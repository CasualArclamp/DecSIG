// made by CasualArclamp
//! CLOVER-II, CLOVER-2000 and CLOVER-2500 (HAL Communications). Each tone sends short smooth
//! pulses, one after the other, and the phase and level of the pulses carry the data. The order
//! of the tones in time names the modem. The rates are from the Signal Identification Wiki. The
//! order of the tones is measured on its recordings.

use crate::rls::{psk, slice};
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, C64, FS, Rng, spec};
use std::f64::consts::TAU;

struct Kind {
    id: &'static str,
    /// The spacing of the tones, Hz.
    spacing: f64,
    /// The time from pulse to pulse, s.
    step: f64,
    /// The place of each tone in time, lowest tone first.
    order: &'static [usize],
}

const KINDS: [Kind; 3] = [
    Kind { id: "clover-ii", spacing: 125.0, step: 0.008, order: &[0, 1, 2, 3] },
    Kind { id: "clover-2000", spacing: 250.0, step: 0.002, order: &[7, 0, 2, 4, 6, 1, 3, 5] },
    Kind { id: "clover-2500", spacing: 312.5, step: 0.0016, order: &[7, 0, 2, 4, 6, 1, 3, 5] },
];

fn turn(cycles: f64) -> C32 {
    C32::cis((TAU * cycles.fract()) as f32)
}

/// The pulse, sampled: a raised cosine, two steps long.
fn pulse(step: f64) -> Vec<f32> {
    let half = (step * FS).round() as i64;
    (-half..=half).map(|i| (0.5 + 0.5 * (std::f64::consts::PI * i as f64 / (half as f64 + 1.0)).cos()) as f32).collect()
}

/// The tone at `f`, through the pulse filter.
fn tone(x: &[C32], f: f64, h: &[f32]) -> Vec<C32> {
    let y: Vec<C32> = x.iter().enumerate().map(|(i, v)| v * turn(-f * i as f64 / FS)).collect();
    let half = h.len() / 2;
    (0..y.len())
        .map(|i| {
            let a = i.saturating_sub(half);
            y[a..(i + half + 1).min(y.len())].iter().zip(&h[a + half - i..]).map(|(v, h)| v * h).sum()
        })
        .collect()
}

/// The part of the level that repeats with the period, 0 to 1. Its phase is the place in time.
fn beat(y: &[C32], period: f64) -> C64 {
    let (mut sum, mut all) = (C64::new(0.0, 0.0), 0.0);
    for (i, v) in y.iter().enumerate() {
        let p = f64::from(v.norm_sqr());
        sum += C64::cis(-TAU * i as f64 / period) * p;
        all += p;
    }
    sum / all.max(1e-30)
}

/// The transform of the search: 15.625 Hz for each bin.
const BINS: usize = 768;

/// The beat of the level at each quarter of the tone spacing, from -`edge` to +`edge`.
fn beats(x: &[C32], k: &Kind, h: &[f32], edge: i64) -> Vec<C64> {
    let period = k.order.len() as f64 * k.step * FS;
    let hop = k.step * FS / 4.0;
    let jump = (k.spacing / 4.0 / (FS / BINS as f64)).round() as i64;
    let size = (2 * edge + 1) as usize;
    let (mut sum, mut all) = (vec![C64::new(0.0, 0.0); size], vec![0.0f64; size]);
    let mut s = vec![C32::ZERO; BINS];
    for n in 0.. {
        let a = (n as f64 * hop) as usize;
        let Some(y) = x.get(a..a + h.len()) else { break };
        s.fill(C32::ZERO);
        s.iter_mut().zip(y).zip(h).for_each(|((o, v), h)| *o = v * h);
        spec::fft(&mut s);
        let turn = C64::cis(-TAU * (a + h.len() / 2) as f64 / period);
        for (i, (sum, all)) in sum.iter_mut().zip(&mut all).enumerate() {
            let p = f64::from(s[((i as i64 - edge) * jump).rem_euclid(BINS as i64) as usize].norm_sqr());
            *sum += turn * p;
            *all += p;
        }
    }
    sum.iter().zip(&all).map(|(s, a)| s / a.max(1e-30)).collect()
}

fn find(x: &[C32], k: &Kind) -> Option<Found> {
    let part = (3.0 * FS) as usize;
    if x.len() < part {
        return None;
    }
    // The part with the most signal.
    let from = (0..=x.len() - part).step_by(part / 2).max_by(|a, b| {
        let p = |a: usize| x[a..a + part].iter().map(|v| v.norm_sqr()).sum::<f32>();
        p(*a).total_cmp(&p(*b))
    })?;
    let edge = (2900.0 / (k.spacing / 4.0)) as i64;
    let mut beats = beats(&x[from..from + part], k, &pulse(k.step), edge);
    if let Some(f) = one(x, k, from, &beats) {
        return Some(f);
    }
    // The other sideband turns the order of the tones.
    beats.reverse();
    let y: Vec<C32> = x.iter().map(|v| v.conj()).collect();
    let mut other = one(&y, k, from, &beats)?;
    other.offset_hz = -other.offset_hz;
    other.detail += ", sideband inverted";
    Some(other)
}

fn one(x: &[C32], k: &Kind, from: usize, beats: &[C64]) -> Option<Found> {
    let n = k.order.len();
    let period = n as f64 * k.step * FS;
    let part = (3.0 * FS) as usize;
    let h = pulse(k.step);
    let grid = k.spacing / 4.0;
    let edge = (beats.len() / 2) as i64;
    let fit = |a: usize| -> C64 {
        k.order.iter().enumerate().map(|(i, o)| beats[a + 4 * i] * C64::cis(TAU * *o as f64 / n as f64)).sum::<C64>() / n as f64
    };
    let last = beats.len().checked_sub(4 * (n - 1))?;
    let a = (0..last).max_by(|a, b| fit(*a).norm().total_cmp(&fit(*b).norm()))?;
    let sum = fit(a);
    let ahead = sum / sum.norm().max(1e-30);
    let agree = (0..n)
        .filter(|i| {
            let v = beats[a + 4 * i] * C64::cis(TAU * k.order[*i] as f64 / n as f64) * ahead.conj();
            v.re > 0.4 * v.norm() && v.norm() > 0.05
        })
        .count();
    if std::env::var("DECSIG_CLOVER").is_ok() {
        eprintln!("{} {:.3} {agree}/{n}", k.id, sum.norm());
    }
    let strong = sum.norm() as f32;
    if strong < 0.14 || agree < n {
        return None;
    }
    let low = (a as i64 - edge) as f64 * grid;
    // Each part of the time must have the same clock. Random tones do not have it.
    let quarter = part / 4;
    let mut parts = [C64::new(0.0, 0.0); 4];
    for (i, o) in k.order.iter().enumerate() {
        let y = tone(&x[from..from + part], low + i as f64 * k.spacing, &h);
        for (q, sum) in parts.iter_mut().enumerate() {
            let turn = (q * quarter) as f64 / period - *o as f64 / n as f64;
            *sum += beat(&y[q * quarter..(q + 1) * quarter], period) * C64::cis(-TAU * turn) * ahead.conj() / n as f64;
        }
    }
    // The tones have about the same power, and four tones need more care than eight.
    let power: Vec<f32> = (0..n).map(|i| decsig_dsp::power(&tone(&x[from..from + part], low + i as f64 * k.spacing, &h))).collect();
    let (most, least) = (power.iter().copied().fold(0.0, f32::max), power.iter().copied().fold(f32::MAX, f32::min));
    let limit = if n == 4 { 0.3 } else { 0.12 };
    let good = parts.iter().filter(|v| v.re > 0.8 * v.norm() && v.norm() > limit).count();
    if std::env::var("DECSIG_CLOVER").is_ok() {
        eprintln!(
            "{} {strong:.2} parts {good} spread {:.1} dB {:?}",
            k.id,
            10.0 * (most / least).log10(),
            parts.map(|v| (v.norm() * 100.0).round())
        );
    }
    if good < 3 || n == 4 && (good < 4 || most > 10.0 * least) {
        return None;
    }

    // The symbols: one for each pulse.
    let first = (-ahead.arg() / TAU * period).rem_euclid(period) + from as f64;
    let first = first.rem_euclid(period);
    let count = ((x.len() as f64 - first) / period) as usize;
    let mut rows = vec![vec![C32::ZERO; n]; count.saturating_sub(1)];
    for (i, o) in k.order.iter().enumerate() {
        let y = tone(x, low + i as f64 * k.spacing, &h);
        let at = |s: usize| {
            let p = first + (s as f64 + *o as f64 / n as f64) * period;
            let (j, u) = (p as usize, p.fract() as f32);
            y.get(j).copied().unwrap_or_default() * (1.0 - u) + y.get(j + 1).copied().unwrap_or_default() * u
        };
        let mean = (0..count).map(|s| at(s).norm()).sum::<f32>() / count.max(1) as f32;
        for (s, row) in rows.iter_mut().enumerate() {
            let (a, b) = (at(s), at(s + 1));
            row[i] = b * a.conj() / a.norm().max(0.1 * mean) / mean.max(1e-20);
        }
    }
    // The number of phases: the smallest that fits.
    let rule = |m: i32| -> C32 {
        let all: f32 = rows.iter().flatten().map(|v| v.norm()).sum();
        rows.iter().flatten().map(|v| (v / v.norm().max(1e-20)).powi(m) * v.norm()).sum::<C32>() / all.max(1e-20)
    };
    let (two, four, eight) = (rule(2), rule(4), rule(8));
    let (m, r) = if two.norm() > 0.45 {
        (2, two)
    } else if four.norm() > 0.3 {
        (4, four)
    } else {
        (8, eight)
    };
    let known = r.norm() > 0.15;
    let back = C32::cis(-r.arg() / m as f32);
    let (mut points, mut items) = (vec![], vec![]);
    for (s, row) in rows.iter().enumerate() {
        let t = (first + (s as f64 + 1.0) * period) / FS;
        let mut bits = vec![];
        let mut by_time: Vec<(usize, C32)> = k.order.iter().copied().zip(row.iter().map(|v| v * back)).collect();
        by_time.sort_by_key(|v| v.0);
        for (_, v) in by_time {
            points.push(Point { t, v });
            let i = slice(v, m as usize);
            let gray = i ^ i >> 1;
            bits.extend((0..(m as usize).ilog2()).rev().map(|b| (gray >> b & 1) as u8));
        }
        if known {
            items.push(Item { t, out: Out::Bits(bits) });
        }
    }
    let name = match (known, m) {
        (true, 2) => ", BPSK",
        (true, 4) => ", QPSK",
        (true, _) => ", 8PSK",
        _ => "",
    };
    Some(Found {
        map: None,
        mode: k.id,
        proved: true,
        quality: (strong / 0.4).min(1.0),
        why: format!("the pulses of all {n} tones come in the correct order"),
        offset_hz: low + (n as f64 - 1.0) / 2.0 * k.spacing,
        baud: FS / period,
        detail: format!("{n} tones, {:.3} Bd each, {} Hz spacing{name}", FS / period, k.spacing),
        view: View::Constellation,
        points,
        items,
    })
}

fn make(k: &Kind, r: &mut Rng, secs: f64) -> Vec<C32> {
    let n = k.order.len();
    let h = pulse(k.step);
    let half = h.len() / 2;
    let mut x = vec![C32::ZERO; (secs * FS) as usize];
    let low = -(n as f64 - 1.0) / 2.0 * k.spacing;
    let period = n as f64 * k.step * FS;
    for (i, o) in k.order.iter().enumerate() {
        let f = low + i as f64 * k.spacing;
        let mut state = C32::ONE;
        for s in 0..(x.len() as f64 / period) as usize {
            state *= psk(r.below(4), 4);
            let at = ((s as f64 + *o as f64 / n as f64) * period).round() as i64 - half as i64;
            for (j, h) in h.iter().enumerate() {
                if let Some(v) = usize::try_from(at + j as i64).ok().and_then(|p| x.get_mut(p)) {
                    *v += state * *h * turn(f * (at + j as i64) as f64 / FS);
                }
            }
        }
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
kinds! { 0 clover_ii test_ii  1 clover_2000 test_2000  2 clover_2500 test_2500 }

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn finds_only_its_own_signal() {
        for (i, a) in KINDS.iter().enumerate() {
            let x = make(a, &mut Rng::new(i as u64 + 1), 5.0);
            let y = chan::pass(&x, &chan::model("awgn").unwrap(), 8.0, 9.0, 5);
            for b in &KINDS {
                let f = find(&y, b);
                if let Some(f) = &f {
                    println!("{} as {}: {} | {} | {:.1} Hz", a.id, b.id, f.quality, f.detail, f.offset_hz);
                }
                assert_eq!(f.is_some(), a.id == b.id, "{} as {}", a.id, b.id);
            }
        }
    }
}
