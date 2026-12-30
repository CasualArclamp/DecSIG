// made by CasualArclamp
//! Fourier tools: spectra, autocorrelation, the analytic signal.

use crate::{C32, median};
use rustfft::FftPlanner;
use std::f32::consts::TAU;
use std::sync::{LazyLock, Mutex};

/// One set of plans for all threads: a plan is slow to make.
static PLAN: LazyLock<Mutex<FftPlanner<f32>>> = LazyLock::new(|| Mutex::new(FftPlanner::new()));

pub fn fft(x: &mut [C32]) {
    let plan = PLAN.lock().unwrap().plan_fft_forward(x.len());
    plan.process(x);
}

/// Inverse, without the 1/N.
pub fn ifft_raw(x: &mut [C32]) {
    let plan = PLAN.lock().unwrap().plan_fft_inverse(x.len());
    plan.process(x);
}

/// Inverse, with the 1/N.
pub fn ifft(x: &mut [C32]) {
    ifft_raw(x);
    let g = 1.0 / x.len() as f32;
    x.iter_mut().for_each(|v| *v *= g);
}

/// Real sound to a complex signal with positive frequencies only.
pub fn analytic(x: &[f32]) -> Vec<C32> {
    let n = fast_len(x.len());
    let mut s: Vec<C32> = x.iter().map(|&v| C32::new(v, 0.0)).collect();
    s.resize(n, C32::ZERO);
    fft(&mut s);
    s[1..n / 2].iter_mut().for_each(|v| *v *= 2.0);
    s[n / 2 + 1..].fill(C32::ZERO);
    ifft(&mut s);
    s.truncate(x.len());
    s
}

/// The next length that has only the factors 2, 3 and 5.
pub fn fast_len(n: usize) -> usize {
    (n.max(2)..)
        .find(|&m| {
            let mut k = m;
            for f in [2, 3, 5] {
                while k % f == 0 {
                    k /= f;
                }
            }
            k == 1 && m % 2 == 0
        })
        .unwrap()
}

/// Mean power spectrum (Hann, half overlap), bin 0 = -rate/2.
pub fn psd(x: &[C32], n: usize) -> Vec<f32> {
    let w: Vec<f32> = (0..n).map(|i| 0.5 - 0.5 * (TAU * i as f32 / n as f32).cos()).collect();
    let g = 1.0 / w.iter().map(|v| v * v).sum::<f32>();
    let mut acc = vec![0f32; n];
    let mut buf = vec![C32::ZERO; n];
    let mut count = 0;
    let mut at = 0;
    loop {
        let seg = &x[at.min(x.len())..(at + n).min(x.len())];
        if seg.len() < n && count > 0 {
            break;
        }
        buf.fill(C32::ZERO);
        buf.iter_mut().zip(seg.iter().zip(&w)).for_each(|(b, (s, w))| *b = s * w);
        fft(&mut buf);
        for (i, v) in buf.iter().enumerate() {
            acc[(i + n / 2) % n] += v.norm_sqr() * g;
        }
        count += 1;
        at += n / 2;
    }
    acc.iter_mut().for_each(|v| *v /= count as f32);
    acc
}

/// |autocorrelation| for lags 0..`max`, 1 at lag 0.
pub fn acf(x: &[C32], max: usize) -> Vec<f32> {
    let n = fast_len(x.len() + max);
    let mut s = x.to_vec();
    s.resize(n, C32::ZERO);
    fft(&mut s);
    s.iter_mut().for_each(|v| *v = C32::new(v.norm_sqr(), 0.0));
    ifft(&mut s);
    let r0 = s[0].re.max(1e-20);
    (0..max.min(x.len())).map(|k| s[k].norm() / r0 * x.len() as f32 / (x.len() - k) as f32).collect()
}

/// Spectrum magnitude of a real series from 0 to rate/2, each bin over the median
/// round it. Returns the values and the Hz of one bin.
pub fn lines(v: &[f32], rate: f64) -> (Vec<f32>, f64) {
    let n = fast_len(v.len());
    let mean = v.iter().sum::<f32>() / v.len().max(1) as f32;
    let len = v.len() as f32;
    let mut s: Vec<C32> =
        v.iter().enumerate().map(|(i, x)| C32::new((x - mean) * (0.5 - 0.5 * (TAU * i as f32 / len).cos()), 0.0)).collect();
    s.resize(n, C32::ZERO);
    fft(&mut s);
    let mag: Vec<f32> = s[..n / 2].iter().map(|v| v.norm()).collect();
    (flatten(&mag, 200), rate / n as f64)
}

/// Each value over the median of the values round it.
pub fn flatten(mag: &[f32], half: usize) -> Vec<f32> {
    let step = (half / 4).max(1);
    let mids: Vec<f32> = (0..mag.len())
        .step_by(step)
        .map(|c| median(&mut mag[c.saturating_sub(half)..(c + half).min(mag.len())].to_vec()).max(1e-20))
        .collect();
    mag.iter().enumerate().map(|(i, m)| m / mids[i / step]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FS, Rng, cis, power};
    use std::f64::consts::TAU;

    #[test]
    fn psd_puts_a_tone_in_the_right_bin() {
        let x: Vec<C32> = (0..9000).map(|n| cis(TAU * -1500.0 * n as f64 / FS)).collect();
        let p = psd(&x, 1200);
        let k = (0..1200).max_by(|&a, &b| p[a].total_cmp(&p[b])).unwrap();
        assert_eq!(k, 600 - 150);
    }

    #[test]
    fn acf_finds_a_period() {
        let mut r = Rng::new(3);
        let one: Vec<C32> = (0..640).map(|_| r.gauss()).collect();
        let x: Vec<C32> = (0..6400).map(|n| if n % 1280 < 640 { one[n % 640] } else { r.gauss() }).collect();
        let a = acf(&x, 2000);
        assert!(a[1280] > 0.35 && a[1000] < 0.1, "{} {}", a[1280], a[1000]);
    }

    #[test]
    fn analytic_signal_has_no_negative_side() {
        let v: Vec<f32> = (0..12_000).map(|n| (TAU * 1000.0 * n as f64 / FS).cos() as f32).collect();
        let x = analytic(&v);
        assert!((power(&x[1000..11_000]) - 1.0).abs() < 0.01);
        assert!((x[6000] - cis(0.0)).norm() < 0.02);
    }
}
