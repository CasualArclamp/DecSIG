// made by CasualArclamp
//! One channel and a band spectrum from a wide receiver, with one FFT for both.
//!
//! The channel uses overlap-save: a forward FFT of `n` samples, the bins near the channel
//! times a filter, and a small inverse FFT. A second channel only needs one more small FFT.
//! The bin width is near 250 Hz, thus the filter is 1 ms long at each sample rate.

use crate::C32;
use rustfft::{Fft, FftPlanner};
use std::f64::consts::{PI, TAU};
use std::sync::Arc;

/// The width of one FFT bin, Hz.
const BIN: f64 = 250.0;
/// The largest number of cells in one band row.
const CELLS: usize = 8192;

pub struct Wide {
    /// Samples in one FFT, and the input is real (two samples in one `C32`).
    n: usize,
    real: bool,
    bin: f64,
    fft: Arc<dyn Fft<f32>>,
    small: Arc<dyn Fft<f32>>,
    m: usize,
    filter: Vec<C32>,
    held: Vec<C32>,
    spec: Vec<C32>,
    work: Vec<C32>,
    twiddle: Vec<C32>,
    /// Blocks since the start, for the phase of the channel.
    block: u64,
    centre: f64,
    turn: f64,
    /// The sum of the band power, its blocks, and the block count of one row.
    power: Vec<f32>,
    summed: usize,
    per_row: u64,
    pub rows: Vec<Vec<f32>>,
}

impl Wide {
    /// `rate` in samples a second. `span` is the approximate width and rate of the channel.
    pub fn new(rate: f64, real: bool, span: f64, rows_per_second: f64) -> Self {
        let n = ((rate / BIN / 8.0).round() as usize * 8).max(16);
        let bin = rate / n as f64;
        let most = if real { n / 2 } else { n };
        let m = ((span / bin / 4.0).round() as usize * 4).clamp(8, most);
        let mut p = FftPlanner::new();
        let size = if real { n / 2 } else { n };
        let small = p.plan_fft_inverse(m);
        // A low-pass of m/4 + 1 taps at the channel rate: Blackman window, -74 dB.
        let taps = m / 4 + 1;
        let cut = if m == n { 0.5 } else { 0.5 - 2.75 / taps as f64 };
        let mut filter = vec![C32::ZERO; m];
        let mid = (taps - 1) as f64 / 2.0;
        for (i, f) in filter.iter_mut().take(taps).enumerate() {
            let t = i as f64 - mid;
            let sinc = if t == 0.0 { 2.0 * cut } else { (TAU * cut * t).sin() / (PI * t) };
            let a = TAU * i as f64 / (taps - 1) as f64;
            *f = C32::new((sinc * (0.42 - 0.5 * a.cos() + 0.08 * (2.0 * a).cos())) as f32, 0.0);
        }
        p.plan_fft_forward(m).process(&mut filter);
        // A real tone of level A has A/2 in each half of the spectrum.
        let gain = if real { 2.0 } else { 1.0 } / n as f32;
        filter.iter_mut().for_each(|f| *f *= gain);
        let twiddle = if real { (0..n / 2).map(|k| C32::from_polar(0.5, (-TAU * k as f64 / n as f64) as f32)).collect() } else { vec![] };
        let blocks = rate / (n as f64 * 0.75);
        Self {
            n,
            real,
            bin,
            fft: p.plan_fft_forward(size),
            small,
            m,
            filter,
            held: vec![C32::ZERO; size / 4],
            spec: vec![C32::ZERO; size],
            work: vec![],
            twiddle,
            block: 0,
            centre: 0.0,
            turn: 0.0,
            power: vec![0.0; size],
            summed: 0,
            per_row: (blocks / rows_per_second).round().max(1.0) as u64,
            rows: vec![],
        }
    }

    /// The sample rate of the channel.
    pub fn out_rate(&self) -> f64 {
        self.m as f64 * self.bin
    }

    /// The part of the channel that the filter keeps, Hz.
    pub fn flat(&self) -> f64 {
        if self.m == self.n { self.out_rate() } else { self.out_rate() * (1.0 - 11.0 / (self.m / 4 + 1) as f64) }
    }

    /// The channel centre in Hz: from 0 for real input, or against the centre for I/Q.
    pub fn set_centre(&mut self, hz: f64) {
        self.centre = hz;
    }

    /// Forget the old samples, after the receiver moved.
    pub fn reset(&mut self) {
        self.held.clear();
        self.held.resize(self.spec.len() / 4, C32::ZERO);
        self.power.fill(0.0);
        self.summed = 0;
    }

    /// Add samples. The channel goes to `out`, and complete band rows go to `rows`.
    pub fn push(&mut self, x: &[C32], out: &mut Vec<C32>) {
        let size = self.spec.len();
        let hop = size / 4 * 3;
        let mut x = x;
        while !x.is_empty() {
            let k = (size - self.held.len()).min(x.len());
            self.held.extend_from_slice(&x[..k]);
            x = &x[k..];
            if self.held.len() == size {
                self.spec.copy_from_slice(&self.held);
                self.held.drain(..hop);
                self.work.resize(self.fft.get_inplace_scratch_len().max(self.small.get_inplace_scratch_len()), C32::ZERO);
                self.fft.process_with_scratch(&mut self.spec, &mut self.work);
                self.channel(out);
                self.band();
                self.block += 1;
            }
        }
    }

    /// Bin `k` of the spectrum of the samples.
    fn at(&self, k: i64) -> C32 {
        let size = self.spec.len() as i64;
        if !self.real {
            return self.spec[k.rem_euclid(size) as usize];
        }
        if !(0..size).contains(&k) {
            return C32::ZERO;
        }
        // The FFT of two real samples in one complex value, split again.
        let (a, b) = (self.spec[k as usize], self.spec[(size - k) as usize % size as usize].conj());
        let d = (a - b) * self.twiddle[k as usize];
        (a + b) * 0.5 + C32::new(d.im, -d.re)
    }

    fn channel(&mut self, out: &mut Vec<C32>) {
        let m = self.m;
        let k0 = (self.centre / self.bin).round() as i64;
        let mut y: Vec<C32> = (0..m)
            .map(|i| {
                let d = if i < m / 2 { i as i64 } else { i as i64 - m as i64 };
                self.at(k0 + d) * self.filter[i]
            })
            .collect();
        self.small.process_with_scratch(&mut y, &mut self.work);
        // The block starts 3/4 of the FFT later each time: quarter turns only.
        let quarter = [C32::ONE, C32::new(0.0, -1.0), -C32::ONE, C32::I][((k0.rem_euclid(4) as u64 * 3 * (self.block % 4)) % 4) as usize];
        let step = -TAU * (self.centre - k0 as f64 * self.bin) / self.out_rate();
        let r = C32::from_polar(1.0, step as f32);
        let mut w = C32::from_polar(1.0, self.turn as f32) * quarter;
        for v in &y[m / 4..] {
            out.push(v * w);
            w *= r;
        }
        self.turn = (self.turn + step * (m - m / 4) as f64) % TAU;
    }

    fn band(&mut self) {
        let size = self.spec.len();
        // One block in four is sufficient for the picture.
        if self.block.is_multiple_of(4) || self.per_row < 8 {
            // A Hann window, made in the frequency domain.
            let mut last = self.at(-1);
            let mut now = self.at(0);
            for k in 0..size {
                let next = self.at(k as i64 + 1);
                self.power[k] += (now * 0.5 - (last + next) * 0.25).norm_sqr();
                (last, now) = (now, next);
            }
            self.summed += 1;
        }
        if (self.block + 1).is_multiple_of(self.per_row) && self.summed > 0 {
            let group = size.div_ceil(CELLS);
            let scale = 1.0 / (self.summed as f32 * self.n as f32 * 0.375 * group as f32);
            let shift = if self.real { 0 } else { size / 2 };
            let row =
                (0..size / group).map(|c| (0..group).map(|i| self.power[(c * group + i + shift) % size]).sum::<f32>() * scale).collect();
            self.rows.push(row);
            self.power.fill(0.0);
            self.summed = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(x: &[C32], rate: f64, hz: f64) -> f32 {
        let s: num_complex::Complex<f64> = x
            .iter()
            .enumerate()
            .map(|(i, v)| {
                num_complex::Complex::new(v.re as f64, v.im as f64) * num_complex::Complex::from_polar(1.0, -TAU * hz * i as f64 / rate)
            })
            .sum();
        s.norm() as f32 / x.len() as f32
    }

    /// Input of a sum of tones: (Hz, level).
    fn make(rate: f64, real: bool, n: usize, tones: &[(f64, f64)]) -> Vec<C32> {
        let at = |i: usize| {
            tones.iter().fold((0.0, 0.0), |(r, q), (f, a)| {
                let p = (TAU * (f * i as f64 / rate).fract()).sin_cos();
                (r + a * p.1, q + a * p.0)
            })
        };
        if real {
            (0..n / 2).map(|i| C32::new(at(2 * i).0 as f32, at(2 * i + 1).0 as f32)).collect()
        } else {
            (0..n).map(|i| C32::new(at(i).0 as f32, at(i).1 as f32)).collect()
        }
    }

    #[test]
    fn a_channel_keeps_level_frequency_and_phase() {
        // The centre is not on a bin, and the blocks have odd lengths.
        for (rate, real, centre) in
            [(8e6, true, 3_826_037.0), (2.048e6, false, -511_113.0), (2.4e6, false, 700_019.0), (912e3, false, 100_001.0)]
        {
            let x = make(rate, real, (rate * 0.1) as usize, &[(centre + 1500.0, 0.3), (centre + 60e3, 0.8)]);
            let mut w = Wide::new(rate, real, 48e3, 10.0);
            assert!((w.out_rate() - 48e3).abs() < 100.0, "{}", w.out_rate());
            w.set_centre(centre);
            let mut y = vec![];
            x.chunks(12_345).for_each(|c| w.push(c, &mut y));
            let y = &y[500..];
            let got = tone(y, w.out_rate(), 1500.0);
            assert!((got - 0.3).abs() < 0.002, "{rate} {got}");
            // All of the power is in that tone: no phase steps, and the tone at 60 kHz is gone.
            let all = y.iter().map(|v| v.norm_sqr()).sum::<f32>() / y.len() as f32;
            assert!((all / 0.09 - 1.0).abs() < 0.002, "{rate} {all}");
        }
    }

    #[test]
    fn the_band_row_shows_a_tone_at_its_place() {
        for (rate, real, hz) in [(16e6, true, 5e6), (2.048e6, false, 0.3e6)] {
            let x = make(rate, real, (rate * 0.25) as usize, &[(hz, 0.5)]);
            let mut w = Wide::new(rate, real, 48e3, 10.0);
            w.push(&x, &mut vec![]);
            assert_eq!(w.rows.len(), 2);
            let r = &w.rows[1];
            let at = (0..r.len()).max_by(|&a, &b| r[a].total_cmp(&r[b])).unwrap() as f64;
            let want = if real { hz / (rate / 2.0) } else { hz / rate + 0.5 } * r.len() as f64;
            assert!((at - want).abs() <= 1.0, "{at} {want}");
            let mut s = r.clone();
            s.sort_by(f32::total_cmp);
            assert!(s[s.len() - 1] > 1e7 * s[s.len() / 2]);
        }
    }

    /// `cargo test --release -p decsig-dsp -- --ignored --nocapture wide_speed`
    #[test]
    #[ignore = "a time measurement"]
    fn wide_speed() {
        for (rate, real) in [(64e6, true), (128e6, true), (10e6, false), (2.048e6, false)] {
            let mut w = Wide::new(rate, real, 192e3, 10.0);
            let x = vec![C32::new(0.01, 0.02); 65536];
            let (t, mut y, mut n) = (std::time::Instant::now(), vec![], 0);
            while n < rate as usize {
                w.push(&x, &mut y);
                n += x.len() * if real { 2 } else { 1 };
            }
            println!("{:.1} MS/s: {:.1} % of one core", rate / 1e6, t.elapsed().as_secs_f64() * 100.0);
        }
    }
}
