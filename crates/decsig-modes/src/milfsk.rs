// made by CasualArclamp
//! Military FSK signals with a rule in their bits: the synchronisation of the T-219
//! "Yakhta" voice scrambler, the Russian 20 Bd FSK with a shift of 7 kHz, and the
//! Japanese signal with 8 tones. The rules are measured on recordings of the Signal
//! Identification Wiki.

use crate::fsk::{Slide, eye, find_pair, level};
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, FS, Rng, fsk, spec::psd};
use std::f64::consts::TAU;

/// The bits as text, 48 in a line.
fn lines(bits: &[(f64, u8)]) -> Vec<Item> {
    bits.chunks(48).map(|c| Item { t: c[c.len() - 1].0, out: Out::Bits(c.iter().map(|b| b.1).collect()) }).collect()
}

// ---------------------------------------------------------------- Yakhta

const YAKHTA: f64 = 100.0;
const SHIFT: f64 = 140.0;
/// Each bit is the sum of the bits 49 and 52 places before it.
const TAPS: (usize, usize) = (49, 52);

pub fn yakhta(r: &mut Rng, secs: f64) -> Vec<C32> {
    let n = (secs * YAKHTA) as usize;
    let mut b: Vec<u8> = (0..TAPS.1).map(|_| r.bit()).collect();
    while b.len() < n {
        b.push(b[b.len() - TAPS.0] ^ b[b.len() - TAPS.1]);
    }
    fsk(&b.iter().map(|b| (f64::from(*b) - 0.5) * SHIFT).collect::<Vec<_>>(), YAKHTA)
}

pub fn test_yakhta(x: &[C32]) -> Option<Found> {
    let (centre, _) = find_pair(x, SHIFT, YAKHTA, 600.0)?;
    let d = level(x, centre, SHIFT, YAKHTA);
    // Real sets have a clock error of up to 1 %.
    let mut best = (0.0f64, YAKHTA, 0.0, 0usize);
    let read = |baud: f64, start: f64| -> Vec<f32> { crate::fsk::sample(&d, start, baud) };
    for i in -10..=10 {
        let baud = YAKHTA * (1.0 + f64::from(i) * 0.001);
        for p in 0..10 {
            let start = f64::from(p) * FS / baud / 10.0;
            let v = read(baud, start);
            let (mut sum, mut n) = (0.0, 0usize);
            for k in TAPS.1..v.len() {
                // Steady bits obey the rule with no signal in them.
                let ones = v[k - TAPS.1..k].iter().filter(|v| **v > 0.0).count();
                if (12..=40).contains(&ones) {
                    sum += f64::from(v[k].signum() * v[k - TAPS.0].signum() * v[k - TAPS.1].signum());
                    n += 1;
                }
            }
            if n >= 150 {
                let s = sum / (n as f64).sqrt();
                if s.abs() > best.0.abs() {
                    best = (s, baud, start, n);
                }
            }
        }
    }
    let (sigma, baud, start, n) = best;
    let agree = 0.5 + 0.5 * sigma.abs() / (n.max(1) as f64).sqrt();
    if sigma.abs() < 9.0 || agree < 0.92 {
        return None;
    }
    // An idle pattern that repeats can obey the rule for most bits.
    let v = read(baud, start);
    let repeats = |p: usize| {
        let same = v.iter().zip(&v[p..]).filter(|(a, b)| (**a > 0.0) == (**b > 0.0)).count();
        same * 100 > 80 * (v.len() - p)
    };
    if (1..=TAPS.1).any(repeats) {
        return None;
    }
    // With the 1 as the upper tone, the sum of three signs is -1 for a true sum.
    let bits: Vec<(f64, u8)> = read(baud, start)
        .iter()
        .enumerate()
        .map(|(k, v)| ((start + (k as f64 + 0.5) * FS / baud) / FS, u8::from((*v > 0.0) == (sigma < 0.0))))
        .collect();
    Some(Found {
        map: None,
        mode: "yakhta",
        proved: true,
        quality: agree as f32,
        why: format!("{:.0} % of {n} bits obey the shift register with 52 stages", agree * 100.0),
        offset_hz: centre,
        baud,
        detail: format!("Synchronisation {baud:.1} Bd, shift about {SHIFT:.0} Hz, between two parts of scrambled voice"),
        view: View::Eye,
        points: eye(&d, start, baud),
        items: lines(&bits),
    })
}

// ---------------------------------------------------------------- 20 Bd, 7 kHz

const SLOW: f64 = 20.0;
/// The bits repeat after 255.
const LOOP7K: [u8; 255] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 1, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 1, 1, 1, 0, 0, 1, 1, 1, 1, 0, 0,
    0, 0, 0, 0, 0, 0, 1, 1, 0, 1, 1, 0, 1, 0, 1, 1, 1, 0, 1, 1, 0, 0, 0, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0, 1, 0, 0, 0, 1, 0, 1, 1, 0, 0, 0, 0,
    0, 1, 0, 1, 0, 1, 1, 0, 0, 1, 1, 0, 0, 0, 1, 1, 1, 1, 0, 1, 0, 1, 1, 0, 1, 1, 0, 0, 0, 1, 0, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 1, 1, 1, 0,
    1, 1, 1, 1, 0, 0, 1, 1, 1, 1, 0, 0, 1, 0, 0, 0, 1, 1, 1, 0, 1, 1, 1, 1, 1, 1, 1, 1, 0, 1, 1, 1, 1, 1, 0, 1, 0, 0, 0, 0, 0, 1, 0, 1, 0,
    1, 0, 0, 0, 1, 0, 1, 0, 1, 0, 1, 1, 0, 0, 0, 0, 1, 0, 1, 1, 1, 1, 1, 0, 0, 1, 0, 1, 1, 0, 0, 0, 0, 1, 0, 0, 1, 1, 1, 0, 1, 0, 0, 1, 1,
    1, 1, 0, 1, 0, 1, 1, 1, 1, 1, 0, 1, 1, 1, 1, 0, 1, 1, 0, 1, 0, 1, 1, 1, 1, 1, 1, 0, 1, 1,
];

/// One of the two tones: it is on for the bits with its value.
pub fn slow7k(r: &mut Rng, secs: f64) -> Vec<C32> {
    let (from, tone) = (r.below(255), r.bit());
    let step = FS / SLOW;
    (0..(secs * FS) as usize)
        .map(|i| {
            let b = LOOP7K[(from + (i as f64 / step) as usize) % 255];
            if b == tone { C32::ONE } else { C32::ZERO }
        })
        .collect()
}

pub fn test_slow7k(x: &[C32]) -> Option<Found> {
    const HOP: usize = 60;
    if (x.len() as f64) < 5.0 * FS {
        return None;
    }
    // The strongest tone in the channel.
    let p = psd(x, 4096);
    let top = (0..p.len()).max_by(|a, b| p[*a].total_cmp(&p[*b]))?;
    let hz = (top as f64 - p.len() as f64 / 2.0) * FS / p.len() as f64;
    let len = (FS / SLOW) as usize;
    let tone = Slide::new(x, hz);
    let e: Vec<f32> = (0..(x.len() - len) / HOP).map(|i| tone.at(i * HOP + len / 2, len)).collect();
    // The level against the strongest value of 3 s, so a fade has less effect. -1 to 1.
    let wide = 3 * 200 / 2;
    let v: Vec<f32> = (0..e.len())
        .map(|i| {
            let most = e[i.saturating_sub(wide)..(i + wide).min(e.len())].iter().copied().fold(1e-9, f32::max);
            2.0 * e[i] / most - 1.0
        })
        .collect();
    let per = len / HOP;
    let mut best = (0.0f32, 0usize, 0usize, 0usize);
    for start in 0..per {
        let b: Vec<f32> = v[start..].iter().step_by(per).copied().collect();
        let mean = b.iter().sum::<f32>() / b.len() as f32;
        let power = b.iter().map(|v| (v - mean).powi(2)).sum::<f32>().sqrt();
        for from in 0..255 {
            let s: f32 = b.iter().enumerate().map(|(k, v)| (v - mean) * if LOOP7K[(from + k) % 255] == 1 { 1.0 } else { -1.0 }).sum();
            // Noise gives a normal value with a deviation of 1.
            let s = s / power.max(1e-9);
            if s.abs() > best.0.abs() {
                best = (s, start, from, b.len());
            }
        }
    }
    let (sigma, start, _, n) = best;
    let fit = sigma.abs() / (n as f32).sqrt();
    if sigma.abs() < 6.5 || fit < 0.5 {
        return None;
    }
    let upper = sigma > 0.0;
    let bits: Vec<(f64, u8)> = v[start..]
        .iter()
        .step_by(per)
        .enumerate()
        .map(|(k, v)| (((start + k * per) * HOP + len) as f64 / FS, u8::from((*v > 0.0) == upper)))
        .collect();
    let points = e
        .iter()
        .zip(&v)
        .enumerate()
        .map(|(i, (_, v))| Point { t: (i * HOP + len / 2) as f64 / FS, v: C32::new((v + 1.0) / 2.0, 0.0) })
        .collect();
    Some(Found {
        map: None,
        mode: "ru-fsk-7k",
        proved: sigma.abs() > 8.0 && fit > 0.6,
        quality: fit.min(1.0),
        why: format!("{n} bits fit the known sequence of 255 bits, {:.0} sigma over the noise", sigma.abs()),
        offset_hz: hz,
        baud: SLOW,
        detail: format!("The tone for the {}. The other tone is 7 kHz away", u8::from(upper)),
        view: View::Envelope,
        points,
        items: lines(&bits),
    })
}

// ---------------------------------------------------------------- Japan, 8 tones

/// Half a bit: the two halves are opposite.
const HALF: f64 = 100.0;
const STEP: f64 = 300.0;
/// Two channels. Each has two tone pairs: (tone for 0, tone for 1), counted from the lowest.
const PAIRS: [[(usize, usize); 2]; 2] = [[(0, 3), (5, 6)], [(1, 2), (4, 7)]];

pub fn japan8(r: &mut Rng, secs: f64) -> Vec<C32> {
    let n = (secs * FS) as usize;
    let half = (FS / HALF) as usize;
    let mut x = vec![C32::ZERO; n];
    for (c, pairs) in PAIRS.iter().enumerate() {
        let bits: Vec<u8> = (0..n / half / 2 + 2).map(|_| r.bit()).collect();
        for (i, v) in x.iter_mut().enumerate() {
            // The second channel is a quarter of a bit later.
            let h = (i + c * half / 2) / half;
            let b = bits[h / 2] ^ (h % 2) as u8;
            for p in pairs {
                let t = if b == 1 { p.1 } else { p.0 };
                *v += C32::cis((TAU * ((t as f64 - 3.5) * STEP * i as f64 / FS).fract()) as f32);
            }
        }
    }
    x
}

pub fn test_japan8(x: &[C32]) -> Option<Found> {
    const HOP: usize = 15;
    let half = (FS / HALF) as usize;
    if x.len() < 3 * FS as usize {
        return None;
    }
    let part = &x[..x.len().min(3 * FS as usize)];
    // For one tuning: the levels of the four tone pairs, -1 to 1.
    let pairs = |x: &[C32], hz: f64| -> Vec<Vec<f32>> {
        let tones: Vec<Vec<f32>> = (0..8)
            .map(|t| {
                let s = Slide::new(x, hz + (t as f64 - 3.5) * STEP);
                (0..(x.len() - half) / HOP).map(|i| s.at(i * HOP + half / 2, half)).collect()
            })
            .collect();
        PAIRS.iter().flatten().map(|p| tones[p.1].iter().zip(&tones[p.0]).map(|(a, b)| (a - b) / (a + b).max(1e-9)).collect()).collect()
    };
    let per = half / HOP;
    // For one channel: (sum, start, both copies agree, the halves are opposite, count).
    let check = |v: &[Vec<f32>], c: usize| {
        (0..per)
            .map(|p| {
                let copy = |i: usize| (v[2 * c][i], v[2 * c + 1][i]);
                let at: Vec<usize> = (p..v[0].len()).step_by(per).collect();
                let same = at.iter().filter(|i| copy(**i).0 * copy(**i).1 > 0.0).count() as f32 / at.len() as f32;
                let sum = |i: usize| copy(i).0 + copy(i).1;
                let turn = (0..2)
                    .map(|o| {
                        let w: Vec<bool> = at[o..].chunks_exact(2).map(|w| sum(w[0]) * sum(w[1]) < 0.0).collect();
                        (w.iter().filter(|v| **v).count() as f32 / w.len() as f32, o)
                    })
                    .max_by(|a, b| a.0.total_cmp(&b.0))
                    .unwrap();
                (same + turn.0, p, same, turn, at.len())
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap()
    };
    let look = |hz: f64| {
        let v = pairs(part, hz);
        let (a, b) = (check(&v, 0), check(&v, 1));
        (a.0.min(b.0), hz)
    };
    let steps: Vec<f64> = (-24..=24).map(|i| f64::from(i) * 25.0).collect();
    let (score, hz) = std::thread::scope(|s| {
        let look = &look;
        let jobs: Vec<_> = steps.chunks(7).map(|c| s.spawn(move || c.iter().map(|h| look(*h)).collect::<Vec<_>>())).collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap()).max_by(|a, b| a.0.total_cmp(&b.0))
    })?;
    // Chance gives about 0.5 for each of the two rules.
    if score < 1.45 {
        return None;
    }
    // The rules pass over a range of tunings. The power in the 8 narrow tones has its top at one.
    let power = |hz: f64| -> f64 {
        (0..8)
            .map(|t| {
                let z = decsig_dsp::mix(part, -(hz + (f64::from(t) - 3.5) * STEP), FS);
                z.chunks_exact(2 * half).map(|c| f64::from(c.iter().sum::<C32>().norm_sqr())).sum::<f64>()
            })
            .sum()
    };
    let fine: Vec<(f64, f64)> = (-20..=20).map(|i| hz + f64::from(i) * 5.0).map(|h| (h, power(h))).collect();
    let mean = fine.iter().map(|f| f.1).sum::<f64>() / fine.len() as f64;
    let over: Vec<(f64, f64)> = fine.iter().map(|f| (f.0, (f.1 - mean).max(0.0))).collect();
    let hz = over.iter().map(|f| f.0 * f.1).sum::<f64>() / over.iter().map(|f| f.1).sum::<f64>().max(1e-12);
    let v = pairs(x, hz);
    let c = [check(&v, 0), check(&v, 1)];
    let (same, turn) = (c[0].2.min(c[1].2), c[0].3.0.min(c[1].3.0));
    let mut items = vec![];
    for (i, c) in c.iter().enumerate() {
        let bits: Vec<(f64, u8)> = (c.1 + c.3.1 * per..v[0].len())
            .step_by(2 * per)
            .map(|p| {
                let sum = |p: usize| if p < v[0].len() { v[2 * i][p] + v[2 * i + 1][p] } else { 0.0 };
                (((p + 2 * per) * HOP) as f64 / FS, u8::from(sum(p) > sum(p + per)))
            })
            .collect();
        // A radar with 50 sweeps in a second gives the same bit all the time.
        let ones = bits.iter().filter(|b| b.1 == 1).count();
        if ones * 10 < bits.len() || ones * 10 > 9 * bits.len() {
            return None;
        }
        for b in bits.chunks(48) {
            let text: String = b.iter().map(|b| char::from(b'0' + b.1)).collect();
            items.push(Item { t: b[b.len() - 1].0, out: Out::Line(format!("Channel {}: {text}", i + 1)) });
        }
    }
    items.sort_by(|a, b| a.t.total_cmp(&b.t));
    let d: Vec<f32> = (0..v[0].len() * HOP).map(|i| ((v[0][i / HOP] + v[1][i / HOP]) / 2.0).clamp(-1.0, 1.0)).collect();
    Some(Found {
        map: None,
        mode: "jpn-fsk-8",
        proved: same > 0.8 && turn > 0.8 && c[0].4 > 200,
        quality: (same + turn) / 2.0,
        why: format!("The two copies agree with {:.0} %, the halves of the bits with {:.0} %", same * 100.0, turn * 100.0),
        offset_hz: hz,
        baud: HALF,
        detail: "Two FSK channels of 50 bit/s, each on two tone pairs, 8 tones 300 Hz apart".into(),
        view: View::Eye,
        points: eye(&d, (c[0].1 * HOP + half / 2) as f64, HALF),
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn each_name_is_only_for_its_own_signal() {
        type Make = fn(&mut Rng, f64) -> Vec<C32>;
        type Test = fn(&[C32]) -> Option<Found>;
        let all: [(&str, Make, Test); 3] =
            [("yakhta", yakhta, test_yakhta), ("ru-fsk-7k", slow7k, test_slow7k), ("jpn-fsk-8", japan8, test_japan8)];
        for (id, make, _) in all {
            let y = chan::pass(&make(&mut Rng::new(4), 12.0), &chan::model("awgn").unwrap(), 8.0, 13.0, 5);
            for (other, _, test) in all {
                let f = test(&y);
                if let Some(f) = &f {
                    println!("{id} as {other}: {} {} | {:.1} Hz", f.proved, f.why, f.offset_hz);
                }
                assert_eq!(f.as_ref().is_some_and(|f| f.proved), id == other, "{id} as {other}");
                assert!(id != other || (f.unwrap().offset_hz - 13.0).abs() < 26.0);
            }
        }
    }

    /// The bits of the generator obey the rule after the reader.
    #[test]
    fn yakhta_gives_its_bits() {
        let f = test_yakhta(&yakhta(&mut Rng::new(9), 8.0)).unwrap();
        let b: Vec<u8> = f.items.iter().flat_map(|i| if let Out::Bits(b) = &i.out { b.clone() } else { vec![] }).collect();
        let ok = (60..700).filter(|i| b[*i] == b[i - TAPS.0] ^ b[i - TAPS.1]).count();
        assert!(ok > 630, "{ok}");
    }
}
