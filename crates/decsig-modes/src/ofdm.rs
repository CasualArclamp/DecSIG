// made by CasualArclamp
//! The modems that send many carriers with a guard time: CIS-20, CIS-45, CIS-60, CIS-93,
//! CIS-112, CIS-128, OFDM-121, the Chinese 30-tone modem, SkyOFDM and the Japanese 30+1+2. A part of each symbol comes two times. The delay between
//! the two copies and the rate of the symbols name the modem. The values are from the
//! Signal Identification Wiki and from measurements on its recordings.

use crate::rls::psk;
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, C64, FS, Rng};
use std::f64::consts::TAU;

struct Kind {
    id: &'static str,
    tones: usize,
    /// The spacing of the carriers. The two copies are 1 / spacing apart.
    spacing: f64,
    bauds: &'static [f64],
    /// Steps of the phase from symbol to symbol. 0 = QAM, so the steps give no bits.
    phases: usize,
}

const KINDS: [Kind; 12] = [
    Kind { id: "cis-20", tones: 20, spacing: 120.0, bauds: &[75.0], phases: 4 },
    Kind { id: "cis-45", tones: 45, spacing: 62.5, bauds: &[40.0, 100.0 / 3.0], phases: 2 },
    Kind { id: "cis-60", tones: 60, spacing: 400.0 / 9.0, bauds: &[320.0 / 9.0], phases: 8 },
    Kind { id: "cis-93", tones: 93, spacing: 31.25, bauds: &[200.0 / 9.0], phases: 4 },
    Kind { id: "cis-112", tones: 112, spacing: 1000.0 / 39.0, bauds: &[200.0 / 9.0], phases: 4 },
    Kind { id: "cis-128", tones: 128, spacing: 23.4375, bauds: &[20.968], phases: 0 },
    Kind { id: "cis-ofdm-121", tones: 121, spacing: 25.0, bauds: &[64.0 / 3.0], phases: 4 },
    // One place in the middle has no carrier.
    Kind { id: "cis-16", tones: 17, spacing: 150.0, bauds: &[74.66], phases: 2 },
    Kind { id: "chn-ofdm-30", tones: 30, spacing: 75.0, bauds: &[60.0], phases: 2 },
    // The recording has 62.64 Bd. A public analysis gives 64 Bd.
    Kind { id: "skyofdm", tones: 28, spacing: 86.2, bauds: &[62.64, 64.0], phases: 0 },
    Kind { id: "skyofdm", tones: 22, spacing: 86.2, bauds: &[62.64, 64.0], phases: 0 },
    // From a public analysis: "about 71 Hz" and 50 Bd. No recording was available, so this
    // name is never sure.
    Kind { id: "jpn-ofdm-30", tones: 30, spacing: 500.0 / 7.0, bauds: &[50.0], phases: 4 },
];

fn turn(cycles: f64) -> C32 {
    C32::cis((TAU * cycles.fract()) as f32)
}

/// Each sample with its copy, without the turn between them.
fn copies(x: &[C32], delay: usize) -> Vec<C32> {
    x.windows(delay + 1).map(|w| w[delay] * w[0].conj()).collect()
}

/// The guard times of a part of the copies.
#[derive(Clone, Copy, Debug, Default)]
struct Fit {
    /// The place of the first guard time, samples.
    at: f64,
    /// Strength against the noise, and the strength of the guard times against the rest.
    sigma: f32,
    contrast: f32,
    /// The sum in the guard times.
    sum: C32,
}

const BINS: usize = 60;

/// Fold the copies with the symbol time.
fn fold(z: &[C32], symbol: f64, guard: f64) -> Fit {
    let mut bins = [C64::new(0.0, 0.0); BINS];
    let mut n = [0usize; BINS];
    let mut all = 0.0f64;
    for (i, v) in z.iter().enumerate() {
        let b = ((i as f64 / symbol).fract() * BINS as f64) as usize % BINS;
        bins[b] += C64::new(v.re.into(), v.im.into());
        n[b] += 1;
        all += f64::from(v.norm_sqr());
    }
    let mean: Vec<C64> = bins.iter().zip(&n).map(|(b, n)| b / (*n).max(1) as f64).collect();
    // The guard time without its edges.
    let w = ((guard / symbol * BINS as f64 * 0.8) as usize).max(2);
    let total: C64 = mean.iter().sum();
    let value = |a: usize| -> (C64, C64) {
        let s: C64 = (a..a + w).map(|i| mean[i % BINS]).sum();
        (s / w as f64, (total - s) / (BINS - w) as f64)
    };
    let best = (0..BINS).max_by(|a, b| value(*a).0.norm().total_cmp(&value(*b).0.norm())).unwrap();
    let (own, rest) = value(best);
    // The copies of band-limited noise agree over about four samples.
    let noise = (all / z.len() as f64 * 4.0 / (z.len() as f64 * w as f64 / BINS as f64)).sqrt();
    Fit {
        at: (best as f64 / BINS as f64 - 0.1 * guard / symbol) * symbol,
        sigma: ((own - rest).norm() / noise.max(1e-30)) as f32,
        contrast: (own.norm() / rest.norm().max(1e-30)) as f32,
        sum: C32::new(own.re as f32, own.im as f32),
    }
}

fn find(x: &[C32], k: &Kind) -> Option<Found> {
    find_at(x, k, None)
}

/// `lowest` is the lowest carrier, if a start sequence gave it.
fn find_at(x: &[C32], k: &Kind, lowest: Option<f64>) -> Option<Found> {
    let delay = (FS / k.spacing).round() as usize;
    // The Chinese modem sends short bursts.
    let part = (if k.id == "chn-ofdm-30" { 2.0 } else { 6.0 } * FS) as usize;
    if x.len() < 2 * delay + 24_000 {
        return None;
    }
    let z = copies(x, delay);
    // The best part of about 6 s, and the best symbol rate.
    let part = part.min(z.len());
    let (from, baud, fit) = (0..=z.len() - part)
        .step_by(part / 2)
        .flat_map(|a| k.bauds.iter().map(move |b| (a, *b)))
        .map(|(a, b)| (a, b, fold(&z[a..a + part], FS / b, FS / b - delay as f64)))
        .max_by(|a, b| a.2.sigma.total_cmp(&b.2.sigma))?;
    if fit.sigma < 6.0 {
        return None;
    }
    let symbol = FS / baud;
    let guard = symbol - delay as f64;
    // A different rate or delay must fit much less well.
    let part = &z[from..from + part];
    let others = [0.97, 0.985, 1.015, 1.03].map(|f| fold(part, symbol * f, guard).sigma).into_iter().fold(0.0, f32::max);
    let near = [-0.09, -0.06, 0.06, 0.09].map(|f| {
        let d = (delay as f64 * (1.0 + f)) as usize;
        let y = &x[from..(from + part.len() + d).min(x.len())];
        fold(&copies(y, d), symbol, guard).sigma
    });
    let others = others.max(near.into_iter().fold(0.0, f32::max));

    // Follow the symbol clock: one place for each second.
    let count = ((x.len() - delay) as f64 / symbol) as usize;
    let block = baud.ceil() as usize;
    let mut starts = vec![0.0f64; count];
    let first = from as f64 + fit.at;
    let mut place = first.rem_euclid(symbol);
    let base = place;
    let from_block = (from as f64 / symbol) as usize / block;
    let mut shift = vec![0.0f64; count / block + 1];
    for way in [1i64, -1] {
        place = 0.0;
        let mut b = from_block as i64;
        while b >= 0 && (b as usize) < shift.len() {
            let a = (base + b as f64 * block as f64 * symbol) as usize;
            let len = (3.0 * block as f64 * symbol) as usize;
            let a = a.saturating_sub(len / 3);
            if a + len / 2 < z.len() {
                let f = fold(&z[a..(a + len).min(z.len())], symbol, guard);
                let mut d = (a as f64 + f.at - base - place).rem_euclid(symbol);
                if d > symbol / 2.0 {
                    d -= symbol;
                }
                if f.sigma > 6.0 && d.abs() < 0.12 * symbol {
                    place += d * 0.5;
                }
            }
            shift[b as usize] = place;
            b += way;
        }
    }
    for (s, v) in starts.iter_mut().enumerate() {
        *v = base + s as f64 * symbol + shift[s / block];
    }

    // The carriers are at the turn of the copies, and at each multiple of the spacing.
    let fine = f64::from(fit.sum.arg()) / TAU * k.spacing;
    let half = (2400.0 / k.spacing) as i64;
    let table: Vec<Vec<C32>> =
        (-half..=half).map(|i| (0..delay).map(|j| turn(-(fine + i as f64 * k.spacing) * j as f64 / FS)).collect()).collect();
    let values: Vec<Vec<C32>> = starts
        .iter()
        .map(|s| {
            // The window ends a little before the end of the symbol, so echoes stay in the guard time.
            let a = (s + guard * 0.85).round() as usize;
            match x.get(a..a + delay) {
                Some(y) => table.iter().map(|w| w.iter().zip(y).map(|(w, v)| w * v).sum()).collect(),
                None => vec![],
            }
        })
        .take_while(|v: &Vec<C32>| !v.is_empty())
        .collect();
    if values.len() < 20 {
        return None;
    }
    let used = ((from as f64 / symbol) as usize).min(values.len() - 20)..(((from + part.len()) as f64 / symbol) as usize).min(values.len());
    let power: Vec<f32> = (0..table.len())
        .map(|i| {
            let mut p: Vec<f32> = values[used.clone()].iter().map(|v| v[i].norm_sqr()).collect();
            decsig_dsp::median(&mut p)
        })
        .collect();
    // The place of the carriers: the largest step between inside and outside.
    let level = |a: usize, b: usize| power[a..b].iter().map(|p| p.max(1e-20).ln()).sum::<f32>() / (b - a).max(1) as f32;
    let places = 2..power.len().checked_sub(k.tones + 2)?;
    let known = lowest.map(|f| ((f - fine) / k.spacing).round() as i64 + half).filter(|a| places.contains(&(*a as usize)));
    let first = known.map(|a| a as usize).or_else(|| {
        places.max_by(|a, b| {
            let v = |a: usize| level(a, a + k.tones) - 0.5 * (level(a - 2, a) + level(a + k.tones, a + k.tones + 2));
            v(*a).total_cmp(&v(*b))
        })
    })?;
    let inside = level(first, first + k.tones).exp();
    let on = power[first..first + k.tones].iter().filter(|p| **p > 0.1 * inside).count();
    let out = |r: std::ops::Range<usize>| power[r].iter().filter(|p| **p > 0.3 * inside).count();
    // The pilot can be next to the carriers.
    let outside = out(first.saturating_sub(4)..first) + out(first + k.tones..(first + k.tones + 4).min(power.len()));

    // The turns from symbol to symbol. A carrier turns with its frequency also without data.
    let turns: Vec<Vec<C32>> = values
        .windows(2)
        .enumerate()
        .map(|(s, w)| {
            let at = |s: usize| (starts[s] + guard * 0.85).round();
            let step = at(s + 1) - at(s);
            (first..first + k.tones)
                .map(|i| {
                    let f = fine + (i as i64 - half) as f64 * k.spacing;
                    w[1][i] * w[0][i].conj() * turn(-f * step / FS)
                })
                .collect()
        })
        .collect();
    let m = if k.phases == 0 { 4 } else { k.phases as i32 };
    let error: C32 = turns[used.start..(used.end - 1).max(used.start + 1)]
        .iter()
        .flatten()
        .map(|d| {
            let n = d.norm().max(1e-20);
            (d / n).powi(m) * n.sqrt()
        })
        .sum();
    let all: f32 = turns[used.start..(used.end - 1).max(used.start + 1)].iter().flatten().map(|d| d.norm().sqrt()).sum();
    let rule = error.norm() / all.max(1e-20);
    let fix = C32::cis(-error.arg() / m as f32);
    let mean: Vec<f32> = (0..k.tones).map(|i| turns.iter().map(|t| t[i].norm()).sum::<f32>() / turns.len() as f32).collect();
    let (mut points, mut items) = (vec![], vec![]);
    for (s, d) in turns.iter().enumerate() {
        let t = (starts[s + 1] + symbol) / FS;
        let mut bits = vec![];
        for (d, mean) in d.iter().zip(&mean) {
            let d = d * fix;
            points.push(Point { t, v: d / d.norm().sqrt().max(1e-15) / mean.sqrt().max(1e-15) });
            if k.phases > 0 {
                let i = crate::rls::slice(d, k.phases);
                let gray = i ^ i >> 1;
                bits.extend((0..k.phases.ilog2()).rev().map(|b| (gray >> b & 1) as u8));
            }
        }
        if k.phases > 0 {
            items.push(Item { t, out: Out::Bits(bits) });
        }
    }
    let name = match k.phases {
        0 => "QAM",
        2 => "differential BPSK",
        4 => "differential QPSK",
        _ => "differential 8PSK",
    };
    let centre = fine + (first as f64 + (k.tones as f64 - 1.0) / 2.0 - half as f64) * k.spacing;
    let good = on + k.tones / 20 >= k.tones && outside <= 2;
    let alone = fit.sigma > 1.8 * others && fit.contrast > 2.5 || fit.sigma > 1.4 * others && fit.contrast > 15.0;
    // A fade can remove carriers. Then the guard time must be very clear.
    let most = on * 4 >= k.tones * 3 || rule > 0.6 && on * 5 >= k.tones * 3;
    let sure = alone && (fit.sigma > 12.0 && good || fit.sigma > 20.0 && most);
    // CIS-16 has equal guard and data times, so its guard time is less clear. The empty place
    // after the seventh carrier is its mark.
    let gap = |i: usize| (power[first + i] < 0.1 * inside) == (i == 7);
    let sixteen = k.id == "cis-16";
    let sure = if sixteen { fit.sigma > 10.0 && rule > 0.65 && (0..17).all(gap) } else { sure };
    // The SkyOFDM values come from one recording, so its limit is higher.
    let sure = sure && k.id != "jpn-ofdm-30" && (k.id != "skyofdm" || fit.sigma > 30.0);
    if std::env::var("DECSIG_OFDM").is_ok() {
        eprintln!(
            "{} {}: sigma {:.1} others {others:.1} contrast {:.1} on {on} outside {outside} rule {rule:.2}",
            k.id, k.tones, fit.sigma, fit.contrast
        );
    }
    if sixteen && !sure {
        return None;
    }
    if !sure && !(fit.sigma > 9.0 && alone) {
        return None;
    }
    Some(Found {
        map: None,
        mode: k.id,
        proved: sure,
        quality: fit.sigma / (fit.sigma + 8.0) * on as f32 / k.tones as f32,
        why: format!(
            "the guard time fits with {:.0} sigma over the noise, {on} of {} carriers are on",
            fit.sigma,
            k.tones - usize::from(sixteen)
        ),
        offset_hz: centre,
        baud,
        detail: format!("{} carriers, {baud:.2} Bd, {:.2} Hz spacing, {name}", k.tones - usize::from(sixteen), k.spacing),
        view: View::Constellation,
        points,
        items,
    })
}

fn make(k: &Kind, r: &mut Rng, secs: f64) -> Vec<C32> {
    let baud = k.bauds[r.below(k.bauds.len())];
    let symbol = FS / baud;
    let delay = FS / k.spacing;
    let n = (secs * baud) as usize;
    let first = -(k.tones as f64 - 1.0) / 2.0 * k.spacing;
    let mut state = vec![C32::ONE; k.tones];
    let mut x = vec![C32::ZERO; (n as f64 * symbol) as usize];
    for s in 0..n {
        let (a, b) = ((s as f64 * symbol).ceil() as usize, (((s + 1) as f64 * symbol).ceil() as usize).min(x.len()));
        for (i, state) in state.iter_mut().enumerate() {
            if k.id == "cis-16" && i == 7 {
                continue;
            }
            let f = first + i as f64 * k.spacing;
            let v = if k.phases == 0 {
                C32::new([-3.0, -1.0, 1.0, 3.0][r.below(4)], [-3.0, -1.0, 1.0, 3.0][r.below(4)]) / 10f32.sqrt()
            } else {
                *state *= psk(r.below(k.phases), k.phases);
                *state
            };
            // The first part of the symbol is a copy of its end.
            let mut w = v * turn(f * (a as f64 - s as f64 * symbol - (symbol - delay)) / FS);
            let step = turn(f / FS);
            for o in &mut x[a..b] {
                *o += w;
                w *= step;
            }
        }
    }
    // The pilot.
    let p = -first + if k.id == "chn-ofdm-30" { 1.0 } else { 3.0 } * k.spacing;
    x.iter_mut().enumerate().for_each(|(j, v)| *v += turn(p * j as f64 / FS) * 2.0);
    x
}

/// The carriers of a burst of the Chinese modem, from the place that its start gives.
pub fn chn30_body(x: &[C32], lowest: f64) -> Option<Found> {
    find_at(x, &KINDS[8], Some(lowest))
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
kinds! { 0 cis20 test_20  1 cis45 test_45  2 cis60 test_60  3 cis93 test_93  4 cis112 test_112  5 cis128 test_128  6 ofdm121 test_121  7 cis16 test_16  8 chn30 test_chn30  9 sky28 sky_28  10 sky22 sky_22  11 jpn30 test_jpn30 }

pub fn test_sky(x: &[C32]) -> Option<Found> {
    let (a, b) = (sky_28(x), sky_22(x));
    if b.as_ref().is_some_and(|b| b.proved && !a.as_ref().is_some_and(|a| a.proved)) { b } else { a.or(b) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn finds_only_its_own_signal() {
        // The Japanese mode has no proof.
        for (i, a) in KINDS.iter().enumerate().take(11) {
            let x = make(a, &mut Rng::new(i as u64 + 1), 9.0);
            let y = chan::pass(&x, &chan::model("awgn").unwrap(), 15.0, 9.0, 5);
            for b in &KINDS {
                let f = find(&y, b);
                if let Some(f) = &f {
                    println!("{} as {}: {} | {} | {:.1} Hz | {}", a.id, b.id, f.why, f.detail, f.offset_hz, f.proved);
                }
                assert_eq!(f.is_some_and(|f| f.proved), a.id == b.id, "{} as {}", a.id, b.id);
            }
        }
    }
}
