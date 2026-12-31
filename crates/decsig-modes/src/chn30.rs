// made by CasualArclamp
//! The Chinese 30-tone modem. Each burst starts with four tones, 600 Hz apart, for 0.5 s. The
//! tones have QPSK with the 60 Bd of the modem, so this start is much clearer than the guard
//! times of the 30 carriers that follow. The layout comes from the Signal Identification Wiki
//! and from measurements on its recordings. The symbols are the same in all bursts of a
//! recording, but not in all recordings, so the test uses only the rule.

use crate::ofdm;
use crate::rls::{psk, slice};
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, FS, Rng};
use std::f64::consts::TAU;

const BAUD: f64 = 60.0;
const SYMBOL: usize = 200;
/// The part of a symbol that has no guard time.
const BODY: usize = 160;
const TONES: usize = 4;
const APART: f64 = 600.0;
/// The symbols of the start.
const LENGTH: usize = 30;
/// The search: steps in time (samples) and frequency (Hz).
const HOP: usize = 40;
const STEP: f64 = 10.0;
/// The lowest carrier and the pilot, from the lowest tone. The mirrored values are for audio
/// from a receiver with the other sideband.
const LOWEST: [f64; 2] = [-375.0, 0.0];
const PILOT: [f64; 2] = [1875.0, -75.0];
/// The middle of the 30 carriers, from the lowest one.
const MIDDLE: f64 = 14.5 * 75.0;

fn turn(cycles: f64) -> C32 {
    C32::cis((TAU * cycles.fract()) as f32)
}

/// The start of a burst.
pub struct Start {
    pub at: usize,
    pub low: f64,
    /// How well the steps of the phase agree with QPSK, 0 to 1.
    pub rule: f32,
    /// The weakest and the second weakest tone against the space beside them.
    pub space: [f32; 2],
    /// How equal the amplitudes are: 1 for PSK, 0.79 for noise.
    pub steady: f32,
    /// The rule a half symbol later. The steps of the phase spoil it there.
    pub late: f32,
    pub steps: Vec<[C32; TONES]>,
}

impl Start {
    /// The limits come from a check of all wiki clips. `help` is for a signal that has a second
    /// proof from its guard times.
    fn good(&self, help: bool) -> bool {
        let mut used = [0; 4];
        self.steps.iter().flatten().for_each(|d| used[slice(*d, 4)] += 1);
        let all = TONES * (LENGTH - 1);
        // Four plain carriers have the same step all the time.
        let mixed = used.iter().all(|n| (all / 10..=all * 45 / 100).contains(n));
        let (rule, space, steady) = if help { (0.42, [1.8, 3.0], 0.6) } else { (0.5, [2.5, 5.0], 0.75) };
        mixed
            && self.rule > rule
            && self.late < 0.6 * self.rule
            && self.steady > steady
            && self.space[0] > space[0]
            && self.space[1] > space[1]
    }
}

/// The best start in the signal.
pub fn start(x: &[C32], help: bool) -> Option<Start> {
    if x.len() < SYMBOL * (LENGTH + 2) {
        return None;
    }
    let size = (FS / STEP) as usize;
    let frames = (x.len() - BODY) / HOP;
    // From -2500 to +2500 Hz.
    let wide = 501usize;
    let mut spec = vec![C32::ZERO; frames * wide];
    let mut buf = vec![C32::ZERO; size];
    for (f, row) in spec.chunks_exact_mut(wide).enumerate() {
        buf.fill(C32::ZERO);
        buf[..BODY].copy_from_slice(&x[f * HOP..f * HOP + BODY]);
        decsig_dsp::spec::fft(&mut buf);
        for (i, v) in row.iter_mut().enumerate() {
            *v = buf[(i + size - wide / 2) % size];
        }
    }
    let lag = SYMBOL / HOP;
    let freq = |i: usize| (i as f64 - (wide / 2) as f64) * STEP;
    let gap = (APART / STEP) as usize;
    let lows = wide - gap * (TONES - 1);
    let turns: Vec<C32> = (0..wide).map(|i| turn(-freq(i) * SYMBOL as f64 / FS)).collect();
    let rows = frames.checked_sub(lag * LENGTH)?;
    // The fourth power of each step, summed over the length of the start: its mean and its weight.
    let mut fours = vec![(C32::ZERO, 0.0f32); (frames - lag) * wide];
    for f in 0..frames - lag {
        for k in 0..wide {
            let d = spec[(f + lag) * wide + k] * spec[f * wide + k].conj() * turns[k];
            let n = d.norm().max(1e-20);
            let u = d / n;
            let u2 = u * u;
            fours[f * wide + k] = (u2 * u2 * n, n);
        }
    }
    let mut lane = vec![(C32::ZERO, 0.0f32); rows * wide];
    for (f, row) in lane.chunks_exact_mut(wide).enumerate() {
        for q in 0..LENGTH - 1 {
            for (o, v) in row.iter_mut().zip(&fours[(f + q * lag) * wide..]) {
                o.0 += v.0;
                o.1 += v.1;
            }
        }
        row.iter_mut().for_each(|o| o.0 /= o.1.max(1e-20));
    }
    // Each tone has the same weight, so two strong tones are not sufficient.
    let mut tops = vec![(0.0f32, 0, 0, 0.0f32); rows / 75 + 1];
    for f in 0..rows {
        for i in 0..lows {
            let (mut s, mut w) = (C32::ZERO, 0.0);
            for t in 0..TONES {
                let v = lane[f * wide + i + t * gap];
                s += v.0;
                w += v.1;
            }
            let rule = s.norm() / TONES as f32;
            // A strong burst is a little better than a weak one with the same rule.
            let value = rule * w.powf(0.1);
            if rule > 0.4 && value > tops[f / 75].0 {
                tops[f / 75] = (value, f, i, rule);
            }
        }
    }
    tops.retain(|t| t.0 > 0.0);
    tops.sort_by(|a, b| b.0.total_cmp(&a.0));
    let look = |f: usize, i: usize, rule: f32| -> Start {
        let line = |k: usize, i: usize| spec[(f + k * lag) * wide + i];
        let raw = |k: usize, t: usize| line(k + 1, i + t * gap) * line(k, i + t * gap).conj() * turns[i + t * gap];
        let error: C32 = (0..TONES).map(|t| lane[f * wide + i + t * gap].0).sum();
        // The fourth power also gives the error of the tuning.
        let angle = error.arg() / 4.0;
        let steps = (0..LENGTH - 1).map(|k| std::array::from_fn(|t| raw(k, t) * C32::cis(-angle))).collect();
        let near = freq(i) + f64::from(angle) / TAU * BAUD;
        // The steps of 15 Hz give the same rule. The turn inside the symbols selects one.
        let inside: C32 = (0..LENGTH * TONES)
            .map(|n| {
                let y = &x[(f + n / TONES * lag) * HOP..][..BODY];
                let tone = near + (n % TONES) as f64 * APART;
                let half = |a: usize| (a..a + BODY / 2).map(|j| y[j] * turn(-tone * j as f64 / FS)).sum::<C32>();
                half(BODY / 2) * half(0).conj()
            })
            .sum();
        let off = f64::from(inside.arg()) / TAU * FS / (BODY / 2) as f64;
        let low = near + (off / 15.0).round() * 15.0;
        // With this window, each tone is zero 75 Hz away. The windows start at the exact frequency.
        let at = |hz: f64| -> Vec<f32> {
            (0..LENGTH)
                .map(|k| {
                    let y = &x[(f + k * lag) * HOP..][..BODY];
                    y.iter().enumerate().map(|(j, v)| v * turn(-hz * j as f64 / FS)).sum::<C32>().norm()
                })
                .collect()
        };
        let power = |v: &[f32]| v.iter().map(|v| v * v).sum::<f32>() / v.len() as f32;
        let (mut space, mut steady) = (vec![], 0.0);
        for t in 0..TONES {
            let tone = low + t as f64 * APART;
            let own = at(tone);
            let beside = [-225.0, -150.0, -75.0, 75.0, 150.0, 225.0].map(|d| power(&at(tone + d))).iter().sum::<f32>() / 6.0;
            space.push(power(&own) / beside.max(1e-20));
            let mean = own.iter().sum::<f32>() / own.len() as f32;
            steady += mean * mean / power(&own).max(1e-20) / TONES as f32;
        }
        space.sort_by(f32::total_cmp);
        let late = (2..=3)
            .map(|h| {
                (0..TONES).map(|t| lane.get((f + h) * wide + i + t * gap).map_or(C32::ZERO, |v| v.0)).sum::<C32>().norm() / TONES as f32
            })
            .fold(0.0, f32::max);
        Start { at: f * HOP, low, rule, space: [space[0], space[1]], steady, late, steps }
    };
    tops.iter().take(12).map(|t| look(t.1, t.2, t.3)).find(|s| s.good(help))
}

pub fn test(x: &[C32]) -> Option<Found> {
    let body = ofdm::test_chn30(x);
    if body.as_ref().is_some_and(|b| b.proved) {
        return body;
    }
    let Some(s) = start(x, body.is_some()) else { return body };
    if std::env::var("DECSIG_OFDM").is_ok() {
        eprintln!(
            "chn30 start at {:.2} s, {:.1} Hz: rule {:.2} late {:.2} space {:.1} {:.1} steady {:.2}",
            s.at as f64 / FS,
            s.low,
            s.rule,
            s.late,
            s.space[0],
            s.space[1],
            s.steady
        );
    }
    // The pilot is on one side of the carriers. It shows if the spectrum is mirrored.
    let rest = &x[(s.at + LENGTH * SYMBOL).min(x.len())..];
    let part = &rest[..rest.len().min(4000)];
    let power = |hz: f64| {
        part.chunks(500)
            .map(|c| c.iter().enumerate().map(|(j, v)| v * turn(-(s.low + hz) * j as f64 / FS)).sum::<C32>().norm_sqr())
            .sum::<f32>()
    };
    let side = usize::from(power(PILOT[1]) > power(PILOT[0]));
    let lowest = s.low + LOWEST[side];
    let centre = lowest + MIDDLE;
    let why = format!("the four tones at the start agree with {:.0} %", s.rule * 100.0);
    if let Some(mut b) = ofdm::chn30_body(&rest[..rest.len().min(4 * FS as usize)], lowest) {
        let from = (s.at + LENGTH * SYMBOL) as f64 / FS;
        b.points.iter_mut().for_each(|p| p.t += from);
        b.items.iter_mut().for_each(|i| i.t += from);
        return Some(Found { proved: true, why: format!("{why}, {}", b.why), ..b });
    }
    let time = |k: usize| (s.at + (k + 2) * SYMBOL) as f64 / FS;
    let mean = s.steps.iter().flatten().map(|d| d.norm()).sum::<f32>() / (s.steps.len() * TONES) as f32;
    let points =
        s.steps.iter().enumerate().flat_map(|(k, d)| d.map(|d| Point { t: time(k), v: d / (d.norm() * mean).sqrt().max(1e-15) })).collect();
    let bits = |d: &[C32; TONES]| {
        d.iter()
            .flat_map(|d| {
                let i = slice(*d, 4);
                let gray = i ^ i >> 1;
                [(gray >> 1 & 1) as u8, (gray & 1) as u8]
            })
            .collect()
    };
    let items = s.steps.iter().enumerate().map(|(k, d)| Item { t: time(k), out: Out::Bits(bits(d)) }).collect();
    Some(Found {
        map: None,
        mode: "chn-ofdm-30",
        proved: true,
        quality: s.rule,
        why,
        offset_hz: centre,
        baud: BAUD,
        detail: "the start of a burst: 4 tones, 60 Bd, differential QPSK".into(),
        view: View::Constellation,
        points,
        items,
    })
}

/// Bursts of four tones and then 30 carriers, with pauses.
pub fn make(r: &mut Rng, secs: f64) -> Vec<C32> {
    let n = (secs * FS) as usize;
    let fixed: Vec<usize> = (0..LENGTH * TONES).map(|_| r.below(4)).collect();
    let mut x = vec![C32::ZERO; (0.3 * FS) as usize];
    while x.len() < n {
        let mut state = [C32::ONE; TONES];
        for k in 0..LENGTH {
            for (t, v) in state.iter_mut().enumerate() {
                *v *= psk(fixed[k * TONES + t], 4);
            }
            x.extend((0..SYMBOL).map(|j| {
                let at = j as f64 - (SYMBOL - BODY) as f64;
                (0..TONES).map(|t| state[t] * turn((t as f64 * APART - LOWEST[0] - MIDDLE) * at / FS)).sum::<C32>() * 2.7
            }));
        }
        x.extend(ofdm::chn30(r, 1.5));
        x.resize(x.len() + (1.2 * FS) as usize, C32::ZERO);
    }
    x.truncate(n);
    x
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn the_start_of_a_weak_burst_is_enough() {
        for seed in 0..4 {
            let x = make(&mut Rng::new(seed), 3.0);
            let y = chan::pass(&x, &chan::model("awgn").unwrap(), 3.0, 17.0, seed + 9);
            let f = test(&y).unwrap();
            println!("{} | {} | {:.1} Hz", f.why, f.detail, f.offset_hz);
            assert!(f.proved && (f.offset_hz - 17.0).abs() < 5.0);
        }
        // Four plain carriers are not this modem.
        let y: Vec<C32> = (0..60_000).map(|j| (0..4).map(|t| turn((t as f64 * 600.0 - 900.0) * j as f64 / FS)).sum::<C32>()).collect();
        assert!(test(&chan::pass(&y, &chan::model("awgn").unwrap(), 20.0, 0.0, 3)).is_none_or(|f| !f.proved));
    }
}
