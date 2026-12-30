// made by CasualArclamp
//! STANAG 4285: 2400 Bd PSK in frames of 256 symbols. A frame is a sync sequence of
//! 80 symbols, then four blocks of 32 data symbols with three probes of 16 between them.

use crate::rls::{Rls, psk, search, slice, soft};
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

fn make(r: &mut Rng, secs: f64, baud: f64) -> Vec<C32> {
    let bits = 1 + r.below(3);
    let (y, c) = (sync(), scramble());
    let n = (secs * baud) as usize;
    let mut s = vec![];
    while s.len() < n {
        s.extend(&y);
        s.extend((0..176).map(|i| c[i] * if probe(i) { C32::ONE } else { psk(r.below(1 << bits), 1 << bits) }));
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

fn find(x: &[C32], baud: f64, mode: &'static str) -> Option<Found> {
    let y = resample(x, FS, 2.0 * baud, baud * 0.6, baud * 0.2);
    let seq = sync();
    let period = 2 * FRAME;
    if y.len() < 6 * period {
        return None;
    }
    // Add up to 56 frames; more does not help the start.
    let part = &y[..y.len().min((14400.0 / baud * 2.0 * baud) as usize)];
    let s = search(part, &seq, baud, 120.0, 6.0);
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
    let (m2, m4) = (mean(2), mean(4));
    let bits = if m2 > 0.35 { 1 } else if m4 > 0.2 { 2 } else { 3 };
    let b = run(Some(1 << bits));
    let probes: Vec<C32> = b.iter().filter(|v| !v.2).map(|v| v.1).collect();
    let noise = probes.iter().map(|v| (v - C32::ONE).norm_sqr()).sum::<f32>() / probes.len() as f32;
    let at = |k: usize| (start + 2 * k) as f64 / (2.0 * baud);
    let points: Vec<Point> = b.iter().filter(|v| v.2).map(|v| Point { t: at(v.0), v: v.1 }).collect();
    let items = b
        .chunks_exact(FRAME)
        .map(|f| Item {
            t: at(f[FRAME - 1].0),
            out: Out::Bits(f.iter().filter(|v| v.2).flat_map(|v| soft(v.1, bits)).map(|s| u8::from(s > 0.0)).collect()),
        })
        .collect();
    Some(Found {
        mode,
        proved: ratio > 6.0 && best.0 > 0.075,
        quality: (level * 1.5).min(1.0),
        why: format!("The sync sequence repeats in {frames} frames, {ratio:.1} times over the noise"),
        offset_hz: hz,
        baud,
        detail: format!("{}, symbol SNR {:.0} dB", ["BPSK", "QPSK", "8PSK"][bits - 1], -10.0 * noise.max(1e-6).log10()),
        view: View::Constellation,
        points,
        items,
    })
}
