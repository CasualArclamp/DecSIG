// made by CasualArclamp
//! Signal tools that all DecSIG crates share.

pub mod chan;
pub mod file;
pub mod spec;
pub mod wide;

pub use num_complex::{Complex32 as C32, Complex64 as C64};
use std::f64::consts::{PI, TAU};

/// Sample rate of a channel (complex baseband), Hz.
pub const FS: f64 = 12_000.0;
/// Each SNR figure in DecSIG has its noise measured in this bandwidth, Hz.
pub const SNR_BW_HZ: f64 = 3000.0;

/// xorshift64* with a splitmix64 start. Copied from QSB (same author).
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        Self((z ^ (z >> 31)) | 1)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// Uniform in (0, 1).
    pub fn unit(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
    pub fn below(&mut self, n: usize) -> usize {
        ((self.unit() * n as f64) as usize).min(n - 1)
    }
    pub fn bit(&mut self) -> u8 {
        (self.next_u64() >> 40) as u8 & 1
    }
    /// Complex Gaussian with E|z|^2 = 1.
    pub fn gauss(&mut self) -> C32 {
        let r = (-self.unit().ln()).sqrt();
        let a = TAU * self.unit();
        C32::new((r * a.cos()) as f32, (r * a.sin()) as f32)
    }
}

pub fn power(x: &[C32]) -> f32 {
    if x.is_empty() { 0.0 } else { (x.iter().map(|v| f64::from(v.norm_sqr())).sum::<f64>() / x.len() as f64) as f32 }
}

pub fn cis(a: f64) -> C32 {
    C32::new(a.cos() as f32, a.sin() as f32)
}

/// Move a signal by `hz`.
pub fn mix(x: &[C32], hz: f64, rate: f64) -> Vec<C32> {
    let step = C64::from_polar(1.0, TAU * hz / rate);
    let mut p = C64::new(1.0, 0.0);
    x.iter()
        .enumerate()
        .map(|(n, v)| {
            if n % 1024 == 0 {
                p = C64::from_polar(1.0, (TAU * hz / rate * n as f64) % TAU);
            }
            let y = *v * C32::new(p.re as f32, p.im as f32);
            p *= step;
            y
        })
        .collect()
}

fn window(u: f64) -> f64 {
    // Blackman-Harris over -1..1.
    if u.abs() >= 1.0 {
        return 0.0;
    }
    let a = PI * (u + 1.0);
    0.35875 - 0.48829 * a.cos() + 0.14128 * (2.0 * a).cos() - 0.01168 * (3.0 * a).cos()
}

const PHASES: usize = 256;

/// The values of a filter with the end at `fc` (cycles a sample), `late` samples late.
fn taps_at(row: &mut [f32], fc: f64, late: f64) {
    let half = (row.len() / 2) as f64;
    let mut sum = 0.0;
    for (i, c) in row.iter_mut().enumerate() {
        let t = i as f64 - (half - 1.0) - late;
        let s = if t.abs() < 1e-9 { 2.0 * fc } else { (TAU * fc * t).sin() / (PI * t) };
        let v = s * window(t / half);
        *c = v as f32;
        sum += v;
    }
    row.iter_mut().for_each(|c| *c /= sum as f32);
}

/// The sum of the products of two complex series.
pub fn dot_c(x: &[C32], w: &[C32]) -> C32 {
    let (mut re, mut im) = ([0f32; 8], [0f32; 8]);
    let (a, b) = (x.chunks_exact(8), w.chunks_exact(8));
    let rest: C32 = a.remainder().iter().zip(b.remainder()).map(|(x, w)| x * w).sum();
    for (x, w) in a.zip(b) {
        for k in 0..8 {
            re[k] += x[k].re * w[k].re - x[k].im * w[k].im;
            im[k] += x[k].re * w[k].im + x[k].im * w[k].re;
        }
    }
    rest + C32::new(re.iter().sum(), im.iter().sum())
}

/// The sum of the products, in eight parts so that the processor does them together.
fn dot(x: &[C32], h: &[f32]) -> C32 {
    let (mut re, mut im) = ([0f32; 8], [0f32; 8]);
    let (a, b) = (x.chunks_exact(8), h.chunks_exact(8));
    let rest: C32 = a.remainder().iter().zip(b.remainder()).map(|(x, h)| x * h).sum();
    for (x, h) in a.zip(b) {
        for k in 0..8 {
            re[k] += x[k].re * h[k];
            im[k] += x[k].im * h[k];
        }
    }
    rest + C32::new(re.iter().sum(), im.iter().sum())
}

/// Change the sample rate and keep only the band of ±`cut` Hz. The filter falls
/// from `cut` to `cut + trans`.
pub struct Resampler {
    step: f64,
    half: usize,
    table: Vec<f32>,
    buf: Vec<C32>,
    /// Position of the next output, in samples of `buf`.
    pos: f64,
}

impl Resampler {
    pub fn new(from: f64, to: f64, cut: f64, trans: f64) -> Self {
        let fc = (cut + trans / 2.0) / from;
        let half = ((2.0 * from / trans).ceil() as usize).max(4);
        let taps = 2 * half;
        let mut table = vec![0f32; (PHASES + 1) * taps];
        // A step of one whole number needs only the first row.
        let whole = (from / to).fract() == 0.0;
        for p in 0..if whole { 1 } else { PHASES + 1 } {
            taps_at(&mut table[p * taps..(p + 1) * taps], fc, p as f64 / PHASES as f64);
        }
        // Half a filter of silence first: output sample 0 is at input sample 0.
        Self { step: from / to, half, table, buf: vec![C32::ZERO; half - 1], pos: (half - 1) as f64 }
    }

    pub fn push(&mut self, x: &[C32], out: &mut Vec<C32>) {
        self.buf.extend_from_slice(x);
        let taps = 2 * self.half;
        loop {
            let i = self.pos as usize;
            if i + self.half >= self.buf.len() {
                break;
            }
            let p = ((self.pos - i as f64) * PHASES as f64).round() as usize;
            let row = &self.table[p * taps..(p + 1) * taps];
            let seg = &self.buf[i + 1 - self.half..=i + self.half];
            out.push(dot(seg, row));
            self.pos += self.step;
        }
        let drop = (self.pos as usize).saturating_sub(self.half - 1).min(self.buf.len());
        self.buf.drain(..drop);
        self.pos -= drop as f64;
    }
}

pub fn resample(x: &[C32], from: f64, to: f64, cut: f64, trans: f64) -> Vec<C32> {
    let mut r = Resampler::new(from, to, cut, trans);
    let mut out = Vec::with_capacity((x.len() as f64 * to / from) as usize + 8);
    r.push(x, &mut out);
    r.push(&vec![C32::ZERO; r.half + 1], &mut out);
    out.truncate((x.len() as f64 * to / from).ceil() as usize);
    out
}

/// Keep ±`cut` Hz of a signal at [`FS`]; no delay.
pub fn lowpass(x: &[C32], cut: f64, trans: f64) -> Vec<C32> {
    if cut + trans >= FS / 2.0 {
        return x.to_vec();
    }
    let half = ((2.0 * FS / trans).ceil() as usize).max(4);
    let mut h = vec![0f32; 2 * half];
    taps_at(&mut h, (cut + trans / 2.0) / FS, 0.0);
    // The product of the spectra is much quicker than the sum of the products.
    let n = (h.len() * 4).next_power_of_two().max(1024);
    let hop = n - h.len();
    let gain = 1.0 / n as f32;
    let mut f: Vec<C32> = h.iter().map(|v| C32::new(v * gain, 0.0)).collect();
    f.resize(n, C32::ZERO);
    spec::fft(&mut f);
    let mut out = vec![C32::ZERO; x.len() + n];
    let mut s = vec![C32::ZERO; n];
    for (k, part) in x.chunks(hop).enumerate() {
        s[..part.len()].copy_from_slice(part);
        s[part.len()..].fill(C32::ZERO);
        spec::fft(&mut s);
        s.iter_mut().zip(&f).for_each(|(s, f)| *s *= f);
        spec::ifft_raw(&mut s);
        out[k * hop..].iter_mut().zip(&s).for_each(|(o, s)| *o += s);
    }
    // The largest value of the filter is at `half` - 1.
    out.drain(..half - 1);
    out.truncate(x.len());
    out
}

/// A signal at `centre` Hz of a wider recording, `width` Hz wide, moved to 0 Hz at [`FS`].
pub fn channel(x: &[C32], rate: f64, centre: f64, width: f64) -> Vec<C32> {
    let cut = (width / 2.0).min(5400.0).min(rate * 0.45);
    let trans = (cut * 0.4).clamp(60.0, 600.0).min(5990.0 - cut);
    resample(&mix(x, -centre, rate), rate, FS, cut, trans)
}

/// Root-raised-cosine pulse, `span` symbols each side, unit energy.
pub fn rrc(sps: f64, alpha: f64, span: usize) -> Vec<f32> {
    let half = (span as f64 * sps).ceil() as i64;
    let mut h: Vec<f64> = (-half..=half)
        .map(|n| {
            let t = n as f64 / sps;
            if t.abs() < 1e-9 {
                1.0 - alpha + 4.0 * alpha / PI
            } else if (4.0 * alpha * t).abs() > 1.0 - 1e-6 && (4.0 * alpha * t).abs() < 1.0 + 1e-6 {
                let a = PI / (4.0 * alpha);
                alpha / 2f64.sqrt() * ((1.0 + 2.0 / PI) * a.sin() + (1.0 - 2.0 / PI) * a.cos())
            } else {
                ((PI * t * (1.0 - alpha)).sin() + 4.0 * alpha * t * (PI * t * (1.0 + alpha)).cos())
                    / (PI * t * (1.0 - (4.0 * alpha * t).powi(2)))
            }
        })
        .collect();
    let e = h.iter().map(|v| v * v).sum::<f64>().sqrt();
    h.iter_mut().for_each(|v| *v /= e);
    h.into_iter().map(|v| v as f32).collect()
}

/// Symbols to a signal at [`FS`] with root-raised-cosine pulses. Symbol k is at `k * FS / baud`.
pub fn shape(sym: &[C32], baud: f64, alpha: f64) -> Vec<C32> {
    let sps = FS / baud;
    const OS: usize = 32;
    const SPAN: usize = 8;
    let h = rrc(sps * OS as f64, alpha, SPAN);
    let mid = (h.len() / 2) as f64;
    let n = (sym.len() as f64 * sps).ceil() as usize;
    let g = (OS as f32).sqrt() * sps.sqrt() as f32;
    (0..n)
        .map(|i| {
            let k0 = (i as f64 / sps) as i64;
            let mut y = C32::ZERO;
            for k in (k0 - SPAN as i64 + 1).max(0)..(k0 + SPAN as i64 + 1).min(sym.len() as i64) {
                let at = mid + (i as f64 - k as f64 * sps) * OS as f64;
                if at >= 0.0 && (at as usize) < h.len() {
                    y += sym[k as usize] * h[at as usize];
                }
            }
            y * g
        })
        .collect()
}

/// Continuous-phase frequency modulation: one tone (Hz) for each symbol.
pub fn fsk(tones: &[f64], baud: f64) -> Vec<C32> {
    let n = (tones.len() as f64 * FS / baud) as usize;
    let mut a = 0f64;
    (0..n)
        .map(|i| {
            a = (a + TAU * tones[((i as f64 * baud / FS) as usize).min(tones.len() - 1)] / FS) % TAU;
            cis(a)
        })
        .collect()
}

pub fn median(v: &mut [f32]) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let m = v.len() / 2;
    *v.select_nth_unstable_by(m, |a, b| a.total_cmp(b)).1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_quick_filter_is_equal_to_the_slow_one() {
        let mut r = Rng::new(5);
        for (n, cut, trans) in [(30_000, 800.0, 60.0), (5000, 2500.0, 400.0), (300, 200.0, 60.0), (0, 200.0, 60.0)] {
            let x: Vec<C32> = (0..n).map(|_| r.gauss()).collect();
            let (a, b) = (lowpass(&x, cut, trans), resample(&x, FS, FS, cut, trans));
            assert_eq!(a.len(), b.len());
            let worst = a.iter().zip(&b).map(|(a, b)| (a - b).norm()).fold(0.0, f32::max);
            assert!(worst < 2e-5, "{n} {cut} {trans}: {worst}");
        }
    }

    #[test]
    fn resampler_keeps_a_tone_and_its_time() {
        let x: Vec<C32> = (0..48_000).map(|n| cis(TAU * 700.0 * n as f64 / 48_000.0)).collect();
        let y = resample(&x, 48_000.0, FS, 2000.0, 400.0);
        assert_eq!(y.len(), 12_000);
        for (n, v) in y.iter().enumerate().take(10_000).skip(2000) {
            assert!((v - cis(TAU * 700.0 * n as f64 / FS)).norm() < 0.01, "{n}");
        }
        let y = resample(&x, 48_000.0, FS, 300.0, 100.0);
        assert!(power(&y[2000..10_000]) < 1e-6);
    }

    #[test]
    fn channel_moves_a_signal_to_zero() {
        let x: Vec<C32> = (0..96_000).map(|n| cis(TAU * 20_000.0 * n as f64 / 96_000.0)).collect();
        let y = channel(&x, 96_000.0, 20_000.0, 500.0);
        assert!((y[6000] - y[7000]).norm() < 0.02);
    }

    #[test]
    fn shaped_symbols_have_unit_power() {
        let mut r = Rng::new(1);
        let s: Vec<C32> = (0..4000).map(|_| cis(TAU * r.below(8) as f64 / 8.0)).collect();
        for baud in [2400.0, 1800.0] {
            let p = power(&shape(&s, baud, 0.2));
            assert!((p - 1.0).abs() < 0.1, "{baud} {p}");
        }
    }
}
