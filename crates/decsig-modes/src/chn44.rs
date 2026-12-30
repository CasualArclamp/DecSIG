// made by CasualArclamp
//! The Chinese "4+4" modem: eight carriers, 300 Hz apart, with 450 Hz between the fourth and
//! the fifth. Each carrier has 75 Bd differential QPSK. The places are from the Signal
//! Identification Wiki. The rate and the modulation are measured on its recordings.

use crate::rls::{psk, slice};
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, C64, FS, Rng};
use std::f64::consts::TAU;

const PLACES: [f64; 8] = [-1125.0, -825.0, -525.0, -225.0, 225.0, 525.0, 825.0, 1125.0];
const SYMBOL: f64 = FS / 75.0;
/// The time in one symbol that the reader uses: the steady part.
const HALF: usize = 80;

fn turn(cycles: f64) -> C32 {
    C32::cis((TAU * cycles.fract()) as f32)
}

/// Running sum of the carrier at `f`, moved to 0 Hz.
fn sums(x: &[C32], f: f64) -> Vec<C64> {
    let mut s = C64::new(0.0, 0.0);
    let mut out = vec![s];
    let (mut w, step) = (C64::new(1.0, 0.0), C64::cis(-TAU * f / FS));
    out.extend(x.iter().map(|v| {
        s += w * C64::new(v.re.into(), v.im.into());
        w *= step;
        s
    }));
    out
}

/// The turns from symbol to symbol, with the first symbol at `at`.
fn turns(s: &[C64], at: f64, width: usize) -> Vec<C32> {
    let edge = |n: usize| (at + n as f64 * SYMBOL).round() as usize;
    let v: Vec<C64> = (0..).take_while(|n| edge(n + 1) < s.len()).map(|n| s[edge(n) + width] - s[edge(n)]).collect();
    v.windows(2)
        .map(|w| {
            let d = w[1] * w[0].conj() / w[0].norm().max(1e-20);
            C32::new(d.re as f32, d.im as f32)
        })
        .collect()
}

/// The sum of the fourth powers, for each unit of level.
fn four(d: &[C32]) -> C32 {
    d.iter().map(|v| (v / v.norm().max(1e-20)).powi(4)).sum::<C32>() / d.len().max(1) as f32
}

pub fn test(x: &[C32]) -> Option<Found> {
    let part = ((3.0 * FS) as usize).min(x.len());
    if x.len() < (1.5 * FS) as usize {
        return None;
    }
    let from = (0..=x.len() - part).step_by(6000).max_by(|a, b| {
        let p = |i: usize| decsig_dsp::power(&x[i..i + part]);
        p(*a).total_cmp(&p(*b))
    })?;
    let y = &x[from..from + part];
    // The carriers sit on a grid of 75 Hz, with a tuning error below that.
    let grid = 9.375;
    let edge = (900.0 / grid) as i64;
    // [frequency][place in the symbol]
    let one = |f: f64| -> Vec<C32> {
        let s = sums(y, f);
        (0..8).map(|p| four(&turns(&s, p as f64 * SYMBOL / 8.0, HALF))).collect()
    };
    let far = (1125.0 / grid) as i64;
    let all: Vec<Vec<C32>> = std::thread::scope(|s| {
        let one = &one;
        let list: Vec<i64> = (-edge - far..=edge + far).collect();
        let jobs: Vec<_> = list
            .chunks(list.len().div_ceil(6))
            .map(|c| c.to_vec())
            .map(|c| s.spawn(move || c.iter().map(|i| one(*i as f64 * grid)).collect::<Vec<_>>()))
            .collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
    });
    let at = |i: i64, p: usize| all[(i + edge + far) as usize][p];
    let score = |i: i64, p: usize| PLACES.iter().map(|c| at(i + (c / grid) as i64, p).norm()).sum::<f32>() / 8.0;
    let (i, p) = (-edge..=edge).flat_map(|i| (0..8).map(move |p| (i, p))).max_by(|a, b| score(a.0, a.1).total_cmp(&score(b.0, b.1)))?;
    let own: Vec<C32> = PLACES.iter().map(|c| at(i + (c / grid) as i64, p)).collect();
    // All the carriers have the same angle, and the space in the middle has no carrier.
    // A recording with a wrong speed has a different angle for each carrier.
    let slope = |a: f64| -> C32 { own.iter().zip(PLACES).map(|(v, c)| v * turn(a * c / 1125.0)).sum() };
    let slant = (-20..=20).map(|a| f64::from(a) * 0.1).max_by(|a, b| slope(*a).norm().total_cmp(&slope(*b).norm()))?;
    let together = slope(slant).norm() / own.iter().map(|v| v.norm()).sum::<f32>().max(1e-9);
    let least = own.iter().map(|v| v.norm()).fold(1.0, f32::min);
    // A short window finds the edge between two symbols: there the rule must fail.
    let short: Vec<Vec<C64>> = PLACES.iter().map(|c| sums(y, c + i as f64 * grid)).collect();
    let other = (0..8)
        .map(|p| short.iter().map(|s| four(&turns(s, p as f64 * SYMBOL / 8.0, HALF / 2)).norm()).sum::<f32>() / 8.0)
        .fold(1.0, f32::min);
    let level = |f: f64| {
        let s = sums(y, f);
        s.iter().step_by(160).zip(s.iter().skip(160).step_by(160)).map(|(a, b)| (b - a).norm_sqr()).sum::<f64>()
    };
    let hz = i as f64 * grid;
    let mut levels: Vec<f64> = PLACES.iter().map(|c| level(c + hz)).collect();
    let middle = level(hz);
    // CIS-16 has carriers between these places.
    let between = [-975.0, -675.0, -375.0, 375.0, 675.0, 975.0].map(|f| level(f + hz)).iter().sum::<f64>() / 6.0;
    levels.sort_by(f64::total_cmp);
    let mean = score(i, p);
    if std::env::var("DECSIG_CHN").is_ok() {
        eprintln!(
            "chn-4+4 mean {mean:.2} least {least:.2} other {other:.2} together {together:.2} middle {:.2} between {:.2} hz {hz}",
            middle / levels[3],
            between / levels[3]
        );
    }
    if mean < 0.4 || least < 0.45 || together < 0.8 || other > 0.8 * mean || middle > 0.5 * levels[3] || between > 0.3 * levels[3] {
        return None;
    }
    let sum = slope(slant);
    let angle = |c: f64| C32::cis(-sum.arg() / 4.0) * turn(slant * c / 1125.0 / 4.0);
    // The angle is the rest of the tuning error.
    let hz = hz + f64::from(sum.arg()) / 4.0 / TAU * 75.0;
    let first = (from as f64 + p as f64 * SYMBOL / 8.0) % SYMBOL;
    let rows: Vec<Vec<C32>> = PLACES.iter().map(|c| turns(&sums(x, c + i as f64 * grid), first, HALF)).collect();
    let (mut points, mut items) = (vec![], vec![]);
    let size: Vec<f32> = rows.iter().map(|r| r.iter().map(|v| v.norm()).sum::<f32>() / r.len().max(1) as f32).collect();
    for s in 0..rows.iter().map(Vec::len).min().unwrap_or(0) {
        let t = (first + (s + 2) as f64 * SYMBOL) / FS;
        let mut bits = vec![];
        for ((r, size), c) in rows.iter().zip(&size).zip(PLACES) {
            let v = r[s] * angle(c) / size.max(1e-20);
            points.push(Point { t, v });
            let i = slice(v, 4);
            let gray = i ^ i >> 1;
            bits.extend([(gray >> 1 & 1) as u8, (gray & 1) as u8]);
        }
        items.push(Item { t, out: Out::Bits(bits) });
    }
    Some(Found {
        map: None,
        mode: "chn-4+4",
        proved: true,
        quality: mean,
        why: "all 8 carriers have the same symbol clock and phase steps, with the wide space in the middle".into(),
        offset_hz: hz,
        baud: 75.0,
        detail: "4 + 4 carriers, 75 Bd each, differential QPSK".into(),
        view: View::Constellation,
        points,
        items,
    })
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    let mut x = vec![C32::ZERO; (secs * FS) as usize];
    for f in PLACES {
        let mut state = C32::ONE;
        for (n, c) in x.chunks_mut(160).enumerate() {
            state *= psk(r.below(4), 4);
            c.iter_mut().enumerate().for_each(|(j, v)| *v += state * turn(f * (n * 160 + j) as f64 / FS));
        }
    }
    x
}
