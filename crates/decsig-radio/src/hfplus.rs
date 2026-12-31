// made by CasualArclamp
//! Airspy HF+ (Dual Port, Discovery and Ranger).
//!
//! No HF+ was available for a test. The protocol comes from libairspyhf (Copyright (c) 2013-2024
//! Youssef Touil and Ian Gilmour, BSD licence). The code is new.

use crate::usb::{Stream, Vendor, claim};
use crate::{Control, Options, Radio, Result};
use decsig_dsp::C32;
use std::time::Duration;

pub const VID: u16 = 0x03eb;
pub const PID: u16 = 0x800c;

const RECEIVE: u8 = 1;
const FREQUENCY: u8 = 2;
const RATES: u8 = 3;
const RATE: u8 = 4;
const CONFIG: u8 = 5;
const AGC: u8 = 10;
const THRESHOLD: u8 = 11;
const ATT: u8 = 12;
const LNA: u8 = 13;
const KINDS: u8 = 14;
const LEVEL: u8 = 15;
const DELTA: u8 = 16;
const TRIM: u8 = 17;
const FRONT: u8 = 18;
const STEPS: u8 = 19;
const MAGIC: u32 = 0xa5ca_71b0;

pub struct HfPlus {
    v: Vendor,
    stream: Stream,
    rate: f64,
    low_if: bool,
    ppb: f64,
    centre: f64,
    scale: f32,
    steps: Vec<f64>,
    att: usize,
    agc: bool,
    high: bool,
    lna: bool,
    mean: C32,
}

fn word(b: &[u8], i: usize) -> u32 {
    b.get(4 * i..4 * i + 4).map_or(0, |w| u32::from_le_bytes(w.try_into().unwrap()))
}

/// The rate to use: (index, rate, low IF). A low-IF rate has no mirror image. 768 kS/s is
/// sufficient for a band view.
fn choose(rates: &[u32], kinds: &[u8]) -> (usize, f64, bool) {
    (0..rates.len())
        .map(|i| (i, f64::from(rates[i]), kinds.get(i) == Some(&1)))
        .filter(|r| r.1 <= 800e3)
        .max_by(|a, b| (a.2, a.1).partial_cmp(&(b.2, b.1)).unwrap())
        .unwrap_or((0, rates.first().map_or(768e3, |r| f64::from(*r)), kinds.first() == Some(&1)))
}

/// The part of the frequency that the receiver could not set, Hz.
fn delta(b: &[u8]) -> f64 {
    let v = i32::from_le_bytes([0, b[1], b[2], b[3]]) >> 8;
    f64::from(v) * 1000.0 / 2f64.powi(i32::from(b[0]))
}

impl HfPlus {
    pub fn open(o: &Options) -> Result<Self> {
        let (_, i) = claim("Airspy HF+", |v, p| (v, p) == (VID, PID))?;
        i.set_alt_setting(1).map_err(|e| e.to_string())?;
        let v = Vendor { i, timeout: Duration::from_millis(500) };
        let count = v.get(RATES, 0, 0, 4).map(|b| word(&b, 0).min(32) as u16).unwrap_or(0);
        let (mut rates, mut kinds) = (vec![768_000], vec![0]);
        if count > 0 {
            let b = v.get(RATES, 0, count, 4 * count)?;
            rates = (0..usize::from(count)).map(|i| word(&b, i)).collect();
            kinds = v.get(KINDS, 0, count, count).unwrap_or(vec![0; usize::from(count)]);
        }
        let (index, rate, low_if) = choose(&rates, &kinds);
        let steps = (|| {
            let n = word(&v.get(STEPS, 0, 0, 4).ok()?, 0).min(64) as u16;
            let b = v.get(STEPS, 0, n, 4 * n).ok()?;
            Some((0..usize::from(n)).map(|i| f64::from(f32::from_bits(word(&b, i)))).collect::<Vec<_>>())
        })()
        .filter(|s| !s.is_empty())
        .unwrap_or((0..9).map(|i| f64::from(i) * 6.0).collect());
        // The calibration of this receiver.
        let c = v.get(CONFIG, 0, 0, 256).unwrap_or_default();
        let (ppb, trim, front) = if word(&c, 0) == MAGIC { (word(&c, 1) as i32, word(&c, 2) as u16, word(&c, 3)) } else { (0, 0, 0) };
        let _ = v.out(TRIM, trim, 0, &[]);
        let _ = v.out(FRONT, front as u16, (front >> 16) as u16, &[]);
        v.out(RECEIVE, 0, 0, &[])?;
        let _ = v.i.clear_halt(0x81);
        v.out(RATE, 0, index as u16, &[])?;
        let level = v.get(LEVEL, 0, 0, 1).ok().and_then(|b| b.first().copied()).unwrap_or(0);
        let mut r = Self {
            v,
            stream: Stream::none(),
            rate,
            low_if,
            ppb: f64::from(ppb),
            centre: 0.0,
            scale: 10f32.powf(-f32::from(level as i8) / 20.0) / 32768.0,
            steps,
            att: 0,
            agc: true,
            high: false,
            lna: false,
            mean: C32::ZERO,
        };
        r.tune(o.hz)?;
        r.v.out(AGC, 1, 0, &[])?;
        let _ = r.v.i.clear_halt(0x81);
        r.stream = Stream::start(&r.v.i, 0x81, 16, 16384, 64);
        std::thread::sleep(Duration::from_millis(20));
        r.v.out(RECEIVE, 1, 0, &[])?;
        Ok(r)
    }
}

impl Radio for HfPlus {
    fn name(&self) -> String {
        format!("Airspy HF+ ({})", if self.low_if { "low IF" } else { "zero IF" })
    }
    fn rate(&self) -> f64 {
        self.rate
    }
    fn range(&self) -> (f64, f64) {
        (if self.low_if { 84e3 } else { 180e3 }, 260e6)
    }
    fn centre(&self) -> f64 {
        self.centre
    }
    fn tune(&mut self, hz: f64) -> Result<()> {
        let k = 1.0 + self.ppb * 1e-9;
        // The receiver has steps of 1 kHz. The engine does the remainder.
        let khz = (hz * k / 1000.0).round().max(self.range().0 / 1000.0);
        self.v.out(FREQUENCY, 0, 0, &(khz as u32).to_be_bytes())?;
        let d = self.v.get(DELTA, 0, 0, 4).ok().filter(|b| b.len() == 4).map_or(0.0, |b| delta(&b));
        self.centre = (khz * 1000.0 - d) / k;
        self.stream.moved();
        Ok(())
    }
    fn read(&mut self, out: &mut Vec<C32>) -> Result<()> {
        let (scale, zero_if, mean) = (self.scale, !self.low_if, &mut self.mean);
        let s = |b: &[u8]| f32::from(i16::from_le_bytes([b[0], b[1]])) * scale;
        // The imaginary part comes first.
        self.stream.read(|b| {
            out.extend(b.chunks_exact(4).map(|p| {
                let mut x = C32::new(s(&p[2..]), s(&p[..2]));
                if zero_if {
                    // The usual I/Q error of the receiver, from libairspyhf, and the DC part.
                    const PHASE: f32 = 0.00006;
                    const LEVEL: f32 = -0.0045;
                    x = C32::new((x.re + PHASE * x.im) * (1.0 + LEVEL), (x.im + PHASE * x.re) * (1.0 - LEVEL));
                    *mean += (x - *mean) * 1e-4;
                    x -= *mean;
                }
                x
            }))
        })
    }
    fn controls(&self) -> Vec<Control> {
        let steps: Vec<String> = self.steps.iter().map(|s| format!("{s:.0} dB")).collect();
        let mut c = vec![Control::switch("agc", "AGC", self.agc)];
        if self.agc {
            c.push(Control::choice("high", "AGC level", &["Low", "High"], usize::from(self.high)));
        } else {
            c.push(Control::choice("att", "Attenuator", &steps.iter().map(String::as_str).collect::<Vec<_>>(), self.att));
        }
        c.push(Control::switch("lna", "Preamplifier", self.lna));
        c
    }
    fn set(&mut self, key: &str, value: f64) -> Result<()> {
        let on = value > 0.5;
        match key {
            "agc" => {
                self.agc = on;
                self.v.out(AGC, u16::from(on), 0, &[])?;
                if on { Ok(()) } else { self.v.out(ATT, self.att as u16, 0, &[]) }
            }
            "high" => {
                self.high = on;
                self.v.out(THRESHOLD, u16::from(on), 0, &[])
            }
            "att" => {
                self.att = (value as usize).min(self.steps.len() - 1);
                self.v.out(ATT, self.att as u16, 0, &[])
            }
            "lna" => {
                self.lna = on;
                self.v.out(LNA, u16::from(on), 0, &[])
            }
            _ => Ok(()),
        }
    }
    fn lost(&self) -> u64 {
        self.stream.lost()
    }
}

impl Drop for HfPlus {
    fn drop(&mut self) {
        let _ = self.v.out(RECEIVE, 0, 0, &[]);
        self.stream.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_low_if_rate_is_first() {
        assert_eq!(choose(&[768_000, 384_000, 256_000, 192_000], &[0, 1, 1, 1]), (1, 384e3, true));
        assert_eq!(choose(&[1_475_000, 768_000, 650_000], &[0, 0, 1]), (2, 650e3, true));
        assert_eq!(choose(&[768_000], &[0]), (0, 768e3, false));
        assert_eq!(choose(&[912_000], &[0]), (0, 912e3, false));
    }

    #[test]
    fn the_frequency_remainder_has_a_sign() {
        assert_eq!(delta(&[8, 0, 1, 0]), 1000.0);
        assert_eq!(delta(&[8, 0, 0xff, 0xff]), -1000.0);
    }
}
