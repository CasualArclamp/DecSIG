// made by CasualArclamp
//! Modems that send many PSK tones side by side: CIS-12, the Codan modem, and the
//! 16-tone and 39-tone modems of MIL-STD-188-110. Each tone turns its phase from symbol to symbol.
//! The 39-tone values are from MIL-STD-188-110C, Appendix B. The others are measured on
//! recordings of the Signal Identification Wiki.

use crate::rls::psk;
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, FS, Rng, mix};
use std::f64::consts::TAU;

struct Kind {
    id: &'static str,
    tones: usize,
    spacing: f64,
    baud: f64,
    /// The pilot tone, in tone spacings from the first tone, and its level.
    pilot: f64,
    level: f32,
    /// 2 = the phase turns by 0 or 180 degrees. 4 = by 45, 135, 225 or 315 degrees.
    phases: usize,
    /// The turn is against a steady tone, and not against the start of the last symbol.
    steady: bool,
    /// Another modem with almost the same tones: its spacing.
    rival: f64,
    detail: &'static str,
}

const CIS12: Kind = Kind {
    id: "cis-12",
    tones: 12,
    spacing: 200.0,
    baud: 120.0,
    pilot: 13.0,
    level: 0.7,
    phases: 2,
    steady: true,
    rival: 0.0,
    detail: "12 tones, 120 Bd, 200 Hz spacing, differential BPSK",
};
const T16: Kind = Kind {
    id: "mil-188-110-16",
    tones: 16,
    spacing: 110.0,
    baud: 75.0,
    pilot: -3.0,
    level: 1.4,
    phases: 4,
    steady: true,
    rival: 112.5,
    detail: "16 tones, 75 Bd, 110 Hz spacing, differential QPSK",
};
const CODAN: Kind = Kind {
    id: "codan-16",
    tones: 16,
    spacing: 112.5,
    baud: 75.0,
    pilot: -3.0,
    level: 0.0,
    phases: 4,
    steady: true,
    rival: 110.0,
    detail: "16 tones, 75 Bd, 112.5 Hz spacing, differential QPSK",
};
const T39: Kind = Kind {
    id: "mil-188-110-39",
    tones: 39,
    spacing: 56.25,
    baud: 400.0 / 9.0,
    pilot: -5.0,
    level: 2.0,
    phases: 4,
    steady: false,
    rival: 0.0,
    detail: "39 tones, 44.44 Bd, 56.25 Hz spacing, differential QPSK",
};

fn turn(cycles: f64) -> C32 {
    C32::cis((TAU * cycles.fract()) as f32)
}

fn make(k: &Kind, r: &mut Rng, secs: f64) -> Vec<C32> {
    let n = (secs * k.baud) as usize;
    let t = FS / k.baud;
    let all = k.tones as f64 + k.pilot.abs() - if k.pilot > 0.0 { k.tones as f64 - 1.0 } else { 0.0 };
    // The band with the pilot goes round 0 Hz.
    let first = -(all - 1.0) / 2.0 * k.spacing + if k.pilot < 0.0 { -k.pilot * k.spacing } else { 0.0 };
    let mut x = vec![C32::ZERO; (n as f64 * t) as usize];
    for i in 0..k.tones {
        let f = first + i as f64 * k.spacing;
        // The start phase of the symbol.
        let mut ph = turn(r.unit());
        for s in 0..n {
            let d = r.below(k.phases);
            ph *= if k.phases == 2 { psk(d, 2) } else { psk(2 * d + 1, 8) };
            if k.steady {
                ph *= turn(f / k.baud);
            }
            let (a, b) = ((s as f64 * t).ceil() as usize, ((s + 1) as f64 * t).ceil() as usize);
            for (j, v) in x.iter_mut().enumerate().take(b).skip(a) {
                *v += ph * turn(f * (j as f64 - s as f64 * t) / FS);
            }
        }
    }
    let p = first + k.pilot * k.spacing;
    x.iter_mut().enumerate().for_each(|(j, v)| *v += turn(p * j as f64 / FS) * k.level);
    x
}

/// The value of each tone in each symbol: `[symbol][tone]`.
fn tones(x: &[C32], k: &Kind, first: f64, count: usize, at: f64) -> Vec<Vec<C32>> {
    let t = FS / k.baud;
    let len = (FS / k.spacing) as usize;
    let table: Vec<Vec<C32>> =
        (0..count).map(|i| (0..len).map(|j| turn(-(first + i as f64 * k.spacing) * j as f64 / FS)).collect()).collect();
    (0..)
        .map(|s| (at + s as f64 * t).round() as usize)
        .take_while(|a| a + len <= x.len())
        .map(|a| table.iter().map(|w| w.iter().zip(&x[a..]).map(|(w, v)| w * v).sum()).collect())
        .collect()
}

/// For each tone: how much the turns agree with the phase set. Noise gives about 1.
fn agree(v: &[Vec<C32>], phases: i32) -> Vec<f32> {
    let n = v.len().saturating_sub(1).max(1) as f32;
    (0..v.first().map_or(0, Vec::len))
        .map(|i| {
            v.windows(2)
                .map(|w| {
                    let d = w[1][i] * w[0][i].conj();
                    (d / d.norm().max(1e-12)).powi(phases)
                })
                .sum::<C32>()
                .norm_sqr()
                / n
        })
        .collect()
}

fn find(x: &[C32], k: &Kind) -> Option<Found> {
    let t = FS / k.baud;
    if (x.len() as f64) < 60.0 * t {
        return None;
    }
    // The strongest part of about 5 s.
    let part = ((5.0 * FS) as usize).min(x.len());
    let from = (0..=x.len() - part).step_by(6000).max_by(|a, b| {
        let p = |i: usize| decsig_dsp::power(&x[i..i + part]);
        p(*a).total_cmp(&p(*b))
    })?;
    let y = &x[from..from + part];
    let edge = 1750.0;
    let count = (2.0 * edge / k.spacing) as usize;
    let sum = |a: &[f32]| (a.iter().sum::<f32>() - a.len() as f32) / (a.len() as f32).sqrt();
    let look = |tune: f64| {
        let first = -edge + tune;
        (0..8)
            .flat_map(|s| {
                let at = f64::from(s) * t / 8.0;
                let a = agree(&tones(y, k, first, count, at), k.phases as i32);
                (0..=count - k.tones).map(move |i| (sum(&a[i..i + k.tones]), first + i as f64 * k.spacing, at)).collect::<Vec<_>>()
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap()
    };
    let best = std::thread::scope(|s| {
        let look = &look;
        let jobs: Vec<_> = (0..8).map(|i| s.spawn(move || look(f64::from(i) * k.spacing / 8.0))).collect();
        jobs.into_iter().map(|j| j.join().unwrap()).max_by(|a, b| a.0.total_cmp(&b.0))
    })?;
    if best.0 < 7.0 {
        return None;
    }
    // A finer place and tuning.
    let (mut sigma, mut first, mut at) = best;
    for (df, dt) in (-2..=2).flat_map(|f| (-2..=2).map(move |t| (f64::from(f), f64::from(t)))) {
        let (f, a) = (best.1 + df * k.spacing / 32.0, (best.2 + dt * t / 32.0).max(0.0));
        let s = sum(&agree(&tones(y, k, f, k.tones, a), k.phases as i32));
        if s > sigma {
            (sigma, first, at) = (s, f, a);
        }
    }
    // Each tone must turn, and the turns must fit one clock. Steady carriers fit all clocks.
    let each = agree(&tones(y, k, first, k.tones, at), k.phases as i32);
    let good = each.iter().filter(|v| **v > 6.0).count();
    let half = sum(&agree(&tones(y, k, first, k.tones, at + t / 2.0), k.phases as i32));
    let slow = agree(&tones(y, k, first, k.tones, at), 1).iter().filter(|v| **v > 0.7 * (part as f32 / t as f32)).count();
    if half > 0.7 * sigma || slow * 4 > k.tones {
        return None;
    }
    // No more tones of the same kind at the sides.
    let side = agree(&tones(y, k, first - k.spacing, k.tones + 2, at), k.phases as i32);
    let outside = [side[0], side[k.tones + 1]].iter().filter(|v| **v > 6.0 && **v > 0.4 * sigma / (k.tones as f32).sqrt()).count();

    // The other modem must fit less well with the same middle.
    if k.rival > 0.0 {
        let other = Kind { spacing: k.rival, ..*k };
        let low = first + (k.tones as f64 - 1.0) / 2.0 * (k.spacing - k.rival);
        let fit = |f: f64, a: f64| sum(&agree(&tones(y, &other, f, k.tones, a.max(0.0)), k.phases as i32));
        let best = (-3..=3)
            .flat_map(|f| (-2..=2).map(move |t| (f64::from(f), f64::from(t))))
            .map(|(f, a)| fit(low + f * 7.0, at + a * t / 16.0))
            .fold(0.0, f32::max);
        // Some clips fit both. The older name stays then.
        let clear = if k.id == "codan-16" { best * 1.15 < sigma && good >= 14 } else { best < 1.15 * sigma };
        if !clear {
            return None;
        }
    }

    // The tuning: the pilot, or the angles of the tones.
    let place = |f: f64| first + k.pilot * k.spacing + f;
    let n = y.len();
    let tone = |f: f64| {
        let z = mix(y, -f, FS);
        // Blocks of 0.25 s, so that a fade does not cancel the tone.
        z.chunks(3000).map(|c| c.iter().sum::<C32>().norm_sqr()).sum::<f32>()
    };
    let steps: Vec<(f64, f32)> = (-32..=32).map(|i| f64::from(i) * k.spacing / 160.0).map(|f| (f, tone(place(f)))).collect();
    let top = steps.iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let mut rest: Vec<f32> = steps.iter().filter(|s| (s.0 - top.0).abs() > 8.0).map(|s| s.1).collect();
    rest.sort_by(f32::total_cmp);
    let pilot = rest.get(rest.len() / 2).is_some_and(|m| top.1 > 8.0 * m) && n > 12_000;
    let tune = if pilot { top.0 } else { 0.0 };

    let at = (at + from as f64) % t;
    let v = tones(x, k, first + tune, k.tones, at);
    let m = k.phases as i32;
    let goal = if k.phases == 4 { -1.0 } else { 1.0 };
    let turned = |steady: bool, s: usize, i: usize| {
        let d = v[s][i] * v[s - 1][i].conj();
        let f = if steady { (first + i as f64 * k.spacing + tune) / k.baud } else { 0.0 };
        d * turn(-f)
    };
    // The error of the turns that is the same for all tones.
    let common = |steady: bool| -> C32 {
        let all = (1..v.len()).flat_map(|s| (0..k.tones).map(move |i| (s, i)));
        all.map(|(s, i)| {
            let d = turned(steady, s, i);
            d.powi(m) / d.norm().max(1e-9).powi(m - 1)
        })
        .sum::<C32>()
            * goal
    };
    // Some 16-tone modems turn against the start of the last symbol.
    let steady = if k.steady { common(true).norm() > common(false).norm() } else { false };
    let turns = |s: usize, i: usize| turned(steady, s, i);
    let error = common(steady);
    // One rule must fit all tones: 1 = the angles of all tones are equal.
    let alone: f32 = (0..k.tones)
        .map(|i| {
            let all = (1..v.len()).map(|s| {
                let d = turns(s, i);
                d.powi(m) / d.norm().max(1e-9).powi(m - 1)
            });
            all.sum::<C32>().norm()
        })
        .sum();
    let rule = error.norm() / alone.max(1e-9);
    let angle = error.arg() / m as f32;
    let fix = C32::cis(-angle);
    let mean: Vec<f32> = (0..k.tones).map(|i| (1..v.len()).map(|s| turns(s, i).norm()).sum::<f32>() / v.len() as f32).collect();
    // The tones have about the same power. The limits come from real clips.
    let mut order = mean.clone();
    order.sort_by(f32::total_cmp);
    let level = order[k.tones / 2];
    let spread = 10.0 * (order[k.tones - 1] / order[k.tones / 8].max(1e-20)).log10();
    if rule < 0.85 || spread > 12.0 || level <= 0.0 {
        return None;
    }
    // The share of the turns that agree. Modems with a different tone spacing give less.
    let share = sigma / (k.tones as f32).sqrt() / (part as f64 / t) as f32;
    // The Codan modem has the test against its rival, so weaker clips can pass.
    let least = if k.phases == 2 {
        0.08
    } else if k.id == "codan-16" {
        0.12
    } else {
        0.2
    };
    let mut points = vec![];
    let mut items = vec![];
    let mut noise = vec![];
    for s in 1..v.len() {
        let time = (at + (s + 1) as f64 * t) / FS;
        let mut bits = vec![];
        for (i, mean) in mean.iter().enumerate() {
            let d = turns(s, i) * fix;
            let d = d / d.norm().sqrt().max(1e-9) / mean.sqrt().max(1e-9);
            points.push(Point { t: time, v: d });
            if k.phases == 2 {
                bits.push(u8::from(d.re < 0.0));
                noise.push(d.im.abs().atan2(d.re.abs()));
            } else {
                // 45 degrees = 01, 135 = 00, 225 = 10, 315 = 11: the earlier bit first. When
                // the turn is not against a steady tone, a multiple of 90 degrees is not known.
                bits.extend([u8::from(d.im < 0.0), u8::from(d.re > 0.0)]);
                noise.push((d.im.abs().atan2(d.re.abs()) - std::f32::consts::FRAC_PI_4).abs());
            }
        }
        items.push(Item { t: time, out: Out::Bits(bits) });
    }
    let error = (noise.iter().map(|v| v * v).sum::<f32>() / noise.len().max(1) as f32).sqrt().to_degrees();
    let hz = first + tune + if steady { f64::from(angle) / TAU * k.baud } else { 0.0 };
    let middle = (k.tones as f64 - 1.0) / 2.0 * k.spacing;
    let proved = sigma > 14.0 && good + k.tones / 20 >= k.tones && outside == 0 && rule > 0.92 && spread < 9.0 && share > least;
    // Many weak signals have a part of these tones, so a probable name is not useful.
    if k.id == "codan-16" && !proved {
        return None;
    }
    Some(Found {
        map: None,
        mode: k.id,
        proved,
        quality: (sigma / (sigma + 20.0)).min(1.0) * good as f32 / k.tones as f32,
        why: format!("{good} of {} tones agree{}, {sigma:.0} sigma over the noise", k.tones, if pilot { " and the pilot" } else { "" }),
        offset_hz: hz + middle,
        baud: k.baud,
        detail: format!("{}, phase error {error:.0} degrees", k.detail),
        view: View::Constellation,
        points,
        items,
    })
}

pub fn generate_cis12(r: &mut Rng, secs: f64) -> Vec<C32> {
    make(&CIS12, r, secs)
}
pub fn generate_16(r: &mut Rng, secs: f64) -> Vec<C32> {
    make(&T16, r, secs)
}
pub fn generate_codan(r: &mut Rng, secs: f64) -> Vec<C32> {
    make(&CODAN, r, secs)
}
pub fn generate_39(r: &mut Rng, secs: f64) -> Vec<C32> {
    make(&T39, r, secs)
}
pub fn test_cis12(x: &[C32]) -> Option<Found> {
    find(x, &CIS12)
}
pub fn test_16(x: &[C32]) -> Option<Found> {
    find(x, &T16)
}
pub fn test_codan(x: &[C32]) -> Option<Found> {
    find(x, &CODAN)
}
pub fn test_39(x: &[C32]) -> Option<Found> {
    find(x, &T39)
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn finds_only_its_own_signal() {
        let kinds = [&CIS12, &T16, &T39, &CODAN];
        for (i, a) in kinds.iter().enumerate() {
            let x = make(a, &mut Rng::new(i as u64 + 1), 8.0);
            let y = chan::pass(&x, &chan::model("awgn").unwrap(), 20.0, 17.0, 5);
            for b in kinds {
                let f = find(&y, b);
                println!("{} as {}: {:?}", a.id, b.id, f.as_ref().map(|f| (&f.why, &f.detail, f.offset_hz, f.proved)));
                assert_eq!(f.is_some_and(|f| f.proved), a.id == b.id, "{} as {}", a.id, b.id);
            }
        }
        // Steady carriers with the spacing of CIS-12.
        let x: Vec<C32> = (0..60_000).map(|j| (0..12).map(|i| turn((f64::from(i) * 200.0 - 1100.0) * f64::from(j) / FS)).sum()).collect();
        let y = chan::pass(&x, &chan::model("awgn").unwrap(), 20.0, 0.0, 5);
        assert!(!find(&y, &CIS12).is_some_and(|f| f.proved));
    }
}
