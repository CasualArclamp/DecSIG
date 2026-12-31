// made by CasualArclamp
//! Signals that send one of many tones at a time: the Russian, Chinese and South African
//! MFSK systems and CROWD36.
//! The grid of the tones, the clock of the changes and the number of the tones name the
//! system. The values are measured on recordings of the Signal Identification Wiki.

use crate::fsk::{eye, tone_level};
use crate::{Found, Item, Out, View};
use decsig_dsp::{C32, C64, FS, Rng, fsk, spec};
use std::f64::consts::TAU;

/// Tones, spacing in Hz, and baud.
type Set = (usize, f64, f64);

struct Kind {
    id: &'static str,
    sets: &'static [Set],
}

const KINDS: [Kind; 8] = [
    Kind { id: "cis-mfsk-11", sets: &[(11, 250.0, 125.0)] },
    Kind { id: "cis-mfsk-16", sets: &[(16, 175.0, 65.79)] },
    Kind { id: "cis-mfsk-20", sets: &[(20, 40.0, 10.0), (20, 40.0, 20.0)] },
    Kind { id: "cis-mfsk-21-13", sets: &[(21, 125.0, 31.25), (13, 250.0, 15.625), (13, 250.0, 62.5)] },
    Kind { id: "cis-mfsk-68", sets: &[(68, 46.875, 46.875)] },
    Kind { id: "crowd36", sets: &[(36, 40.0, 20.0), (36, 40.0, 40.0), (36, 40.0, 10.0)] },
    Kind { id: "chinese-64", sets: &[(64, 37.5, 37.5)] },
    Kind { id: "mhf-50", sets: &[(33, 65.2, 54.35)] },
];

/// Looks at each symbol time.
const PARTS: usize = 8;

/// The strongest frequency at each step, and its share of the power.
fn track(x: &[C32], baud: f64) -> (Vec<(f64, f32)>, f64) {
    let len = (FS / baud).round() as usize;
    let hop = FS / baud / PARTS as f64;
    let n = (2 * len).next_power_of_two().max(512);
    let window: Vec<f32> = (0..len).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * (i as f32 + 0.5) / len as f32).cos()).collect();
    let mut b = vec![C32::ZERO; n];
    let steps = ((x.len().saturating_sub(len)) as f64 / hop) as usize;
    let v = (0..steps)
        .map(|s| {
            let a = (s as f64 * hop) as usize;
            b.fill(C32::ZERO);
            b.iter_mut().zip(&x[a..]).zip(&window).for_each(|((b, x), w)| *b = x * w);
            spec::fft(&mut b);
            let p = |i: usize| b[i % n].norm_sqr();
            let total: f32 = b.iter().map(|v| v.norm_sqr()).sum();
            let top = (0..n).max_by(|a, b| p(*a).total_cmp(&p(*b))).unwrap();
            let (l, m, r) = (p(top + n - 1).sqrt(), p(top).sqrt(), p(top + 1).sqrt());
            let fine = if l + r > 0.0 { 0.5 * (l - r) / (l - 2.0 * m + r).min(-1e-20) } else { 0.0 };
            let i = if top > n / 2 { top as f64 - n as f64 } else { top as f64 };
            // The main lobe has this many bins.
            let w = 2 * n / len;
            let own: f32 = (0..=2 * w).map(|k| p(top + n + k - w)).sum();
            ((i + f64::from(fine)) * FS / n as f64, own / total.max(1e-20))
        })
        .collect();
    (v, hop)
}

struct Fit {
    set: Set,
    grid: f64,
    clock: f64,
    /// The time of the first change, samples.
    start: f64,
    /// The offset of the grid, and the lowest tone in it.
    offset: f64,
    first: i64,
    used: usize,
    span: usize,
    symbols: Vec<(f64, i64)>,
}

fn fit(x: &[C32], set: Set) -> Option<Fit> {
    let (tones, spacing, baud) = set;
    let (v, hop) = track(x, baud);
    let mut share: Vec<f32> = v.iter().map(|v| v.1).collect();
    if share.len() < 30 * PARTS {
        return None;
    }
    let least = 0.5 * decsig_dsp::median(&mut share);
    // Steady frequencies only.
    let calm = |i: usize| {
        i > 0
            && i + 1 < v.len()
            && v[i].1 > least
            && (v[i].0 - v[i - 1].0).abs() < 0.12 * spacing
            && (v[i + 1].0 - v[i].0).abs() < 0.12 * spacing
    };
    let (mut sum, mut n) = (C64::new(0.0, 0.0), 0);
    for (i, v) in v.iter().enumerate() {
        if calm(i) {
            sum += C64::from_polar(1.0, TAU * v.0 / spacing);
            n += 1;
        }
    }
    if n * 5 < v.len() {
        return None;
    }
    let grid = sum.norm() / f64::from(n as u32);
    let offset = sum.arg() / TAU * spacing;
    if grid < 0.6 {
        return None;
    }
    let tone = |f: f64| ((f - offset) / spacing).round() as i64;
    // The changes, between two looks with different tones.
    let changes: Vec<f64> = v
        .windows(2)
        .enumerate()
        .filter(|(_, w)| w[0].1.min(w[1].1) > 0.5 * least && tone(w[0].0) != tone(w[1].0))
        .map(|(i, _)| (i as f64 + 1.0) * hop + FS / baud / 2.0)
        .collect();
    if changes.len() < 15 {
        return None;
    }
    // The clock in parts, so that a small clock error has no effect.
    let fold = |rate: f64| -> f64 {
        let parts = changes.chunks(60).map(|c| c.iter().map(|t| C64::from_polar(1.0, TAU * t * rate / FS)).sum::<C64>().norm());
        parts.sum::<f64>() / changes.len() as f64
    };
    let clock = fold(baud);
    // With half the speed, all changes would be at each second clock.
    let slow = fold(baud / 2.0).max(fold(baud / 3.0));
    if clock < 0.45 || slow > 0.6 {
        return None;
    }
    // Follow the clock and read each symbol in its middle.
    let phase = |a: f64, b: f64| {
        let s: C64 = changes.iter().filter(|t| (a..b).contains(*t)).map(|t| C64::from_polar(1.0, TAU * t * baud / FS)).sum();
        (s.norm() > 2.0).then(|| (s.arg() / TAU).rem_euclid(1.0))
    };
    let symbol = FS / baud;
    let start = phase(0.0, 40.0 * symbol).or_else(|| phase(0.0, f64::MAX))? * symbol;
    let mut symbols = vec![];
    let (mut t, mut k) = (start, 0);
    while t + 1.5 * symbol < x.len() as f64 {
        if k % 10 == 0
            && let Some(p) = phase(t - 20.0 * symbol, t + 20.0 * symbol)
        {
            let d = p * symbol - t.rem_euclid(symbol);
            t += 0.5 * (d - (d / symbol).round() * symbol);
        }
        // The look that has all of this symbol starts at t.
        if let Some(v) = v.get((t.max(0.0) / hop).round() as usize).filter(|v| v.1 > least) {
            symbols.push((t, tone(v.0)));
        }
        t += symbol;
        k += 1;
    }
    // The tones that are in use.
    let mut count = std::collections::BTreeMap::new();
    symbols.iter().for_each(|s| *count.entry(s.1).or_insert(0usize) += 1);
    let real: Vec<i64> = count.iter().filter(|c| *c.1 * 4 * tones > symbols.len() && *c.1 > 1).map(|c| *c.0).collect();
    let (first, last) = (*real.first()?, *real.last()?);
    let span = (last - first) as usize + 1;
    // A wider grid also fits this one: then only each second tone is in use.
    let odd = real.iter().filter(|t| (**t - first) % 2 != 0).count();
    // 2G ALE has 8 tones with the spacing and the speed of the 11-tone system.
    let ale = tones == 11 && span < 9;
    if ale || span > tones || span * 3 < tones * 2 || real.len() * 2 < tones || odd * 5 < real.len() {
        return None;
    }
    Some(Fit { set, grid, clock, start, offset, first, used: real.len(), span, symbols })
}

fn find(x: &[C32], k: &Kind) -> Option<Found> {
    let f = k.sets.iter().filter_map(|s| fit(x, *s)).max_by(|a, b| (a.grid * a.clock).total_cmp(&(b.grid * b.clock)))?;
    let (tones, spacing, baud) = f.set;
    let middle = f.offset + (f.first as f64 + (f.span as f64 - 1.0) / 2.0) * spacing;
    let level = tone_level(x, middle, (f.span as f64 - 1.0) * spacing, baud);
    let items = f
        .symbols
        .chunks(16)
        .map(|c| {
            let t: Vec<String> = c.iter().map(|s| format!("{:2}", s.1 - f.first + 1)).collect();
            Item { t: (c[c.len() - 1].0 + FS / baud) / FS, out: Out::Line(t.join(" ")) }
        })
        .collect();
    Some(Found {
        map: None,
        mode: k.id,
        proved: f.symbols.len() >= 40
            && (f.grid > 0.75 && f.clock > 0.55 && f.used * 10 >= tones * 6 || f.grid > 0.9 && f.clock > 0.7 && f.used * 2 >= tones),
        quality: ((f.grid * f.clock) as f32).clamp(0.0, 1.0).sqrt(),
        why: format!("{} tones on the grid with {:.0} %, changes on the clock with {:.0} %", f.used, f.grid * 100.0, f.clock * 100.0),
        offset_hz: middle,
        baud,
        detail: format!("MFSK, {tones} tones, {spacing:.1} Hz apart, {baud:.2} Bd. The output is the tone numbers"),
        view: View::Eye,
        points: eye(&level, f.start + FS / baud / 2.0, baud),
        items,
    })
}

fn make(set: Set, r: &mut Rng, secs: f64) -> Vec<C32> {
    let (tones, spacing, baud) = set;
    let f: Vec<f64> = (0..(secs * baud) as usize).map(|_| (r.below(tones) as f64 - (tones as f64 - 1.0) / 2.0) * spacing).collect();
    fsk(&f, baud)
}

macro_rules! kinds {
    ($($n:literal $make:ident $test:ident)*) => { $(
        pub fn $make(r: &mut Rng, secs: f64) -> Vec<C32> {
            let sets = KINDS[$n].sets;
            make(sets[r.below(sets.len())], r, secs)
        }
        pub fn $test(x: &[C32]) -> Option<Found> {
            find(x, &KINDS[$n])
        }
    )* };
}
kinds! { 0 mfsk11 test_11  1 mfsk16 test_16  2 mfsk20 test_20  3 mfsk21 test_21  4 mfsk68 test_68  5 crowd36 test_crowd  6 chinese64 test_chinese  7 mhf50 test_mhf }

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn finds_only_its_own_signal() {
        for (i, a) in KINDS.iter().enumerate() {
            for set in a.sets {
                let x = make(*set, &mut Rng::new(i as u64 + 1), 14.0);
                let y = chan::pass(&x, &chan::model("awgn").unwrap(), 8.0, 11.0, 5);
                for b in &KINDS {
                    let f = find(&y, b);
                    if let Some(f) = &f {
                        println!("{} {set:?} as {}: {} | {:.1} Hz | {}", a.id, b.id, f.why, f.offset_hz, f.proved);
                    }
                    assert_eq!(f.is_some_and(|f| f.proved), a.id == b.id, "{} {set:?} as {}", a.id, b.id);
                }
            }
        }
    }
}
