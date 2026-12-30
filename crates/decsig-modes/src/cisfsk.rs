// made by CasualArclamp
//! Russian two-tone signals with one or three channels. The exact speed, the shift, the
//! places of the channels and a fixed bit in each frame name the system. The values are
//! from the Signal Identification Wiki and from measurements on its recordings.

use crate::fsk::{clock, eye, find_pair, level, sample};
use crate::{Found, Item, Out, View};
use decsig_dsp::{C32, C64, FS, Rng, fsk, spec::psd};
use std::f64::consts::TAU;

struct Kind {
    id: &'static str,
    shift: f64,
    bauds: &'static [f64],
    /// Hz between the three channels, or 0 for one channel.
    apart: f64,
    /// Bits in a frame with a fixed bit, or 0 when no frame is known.
    frame: usize,
}

const KINDS: [Kind; 6] = [
    Kind { id: "cis-11", shift: 500.0, bauds: &[100.72], apart: 0.0, frame: 11 },
    Kind { id: "cis-14", shift: 490.0, bauds: &[95.76], apart: 0.0, frame: 14 },
    Kind { id: "cis-40-5", shift: 500.0, bauds: &[40.5], apart: 0.0, frame: 0 },
    Kind { id: "cis-81-81", shift: 500.0, bauds: &[80.95], apart: 0.0, frame: 0 },
    Kind { id: "cis-3x144", shift: 240.0, bauds: &[145.09], apart: 966.0, frame: 0 },
    Kind { id: "cis-3xbaudot", shift: 240.0, bauds: &[100.85], apart: 970.0, frame: 0 },
];

/// One channel: its level, and how well the changes agree with the clock.
struct Channel {
    level: Vec<f32>,
    fit: f64,
    changes: usize,
}

fn channel(x: &[C32], centre: f64, shift: f64, baud: f64) -> Channel {
    let level = level(x, centre, shift, baud);
    let mut changes = vec![];
    let mut side = 0.0f32;
    let mut last = 0;
    // A change counts when the level goes clearly to the other side.
    for (i, v) in level.iter().enumerate() {
        if v.abs() > 0.3 {
            if side * v < 0.0 {
                changes.push((last + i) as f64 / 2.0);
            }
            side = v.signum();
            last = i;
        }
    }
    Channel { fit: agree(&changes, baud), changes: changes.len(), level }
}

/// How well the times agree with a clock: 1 = all, 0 = chance.
fn agree(times: &[f64], baud: f64) -> f64 {
    let (mut sum, mut n) = (0.0, 0);
    // Parts of about 100 changes, so a small clock error has a small effect.
    for c in times.chunks(100).filter(|c| c.len() >= 20) {
        sum += c.iter().map(|t| C64::from_polar(1.0, TAU * t * baud / FS)).sum::<C64>().norm();
        n += c.len();
    }
    if n == 0 { 0.0 } else { sum / n as f64 }
}

/// The best fixed bit of a frame: its place and its share.
fn fixed(b: &[u8], frame: usize) -> (usize, f32) {
    (0..frame)
        .map(|p| {
            let (mut n, mut ones) = (0, 0);
            b.iter().skip(p).step_by(frame).for_each(|v| {
                n += 1;
                ones += usize::from(*v);
            });
            (p, ones.max(n - ones) as f32 / n.max(1) as f32)
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or((0, 0.0))
}

fn find(x: &[C32], k: &Kind) -> Option<Found> {
    if x.len() < 48_000 {
        return None;
    }
    let baud = k.bauds[0];
    let places: &[f64] = if k.apart > 0.0 { &[-1.0, 0.0, 1.0] } else { &[0.0] };
    let centres = if k.apart > 0.0 { triples(x, k) } else { vec![find_pair(x, k.shift, baud, 900.0)?.0] };
    let (centre, all) = centres
        .into_iter()
        .map(|c| (c, places.iter().map(|p| channel(x, c + p * k.apart, k.shift, baud)).collect::<Vec<_>>()))
        .max_by(|a, b| least(&a.1).total_cmp(&least(&b.1)))?;
    let fit = least(&all);
    // Chance gives about 0.1. One of three channels can be weak.
    let two = all.iter().map(|c| c.fit).sum::<f64>() - fit;
    let limit = if k.apart > 0.0 { 0.2 } else { 0.45 };
    if fit < limit || k.apart > 0.0 && two < 0.85 || all.iter().any(|c| c.changes < 40) {
        return None;
    }
    let mut first = vec![];
    let bits: Vec<Vec<u8>> = all
        .iter()
        .map(|c| {
            let a = clock(&c.level, baud);
            first.push(a);
            sample(&c.level, a, baud).iter().map(|v| u8::from(*v > 0.0)).collect()
        })
        .collect();
    let middle = bits.len() / 2;
    // A radar also has a regular level, but it changes many times in a symbol, and it is
    // not steady in the middle of a symbol.
    let steady = all
        .iter()
        .zip(&first)
        .filter(|(c, f)| {
            let v = sample(&c.level, **f, baud);
            v.iter().map(|v| v.abs()).sum::<f32>() > 0.4 * v.len() as f32 && c.changes < v.len()
        })
        .count();
    if steady * 3 < 2 * all.len() {
        return None;
    }
    let end = |bit: usize| (first[middle] + (bit as f64 + 0.5) * FS / baud) / FS;
    let mut proved = fit > if k.apart > 0.0 { 0.22 } else { 0.5 };
    let (why, mut detail);
    let mut items = vec![];
    if k.apart > 0.0 {
        why = format!("three channels have the same clock, the weakest agrees with {:.0} %", fit * 100.0);
        detail = format!("FSK, 3 channels, {:.0} Hz apart, {baud:.2} Bd, shift {:.0} Hz", k.apart, k.shift);
        for (i, line) in (0..).zip(bits[middle].chunks(48)) {
            for (c, b) in bits.iter().enumerate() {
                let b = &b[(i * 48).min(b.len())..((i + 1) * 48).min(b.len())];
                let text: String = b.iter().map(|b| char::from(b'0' + b)).collect();
                items.push(Item { t: end(i * 48 + line.len()), out: Out::Line(format!("{}: {text}", char::from(b'A' + c as u8))) });
            }
        }
    } else {
        detail = format!("FSK, {baud:.2} Bd, shift {:.0} Hz", k.shift);
        // A signal with half of the speed also agrees with this clock.
        if k.frame == 0 {
            let odd = |p: usize| bits[0].windows(2).skip(p).step_by(2).filter(|w| w[0] != w[1]).count();
            let (a, b) = (odd(0), odd(1));
            if a.min(b) * 5 < a.max(b) {
                return None;
            }
            proved = false;
            why = format!("only the speed and the shift agree, the clock with {:.0} %", fit * 100.0);
        } else {
            let (place, share) = fixed(&bits[0], k.frame);
            // Other frame lengths must not have a fixed bit.
            let other = [k.frame - 2, k.frame - 1, k.frame + 1, k.frame + 2].map(|f| fixed(&bits[0], f).1).into_iter().fold(0.0, f32::max);
            if share < 0.93 || other > share - 0.03 {
                return None;
            }
            proved &= share > 0.96 && bits[0].len() >= 25 * k.frame && other < share - 0.05;
            why = format!("one bit of each {} is fixed in {:.0} % of the frames", k.frame, share * 100.0);
            detail += &format!(", frames of {} bits", k.frame);
            let from = (place + 1) % k.frame;
            items = bits[0][from..]
                .chunks(k.frame)
                .enumerate()
                .map(|(i, c)| Item { t: end(from + i * k.frame + c.len()), out: Out::Bits(c.to_vec()) })
                .collect();
        }
        if items.is_empty() {
            items = bits[0].chunks(16).enumerate().map(|(i, c)| Item { t: end(i * 16 + c.len()), out: Out::Bits(c.to_vec()) }).collect();
        }
    }
    Some(Found {
        map: None,
        mode: k.id,
        proved,
        quality: if proved { 0.8 + 0.2 * fit as f32 } else { 0.7 * fit as f32 },
        why,
        offset_hz: centre,
        baud,
        detail,
        view: View::Eye,
        points: eye(&all[middle].level, first[middle], baud),
        items,
    })
}

/// The best places for the middle of three channels: all six tones are strong there.
fn triples(x: &[C32], k: &Kind) -> Vec<f64> {
    const N: usize = 2400;
    let hz = FS / N as f64;
    let p = psd(x, N);
    let half = (k.bauds[0] * 0.2 / hz) as i64;
    let sum = |f: f64| -> f32 {
        let c = (f / hz).round() as i64 + (N / 2) as i64;
        (c - half..=c + half).map(|i| p.get(i as usize).copied().unwrap_or(0.0)).sum()
    };
    let value = |c: f64| -> f32 {
        let pairs = [-1.0, 0.0, 1.0].map(|p| {
            let c = c + p * k.apart;
            (sum(c - k.shift / 2.0) * sum(c + k.shift / 2.0)).sqrt()
        });
        let gaps = sum(c - k.apart / 2.0) + sum(c + k.apart / 2.0);
        pairs.iter().map(|v| v.max(1e-20).ln()).sum::<f32>() / 3.0 - gaps.max(1e-20).ln() * 0.3
    };
    let mut v: Vec<(f32, f64)> = (-120..=120).map(|i| f64::from(i) * hz).map(|c| (value(c), c)).collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut out: Vec<f64> = vec![];
    for (_, c) in v {
        if out.iter().all(|o| (o - c).abs() > 25.0) {
            out.push(c);
        }
        if out.len() == 3 {
            break;
        }
    }
    out
}

fn least(v: &[Channel]) -> f64 {
    v.iter().map(|c| c.fit).fold(1.0, f64::min)
}

fn make(k: &Kind, r: &mut Rng, secs: f64) -> Vec<C32> {
    let baud = k.bauds[0];
    let places: &[f64] = if k.apart > 0.0 { &[-1.0, 0.0, 1.0] } else { &[0.0] };
    let mut x = vec![C32::ZERO; (secs * FS) as usize];
    for p in places {
        let f: Vec<f64> = (0..(secs * baud) as usize + 2)
            .map(|i| {
                let one = if k.frame > 0 && i % k.frame == 0 { 1 } else { r.bit() };
                p * k.apart + if one == 1 { k.shift / 2.0 } else { -k.shift / 2.0 }
            })
            .collect();
        x.iter_mut().zip(fsk(&f, baud)).for_each(|(a, b)| *a += b);
    }
    x
}

macro_rules! kinds {
    ($($n:literal $make:ident $test:ident)*) => { $(
        pub fn $make(r: &mut Rng, secs: f64) -> Vec<C32> {
            make(&KINDS[$n], r, secs)
        }
        pub fn $test(x: &[C32]) -> Option<Found> {
            find(x, &KINDS[$n])
        }
    )* };
}
kinds! { 0 cis11 test_11  1 cis14 test_14  2 cis40 test_40  3 cis81 test_81  4 cis3x144 test_3x144  5 cis3xbaudot test_3xbaudot }

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn finds_only_its_own_signal() {
        for (i, a) in KINDS.iter().enumerate() {
            let x = make(a, &mut Rng::new(i as u64 + 1), 12.0);
            let y = chan::pass(&x, &chan::model("awgn").unwrap(), 12.0, 20.0, 5);
            for b in &KINDS {
                let f = find(&y, b);
                if let Some(f) = &f {
                    println!("{} as {}: {} | {} | {:.1} Hz | {}", a.id, b.id, f.why, f.detail, f.offset_hz, f.proved);
                }
                assert_eq!(f.is_some(), a.id == b.id, "{} as {}", a.id, b.id);
                if let Some(f) = f {
                    // Without a frame, the speed alone cannot prove a name.
                    assert_eq!(f.proved, a.frame > 0 || a.apart > 0.0);
                    assert!((f.offset_hz - 20.0).abs() < 25.0);
                }
            }
        }
    }

    #[test]
    fn a_usual_teletype_is_not_cis() {
        for (baud, shift) in [(100.0, 500.0), (50.0, 500.0), (96.0, 490.0), (81.92, 500.0), (150.0, 500.0)] {
            let mut r = Rng::new(9);
            let f: Vec<f64> = (0..(12.0 * baud) as usize).map(|_| if r.bit() == 1 { shift / 2.0 } else { -shift / 2.0 }).collect();
            let y = chan::pass(&fsk(&f, baud), &chan::model("awgn").unwrap(), 15.0, 0.0, 5);
            for k in &KINDS {
                assert!(find(&y, k).is_none_or(|f| !f.proved), "{baud} {shift} as {}", k.id);
            }
        }
    }
}
