// made by CasualArclamp
//! The Monitor: the sound of the band that the decoder uses.

use crate::live::Tap;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use decsig_dsp::{C32, Resampler};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The band of a decoder in the source.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub centre: f64,
    pub width: f64,
}

/// The rate after the first filter of a wide source.
const MIDDLE: f64 = 16_000.0;

/// Filters the band and makes real sound from it.
struct Voice {
    rate: f64,
    out: f64,
    iq: bool,
    /// A wide source gets a lower rate first, so that the narrow filter stays short.
    first: Option<Resampler>,
    band: Option<(Band, Resampler)>,
    /// The two oscillators, in turns.
    down: f64,
    up: f64,
    level: f32,
    /// Samples since the last change of the band.
    age: usize,
}

impl Voice {
    fn new(rate: f64, iq: bool, out: f64) -> Self {
        let first = (rate > 2.0 * MIDDLE).then(|| Resampler::new(rate, MIDDLE, 6000.0, 2000.0));
        Self { rate, out, iq, first, band: None, down: 0.0, up: 0.0, level: 0.0, age: 0 }
    }

    /// Small movements of the measured band must not disturb the sound.
    fn tune(&mut self, b: Band) {
        let b = Band { centre: b.centre, width: b.width.clamp(100.0, 12_000.0) };
        if let Some((a, _)) = &self.band {
            let w = a.width;
            if (a.centre - b.centre).abs() < (0.05 * w).max(15.0) && (a.width / b.width).ln().abs() < 0.2 {
                return;
            }
        }
        let cut = (b.width / 2.0).min(0.42 * self.out).min(0.45 * self.rate);
        let rate = if self.first.is_some() { MIDDLE } else { self.rate };
        self.band = Some((b, Resampler::new(rate, self.out, cut, (cut * 0.15).clamp(25.0, 300.0))));
        self.age = 0;
    }

    fn push(&mut self, x: &[C32], volume: f32) -> Vec<f32> {
        let Some((b, filter)) = &mut self.band else { return vec![] };
        // Audio keeps its pitch. An I/Q signal goes to a place that a person can hear.
        let pitch = if self.iq { 1500.0f64.max(b.width / 2.0 + 200.0) } else { b.centre };
        let osc = |turns: &mut f64, step: f64| {
            *turns = (*turns + step).rem_euclid(1.0);
            C32::cis((*turns * std::f64::consts::TAU) as f32)
        };
        let y: Vec<C32> = x.iter().map(|v| v * osc(&mut self.down, -b.centre / self.rate)).collect();
        let y = match &mut self.first {
            Some(f) => {
                let mut z = vec![];
                f.push(&y, &mut z);
                z
            }
            None => y,
        };
        let mut z = vec![];
        filter.push(&y, &mut z);
        let fade = 0.02 * self.out as f32;
        z.iter()
            .map(|v| {
                let v = (v * osc(&mut self.up, pitch / self.out)).re;
                // Automatic level: down in 5 ms, up in about 1 s.
                let p = v * v;
                let k = if p > self.level { 1.0 / (0.005 * self.out as f32) } else { 1.0 / self.out as f32 };
                self.level += (p - self.level) * k;
                self.age += 1;
                let gain = 0.16 / self.level.sqrt().max(1e-5) * (self.age as f32 / fade).min(1.0);
                (v * gain).tanh() * volume
            })
            .collect()
    }
}

/// The sound outputs, the usual one first.
pub fn outputs() -> Vec<String> {
    let host = cpal::default_host();
    let mut v: Vec<String> = host.output_devices().map(|d| d.map(|d| d.to_string()).collect()).unwrap_or_default();
    if let Some(i) = host.default_output_device().and_then(|d| v.iter().position(|n| *n == d.to_string())) {
        v[..=i].rotate_right(1);
    }
    v
}

#[derive(Default)]
struct State {
    stop: AtomicBool,
    volume: AtomicU32,
    band: Mutex<Option<Band>>,
    error: Mutex<Option<String>>,
}

/// Plays until it is dropped.
pub struct Monitor {
    state: Arc<State>,
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::Relaxed);
    }
}

impl Monitor {
    /// `output` is a name from `outputs`, or empty for the usual one.
    pub fn start(tap: Tap, output: &str, volume: f32) -> Self {
        let state = Arc::new(State::default());
        state.volume.store(volume.to_bits(), Ordering::Relaxed);
        let (s, output) = (state.clone(), output.to_string());
        std::thread::spawn(move || {
            if let Err(e) = run(&s, tap, &output) {
                *s.error.lock().unwrap() = Some(e);
            }
        });
        Self { state }
    }
    pub fn volume(&self, v: f32) {
        self.state.volume.store(v.to_bits(), Ordering::Relaxed);
    }
    /// The band on the output now.
    pub fn band(&self) -> Option<Band> {
        *self.state.band.lock().unwrap()
    }
    pub fn error(&self) -> Option<String> {
        self.state.error.lock().unwrap().clone()
    }
}

fn run(s: &Arc<State>, mut tap: Tap, name: &str) -> Result<(), String> {
    let host = cpal::default_host();
    let device = if name.is_empty() {
        host.default_output_device().ok_or("there is no sound output")?
    } else {
        let mut all = host.output_devices().map_err(|e| e.to_string())?;
        all.find(|d| d.to_string() == name).ok_or_else(|| format!("there is no sound output with the name {name}"))?
    };
    let c = device.default_output_config().map_err(|e| e.to_string())?;
    let (channels, out) = (usize::from(c.channels()), f64::from(c.sample_rate()));
    let queue = Arc::new(Mutex::new((VecDeque::<f32>::new(), false)));
    // The sound starts when 0.15 s wait in the queue.
    let ready = (0.15 * out) as usize;
    let stream = match c.sample_format() {
        cpal::SampleFormat::F32 => play::<f32>(&device, c.config(), &queue, s, channels, ready),
        cpal::SampleFormat::I16 => play::<i16>(&device, c.config(), &queue, s, channels, ready),
        cpal::SampleFormat::I32 => play::<i32>(&device, c.config(), &queue, s, channels, ready),
        f => return Err(format!("DecSIG cannot write the sample format {f}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    let mut voice: Option<Voice> = None;
    while !s.stop.load(Ordering::Relaxed) && s.error.lock().unwrap().is_none() {
        std::thread::sleep(Duration::from_millis(10));
        let Some((x, rate, iq, band)) = tap.take() else { continue };
        let v = match &mut voice {
            Some(v) if v.rate == rate && v.iq == iq => v,
            v => v.insert(Voice::new(rate, iq, out)),
        };
        v.tune(band);
        *s.band.lock().unwrap() = v.band.as_ref().map(|b| b.0);
        let y = v.push(&x, f32::from_bits(s.volume.load(Ordering::Relaxed)));
        let mut q = queue.lock().unwrap();
        q.0.extend(y);
        // The clocks of the source and of the output are not equal.
        let most = (0.7 * out) as usize;
        if q.0.len() > most {
            let cut = q.0.len() - 2 * ready;
            q.0.drain(..cut);
        }
    }
    Ok(())
}

fn play<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    queue: &Arc<Mutex<(VecDeque<f32>, bool)>>,
    state: &Arc<State>,
    channels: usize,
    ready: usize,
) -> Result<cpal::Stream, cpal::Error> {
    let (queue, state) = (queue.clone(), state.clone());
    device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            let mut q = queue.lock().unwrap();
            q.1 |= q.0.len() >= ready;
            for f in data.chunks_mut(channels) {
                let v = if q.1 { q.0.pop_front() } else { None };
                q.1 = v.is_some();
                f.fill(T::from_sample_(v.unwrap_or(0.0)));
            }
        },
        move |e| *state.error.lock().unwrap() = Some(e.to_string()),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(y: &[f32], hz: f64, rate: f64) -> f32 {
        let y = &y[y.len() / 2..];
        let s: C32 = y.iter().enumerate().map(|(i, v)| C32::cis((-std::f64::consts::TAU * hz * i as f64 / rate) as f32) * *v).sum();
        s.norm() * 2.0 / y.len() as f32
    }

    #[test]
    fn only_the_band_is_audible() {
        for (iq, rate) in [(false, 12_000.0), (true, 12_000.0), (true, 192_000.0)] {
            // A signal at 1800 Hz, and a stronger one at 3000 Hz.
            let x: Vec<C32> = (0..2 * rate as i32)
                .map(|i| {
                    let t = std::f64::consts::TAU * f64::from(i) / rate;
                    C32::cis((t * 1800.0) as f32) + C32::cis((t * 3000.0) as f32) * 5.0
                })
                .collect();
            let mut v = Voice::new(rate, iq, 48_000.0);
            let mut y = vec![];
            for c in x.chunks(rate as usize / 24) {
                // The measured centre moves a little.
                v.tune(Band { centre: 1800.0 + (y.len() % 7) as f64, width: 600.0 });
                y.extend(v.push(c, 1.0));
            }
            assert!(y.len().abs_diff(96_000) < 3000, "{}", y.len());
            let (own, other) = if iq { (1500.0, 2700.0) } else { (1800.0, 3000.0) };
            let (a, b) = (tone(&y, own, 48_000.0), tone(&y, other, 48_000.0));
            println!("own {a} other {b}");
            assert!((0.12..0.3).contains(&a) && b < 0.002, "own {a} other {b}");
        }
    }
}
