// made by CasualArclamp
//! STANAG 4285: 2400 Bd PSK in frames of 256 symbols. A frame is a sync sequence of
//! 80 symbols, then four blocks of 32 data symbols with three probes of 16 between them.

use crate::fec::{conv_encode, viterbi};
use crate::rls::{Rls, psk, refine, search, slice, soft};
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, FS, Rng, mix, resample, shape};

const FRAME: usize = 256;

/// The sync sequence: x^5 + x^2 + 1, period 31.
pub fn sync() -> Vec<C32> {
    let mut s = 0b11010u8;
    (0..80)
        .map(|_| {
            let b = s & 1;
            let f = (s ^ s >> 2) & 1;
            s = s >> 1 | f << 4;
            C32::new(if b == 1 { -1.0 } else { 1.0 }, 0.0)
        })
        .collect()
}

/// The turn of each of the 176 symbols after the sync: x^9 + x^4 + 1, three steps
/// a symbol, started again in each frame.
pub fn scramble() -> Vec<C32> {
    let mut s = 0x1FFu16;
    (0..176)
        .map(|_| {
            let v = (s & 7) as usize;
            for _ in 0..3 {
                let f = (s ^ s >> 4) & 1;
                s = s >> 1 | f << 8;
            }
            psk(v, 8)
        })
        .collect()
}

/// Is symbol `i` after the sync a probe?
fn probe(i: usize) -> bool {
    i % 48 >= 32 && i < 144
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    make(r, secs, 2400.0)
}

/// STANAG 4529: the same frame at half the rate.
pub fn generate_4529(r: &mut Rng, secs: f64) -> Vec<C32> {
    make(r, secs, 1200.0)
}

/// The interleaver has 32 rows. Bit n goes into row 9n mod 32, and row r waits for
/// r × `step` turns.
fn interleave(x: &[u8], step: usize) -> Vec<u8> {
    let turns = x.len() / 32;
    let mut y = vec![0; turns * 32];
    for c in 0..turns {
        for n in 0..32 {
            let r = 9 * n % 32;
            if c + r * step < turns {
                y[(c + r * step) * 32 + r] = x[c * 32 + n];
            }
        }
    }
    y
}

struct Corrected {
    bits: Vec<u8>,
    /// Data bits a frame, and the frames that a bit waits in the interleaver.
    frame: usize,
    wait: usize,
    name: String,
}

/// Remove the interleaver and the error correction (rate 1/2, K = 7). The parity rule
/// of the code finds the interleaver. 8PSK uses a shortened code that is not done here.
fn correct(soft: &[f32], bits: usize) -> Option<Corrected> {
    if bits > 2 {
        return None;
    }
    for (step, kind) in [(bits, "short"), (12 * bits, "long")] {
        let turns = (soft.len() / 32).saturating_sub(31 * step);
        if turns < 12 {
            continue;
        }
        let x: Vec<f32> = (0..turns * 32).map(|i| (i / 32, 9 * (i % 32) % 32)).map(|(c, r)| soft[(c + r * step) * 32 + r]).collect();
        // Slow rates send each pair of code bits 2, 4 or 8 times.
        let hard = |i: usize| x[i] > 0.0;
        let agree = |rep: usize, shift: usize| {
            let v: Vec<bool> = (0..x.len() / 2 / rep - 1)
                .flat_map(|g| (0..2).map(move |b| (g, b)))
                .map(|(g, b)| hard(2 * (g * rep + shift) + b) == hard(2 * (g * rep + shift + rep / 2) + b))
                .collect();
            v.iter().filter(|v| **v).count() as f32 / v.len().max(1) as f32
        };
        // A true repeat agrees inside its group and not across two groups.
        let rep = [8, 4, 2].into_iter().find(|&r| agree(r, 0) > 0.75 && agree(r, r / 2) < 0.7).unwrap_or(1);
        let code: Vec<f32> = x.chunks_exact(2 * rep).flat_map(|g| [0, 1].map(|b| g.iter().skip(b).step_by(2).sum::<f32>())).collect();
        let n = code.len() / 2;
        let mut bad = 0;
        for k in 6..n {
            let mut p = false;
            // A code word times the other polynomial gives the same sum.
            for i in 0..7 {
                p ^= 0x4F >> i & 1 == 1 && code[2 * (k - i)] > 0.0;
                p ^= 0x6D >> i & 1 == 1 && code[2 * (k - i) + 1] > 0.0;
            }
            bad += usize::from(p);
        }
        let share = bad as f32 / (n - 6) as f32;
        if share > 0.5 - 3.5 / (n as f32).sqrt() {
            continue;
        }
        let (data, _) = viterbi(&code);
        return Some(Corrected {
            bits: data,
            frame: 64 * bits / rep,
            wait: (31 * step).div_ceil(4 * bits),
            name: format!("{} bit/s, {kind} interleaver", 600 * bits / rep),
        });
    }
    None
}

fn make(r: &mut Rng, secs: f64, baud: f64) -> Vec<C32> {
    let bits = 1 + r.below(3);
    let (y, c) = (sync(), scramble());
    let n = (secs * baud) as usize;
    // Teletype text with error correction for BPSK and QPSK, random bits for 8PSK.
    let need = (n / FRAME + 2) * 128 * bits;
    let air: Vec<u8> = if bits < 3 {
        let mut data = vec![];
        while data.len() < need {
            for c in crate::rtty::encode("THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 0123456789\r\n") {
                data.push(0);
                data.extend((0..5).map(|i| c >> i & 1));
                data.push(1);
            }
        }
        interleave(&conv_encode(&data), if bits == 2 { 2 } else { 1 })
    } else {
        (0..need).map(|_| r.bit()).collect()
    };
    let mut air = air.chunks_exact(bits).map(|b| {
        let g = b.iter().fold(0usize, |a, b| a << 1 | usize::from(*b));
        psk((0..1 << bits).find(|p| p ^ p >> 1 == g).unwrap(), 1 << bits)
    });
    let mut s = vec![];
    while s.len() < n {
        s.extend(&y);
        s.extend((0..176).map(|i| c[i] * if probe(i) { C32::ONE } else { air.next().unwrap() }));
    }
    let skip = r.below(FRAME);
    shape(&s[skip..n.min(s.len())], baud, 0.2)
}

pub fn test(x: &[C32]) -> Option<Found> {
    find(x, 2400.0, "stanag-4285")
}

pub fn test_4529(x: &[C32]) -> Option<Found> {
    find(x, 1200.0, "stanag-4529")
}

/// The relative clock error: the frame length that puts the most power on the sync
/// sequences of all frames.
fn drift(y: &[C32], seq: &[C32], baud: f64, start: usize, period: usize) -> f64 {
    let s = search(y, seq, baud, 0.0, 1.0);
    let Some(hit) = s.first().map(|s| &s.hit) else { return 0.0 };
    let len = hit.len() as f64;
    // Steps of a quarter of a half symbol at the end, up to 300 ppm.
    let step = 0.25 / len;
    let n = (3e-4 / step).ceil() as i32;
    let power = |slip: f64, shift: f64| -> f32 {
        (0..)
            .map(|f| start as f64 + shift + (f * period) as f64 * (1.0 + slip))
            .take_while(|p| *p + 1.0 < len)
            .filter(|p| *p >= 0.0)
            .map(|p| {
                let u = p.fract() as f32;
                hit[p as usize] * (1.0 - u) + hit[p as usize + 1] * u
            })
            .sum()
    };
    (-n..=n)
        .flat_map(|k| (-4..=4).map(move |s| (f64::from(k) * step, f64::from(s) * 0.5)))
        .map(|(e, s)| (e, power(e, s)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(0.0, |v| v.0)
}

fn find(x: &[C32], baud: f64, mode: &'static str) -> Option<Found> {
    let y = resample(x, FS, 2.0 * baud, baud * 0.6, baud * 0.2);
    let seq = sync();
    let period = 2 * FRAME;
    if y.len() < 6 * period {
        return None;
    }
    // Add up to 56 frames; more does not help the start.
    let part = &y[..y.len().min((14400.0 / baud * 2.0 * baud) as usize)];
    // `refine` can correct half of the frame rate, so the step follows the baud.
    let s = search(part, &seq, baud, 120.0, baud / 400.0);
    let (mut best, mut sum, mut count) = ((0f32, 0usize, 0f64), 0f64, 0f64);
    let frames = part.len() / period - 1;
    for f in &s {
        for p in 0..period {
            let v = f.hit[p..].iter().step_by(period).take(frames).sum::<f32>() / frames as f32;
            sum += f64::from(v);
            count += 1.0;
            if v > best.0 {
                best = (v, p, f.hz);
            }
        }
    }
    let ratio = best.0 / (sum / count) as f32;
    // Noise stays below 3, and other narrow or repeated signals below 4.
    if ratio < 4.0 || best.0 < 0.05 {
        return None;
    }
    let (level, start, hz) = best;
    let hit = &s.iter().find(|f| f.hz == hz)?.hit;
    let mean = |p: usize| hit[p..].iter().step_by(period).take(frames).sum::<f32>() / frames as f32;
    if !crate::serial::alone(start, period, (sum / count) as f32, mean) {
        return None;
    }
    // The clocks of the transmitter and the recorder differ: 100 ppm is 5 symbols in 20 s.
    let slip = drift(&mix(&y, -hz, 2.0 * baud), &seq, baud, start, period);
    let y = resample(x, FS, 2.0 * baud / (1.0 + slip), baud * 0.6, baud * 0.2);
    let hz = refine(&y, &seq, baud, start, period, hz);
    let z = mix(&y, -hz, 2.0 * baud);
    let g = decsig_dsp::power(&z).sqrt().max(1e-9).recip();
    let z: Vec<C32> = z.iter().map(|v| v * g).collect();
    let turn = scramble();
    let n = (z.len() - start) / 2;
    let run = |set: Option<usize>| {
        let mut q = Rls::new(8, 3, 0.99);
        let mut dec = vec![C32::ZERO; n];
        let mut out: Vec<(usize, C32, bool)> = vec![];
        let first = 2 * FRAME.min(n);
        // Learn on the first two frames, then start again at the first symbol.
        for k in (0..first).chain(0..n) {
            let v = q.output(&z, (start + 2 * k) as i64, |i| if k >= i { dec[k - i] } else { C32::ZERO });
            let i = k % FRAME;
            let (want, sure) = if i < 80 {
                (seq[i], true)
            } else {
                let t = turn[i - 80];
                if probe(i - 80) {
                    (t, true)
                } else {
                    let m = set.unwrap_or(8);
                    (psk(slice(v * t.conj(), m), m) * t, set.is_some())
                }
            };
            dec[k] = want;
            if sure {
                q.learn(v, want);
            }
            out.push((k, if i < 80 { v * seq[i] } else { v * turn[i - 80].conj() }, i >= 80 && !probe(i - 80)));
        }
        out.split_off(first)
    };
    // The set of the data symbols, from the mean of their powers.
    let a = run(None);
    let data: Vec<C32> = a.iter().filter(|v| v.2).map(|v| v.1 / v.1.norm().max(1e-9)).collect();
    let mean = |m: i32| (data.iter().map(|v| v.powi(m)).sum::<C32>() / data.len() as f32).norm();
    let (m2, m4, m8) = (mean(2), mean(4), mean(8));
    // A weak signal lowers all three values, and the high powers most. So the values are
    // compared with each other: the true set has the largest one.
    let least = (4.0 / (data.len() as f32).sqrt()).max(0.02);
    let bits = if m2 > least && m2 > m4 {
        1
    } else if m4 > least && m4 > m8 {
        2
    } else {
        3
    };
    let mut b = run(Some(1 << bits));
    // After the end of the signal, the known symbols do not agree. Remove that part: it can
    // be noise or a different signal.
    let known: Vec<f32> = b
        .chunks_exact(FRAME)
        .map(|f| f.iter().filter(|v| !v.2).map(|v| v.1.re.clamp(-2.0, 2.0)).sum::<f32>() / f.iter().filter(|v| !v.2).count() as f32)
        .collect();
    let mut order = known.clone();
    order.sort_unstable_by(f32::total_cmp);
    let usual = order[order.len() * 4 / 5];
    if let Some(last) = (0..known.len()).rev().find(|&k| {
        // Two frames together, so that one weak frame is not the end.
        let v = &known[k.saturating_sub(1)..=k];
        known[k] > 0.4 * usual && v.iter().sum::<f32>() > 0.8 * usual * v.len() as f32 / 2.0
    }) {
        b.truncate((last + 1) * FRAME);
    }
    let probes: Vec<C32> = b.iter().filter(|v| !v.2).map(|v| v.1).collect();
    let noise = probes.iter().map(|v| (v - C32::ONE).norm_sqr()).sum::<f32>() / probes.len() as f32;
    let at = |k: usize| (start + 2 * k) as f64 / (2.0 * baud);
    let points: Vec<Point> = b.iter().filter(|v| v.2).map(|v| Point { t: at(v.0), v: v.1 }).collect();
    let frames_soft: Vec<(f64, Vec<f32>)> =
        b.chunks_exact(FRAME).map(|f| (at(f[FRAME - 1].0), f.iter().filter(|v| v.2).flat_map(|v| soft(v.1, bits)).collect())).collect();
    let mut items: Vec<Item> =
        frames_soft.iter().map(|(t, f)| Item { t: *t, out: Out::Bits(f.iter().map(|s| u8::from(*s > 0.0)).collect()) }).collect();
    let all: Vec<f32> = frames_soft.iter().flat_map(|f| f.1.iter().copied()).collect();
    let data = correct(&all, bits);
    if let Some(d) = &data {
        // The decoder needs one frame to find its state.
        items.extend(
            d.bits
                .chunks_exact(d.frame)
                .enumerate()
                .skip(1)
                .filter_map(|(k, c)| Some(Item { t: frames_soft.get(k + d.wait)?.0, out: Out::Data(c.to_vec()) })),
        );
    }
    let rate = data.map_or(String::new(), |d| format!(", {}", d.name));
    Some(Found {
        map: None,
        mode,
        proved: ratio > 6.0 && best.0 > 0.075,
        quality: level.sqrt().min(1.0),
        why: format!("The sync sequence repeats in {frames} frames, {ratio:.1} times over the noise"),
        offset_hz: hz,
        baud,
        detail: format!("{}{rate}, symbol SNR {:.0} dB", ["BPSK", "QPSK", "8PSK"][bits - 1], -10.0 * noise.max(1e-6).log10()),
        view: View::Constellation,
        points,
        items,
    })
}
