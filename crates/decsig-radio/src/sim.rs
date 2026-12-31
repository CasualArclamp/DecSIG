// made by CasualArclamp
//! A simulated band with noise, carriers and one recording. It tests the program without a
//! receiver.

use crate::{Control, Options, Radio, Result};
use decsig_dsp::{C32, Rng, file};
use rustfft::FftPlanner;
use std::f64::consts::TAU;
use std::time::{Duration, Instant};

/// The recording is at this frequency, Hz.
pub const AT: f64 = 3_826_000.0;
const TABLE: usize = 1 << 20;
const BLOCK: usize = 1 << 16;

pub struct Sim {
    /// The recording, with eight times its rate.
    x: Vec<C32>,
    step: f64,
    table: Vec<C32>,
    rate: f64,
    real: bool,
    centre: f64,
    gain: f64,
    n: u64,
    rng: Rng,
    start: Instant,
}

/// Eight times the rate, with an FFT.
fn finer(x: &[C32]) -> Vec<C32> {
    let n = x.len();
    let mut p = FftPlanner::new();
    let mut a = x.to_vec();
    p.plan_fft_forward(n).process(&mut a);
    let mut b = vec![C32::ZERO; 8 * n];
    let half = n / 2;
    b[..half].copy_from_slice(&a[..half]);
    b[7 * n + half..].copy_from_slice(&a[half..]);
    p.plan_fft_inverse(8 * n).process(&mut b);
    b.iter_mut().for_each(|v| *v /= n as f32);
    b
}

impl Sim {
    pub fn open(o: &Options) -> Result<Self> {
        let r = file::read(o.file.as_ref().ok_or("the test band needs a recording")?, file::Kind::Auto)?;
        let level = (r.x.iter().map(|v| v.norm_sqr()).sum::<f32>() / r.x.len().max(1) as f32).sqrt().max(1e-9);
        let x: Vec<C32> = r.x.iter().map(|v| v * (0.02 / level)).collect();
        let (rate, real) = (o.rate(), o.rate() > 20e6);
        let mut s = Self {
            x: finer(&x),
            step: 8.0 * r.rate / rate,
            table: vec![],
            rate,
            real,
            centre: 0.0,
            gain: 0.0,
            n: 0,
            rng: Rng::new(7),
            start: Instant::now(),
        };
        s.tune(o.hz)?;
        s.fill();
        Ok(s)
    }

    /// Noise and carriers. Each carrier has a whole number of cycles in 4096 samples, thus the
    /// table can start at each multiple of 4096.
    fn fill(&mut self) {
        let mut r = Rng::new(3);
        let sigma = if self.real { 0.004 } else { 0.002 };
        let mut t: Vec<C32> = (0..TABLE).map(|_| r.gauss() * sigma).collect();
        let grid = self.rate / 4096.0;
        for _ in 0..40 {
            let f = (r.next_u64() % 30_000_000) as f64;
            let near = (f - AT).abs() < 150e3;
            let k = ((f - self.centre) / grid).round();
            let inside = if self.real { (0.0..2048.0).contains(&k) } else { k.abs() < 1900.0 };
            let a = 10f32.powf(-((r.next_u64() % 40) as f32) / 20.0) * 0.02;
            if near || !inside {
                continue;
            }
            for (i, v) in t.iter_mut().enumerate() {
                let turn = |i: usize| (TAU * ((k * i as f64 / 4096.0).fract())) as f32;
                *v += if self.real { C32::new(turn(2 * i).cos(), turn(2 * i + 1).cos()) } else { C32::from_polar(1.0, turn(i)) } * a;
            }
        }
        self.table = t;
    }

    /// The next 4096 samples of the recording, or 8192 real ones.
    fn part(&mut self) -> Vec<C32> {
        let (len, each) = (self.x.len(), if self.real { 2 } else { 1 });
        let cycle = (AT - self.centre) / self.rate;
        let turn = |n: f64| C32::from_polar(1.0, (n.fract() * TAU) as f32);
        let (mut w, r) = (turn(self.n as f64 * cycle), turn(cycle));
        let mut p = self.n as f64 * self.step % len as f64;
        let mut next = || {
            let k = p as usize;
            let (a, b) = (self.x[k], self.x[if k + 1 == len { 0 } else { k + 1 }]);
            let y = (a + (b - a) * (p - k as f64) as f32) * w;
            w *= r;
            p += self.step;
            if p >= len as f64 {
                p -= len as f64;
            }
            y
        };
        let v = (0..4096).map(|_| if each == 2 { C32::new(next().re, next().re) } else { next() }).collect();
        self.n += 4096 * each;
        v
    }
}

impl Radio for Sim {
    fn name(&self) -> String {
        "Test band".into()
    }
    fn rate(&self) -> f64 {
        self.rate
    }
    fn real(&self) -> bool {
        self.real
    }
    fn range(&self) -> (f64, f64) {
        if self.real { (0.0, 0.0) } else { (0.0, 30e6) }
    }
    fn centre(&self) -> f64 {
        self.centre
    }
    fn tune(&mut self, hz: f64) -> Result<()> {
        if !self.real {
            self.centre = hz;
            self.fill();
        }
        Ok(())
    }
    fn read(&mut self, out: &mut Vec<C32>) -> Result<()> {
        let due = Duration::from_secs_f64(self.n as f64 / self.rate);
        std::thread::sleep(due.saturating_sub(self.start.elapsed()));
        let g = 10f32.powf(self.gain as f32 / 20.0);
        for _ in 0..BLOCK / 4096 {
            let from = (self.rng.next_u64() as usize % (TABLE / 4096)) * 4096;
            let x = self.part();
            out.extend(x.iter().zip(&self.table[from..from + 4096]).map(|(v, t)| (v + t) * g));
        }
        Ok(())
    }
    fn controls(&self) -> Vec<Control> {
        vec![Control::slider("gain", "Gain", [-20.0, 20.0, 1.0], "dB", self.gain), Control::switch("dither", "Dither", true)]
    }
    fn set(&mut self, key: &str, value: f64) -> Result<()> {
        if key == "gain" {
            self.gain = value;
        }
        Ok(())
    }
}
