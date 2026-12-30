// made by CasualArclamp
//! Recordings: WAV, FLAC, MP3 and Ogg Vorbis, as audio or as I/Q.

use crate::spec::analytic;
use crate::{C32, power};
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::probe::Hint;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    /// Two channels that are not a copy of each other are I/Q.
    #[default]
    Auto,
    Audio,
    Iq,
}

/// A band of the radio spectrum with time: complex samples round `centre` 0 Hz.
#[derive(Clone, Debug)]
pub struct Recording {
    pub rate: f64,
    pub x: Vec<C32>,
    pub iq: bool,
}

pub fn read(path: &Path, kind: Kind) -> Result<Recording, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut hint = Hint::new();
    if let Some(e) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(e);
    }
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let err = |e: Error| format!("{}: {e}", path.display());
    let mut format = symphonia::default::get_probe().format(&hint, mss, &Default::default(), &Default::default()).map_err(err)?.format;
    let track = format.default_track().ok_or("the file has no sound")?;
    let id = track.id;
    let eight = track.codec_params.codec == symphonia::core::codecs::CODEC_TYPE_PCM_U8;
    let mut dec = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default()).map_err(err)?;
    let (mut data, mut rate, mut ch) = (Vec::<f32>::new(), 0u32, 1usize);
    while let Ok(p) = format.next_packet() {
        if p.track_id() != id {
            continue;
        }
        match dec.decode(&p) {
            Ok(b) => {
                rate = b.spec().rate;
                ch = b.spec().channels.count();
                let mut s = SampleBuffer::<f32>::new(b.capacity() as u64, *b.spec());
                s.copy_interleaved_ref(b);
                data.extend_from_slice(s.samples());
            }
            Err(Error::DecodeError(_)) => {}
            Err(e) => return Err(err(e)),
        }
    }
    // The middle of 8 bits is 127.5, and not 128. Weak recordings need this half step.
    if eight {
        data.iter_mut().for_each(|v| *v += 1.0 / 256.0);
    }
    if data.is_empty() || rate == 0 {
        return Err(format!("{}: no samples", path.display()));
    }
    let pairs: Vec<C32> = data.chunks_exact(ch).map(|c| C32::new(c[0], if ch > 1 { c[1] } else { c[0] })).collect();
    let iq = ch == 2
        && match kind {
            Kind::Iq => true,
            Kind::Audio => false,
            Kind::Auto => {
                let (mut ll, mut rr, mut lr) = (0f64, 0f64, 0f64);
                for p in &pairs {
                    ll += f64::from(p.re * p.re);
                    rr += f64::from(p.im * p.im);
                    lr += f64::from(p.re * p.im);
                }
                let balance = ll.min(rr) / ll.max(rr).max(1e-12);
                balance > 0.7 && lr.abs() / (ll * rr).sqrt().max(1e-12) < 0.5
            }
        };
    let mut x = if iq { pairs } else { analytic(&pairs.iter().map(|p| (p.re + p.im) * 0.5).collect::<Vec<_>>()) };
    let g = power(&x).sqrt().max(1e-9).recip();
    x.iter_mut().for_each(|v| *v *= g);
    Ok(Recording { rate: f64::from(rate), x, iq })
}

/// Two-channel 16-bit WAV (I/Q).
pub fn write_iq(path: &Path, x: &[C32], rate: u32) -> std::io::Result<()> {
    let peak = x.iter().map(|v| v.re.abs().max(v.im.abs())).fold(1e-9, f32::max);
    let g = 30_000.0 / peak;
    write(path, x.iter().flat_map(|v| [(v.re * g) as i16, (v.im * g) as i16]), x.len() * 2, 2, rate)
}

/// One-channel 16-bit WAV: the signal at `centre` Hz of audio.
pub fn write_audio(path: &Path, x: &[C32], rate: u32, centre: f64) -> std::io::Result<()> {
    let y = crate::mix(x, centre, f64::from(rate));
    let g = 30_000.0 / y.iter().map(|v| v.re.abs()).fold(1e-9, f32::max);
    write(path, y.iter().map(|v| (v.re * g) as i16), y.len(), 1, rate)
}

fn write(path: &Path, s: impl Iterator<Item = i16>, n: usize, ch: u16, rate: u32) -> std::io::Result<()> {
    let bytes = (n * 2) as u32;
    let mut b = Vec::with_capacity(44 + n * 2);
    b.extend_from_slice(b"RIFF");
    b.extend((36 + bytes).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(ch.to_le_bytes());
    b.extend(rate.to_le_bytes());
    b.extend((rate * u32::from(ch) * 2).to_le_bytes());
    b.extend((ch * 2).to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend(bytes.to_le_bytes());
    s.for_each(|v| b.extend(v.to_le_bytes()));
    std::fs::write(path, b)
}
