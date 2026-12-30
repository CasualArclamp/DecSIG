// made by CasualArclamp
//! STANAG 4539, which is also MIL-STD-188-110 Appendix C. 2400 Bd, QPSK to 64QAM.
//! Each frame has 256 data symbols and a known probe of 31 symbols. The signs of the
//! probes tell the data rate and the interleaver. After 72 frames there are 72 more
//! known symbols. From MIL-STD-188-110C, Appendix C. Checked against gr-digitalhf.

use crate::fec::{conv_encode, viterbi_ring};
use crate::rls::psk;
use crate::serial::{Bank, Set, Slot, Symbol, alone, corrected, equalise, follow, psk_set, snr, soft_bits, step_hz, symbol};
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, Rng, mix, shape};

const BAUD: f64 = 2400.0;
const DATA: usize = 256;
const PROBE: usize = 31;
const FRAME: usize = DATA + PROBE;
/// Frames between two preambles, and the length of such a preamble.
const TURN: i64 = 72;
const EXTRA: usize = 72;

const HEAD: [u8; 184] = [
    1, 5, 1, 3, 6, 1, 3, 1, 1, 6, 3, 7, 7, 3, 5, 4, 3, 6, 6, 4, 5, 4, 0, 2, 2, 2, 6, 0, 7, 5, 7, 4, 0, 7, 5, 7, 1, 6, 1, 0, 5, 2, 2, 6, 2,
    3, 6, 0, 0, 5, 1, 4, 2, 2, 2, 3, 4, 0, 6, 2, 7, 4, 3, 3, 7, 2, 0, 2, 6, 4, 4, 1, 7, 6, 2, 0, 6, 2, 3, 6, 7, 4, 3, 6, 1, 3, 7, 4, 6, 5,
    7, 2, 0, 1, 1, 1, 4, 4, 0, 0, 5, 7, 7, 4, 7, 3, 5, 4, 1, 6, 5, 6, 6, 4, 6, 3, 4, 3, 0, 7, 1, 3, 4, 7, 0, 1, 4, 3, 3, 3, 5, 1, 1, 1, 4,
    6, 1, 0, 6, 0, 1, 3, 1, 4, 1, 7, 7, 6, 3, 0, 0, 7, 2, 7, 2, 0, 2, 6, 1, 1, 1, 2, 7, 7, 5, 3, 3, 6, 0, 5, 3, 3, 1, 0, 7, 1, 1, 0, 3, 0,
    4, 0, 7, 3,
];

/// (bit/s, code of the rate, set, steps of the interleaver for 1, 3, 9, 18, 36, 72 frames)
const RATES: [(u32, u8, Set, [usize; 6]); 6] = [
    (3200, 1, Set::Psk(2), [97, 229, 805, 1393, 3281, 6985]),
    (4800, 2, Set::Psk(3), [145, 361, 1045, 2089, 5137, 10273]),
    (6400, 3, Set::Qam(4), [189, 481, 1393, 3281, 6985, 11141]),
    (8000, 4, Set::Qam(5), [201, 601, 1741, 3481, 8561, 14441]),
    (9600, 5, Set::Qam(6), [229, 805, 2089, 5137, 10273, 17329]),
    (12800, 6, Set::Qam(6), [1; 6]),
];
const FRAMES: [usize; 6] = [1, 3, 9, 18, 36, 72];

#[derive(Clone, Copy, Debug, PartialEq)]
struct Kind {
    rate: usize,
    len: usize,
}

impl Kind {
    fn set(&self) -> Set {
        RATES[self.rate].2
    }
    fn coded(&self) -> bool {
        RATES[self.rate].0 < 12800
    }
    /// Code bits of a block.
    fn size(&self) -> usize {
        DATA * self.set().bits() * FRAMES[self.len]
    }
    /// The sign of probe `t` (0 = after the first data of a turn). True = turned by 180 degrees.
    fn sign(&self, t: usize) -> bool {
        let bit = |v: usize, i: usize| v >> (2 - i) & 1 == 1;
        match t % 18 {
            0..=6 => true,
            i @ 8..=10 => bit(RATES[self.rate].1.into(), i - 8),
            i @ 11..14 => bit(self.len + 1, i - 11),
            i @ 14..17 => bit(t / 18 + 1, i - 14),
            _ => false,
        }
    }
    /// The 72 known symbols between two turns, as steps of 45 degrees.
    fn extra(&self) -> Vec<u8> {
        const BARKER: [u8; 13] = [0, 4, 0, 4, 0, 0, 4, 4, 0, 0, 0, 0, 0];
        let mut v = vec![2];
        for i in 0..3 {
            let bits = (RATES[self.rate].1 >> (2 - i) & 1) << 1 | (self.len as u8 + 1) >> (2 - i) & 1;
            let d = [0, 2, 6, 4][usize::from(bits)];
            v.extend(BARKER.map(|b| (b + d) % 8));
        }
        v.push(6);
        v.extend(probe().map(|p| (p + 4) % 8));
        v
    }
}

fn probe() -> [u8; PROBE] {
    const P: [u8; 16] = [0, 0, 0, 0, 0, 2, 4, 6, 0, 4, 0, 4, 0, 6, 4, 2];
    std::array::from_fn(|i| P[i % 16])
}

fn scramble(set: Set) -> Vec<u8> {
    let (n, mask) = if let Set::Qam(b) = set { (b, (1u16 << b) - 1) } else { (3, 7) };
    let mut s = 1u16;
    (0..DATA)
        .map(|_| {
            let v = (s & mask) as u8;
            (0..n).for_each(|_| s = s >> 1 | ((s ^ s >> 4) & 1) << 8);
            v
        })
        .collect()
}

/// The bits of the 8PSK table are Gray with the last bit turned.
fn table(set: Set, bits: &mut [u8]) {
    if set == Set::Psk(3) {
        bits.chunks_exact_mut(3).for_each(|b| b[2] ^= 1);
    }
}

fn encode(k: &Kind, data: &[u8]) -> Vec<u8> {
    let ring: Vec<u8> = data.iter().chain(&data[..6]).copied().collect();
    let code = conv_encode(&ring).split_off(12);
    let cut: Vec<u8> = code.chunks_exact(6).flat_map(|c| [c[0], c[1], c[2], c[5]]).collect();
    let step = RATES[k.rate].3[k.len];
    let mut air = vec![0; cut.len()];
    cut.iter().enumerate().for_each(|(n, b)| air[n * step % cut.len()] = *b);
    air
}

/// The data of one block, and the share of the soft weight that agrees with the code.
fn decode(k: &Kind, air: &[f32]) -> (Vec<u8>, f32) {
    let step = RATES[k.rate].3[k.len];
    let cut: Vec<f32> = (0..air.len()).map(|n| air[n * step % air.len()]).collect();
    let code: Vec<f32> = cut.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2], 0.0, 0.0, c[3]]).collect();
    let (mut bits, agree) = viterbi_ring(&code);
    // The first pair of the code belongs to the seventh bit.
    bits.rotate_right(6);
    (bits, agree)
}

fn make(k: &Kind, r: &mut Rng, secs: f64) -> Vec<C32> {
    let n = (secs * BAUD) as usize;
    let set = k.set();
    let scr = scramble(set);
    let mut s: Vec<C32> = HEAD.iter().map(|v| psk((*v).into(), 8)).collect();
    let known = |s: &mut Vec<C32>, v: &[u8], sign: bool| s.extend(v.iter().map(|v| psk(usize::from(*v) + if sign { 4 } else { 0 }, 8)));
    known(&mut s, &probe(), false);
    let skip = if r.below(2) == 0 { 0 } else { r.below(TURN as usize * FRAME) };
    let mut text = b"The quick brown fox jumps over the lazy dog 0123456789\r\n"
        .iter()
        .cycle()
        .flat_map(|c| std::iter::once(0).chain((0..8).map(move |i| c >> i & 1)).chain(std::iter::once(1)));
    while s.len() < skip + n {
        known(&mut s, &k.extra(), false);
        let mut bits: Vec<u8> = vec![];
        for _ in 0..TURN as usize / FRAMES[k.len] {
            let data: Vec<u8> = text.by_ref().take(if k.coded() { k.size() / 4 * 3 } else { k.size() }).collect();
            bits.extend(if k.coded() { encode(k, &data) } else { data });
        }
        table(set, &mut bits);
        for (t, f) in bits.chunks_exact(DATA * set.bits()).enumerate() {
            s.extend(f.chunks_exact(set.bits()).zip(&scr).map(|(b, c)| symbol(set, *c, b)));
            known(&mut s, &probe(), k.sign(t));
        }
    }
    shape(&s[skip..skip + n], BAUD, 0.25)
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    let k = Kind { rate: r.below(5), len: r.below(4) };
    make(&k, r, secs)
}

/// The place of frame `f` against frame 0, in half symbols. A turn starts at frame `r`.
fn grid(f: i64, r: i64) -> i64 {
    2 * FRAME as i64 * f + 2 * EXTRA as i64 * ((f - r).div_euclid(TURN) - (-r).div_euclid(TURN))
}

/// The rate and the interleaver from the signs of the probes, and the first frame of a
/// turn. `steps` = products of the probe values of frame f + 1 and frame f.
fn signs(steps: &[(i64, f32)], starts: &[i64]) -> Option<(Kind, i64, f32)> {
    let all: f32 = steps.iter().map(|s| s.1.abs()).sum();
    let mut best: Option<(Kind, i64, f32)> = None;
    // The best value of a different kind: few probes can fit more than one.
    let mut next = 0.0;
    for rate in 0..6 {
        for len in 0..6 {
            let k = Kind { rate, len };
            let signs: Vec<bool> = (0..72).map(|t| k.sign(t)).collect();
            for &r in starts {
                let sum: f32 = steps
                    .iter()
                    .map(|(f, v)| {
                        let t = (f - r).rem_euclid(TURN) as usize;
                        if signs[t] == signs[(t + 1) % 72] { *v } else { -v }
                    })
                    .sum();
                let sum = sum / all.max(1e-9);
                if best.is_none_or(|b| sum > b.2) {
                    if let Some(b) = best.filter(|b| b.0 != k) {
                        next = b.2;
                    }
                    best = Some((k, r, sum));
                } else if best.is_some_and(|b| b.0 != k) {
                    next = sum.max(next);
                }
            }
        }
    }
    best.filter(|b| b.2 > 0.5 && b.2 > next + 0.05)
}

pub fn test(x: &[C32]) -> Option<Found> {
    let bank = Bank::new(x, BAUD, PROBE);
    if bank.y.len() < 8 * 2 * FRAME {
        return None;
    }
    let known = probe().map(|v| psk(v.into(), 8));
    let seqs = bank.sequences(&[known.to_vec()]);
    let period = 2 * FRAME;
    let part = 24;
    let one = |hz: f64| {
        let c = &bank.at(&seqs, hz)[0];
        let mut best = (0.0f32, 0usize, 0usize);
        for phase in 0..period {
            let h: Vec<f32> = c[phase.min(c.len())..].iter().step_by(period).map(|v| v.norm_sqr()).collect();
            let len = part.min(h.len());
            for i in (0..=h.len() - len).step_by(part / 2) {
                let m = h[i..i + len].iter().sum::<f32>() / len as f32;
                let z = (m * PROBE as f32 - 1.0) * (len as f32).sqrt();
                if z > best.0 {
                    best = (z, phase, i);
                }
            }
        }
        (hz, best)
    };
    let steps: Vec<f64> = (-6..=6).map(|k| f64::from(k) * 20.0).collect();
    let all: Vec<_> = std::thread::scope(|s| {
        let one = &one;
        let h: Vec<_> = steps.chunks(4).map(|c| s.spawn(move || c.iter().map(|h| one(*h)).collect::<Vec<_>>())).collect();
        h.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    let (hz, (sigma, phase, first)) = all.into_iter().max_by(|a, b| a.1.0.total_cmp(&b.1.0))?;
    if sigma < 8.0 {
        return None;
    }
    let c = bank.at(&seqs, hz).remove(0);
    let mean = |phase: usize| {
        let h = (first..first + part).filter_map(|j| c.get(phase + j * period));
        h.clone().map(|v| v.norm_sqr()).sum::<f32>() / h.count().max(1) as f32
    };
    if !alone(phase, period, 1.0 / PROBE as f32, mean) {
        return None;
    }
    // Frame 0 is in the strongest part, so it is not on the other side of a preamble.
    let power = |i: usize| (0..5).filter_map(|k| c.get(phase + (i + k) * period)).map(|v| v.norm_sqr()).sum::<f32>();
    let zero = (first..first + part).max_by(|a, b| power(*a).total_cmp(&power(*b)))? + 2;
    let place = (phase + zero * period) as i64;
    let at = |f: i64, r: i64, shift: i64| usize::try_from(place + grid(f, r) + shift).ok().filter(|p| *p < c.len());
    // Try each place of the preambles.
    let ways: Vec<_> = (0..TURN)
        .map(|r| {
            let hit = |f: i64, s: i64| at(f, r, s).map(|p| c[p].norm_sqr());
            let l = follow((-2, 3), place as f64, FRAME as f64, 1.0 / PROBE as f32, hit);
            let shift = |f: i64| (l.0 - place as f64 + l.1 * grid(f, r) as f64).round() as i64;
            let sum: f32 = (l.2..l.3).filter_map(|f| hit(f, shift(f))).map(|h| h - 1.0 / PROBE as f32).sum();
            (r, l, sum)
        })
        .collect();
    let top = ways.iter().map(|w| w.2).fold(0.0, f32::max);
    let (r, (start, slip, from, to), sum) = *ways.iter().max_by(|a, b| a.2.total_cmp(&b.2))?;
    let frames = usize::try_from(to - from).ok().filter(|n| *n >= 6)?;
    let level = sum / frames as f32 + 1.0 / PROBE as f32;
    let shift = |f: i64| (start - place as f64 + slip * grid(f, r) as f64).round() as i64;
    // Tuning: from the repeat in each probe, then from probe to probe.
    let y = mix(&bank.y, -hz, 2.0 * BAUD);
    let turn: C32 = (from..to)
        .filter_map(|f| at(f, r, shift(f)))
        .flat_map(|p| (0..15).map(move |i| p + 2 * i))
        .filter_map(|p| {
            let k = (p, *y.get(p + 32)?);
            Some(k.1 * y[k.0].conj())
        })
        .sum();
    let rough = hz + f64::from(turn.arg()) / std::f64::consts::TAU * BAUD / 16.0;
    let c = bank.at(&seqs, rough).remove(0);
    let value = |f: i64, r: i64| at(f, r, shift(f)).map(|p| c[p]);
    let hz = rough
        + step_hz(
            (from..to - 1).filter(|f| (f + 1 - r).rem_euclid(TURN) != 0).filter_map(|f| Some(value(f + 1, r)? * value(f, r)?.conj())),
            FRAME as f64 / BAUD,
        );
    let c = bank.at(&seqs, hz).remove(0);
    let value = |f: i64, r: i64| at(f, r, shift(f)).map(|p| c[p]);
    let steps: Vec<(i64, f32)> = (from..to - 1).filter_map(|f| Some((f, (value(f + 1, r)? * value(f, r)?.conj()).re))).collect();
    // With no preamble in view, many starts fit the grid.
    let starts: Vec<i64> = ways.iter().filter(|w| w.2 > 0.93 * top).map(|w| w.0).collect();
    let found = signs(&steps, &starts).filter(|_| steps.len() >= 12);
    let r = found.map_or(r, |b| b.1);
    let kind = found.map(|b| b.0);

    let z = corrected(x, BAUD, slip, hz);
    let zero = start / (1.0 + slip);
    // Frame f has its data before its probe.
    let begin = |f: i64| zero.round() as i64 + grid(f, r) - 2 * DATA as i64;
    let from = (from..to).find(|f| begin(*f) >= 0)?;
    let to = (from..to).rev().find(|f| begin(*f) + 2 * FRAME as i64 <= z.len() as i64)? + 1;
    let first = |f: i64| (f - r).rem_euclid(TURN) == 0;
    let mut sign = false;
    let mut build = |set: Set| {
        let scr = scramble(set);
        let mut slots = vec![];
        // The place of each frame in the slots.
        let mut frame = vec![];
        for f in from..to {
            if f > from && first(f) {
                match &kind {
                    Some(k) => slots.extend(k.extra().iter().map(|v| Slot::Known(psk((*v).into(), 8)))),
                    None => slots.extend([Slot::Skip; EXTRA]),
                }
            }
            frame.push(slots.len());
            slots.extend(scr.iter().map(|s| Slot::Data(*s)));
            match &kind {
                Some(k) => sign = k.sign((f - r).rem_euclid(TURN) as usize),
                None if f > from => {
                    // Without a pattern: the sign against the last probe.
                    sign ^= steps.iter().find(|s| s.0 == f - 1).is_some_and(|s| s.1 < 0.0);
                }
                None => {}
            }
            slots.extend(known.iter().map(|v| Slot::Known(if sign { -v } else { *v })));
        }
        (slots, frame)
    };
    let learn = 6 * FRAME;
    let set = if let Some(k) = kind {
        k.set()
    } else {
        let (slots, _) = build(Set::Psk(0));
        psk_set(&equalise(&z, begin(from), &slots, Set::Psk(0), learn))
    };
    let (slots, place) = build(set);
    let out = equalise(&z, begin(from), &slots, set, learn);
    let time = |k: usize| (begin(from) as f64 + 2.0 * k as f64) * (1.0 + slip) / (2.0 * BAUD);
    let frame = |i: usize| -> &[Symbol] { &out[place[i]..place[i] + FRAME] };
    let noise = |i: usize| frame(i)[DATA..].iter().map(|v| (v.v - C32::ONE).norm_sqr()).sum::<f32>() / PROBE as f32;
    let good = |i: &usize| noise(*i) < 0.7;
    let head = (0..place.len()).find(good).unwrap_or(0);
    let tail = (0..place.len()).rev().find(good).map_or(0, |i| i + 1);
    let mut points = vec![];
    let mut soft = vec![];
    let mut items = vec![];
    for i in 0..place.len() {
        let mut s: Vec<f32> = vec![];
        for v in &frame(i)[..DATA] {
            s.extend(soft_bits(set, v));
        }
        if set == Set::Psk(3) {
            s.chunks_exact_mut(3).for_each(|b| b[2] = -b[2]);
        }
        if (head..tail).contains(&i) {
            points.extend(frame(i)[..DATA].iter().map(|v| Point { t: time(v.k), v: v.v }));
            let bits = s.iter().map(|v| u8::from(*v > 0.0)).collect();
            items.push(Item { t: time(place[i] + FRAME), out: Out::Bits(bits) });
        }
        soft.push(s);
    }
    let mut detail = set.name().to_string();
    let mut fits = None;
    if let Some(k) = kind {
        let n = FRAMES[k.len];
        detail += &format!(", {} bit/s, interleaver of {n} frame{}", RATES[k.rate].0, if n == 1 { "" } else { "s" });
        let mut agree = vec![];
        for i in (head..(tail + 1).saturating_sub(n)).filter(|i| ((from + *i as i64 - r).rem_euclid(TURN) as usize).is_multiple_of(n)) {
            let air = soft[i..i + n].concat();
            let bits = if k.coded() {
                let (b, a) = decode(&k, &air);
                agree.push(a);
                b
            } else {
                air.iter().map(|v| u8::from(*v > 0.0)).collect()
            };
            items.push(Item { t: time(place[i + n - 1] + FRAME), out: Out::Data(bits) });
        }
        if !agree.is_empty() {
            fits = Some(agree.iter().sum::<f32>() / agree.len() as f32);
        }
    }
    let code = fits.map_or(String::new(), |a| format!(", {:.0} % of the code agrees", 100.0 * a));
    Some(Found {
        map: None,
        mode: "stanag-4539",
        proved: sigma > 14.0 && level > 0.1,
        quality: level.sqrt().min(1.0),
        why: format!("{frames} known probes of 31 symbols, {sigma:.0} sigma over the noise"),
        offset_hz: hz,
        baud: BAUD,
        detail: format!("{detail}, symbol SNR {:.0} dB{code}", snr(&out)),
        view: View::Constellation,
        points,
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn a_block_goes_round() {
        for k in (0..5).flat_map(|rate| (0..6).map(move |len| Kind { rate, len })) {
            let mut r = Rng::new(3);
            let data: Vec<u8> = (0..k.size() / 4 * 3).map(|_| r.below(2) as u8).collect();
            let air: Vec<f32> = encode(&k, &data).iter().map(|b| f32::from(*b) * 2.0 - 1.0).collect();
            let (d, agree) = decode(&k, &air);
            assert!(d == data && agree > 0.99, "{k:?} {agree}");
        }
    }

    #[test]
    fn each_rate_gives_its_text() {
        std::thread::scope(|s| {
            for (i, (rate, len)) in [(0, 0), (0, 2), (1, 1), (1, 3), (2, 0), (2, 2), (3, 1), (4, 0), (4, 3), (5, 0)].into_iter().enumerate()
            {
                s.spawn(move || {
                    let k = Kind { rate, len };
                    let x = make(&k, &mut Rng::new(i as u64 + 1), 10.0);
                    let snr = [17.0, 20.0, 24.0, 27.0, 32.0, 40.0][rate];
                    let y = chan::pass(&x, &chan::model("awgn").unwrap(), snr, 23.0, 5);
                    let f = test(&y).unwrap_or_else(|| panic!("{k:?}"));
                    let data: Vec<Vec<u8>> =
                        f.items.iter().filter_map(|i| if let Out::Data(d) = &i.out { Some(d.clone()) } else { None }).collect();
                    println!("{k:?} | {} | {} | {:.1} Hz | {} blocks", f.detail, f.why, f.offset_hz, data.len());
                    assert!(f.proved && (f.offset_hz - 23.0).abs() < 1.0, "{k:?} {} {}", f.detail, f.offset_hz);
                    let text = crate::codes::auto(&data.concat()).map_or(String::new(), |a| a.text);
                    assert!(text.contains("brown fox jumps"), "{k:?}: {} {text}", f.detail);
                });
            }
        });
    }
}
