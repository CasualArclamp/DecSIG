// made by CasualArclamp
//! Sound card input: the audio or IF of a receiver on one channel, or I/Q on two.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use decsig_dsp::C32;
use std::sync::{Arc, Mutex};

/// What the sound card gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Feed {
    /// The audio or the IF of a receiver, on the left channel.
    #[default]
    Audio,
    AudioRight,
    /// I on the left channel, Q on the right channel.
    Iq,
    /// Q on the left channel, I on the right channel.
    IqSwapped,
}

impl Feed {
    pub const ALL: [Feed; 4] = [Feed::Audio, Feed::AudioRight, Feed::Iq, Feed::IqSwapped];

    pub fn name(self) -> &'static str {
        match self {
            Feed::Audio => "Audio or IF, left",
            Feed::AudioRight => "Audio or IF, right",
            Feed::Iq => "I/Q",
            Feed::IqSwapped => "I/Q swapped",
        }
    }
    pub fn iq(self) -> bool {
        matches!(self, Feed::Iq | Feed::IqSwapped)
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "audio" => Feed::Audio,
            "right" => Feed::AudioRight,
            "iq" => Feed::Iq,
            "qi" => Feed::IqSwapped,
            _ => return None,
        })
    }
}

/// The names of the input devices, the usual one first.
pub fn devices() -> Vec<String> {
    let host = cpal::default_host();
    let mut v: Vec<String> = host.input_devices().map(|d| d.map(|d| d.to_string()).collect()).unwrap_or_default();
    if let Some(i) = host.default_input_device().and_then(|d| v.iter().position(|n| *n == d.to_string())) {
        v[..=i].rotate_right(1);
    }
    v
}

/// Makes complex samples from the frames of the sound card.
struct Convert {
    feed: Feed,
    channels: usize,
    /// Real audio: the filter that keeps the positive frequencies, and the old samples.
    taps: Vec<C32>,
    past: Vec<f32>,
    /// I/Q: the mean, which is an error of the sound card.
    mean: C32,
    slow: f32,
}

const TAPS: usize = 511;

impl Convert {
    fn new(feed: Feed, channels: usize, rate: f64) -> Self {
        let mid = (TAPS / 2) as f32;
        let taps = (0..TAPS)
            .map(|i| {
                // A low-pass filter of a quarter of the rate, moved up by a quarter.
                let t = i as f32 - mid;
                let x = std::f32::consts::FRAC_PI_2 * t;
                let low = if t == 0.0 { 1.0 } else { x.sin() / x };
                let w = 0.5 + 0.5 * (std::f32::consts::PI * t / (mid + 1.0)).cos();
                C32::from_polar(low * w, x)
            })
            .collect();
        let slow = (std::f64::consts::TAU * 2.0 / rate) as f32;
        Self { feed, channels, taps, past: vec![0.0; TAPS - 1], mean: C32::ZERO, slow }
    }

    fn push(&mut self, data: &[f32]) -> Vec<C32> {
        let frames = data.chunks_exact(self.channels);
        let right = usize::from(self.channels > 1);
        if self.feed.iq() {
            return frames
                .map(|f| {
                    let v = if self.feed == Feed::Iq { C32::new(f[0], f[right]) } else { C32::new(f[right], f[0]) };
                    self.mean += (v - self.mean) * self.slow;
                    v - self.mean
                })
                .collect();
        }
        let pick = if self.feed == Feed::AudioRight { right } else { 0 };
        self.past.extend(frames.map(|f| f[pick]));
        let out = self.past.windows(TAPS).map(|w| w.iter().rev().zip(&self.taps).map(|(x, h)| h * *x).sum()).collect();
        self.past.drain(..self.past.len() - (TAPS - 1));
        out
    }
}

pub struct Card {
    _stream: cpal::Stream,
    pub rate: f64,
    queue: Arc<Mutex<Vec<f32>>>,
    error: Arc<Mutex<Option<String>>>,
    convert: Convert,
}

impl Card {
    pub fn open(name: &str, feed: Feed) -> Result<Self, String> {
        let host = cpal::default_host();
        let device = if name.is_empty() {
            host.default_input_device().ok_or("there is no sound card input")?
        } else {
            let mut all = host.input_devices().map_err(|e| e.to_string())?;
            all.find(|d| d.to_string() == name).ok_or_else(|| format!("there is no sound card input with the name {name}"))?
        };
        let c = device.default_input_config().map_err(|e| format!("{name}: {e}"))?;
        let (channels, rate) = (usize::from(c.channels()), f64::from(c.sample_rate()));
        if feed.iq() && channels < 2 {
            return Err(format!("{name}: this input has one channel, and I/Q needs two"));
        }
        let queue = Arc::new(Mutex::new(vec![]));
        let error = Arc::new(Mutex::new(None));
        // Not more than 5 seconds wait in the queue.
        let most = 5 * channels * rate as usize;
        let s = match c.sample_format() {
            cpal::SampleFormat::F32 => stream::<f32>(&device, c.config(), &queue, &error, most),
            cpal::SampleFormat::I16 => stream::<i16>(&device, c.config(), &queue, &error, most),
            cpal::SampleFormat::I32 => stream::<i32>(&device, c.config(), &queue, &error, most),
            f => return Err(format!("{name}: DecSIG cannot read the sample format {f}")),
        }
        .map_err(|e| format!("{name}: {e}"))?;
        s.play().map_err(|e| format!("{name}: {e}"))?;
        Ok(Self { _stream: s, rate, queue, error, convert: Convert::new(feed, channels, rate) })
    }

    /// The samples since the last call.
    pub fn take(&mut self) -> Vec<C32> {
        let data = std::mem::take(&mut *self.queue.lock().unwrap());
        self.convert.push(&data)
    }

    pub fn error(&self) -> Option<String> {
        self.error.lock().unwrap().clone()
    }
}

fn stream<T: SizedSample>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    queue: &Arc<Mutex<Vec<f32>>>,
    error: &Arc<Mutex<Option<String>>>,
    most: usize,
) -> Result<cpal::Stream, String>
where
    f32: FromSample<T>,
{
    let (queue, error) = (queue.clone(), error.clone());
    device
        .build_input_stream(
            config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                let mut q = queue.lock().unwrap();
                if q.len() + data.len() <= most {
                    q.extend(data.iter().map(|v| f32::from_sample_(*v)));
                }
            },
            move |e| *error.lock().unwrap() = Some(e.to_string()),
            None,
        )
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(x: &[C32], hz: f64) -> f32 {
        let x = &x[1000..];
        x.iter().enumerate().map(|(i, v)| v * C32::cis((-std::f64::consts::TAU * hz * i as f64 / 48_000.0) as f32)).sum::<C32>().norm()
            / x.len() as f32
    }

    #[test]
    fn audio_has_no_image() {
        for hz in [300.0, 1500.0, 12_000.0, 20_000.0] {
            // The signal is on the right channel, and the blocks have different lengths.
            let x: Vec<f32> =
                (0..24_000).flat_map(|i| [0.3, (std::f64::consts::TAU * hz * f64::from(i) / 48_000.0).cos() as f32]).collect();
            let mut c = Convert::new(Feed::AudioRight, 2, 48_000.0);
            let y: Vec<C32> = x.chunks(962).flat_map(|b| c.push(b)).collect();
            assert_eq!(y.len(), 24_000);
            let (good, image) = (tone(&y, hz), tone(&y, -hz));
            assert!((0.45..1.05).contains(&good) && image < 0.01 * good, "{hz}: {good} {image}");
        }
    }

    #[test]
    fn iq_keeps_its_side() {
        let x: Vec<f32> = (0..48_000)
            .flat_map(|i| {
                let v = C32::cis((std::f64::consts::TAU * 5000.0 * f64::from(i) / 48_000.0) as f32) + C32::new(0.5, -0.2);
                [v.re, v.im]
            })
            .collect();
        for (feed, side) in [(Feed::Iq, 1.0), (Feed::IqSwapped, -1.0)] {
            let y = Convert::new(feed, 2, 48_000.0).push(&x);
            assert!(tone(&y, 5000.0 * side) > 0.95 && tone(&y, -5000.0 * side) < 0.02, "{feed:?}");
            assert!(tone(&y[30_000..], 0.0) < 0.02);
        }
    }
}
