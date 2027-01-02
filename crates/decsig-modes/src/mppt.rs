// made by CasualArclamp
//! Noise of a power converter, for example the MPPT stage or the inverter of a solar system.
//!
//! A converter switches its current at a fixed rate of some 10 kHz. The edges make a band of
//! noise at each multiple of this rate, up to some 10 MHz. The mains change the load 100 or 120
//! times a second, so each band has lines at that distance. Two things together are the proof:
//!
//! - bands at exactly equal distances on both sides of this one, in the full band of the receiver
//! - the mains in this band: lines at that distance, or a power that changes at that rate.
//!
//! The signal cannot show which device makes it. An air conditioner or a battery charger can
//! have the same pattern.

use crate::{Found, View};
use decsig_dsp::{C32, FS, lowpass, median, spec};

/// The switching rates of the search, Hz.
const LOW: f64 = 10e3;
const HIGH: f64 = 130e3;
/// Bands on each side.
const SIDE: i64 = 24;
/// The widest bin that still shows one band, Hz.
const COARSE: f64 = 600.0;
/// The least part of the strong lines at multiples of the mains. Real recordings have 0.57 to 1.0
/// with the mains, and 0.03 to 0.16 with beats only.
const OWN: f32 = 0.35;

/// Bands at equal distances round one of them.
#[derive(Clone, Copy, Debug)]
pub struct Ladder {
    /// The centre of this band against the place of the search, Hz.
    pub offset: f64,
    /// Hz between the bands.
    pub step: f64,
    /// How far the bands are over the mean of all places.
    pub sigma: f32,
    /// The part of the bands that is there.
    pub share: f32,
    pub bands: usize,
    /// The mean level of the bands, and of the places between them, dB over the noise.
    pub level: f32,
    pub between: f32,
}

/// The mains lines of one band.
#[derive(Clone, Copy, Debug)]
pub struct Mains {
    pub hz: f64,
    /// The mean autocorrelation at 20 multiples of the half period, and between them.
    pub strength: f32,
    pub rest: f32,
    /// How much the power changes at twice the mains frequency, over the noise of the spectrum.
    /// `other` is the same for the other mains frequency.
    pub beat: f32,
    pub other: f32,
    /// The part of the strong lines in the power that is at multiples of the mains frequency.
    pub own: f32,
    /// The number of strong lines.
    pub lines: usize,
}

/// Look for bands at equal distances from `at` (Hz from the start of `power`). `bin` is in Hz.
/// The band can be `reach` Hz from there.
pub fn ladder(power: &[f32], bin: f64, at: f64, reach: f64) -> Option<Ladder> {
    let n = power.len();
    if n < 300 || bin > COARSE {
        return None;
    }
    let db: Vec<f32> = power.iter().map(|p| 10.0 * p.max(1e-30).log10()).collect();
    // The noise changes slowly along the band. The mean of three bins then fits one band.
    let half = (12_500.0 / bin) as usize;
    let flat: Vec<f32> = (0..n)
        .map(|i| {
            let mut near = db[i.saturating_sub(half)..(i + half + 1).min(n)].to_vec();
            (db[i] - median(&mut near)).clamp(-1.0, 8.0)
        })
        .collect();
    let v: Vec<f32> = (0..n).map(|i| (flat[i.saturating_sub(1)] + flat[i] + flat[(i + 1).min(n - 1)]) / 3.0).collect();
    // The filter of the receiver is at the edges.
    let (a, b) = (n / 50, n - n / 50);
    let all = &v[a..b];
    let mean = all.iter().sum::<f32>() / all.len() as f32;
    let spread = (all.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / all.len() as f32).sqrt();
    let near = (reach / bin).round() as i64;
    let first = (at / bin).round() as i64;
    let at = (first - near..=first + near)
        .filter(|i| (a as i64..b as i64).contains(i))
        .max_by(|i, j| v[*i as usize].total_cmp(&v[*j as usize]))?;
    if spread <= 0.0 {
        return None;
    }
    let place = |k: f64, step: f64| {
        let i = (at as f64 + k * step).round();
        (i >= a as f64 && i < b as f64).then(|| v[i as usize])
    };
    let sides = || (-SIDE..=SIDE).filter(|k| *k != 0);
    // So fine that the last band is still in its bin.
    let fine = 0.5 / SIDE as f64;
    let count = ((HIGH - LOW) / bin / fine) as usize;
    let (sigma, step) = (0..count)
        .filter_map(|i| {
            let step = LOW / bin + i as f64 * fine;
            let (sum, m) = sides().filter_map(|k| place(k as f64, step)).fold((0.0, 0), |(s, m), x| (s + x, m + 1));
            (m >= 5).then(|| ((sum / m as f32 - mean) / spread * (m as f32).sqrt(), step))
        })
        .max_by(|x, y| x.0.total_cmp(&y.0))?;
    let on: Vec<f32> = sides().filter_map(|k| place(k as f64, step)).collect();
    let off: Vec<f32> = (-SIDE..SIDE).filter_map(|k| place(k as f64 + 0.5, step)).collect();
    Some(Ladder {
        offset: (at - first) as f64 * bin,
        step: step * bin,
        sigma,
        share: on.iter().filter(|x| **x > mean + spread * 0.5).count() as f32 / on.len() as f32,
        bands: on.len(),
        level: on.iter().sum::<f32>() / on.len() as f32,
        between: off.iter().sum::<f32>() / off.len().max(1) as f32,
    })
}

/// The mains lines in a channel of 12 kHz.
pub fn mains(x: &[C32]) -> Option<Mains> {
    if x.len() < (3.0 * FS) as usize {
        return None;
    }
    let a = spec::acf(x, (0.25 * FS) as usize);
    let rest = median(&mut a[(0.002 * FS) as usize..(0.2 * FS) as usize].to_vec());
    // The power of one band, without short strong clicks.
    let mut e: Vec<f32> = lowpass(x, 650.0, 200.0).iter().map(|v| v.norm_sqr()).collect();
    let most = 8.0 * median(&mut e.clone());
    e.iter_mut().for_each(|v| *v = v.min(most));
    let (lines, bin) = spec::lines(&e, FS);
    let beat = |hz: f64| {
        let top = |k: usize| {
            let c = (2.0 * hz * k as f64 / bin).round() as usize;
            lines.get(c - 2..c + 3).map_or(0.0, |v| v.iter().copied().fold(0.0, f32::max))
        };
        (1..=4).map(|k| top(k).powi(2)).sum::<f32>().sqrt()
    };
    // Several converters with almost the same clock make beats at many rates, and one of them can
    // be near the mains by accident. Then most of the strong lines are at other rates.
    let strong: Vec<(f64, f32)> = ((15.0 / bin) as usize..lines.len().min((620.0 / bin) as usize))
        .filter(|i| lines[*i] > 6.0 && lines[*i] >= lines[i - 1] && lines[*i] > lines[i + 1])
        .map(|i| (i as f64 * bin, lines[i]))
        .collect();
    let own = |hz: f64| {
        let on = strong.iter().filter(|(f, _)| (f - (f / hz).round() * hz).abs() < 2.5 * bin).map(|l| l.1).sum::<f32>();
        on / strong.iter().map(|l| l.1).sum::<f32>().max(1e-9)
    };
    [50.0, 60.0]
        .map(|hz| {
            let t = FS / (2.0 * hz);
            // The mains frequency is seldom more than 0.1 % wrong.
            let top = |k: usize| {
                let c = (k as f64 * t).round() as usize;
                a.get(c - 3..c + 4).map_or(0.0, |v| v.iter().copied().fold(0.0, f32::max))
            };
            Mains {
                hz,
                strength: (1..=20).map(top).sum::<f32>() / 20.0,
                rest,
                beat: beat(hz),
                other: beat(110.0 - hz),
                own: own(hz),
                lines: strong.len(),
            }
        })
        .into_iter()
        .max_by(|p, q| p.beat.total_cmp(&q.beat))
}

/// `at` is the centre of the channel in `power`, Hz from the start. `channel` gives the samples
/// at an offset: it runs only after the bands agree.
pub fn read(channel: impl FnOnce(f64) -> Vec<C32>, power: &[f32], bin: f64, at: f64, reach: f64) -> Option<Found> {
    let l = ladder(power, bin, at, reach)?;
    if std::env::var("DECSIG_MPPT").is_ok() {
        eprintln!("at {at:.0} {l:.2?}");
    }
    if l.sigma < 10.0 {
        return None;
    }
    let m = mains(&channel(l.offset))?;
    if std::env::var("DECSIG_MPPT").is_ok() {
        eprintln!("{m:.2?}");
    }
    let bands = l.level - l.between > 1.2;
    // Lines that stay in phase for a quarter of a second.
    let sharp = l.share >= 0.5 && m.strength > 0.15 && m.strength > 3.0 * m.rest;
    // Stations are at multiples of 5 or 9 kHz, and a transmitter can have a hum.
    let raster = [5000.0, 9000.0].iter().any(|r| (l.step / r - (l.step / r).round()).abs() * r < 40.0);
    let beats = l.sigma > 12.0 && l.share >= 0.6 && !raster && m.beat > 9.0 && m.beat > 2.5 * m.other;
    let proved = bands && m.own > OWN && (sharp || beats);
    // Very clear bands with no mains are from a switch too, but there is no second proof.
    let clear = bands && !raster && l.sigma > 20.0 && l.share >= 0.9;
    if !proved && !clear {
        return None;
    }
    let (step, sigma) = (l.step / 1e3, l.sigma);
    let (why, mains) = if proved {
        (
            format!("Bands each {step:.1} kHz ({sigma:.0} sigma), and they change with the {:.0} Hz mains", m.hz),
            format!("{:.0} Hz mains", m.hz),
        )
    } else {
        let beats = if m.lines >= 8 { ". Beats at many rates fit several devices with almost the same clock" } else { "" };
        (format!("Bands each {step:.1} kHz ({sigma:.0} sigma), but they do not change with the mains{beats}"), "no mains lines".into())
    };
    Some(Found {
        mode: "solar-mppt",
        proved,
        quality: (l.sigma / 16.0).clamp(0.0, 1.0),
        why,
        offset_hz: l.offset,
        detail: format!("{step:.1} kHz switching, {mains}, {:.0} of {} bands", l.share * l.bands as f32, l.bands),
        view: View::Constellation,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::Rng;
    use std::f64::consts::TAU;

    const BIN: f64 = 250.0;
    const BINS: usize = 8192;

    /// Noise, and bands of 1.2 kHz at `first + k * step`.
    fn band(r: &mut Rng, first: f64, step: f64) -> Vec<f32> {
        (0..BINS)
            .map(|i| {
                let d = (i as f64 * BIN - first).rem_euclid(step);
                let on = d.min(step - d) < 600.0;
                (if on { 2.5 } else { 1.0 }) * (1.0 + 0.1 * r.gauss().re)
            })
            .collect()
    }

    /// Lines at 100 or 120 Hz with any phase, and noise.
    fn lines(r: &mut Rng, mains: f64) -> Vec<C32> {
        let phase: Vec<f64> = (0..11).map(|_| r.unit() * TAU).collect();
        (0..(8.0 * FS) as usize)
            .map(|i| {
                let t = i as f64 / FS;
                let s: C32 = (0..11).map(|k| decsig_dsp::cis((TAU * (k as f64 - 5.0) * 2.0 * mains * t + phase[k]) % TAU)).sum();
                s * 0.3 + r.gauss()
            })
            .collect()
    }

    #[test]
    fn both_proofs_give_the_name() {
        let mut r = Rng::new(3);
        for (mains, step) in [(50.0, 32_000.0), (60.0, 18_750.0), (50.01, 19_230.0)] {
            let p = band(&mut r, 700_000.0 % step, step);
            let f = read(|_| lines(&mut r, mains), &p, BIN, 700_300.0, 750.0).unwrap();
            assert!(f.proved, "{}", f.why);
            let got: f64 = f.detail.split(' ').next().unwrap().parse().unwrap();
            assert!((got - step / 1e3).abs() < 0.06, "{}", f.detail);
            assert!(f.detail.contains(&format!("{mains:.0} Hz mains")), "{}", f.detail);
        }
    }

    /// Six devices with a clock error of some Hz in this band. Their beats include 60.0 and 120.1 Hz.
    #[test]
    fn beats_of_equal_clocks_are_not_the_mains() {
        let mut r = Rng::new(7);
        let hz = [0.0, 22.8, 60.0, 107.4, 120.1, 182.0];
        let x: Vec<C32> = (0..(8.0 * FS) as usize)
            .map(|i| hz.iter().map(|f| decsig_dsp::cis((TAU * f * i as f64 / FS) % TAU)).sum::<C32>() + r.gauss() * 0.5)
            .collect();
        let p = band(&mut r, 700_000.0 % 18_750.0, 18_750.0);
        let m = mains(&x).unwrap();
        assert!(m.own < OWN && m.lines >= 8, "{m:?}");
        if let Some(f) = read(|_| x.clone(), &p, BIN, 700_000.0, 750.0) {
            assert!(!f.proved && !f.detail.contains("Hz mains"), "{}", f.detail);
        }
    }

    #[test]
    fn one_proof_is_not_sufficient() {
        let mut r = Rng::new(4);
        let noise: Vec<C32> = (0..(8.0 * FS) as usize).map(|_| r.gauss()).collect();
        // Stations each 10 kHz have no mains lines.
        let stations = band(&mut r, 0.0, 10_000.0);
        assert!(read(|_| noise.clone(), &stations, BIN, 700_000.0, 750.0).is_none());
        // A different converter, or a comb of a different kind.
        let bands = band(&mut r, 700_000.0 % 32_000.0, 32_000.0);
        assert!(read(|_| noise.clone(), &bands, BIN, 700_000.0, 750.0).is_none_or(|f| !f.proved && f.detail.contains("no mains")));
        // Mains lines with no other bands: a hum on one signal.
        let empty: Vec<f32> = (0..BINS).map(|_| 1.0 + 0.1 * r.gauss().re).collect();
        assert!(read(|_| lines(&mut r, 50.0), &empty, BIN, 700_000.0, 750.0).is_none());
    }

    #[test]
    fn a_band_that_changes_with_the_mains_has_no_lines() {
        let mut r = Rng::new(5);
        let mut noise = |depth: f64| -> Vec<C32> {
            (0..(8.0 * FS) as usize).map(|i| r.gauss() * (1.0 + depth * (TAU * 100.0 * i as f64 / FS).sin()) as f32).collect()
        };
        let (still, moving) = (noise(0.0), noise(0.4));
        let mut r = Rng::new(6);
        let p = band(&mut r, 700_000.0 % 16_000.0, 16_000.0);
        // The band is 1.2 kHz from the place of the search.
        let f = read(|_| moving.clone(), &p, BIN, 701_200.0, 3000.0).unwrap();
        assert!((f.offset_hz + 1200.0).abs() < 600.0, "{}", f.offset_hz);
        assert!(read(|_| still.clone(), &p, BIN, 701_200.0, 3000.0).is_none_or(|f| !f.proved));
        // Stations with a hum, each 10 kHz.
        let stations = band(&mut r, 0.0, 10_000.0);
        assert!(read(|_| moving.clone(), &stations, BIN, 700_000.0, 750.0).is_none());
    }
}
