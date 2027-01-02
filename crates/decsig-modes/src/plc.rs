// made by CasualArclamp
//! Noise of a network over the power lines of a house (HomePlug AV, and G.hn with almost the
//! same times). It is not a radio signal. It fills most of 2 to 28 MHz, without the amateur bands.
//!
//! - The stations share the line in a plan that starts again each two mains cycles: 40 ms at
//!   50 Hz. The power then repeats at this time, in all parts of the band at once.
//! - Its OFDM symbols have tones each 24.414 kHz. A symbol repeats its end after 40.96 us.
//!
//! The first property alone gives a probable name, and both give the proof. This reader measures
//! the noise. It does not read the traffic, which is encrypted.

use crate::{Found, View};
use decsig_dsp::{C32, cis, median, spec};
use std::f64::consts::TAU;

/// The distance of the tones, Hz.
pub const TONE: f64 = 24_414.062_5;
/// The least source rate, and the least rate that shows the symbols, Hz.
pub const LEAST: f64 = 47_000.0;
const FINE: f64 = 90_000.0;
/// The width of one part, and the time of one power value.
const PART: f64 = 8_000.0;
const STEP: f64 = 0.0005;

#[derive(Clone, Copy, Debug)]
pub struct Measure {
    /// The mains frequency, and the repetition at 1, 2, 3 and 5 plans: the lowest.
    pub mains: f64,
    pub repeat: f32,
    /// The highest repetition at all other times.
    pub rest: f32,
    /// The mean correlation of the power of two parts at the same time.
    pub together: f32,
    /// The same for the place of the box, and its power over the other parts.
    pub here: f32,
    pub over: f32,
    /// The correlation at 40.96 us, and the median and the highest one at other times.
    pub symbol: Option<(f32, f32, f32)>,
}

/// The spectrum of a source, for parts of it.
struct Band {
    x: Vec<C32>,
    bin: f64,
}

impl Band {
    fn new(x: &[C32], rate: f64) -> Band {
        let mut n = x.len();
        while spec::fast_len(n) != n {
            n -= 1;
        }
        let mut x = x[..n].to_vec();
        spec::fft(&mut x);
        Band { bin: rate / n as f64, x }
    }

    /// `count` bins round `hz`, in the order of their frequency.
    fn bins(&self, hz: f64, count: usize) -> Vec<C32> {
        let n = self.x.len() as i64;
        let first = (hz / self.bin).round() as i64 - count as i64 / 2;
        (0..count as i64).map(|i| self.x[(first + i).rem_euclid(n) as usize]).collect()
    }

    /// The change of the power with time, without lines, and the mean power: of all, and without
    /// the lines.
    fn power(&self, hz: f64, width: f64) -> (Vec<f32>, f32, f32) {
        let mut v = self.bins(hz, spec::fast_len((width / self.bin) as usize));
        let all = v.iter().map(|v| v.norm_sqr()).sum::<f32>() / v.len() as f32;
        flat(&mut v, 512, false);
        let calm = v.iter().map(|v| v.norm_sqr()).sum::<f32>() / v.len() as f32;
        let rate = v.len() as f64 * self.bin;
        spec::ifft(&mut v);
        let n = (rate * STEP).round().max(1.0) as usize;
        let mut e: Vec<f32> = v.chunks_exact(n).map(|c| c.iter().map(|v| v.norm_sqr()).sum::<f32>()).collect();
        // One click must not decide the result.
        let most = 8.0 * median(&mut e.clone());
        e.iter_mut().for_each(|v| *v = v.min(most).sqrt());
        // Only the fast changes.
        let half = (0.1 / STEP) as usize;
        let mut sum = vec![0f64; e.len() + 1];
        e.iter().enumerate().for_each(|(i, v)| sum[i + 1] = sum[i] + f64::from(*v));
        let mut e: Vec<f32> = (0..e.len())
            .map(|i| {
                let (a, b) = (i.saturating_sub(half), (i + half + 1).min(e.len()));
                e[i] - ((sum[b] - sum[a]) / (b - a) as f64) as f32
            })
            .collect();
        let size = (e.iter().map(|v| v * v).sum::<f32>() / e.len().max(1) as f32).sqrt().max(1e-20);
        e.iter_mut().for_each(|v| *v /= size);
        (e, all, calm)
    }
}

/// Remove the lines of a spectrum. `even` also gives each group of bins the same power.
fn flat(v: &mut [C32], group: usize, even: bool) {
    for g in v.chunks_mut(group) {
        let m = median(&mut g.iter().map(|v| v.norm_sqr()).collect::<Vec<_>>()) / 0.69 + 1e-20;
        g.iter_mut().for_each(|v| {
            *v = match v.norm_sqr() {
                p if p > 20.0 * m => C32::ZERO,
                _ if even => *v / m.sqrt(),
                _ => *v,
            }
        });
    }
}

fn mean(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len()).max(1);
    a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>() / n as f32
}

/// The repetition of the power at the plan of two mains cycles.
fn plan(e: &[f32], mains: f64) -> (f32, f32) {
    let a = |k: usize| mean(e, &e[k..]);
    let t = 2.0 / mains / STEP;
    let size = mean(e, e).max(1e-20);
    let top = |c: f64| (c.round() as usize - 1..=c.round() as usize + 1).map(a).fold(f32::MIN, f32::max) / size;
    let repeat = [1.0, 2.0, 3.0, 5.0].iter().map(|k| top(k * t)).fold(f32::MAX, f32::min);
    let other = (0.005 / STEP) as usize..(1.92 * t) as usize;
    let rest = other.filter(|k| (*k as f64 / t - 1.0).abs() > 0.08).map(a).fold(f32::MIN, f32::max) / size;
    (repeat, rest)
}

/// The correlation at the symbol time, and at the other times.
fn symbol(b: &Band, rate: f64) -> (f32, f32, f32) {
    let width = rate * 0.84;
    let mut v = b.bins(0.0, spec::fast_len((width / b.bin) as usize));
    flat(&mut v, 1024, true);
    // A weak part of the time counts as much as a strong one.
    let n = v.len();
    spec::ifft(&mut v);
    for c in v.chunks_mut(256) {
        let p = (c.iter().map(|v| v.norm_sqr()).sum::<f32>() / c.len() as f32).sqrt().max(1e-20);
        c.iter_mut().for_each(|v| *v /= p);
    }
    spec::fft(&mut v);
    // Groups of bins are sufficient for such short times.
    let p: Vec<f32> = v
        .chunks(256)
        .enumerate()
        .map(|(i, c)| {
            let w = (std::f64::consts::PI * (i * 256) as f64 / n as f64).sin().powi(2) as f32;
            c.iter().map(|v| v.norm_sqr()).sum::<f32>() * w
        })
        .collect();
    let all = p.iter().sum::<f32>().max(1e-20);
    let at = |t: f64| p.iter().enumerate().map(|(i, p)| cis(TAU * ((i * 256) as f64 * b.bin * t).fract()) * *p).sum::<C32>().norm() / all;
    let t = 1.0 / TONE;
    let gap = 1.6 / width;
    let here = [-0.7e-6, 0.0, 0.7e-6].map(|d| at(t + d)).into_iter().fold(0.0, f32::max);
    let mut rest: Vec<f32> = (48..180).map(|i| f64::from(i) * 0.5e-6).filter(|v| (v - t).abs() > gap).map(at).collect();
    let most = rest.iter().copied().fold(0.0, f32::max);
    (here, median(&mut rest), most)
}

/// Measure the noise in a source, and at one place in it (Hz).
pub fn measure(x: &[C32], rate: f64, at: f64) -> Option<Measure> {
    if rate < LEAST || (x.len() as f64) < 3.0 * rate {
        return None;
    }
    let b = Band::new(x, rate);
    let edge = 0.42 * rate - PART / 2.0;
    let count = ((2.0 * edge / PART) as usize + 1).min(14);
    let parts: Vec<_> = (0..count).map(|i| b.power(-edge + 2.0 * edge * i as f64 / (count - 1) as f64, PART)).collect();
    let len = parts.iter().map(|p| p.0.len()).min()?;
    let sum: Vec<f32> = (0..len).map(|i| parts.iter().map(|p| p.0[i]).sum::<f32>() / count as f32).collect();
    let n = count as f32;
    let together = (mean(&sum, &sum) * n - 1.0) / (n - 1.0);
    let (mains, (repeat, rest)) = [50.0, 60.0].map(|m| (m, plan(&sum, m))).into_iter().max_by(|a, b| a.1.0.total_cmp(&b.1.0))?;
    // A narrow part, so that a carrier near the box does not count.
    let (e, all, _) = b.power(at, PART / 2.0);
    let here = mean(&e, &sum) / mean(&sum, &sum).sqrt().max(1e-20);
    let level = median(&mut parts.iter().map(|p| p.2).collect::<Vec<_>>()).max(1e-20);
    let good = repeat > 0.35 && together > 0.1;
    let symbol = (good && rate >= FINE).then(|| symbol(&b, rate));
    Some(Measure { mains, repeat, rest, together, here, over: 10.0 * (all / level).log10(), symbol })
}

/// `places` are the centres that the box can have, the best first, Hz.
pub fn read(x: &[C32], rate: f64, places: &[f64]) -> Option<Found> {
    let show = std::env::var("DECSIG_PLC").is_ok();
    for at in places {
        let m = measure(x, rate, *at)?;
        if show {
            eprintln!("{at:.0} {m:.3?}");
        }
        // The mains alone give 20 and 10 ms, and a radar is at a different time in each part.
        if m.repeat < 0.5 || m.rest > 0.6 * m.repeat || m.together < 0.15 {
            return None;
        }
        // A signal that is over the noise needs its own name.
        if m.here < 0.35 || m.over > 5.0 {
            continue;
        }
        let proved = m.symbol.is_some_and(|(s, mid, most)| s > 0.012 && s > 3.0 * mid && s > 1.25 * most);
        let plan = 2000.0 / m.mains;
        let mut why = format!(
            "The power repeats each {plan:.1} ms, two {:.0} Hz mains cycles, in all parts of the band ({:.0} %)",
            m.mains,
            m.repeat * 100.0
        );
        if let Some((s, mid, _)) = m.symbol.filter(|_| proved) {
            why += &format!(", and the symbols repeat after 41 us ({:.0} times over the other times)", s / mid.max(1e-6));
        }
        return Some(Found {
            mode: "power-line",
            proved,
            quality: m.repeat.clamp(0.0, 1.0),
            why,
            offset_hz: *at - places[0],
            detail: format!("{plan:.1} ms plan, {:.0} Hz mains{}", m.mains, if proved { ", 24.4 kHz tones" } else { "" }),
            view: View::Constellation,
            ..Default::default()
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::Rng;

    /// OFDM in time slots that are the same in each plan, over noise.
    fn network(r: &mut Rng, rate: f64, seconds: f64, plan: f64, tone: f64) -> Vec<C32> {
        let slots: Vec<f32> = (0..50).map(|_| if r.unit() < 0.35 { 4.0 } else { 0.0 }).collect();
        let k = (rate / 2.0 / tone) as i32 + 1;
        // Eight values for each sample, so that the edges of the symbols are at the right times.
        let fine = rate * 8.0;
        let period = 1.0 / tone + 5.56e-6;
        let (mut last, mut a) = (-1i64, vec![]);
        let wide: Vec<C32> = (0..(seconds * fine) as usize)
            .map(|i| {
                let t = i as f64 / fine;
                let m = (t / period) as i64;
                if m != last {
                    last = m;
                    a = (-k..=k).map(|_| r.gauss()).collect();
                }
                let on = slots[((t / plan).fract() * 50.0) as usize];
                let s = t - m as f64 * period;
                let v: C32 = (-k..=k).zip(&a).map(|(k, a)| cis(TAU * (f64::from(k) * tone * s).fract()) * *a).sum();
                v * on
            })
            .collect();
        decsig_dsp::resample(&wide, fine, rate, rate * 0.45, rate * 0.1).iter().map(|v| *v * 0.5 + r.gauss()).collect()
    }

    #[test]
    fn a_network_has_both_proofs() {
        let mut r = Rng::new(8);
        for plan in [0.04, 1.0 / 30.0] {
            let x = network(&mut r, 192_000.0, 4.0, plan, TONE);
            let f = read(&x, 192_000.0, &[3000.0]).unwrap();
            assert!(f.proved && f.mode == "power-line", "{}", f.why);
            assert!(f.detail.starts_with(&format!("{:.1} ms", plan * 1000.0)), "{}", f.detail);
            // The narrow source cannot show the symbols.
            let x = network(&mut r, 48_000.0, 4.0, plan, TONE);
            assert!(!read(&x, 48_000.0, &[3000.0]).unwrap().proved);
        }
    }

    #[test]
    fn other_noise_has_no_name() {
        let mut r = Rng::new(9);
        // Different tones: the time plan alone is not a proof.
        let x = network(&mut r, 96_000.0, 4.0, 0.04, 17_000.0);
        assert!(read(&x, 96_000.0, &[0.0]).is_none_or(|f| !f.proved));
        // Noise that changes with each half mains cycle.
        let hum: Vec<C32> = (0..4 * 96_000).map(|i| r.gauss() * (1.0 + 0.9 * (TAU * 100.0 * f64::from(i) / 96e3).sin()) as f32).collect();
        assert!(read(&hum, 96_000.0, &[0.0]).is_none());
        let still: Vec<C32> = (0..4 * 96_000).map(|_| r.gauss()).collect();
        assert!(read(&still, 96_000.0, &[0.0]).is_none());
        // A radar with 25 sweeps a second over the full source.
        let radar: Vec<C32> = (0..4 * 96_000)
            .map(|i| {
                let t = (f64::from(i) / 96e3) % 0.04;
                cis(TAU * (-40e3 * t + 1e6 * t * t)) * 2.0 + r.gauss()
            })
            .collect();
        assert!(read(&radar, 96_000.0, &[0.0]).is_none());
    }

    #[test]
    fn a_signal_over_the_noise_does_not_get_this_name() {
        let mut r = Rng::new(10);
        let mut x = network(&mut r, 96_000.0, 4.0, 0.04, TONE);
        let s: Vec<C32> = (0..x.len() / 48 + 2).map(|_| r.gauss()).collect();
        x.iter_mut().enumerate().for_each(|(i, v)| *v += s[i / 48] * 6.0 * cis(TAU * (10_000.0 * i as f64 / 96e3).fract()));
        assert!(read(&x, 96_000.0, &[10_000.0]).is_none());
        // The next free place gets it.
        let f = read(&x, 96_000.0, &[10_000.0, 22_000.0]).unwrap();
        assert!((f.offset_hz - 12_000.0).abs() < 1.0);
    }
}
