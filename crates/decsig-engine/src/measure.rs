// made by CasualArclamp
//! What can be seen of a signal with no knowledge of its mode.

use decsig_dsp::{C32, FS, median, spec};

/// The longest lag of the autocorrelation view, ms.
pub const ACF_MS: f64 = 600.0;
/// The end of the baud view, Hz.
pub const BAUD_MAX: f64 = 3000.0;

#[derive(Clone, Debug, Default)]
pub struct Measured {
    /// The centre against the centre of the channel, Hz.
    pub centre_hz: f64,
    pub width_hz: f64,
    pub snr_db: f32,
    /// Power spectrum of the channel, bin 0 = -6 kHz.
    pub psd: Vec<f32>,
    /// |autocorrelation|, one value for each sample at 12 kHz.
    pub acf: Vec<f32>,
    /// Baud lines over the level round them, and the Hz of one value.
    pub lines: Vec<f32>,
    pub line_hz: f64,
    /// Share of the time at each frequency, -1500 to 1500 Hz.
    pub tones: Vec<f32>,
}

/// The strongest band of a spectrum: (first bin, last bin, floor).
pub fn band(p: &[f32], bin_hz: f64) -> Option<(usize, usize, f32)> {
    pick(p, bin_hz, None)
}

/// The strongest band that is 3 dB over the noise and has a part in `near` (bins).
pub fn band_near(p: &[f32], bin_hz: f64, near: (usize, usize)) -> Option<(usize, usize, f32)> {
    pick(p, bin_hz, Some(near))
}

fn pick(p: &[f32], bin_hz: f64, near: Option<(usize, usize)>) -> Option<(usize, usize, f32)> {
    let w = ((30.0 / bin_hz) as usize).max(1);
    let s: Vec<f32> = (0..p.len())
        .map(|i| {
            let r = &p[i.saturating_sub(w)..(i + w + 1).min(p.len())];
            r.iter().sum::<f32>() / r.len() as f32
        })
        .collect();
    let top = s.iter().copied().fold(0.0, f32::max);
    if top <= 0.0 {
        return None;
    }
    // Leave out the part that a filter made silent.
    let mut live: Vec<f32> = s.iter().copied().filter(|v| *v > top * 1e-5).collect();
    let k = live.len() / 5;
    let floor = *live.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1;
    // The noise is not flat: ask for 3 dB, or for less when nothing stands out.
    let limit = if near.is_some() { floor * 2.2 } else { (floor * 2.2).min(top * 0.5) };
    let gap = (150.0 / bin_hz) as usize;
    type Band = Option<(f32, usize, usize)>;
    let (mut best, mut now): (Band, Band) = (None, None);
    for (i, v) in s.iter().enumerate() {
        if *v > limit {
            now = Some(match now {
                Some((e, a, b)) if i - b <= gap => (e + v - floor.min(*v), a, i),
                _ => (v - floor.min(*v), i, i),
            });
            let (e, a, b) = now.unwrap();
            if near.is_none_or(|(n0, n1)| a <= n1 && b >= n0) && best.is_none_or(|b| e > b.0) {
                best = now;
            }
        }
    }
    best.map(|(_, a, b)| ((a + w / 2).min(b), b.saturating_sub(w / 2).max(a), floor))
}

pub fn measure(x: &[C32]) -> Measured {
    const N: usize = 1200;
    let hz = FS / N as f64;
    let psd = spec::psd(x, N);
    let mut m = Measured { psd: psd.clone(), ..Default::default() };
    if let Some((a, b, floor)) = band(&psd, hz) {
        m.centre_hz = ((a + b) as f64 / 2.0 - (N / 2) as f64) * hz;
        m.width_hz = (b - a + 1) as f64 * hz;
        let all: f32 = psd[a..=b].iter().sum();
        let noise = floor * (b - a + 1) as f32;
        m.snr_db = 10.0 * ((all - noise).max(1e-9) / (floor * (decsig_dsp::SNR_BW_HZ / hz) as f32)).log10();
    }
    let cut = (m.width_hz * 0.6 + 60.0).min(5000.0);
    let y = decsig_dsp::lowpass(&decsig_dsp::mix(x, -m.centre_hz, FS), cut, (cut * 0.3).max(60.0));
    m.acf = spec::acf(&y, (ACF_MS / 1000.0 * FS) as usize);
    // Symbol steps show in the power, and in the change of the frequency.
    let power: Vec<f32> = y.iter().map(|v| v.norm_sqr()).collect();
    let mut last = C32::ONE;
    let step: Vec<f32> = y
        .windows(2)
        .map(|w| {
            let d = w[1] * w[0].conj();
            let e = (d - last).norm() / (d.norm() + last.norm()).max(1e-12);
            last = d;
            e
        })
        .collect();
    let (a, hz) = spec::lines(&power[1..], FS);
    let (b, _) = spec::lines(&step, FS);
    let keep = ((BAUD_MAX / hz) as usize).min(a.len());
    m.lines = a[..keep].iter().zip(&b[..keep]).map(|(a, b)| a.max(*b)).collect();
    m.line_hz = hz;
    let mut t = vec![0f32; 300];
    let z = decsig_dsp::lowpass(x, 1500.0, 300.0);
    for w in z.windows(9).step_by(3) {
        let s: C32 = w.windows(2).map(|v| v[1] * v[0].conj()).sum();
        let f = f64::from(s.arg()) / std::f64::consts::TAU * FS;
        let i = (f + 1500.0) / 10.0;
        if (0.0..300.0).contains(&i) {
            t[i as usize] += s.norm();
        }
    }
    let sum = t.iter().sum::<f32>().max(1e-12);
    t.iter_mut().for_each(|v| *v /= sum);
    m.tones = t;
    m
}

impl Measured {
    /// The middle of the strong part of the band, Hz. Noise on one side of a strong signal makes
    /// the band too wide, and its centre is then not the centre of the signal.
    pub fn cores(&self) -> Vec<f64> {
        let n = self.psd.len();
        if n == 0 || self.width_hz < 1000.0 {
            return vec![];
        }
        let hz = FS / n as f64;
        let bin = |f: f64| ((f / hz + (n / 2) as f64).max(0.0) as usize).min(n - 1);
        let (a, b) = (bin(self.centre_hz - self.width_hz / 2.0), bin(self.centre_hz + self.width_hz / 2.0));
        let r = (60.0 / hz) as usize;
        let level = |i: usize| {
            let v = &self.psd[i.saturating_sub(r)..(i + r + 1).min(n)];
            v.iter().sum::<f32>() / v.len() as f32
        };
        let v: Vec<f32> = (a..=b).map(level).collect();
        let top = v.iter().copied().fold(0.0, f32::max);
        [0.1, 0.4]
            .iter()
            .filter_map(|part| {
                let on = |x: &f32| *x > top * part;
                let (c, d) = (v.iter().position(on)?, v.iter().rposition(on)?);
                Some(((2 * a + c + d) as f64 / 2.0 - (n / 2) as f64) * hz)
            })
            .collect()
    }

    /// A modem that repeats its frame at `rate`: one symbol rate stands out of the multiples of
    /// `rate`. A sweep has all multiples, or each third or sixth one when a radar sends
    /// three beams.
    pub fn is_data_frame(&self, rate: f64) -> bool {
        [2400.0, 1800.0, 1200.0].iter().any(|b| {
            let k = (b / rate).round();
            let near = (-12..=12).filter(|d| *d != 0).map(|d| self.line_at((k + f64::from(d)) * rate)).fold(0.0, f32::max);
            let line = self.line_at(*b);
            (k * rate / b - 1.0).abs() < 3e-4 && line > 7.0 && line > 1.4 * near
        })
    }

    /// The strength of a baud line over the level round it; more than about 6 is a line.
    pub fn line_at(&self, baud: f64) -> f32 {
        let c = baud / self.line_hz.max(1e-9);
        let r = (c * 4e-4).max(1.5);
        let a = (c - r).max(0.0) as usize;
        self.lines
            .get(a..=((c + r) as usize).min(self.lines.len().saturating_sub(1)))
            .map_or(0.0, |v| v.iter().copied().fold(0.0, f32::max))
    }

    /// The height of the autocorrelation at a lag, and the level round it.
    pub fn peak_at(&self, ms: f64) -> (f32, f32) {
        let c = (ms / 1000.0 * FS).round() as usize;
        let Some(v) = self.acf.get(c.saturating_sub(4)..(c + 5).min(self.acf.len())).filter(|v| !v.is_empty()) else { return (0.0, 1.0) };
        let mut near = self.acf[c.saturating_sub(300)..(c + 300).min(self.acf.len())].to_vec();
        (v.iter().copied().fold(0.0, f32::max), median(&mut near))
    }

    /// The strongest baud line above 20 Hz.
    pub fn best_line(&self) -> Option<(f64, f32)> {
        let from = (20.0 / self.line_hz) as usize;
        let k = (from..self.lines.len()).max_by(|&a, &b| self.lines[a].total_cmp(&self.lines[b]))?;
        (self.lines[k] > 8.0).then_some((k as f64 * self.line_hz, self.lines[k]))
    }

    /// The first strong autocorrelation peak after 20 ms.
    pub fn best_peak(&self) -> Option<(f64, f32)> {
        let from = (0.020 * FS) as usize;
        let v = self.acf.get(from..)?;
        let mut s = v.to_vec();
        let mid = median(&mut s);
        let top = v.iter().copied().fold(0.0, f32::max);
        let k = v.iter().position(|x| *x > top * 0.85)?;
        let k = (k..(k + 12).min(v.len())).max_by(|&a, &b| v[a].total_cmp(&v[b]))?;
        (top > 0.12 && top > 4.0 * mid).then_some(((from + k) as f64 / FS * 1000.0, v[k]))
    }
}
