// made by CasualArclamp
//! Two-tone demodulation that RTTY, SITOR-B and DSC share, and the eye picture.

use crate::Point;
use decsig_dsp::{C32, C64, FS, mix, spec::psd};

/// Sums over a window that slides along a signal.
pub struct Slide(Vec<C64>);

impl Slide {
    pub fn new(x: &[C32], hz: f64) -> Self {
        let mut s = C64::new(0.0, 0.0);
        let mut v = Vec::with_capacity(x.len() + 1);
        v.push(s);
        for y in mix(x, -hz, FS) {
            s += C64::new(y.re.into(), y.im.into());
            v.push(s);
        }
        Self(v)
    }
    /// |sum| over `w` samples round `n`.
    pub fn at(&self, n: usize, w: usize) -> f32 {
        let top = self.0.len() - 1;
        (self.0[(n + w / 2).min(top)] - self.0[n.saturating_sub(w - w / 2).min(top)]).norm() as f32
    }
}

/// The centre of a tone pair `shift` Hz apart, and how much both tones stand out.
pub fn find_pair(x: &[C32], shift: f64, baud: f64, range: f64) -> Option<(f64, f32)> {
    if x.len() < 6000 {
        return None;
    }
    const N: usize = 2400;
    let hz = FS / N as f64;
    let p = psd(x, N);
    let half = (baud * 0.4 / hz).round().max(1.0) as i64;
    let sum = |f: f64| -> f32 {
        let c = (f / hz).round() as i64 + (N / 2) as i64;
        (c - half..=c + half).map(|i| p.get(i as usize).copied().unwrap_or(0.0)).sum()
    };
    let best = (-(range / hz) as i64..=(range / hz) as i64)
        .map(|k| {
            let f = k as f64 * hz;
            let (a, b) = (sum(f - shift / 2.0), sum(f + shift / 2.0));
            // The gap between the tones must be lower than the tones.
            let gap = if shift > 2.2 * baud { sum(f) } else { 0.0 };
            (f, (a * b).sqrt() - gap)
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    let mut s: Vec<f32> = p.clone();
    let floor = decsig_dsp::median(&mut s) * (2 * half + 1) as f32;
    (best.1 > floor * 1.5).then_some((best.0, best.1 / floor.max(1e-20)))
}

/// Tone level for each sample: +1 = the upper tone, -1 = the lower tone.
pub fn level(x: &[C32], centre: f64, shift: f64, baud: f64) -> Vec<f32> {
    let w = (FS / baud).round() as usize;
    let (hi, lo) = (Slide::new(x, centre + shift / 2.0), Slide::new(x, centre - shift / 2.0));
    (0..x.len())
        .map(|n| {
            let (a, b) = (hi.at(n, w), lo.at(n, w));
            (a - b) / (a + b).max(1e-9)
        })
        .collect()
}

/// The start of a symbol clock: the time of the first symbol centre.
pub fn clock(d: &[f32], baud: f64) -> f64 {
    let sps = FS / baud;
    let steps = 24;
    let score = |p: f64| -> f32 {
        let n = ((d.len() as f64 - p) / sps) as usize;
        (0..n).map(|k| d[(p + k as f64 * sps) as usize].abs()).sum::<f32>() / n.max(1) as f32
    };
    (0..steps).map(|i| i as f64 * sps / steps as f64).max_by(|a, b| score(*a).total_cmp(&score(*b))).unwrap_or(0.0)
}

pub fn sample(d: &[f32], first: f64, baud: f64) -> Vec<f32> {
    let sps = FS / baud;
    (0..).map(|k| (first + k as f64 * sps) as usize).take_while(|&n| n < d.len()).map(|n| d[n]).collect()
}

/// Points of the eye picture from a tone level.
pub fn eye(d: &[f32], first: f64, baud: f64) -> Vec<Point> {
    let sps = FS / baud;
    let step = (sps / 16.0).max(1.0);
    (0..)
        .map(|i| i as f64 * step)
        .take_while(|&n| n as usize + 1 < d.len())
        .map(|n| (n, d[n as usize] + (d[n as usize + 1] - d[n as usize]) * n.fract() as f32))
        .map(|(n, v)| Point { t: n / FS, v: C32::new(v, ((n - first) / sps + 0.5).rem_euclid(2.0) as f32) })
        .collect()
}

/// Tone level of a many-tone signal from its phase steps, scaled by `span` Hz.
pub fn tone_level(x: &[C32], centre: f64, span: f64, baud: f64) -> Vec<f32> {
    let w = ((FS / baud * 0.6) as usize).max(4);
    let y = mix(x, -centre, FS);
    let mut acc = vec![C64::new(0.0, 0.0); y.len() + 1];
    for n in 0..y.len() {
        let d = if n > 0 { y[n] * y[n - 1].conj() } else { C32::ZERO };
        acc[n + 1] = acc[n] + C64::new(d.re.into(), d.im.into());
    }
    (0..y.len())
        .map(|n| {
            let s = acc[(n + w / 2).min(y.len())] - acc[n.saturating_sub(w / 2)];
            (s.arg() / std::f64::consts::TAU * FS / (span / 2.0)).clamp(-1.3, 1.3) as f32
        })
        .collect()
}
