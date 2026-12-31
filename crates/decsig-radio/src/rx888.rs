// made by CasualArclamp
//! RX-888 (first model and MkII): 16-bit real samples of all of HF.
//!
//! No RX-888 was available for a test. The facts come from three independent open programs:
//! ka9q-radio (Phil Karn, KA9Q), rx888_stream (Ruslan Migirov) and ExtIO_sddc (Oscar Steila,
//! IK1XPV). The code is new.
//!
//! The receiver has no program when it starts, thus the host sends it. The program file contains
//! parts of the Cypress FX3 SDK, whose licence does not agree with the GPL. DecSIG does not have
//! the file: the user selects it.

use crate::usb::{Stream, Vendor, claim};
use crate::{Control, Options, Radio, Result};
use decsig_dsp::C32;
use std::time::{Duration, Instant};

pub const VID: u16 = 0x04b4;
pub const BOOT: u16 = 0x00f3;
pub const RUN: u16 = 0x00f1;

const LOAD: u8 = 0xa0;
const START: u8 = 0xaa;
const STOP: u8 = 0xab;
const TEST: u8 = 0xac;
const GPIO: u8 = 0xad;
const ADC: u8 = 0xb2;
const ARGUMENT: u8 = 0xb6;
const TUNER_OFF: u8 = 0xb8;
const ATTENUATOR: u16 = 10;
const VGA: u16 = 11;

const DITHER: u32 = 1 << 6;
const RANDOM: u32 = 1 << 7;
/// First model: 0 dB = bit 14, 10 dB = bits 13 and 14, 20 dB = bit 13.
const STEPS: [u32; 3] = [1 << 14, 3 << 13, 1 << 13];

/// A program for the FX3 chip: blocks of (address, bytes), and the start address.
#[derive(Debug, PartialEq)]
pub struct Firmware {
    pub blocks: Vec<(u32, Vec<u8>)>,
    pub entry: u32,
}

/// Read a firmware file and check it.
pub fn firmware(b: &[u8]) -> Result<Firmware> {
    let bad = |t: &str| Err(format!("the RX-888 firmware file is not correct: {t}"));
    if b.len() < 16 || b[..2] != *b"CY" || b[3] != 0xb0 {
        return bad("it is not an FX3 image");
    }
    let word = |at: usize| b.get(at..at + 4).map(|w| u32::from_le_bytes(w.try_into().unwrap()));
    let (mut at, mut sum, mut blocks) = (4, 0u32, vec![]);
    loop {
        let (Some(n), Some(addr)) = (word(at), word(at + 4)) else { return bad("it is too short") };
        at += 8;
        if n == 0 {
            return match word(at) {
                Some(s) if s == sum && !blocks.is_empty() => Ok(Firmware { blocks, entry: addr }),
                _ => bad("the check sum is wrong"),
            };
        }
        let Some(d) = (n as usize).checked_mul(4).and_then(|n| b.get(at..at.checked_add(n)?)) else {
            return bad("it is too short");
        };
        sum = d.chunks_exact(4).fold(sum, |s, w| s.wrapping_add(u32::from_le_bytes(w.try_into().unwrap())));
        blocks.push((addr, d.to_vec()));
        at += d.len();
    }
}

fn upload(o: &Options) -> Result<()> {
    let path = o.file.as_ref().ok_or(
        "the RX-888 needs its firmware file. Select SDDC_FX3.img (all models, from the ExtIO_sddc project) or the image of the rx888-firmware project (MkII only)",
    )?;
    let f = firmware(&std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?)?;
    let (_, i) = claim("RX-888", |v, p| (v, p) == (VID, BOOT))?;
    let v = Vendor { i, timeout: Duration::from_secs(2) };
    let split = |a: u32| (a as u16, (a >> 16) as u16);
    for (addr, d) in &f.blocks {
        for (k, c) in d.chunks(4096).enumerate() {
            let (lo, hi) = split(addr + 4096 * k as u32);
            v.out(LOAD, lo, hi, c)?;
            if v.get(LOAD, lo, hi, c.len() as u16)? != c {
                return Err("the RX-888 did not store its firmware correctly".into());
            }
        }
    }
    let (lo, hi) = split(f.entry);
    // The receiver goes off the bus at this moment, thus an error here is usual.
    let _ = v.out(LOAD, lo, hi, &[]);
    drop(v);
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(8) {
        std::thread::sleep(Duration::from_millis(250));
        if present(RUN) {
            std::thread::sleep(Duration::from_millis(300));
            return Ok(());
        }
    }
    Err("the RX-888 did not start its firmware. Disconnect it and connect it again".into())
}

fn present(pid: u16) -> bool {
    nusb::list_devices().is_ok_and(|mut l| l.any(|d| (d.vendor_id(), d.product_id()) == (VID, pid)))
}

/// The AD8370 code for a gain in dB: (code, true gain).
fn vga(db: f64) -> (u8, f64) {
    let v = 10f64.powf(db / 20.0);
    let (low, high) = (0.055_744, 0.055_744 * 7.079_458);
    let (step, bit) = if v > 127.0 * low { (high, 0x80) } else { (low, 0) };
    let c = (v / step).round().clamp(1.0, 127.0);
    (c as u8 | bit, 20.0 * (c * step).log10())
}

/// Undo the output randomizer of the ADC.
fn plain(x: i16) -> i16 {
    x ^ (-2 * (x & 1))
}

pub struct Rx888 {
    v: Vendor,
    stream: Stream,
    second: bool,
    clock: f64,
    gpio: u32,
    att: f64,
    gain: f64,
}

impl Rx888 {
    pub fn open(o: &Options) -> Result<Self> {
        if !present(RUN) {
            if !present(BOOT) {
                return Err("no RX-888 is connected".into());
            }
            upload(o)?;
        }
        let (info, i) = claim("RX-888", |v, p| (v, p) == (VID, RUN))?;
        if info.speed().is_some_and(|s| s < nusb::Speed::Super) {
            return Err("the RX-888 is on a USB 2 port. Connect it to a USB 3 port".into());
        }
        // The clock command can take more than one second.
        let v = Vendor { i, timeout: Duration::from_secs(5) };
        let zero = [0u8; 4];
        let _ = v.out(STOP, 0, 0, &zero);
        let second = match v.get(TEST, 0, 0, 4)?.first() {
            Some(3) => false,
            Some(4) => true,
            m => return Err(format!("this is not an RX-888 or RX-888 MkII (model {m:?})")),
        };
        // Firmware without the VHF tuner refuses this.
        let _ = v.out(TUNER_OFF, 0, 0, &zero);
        let clock = o.rate();
        let gpio = DITHER | RANDOM;
        let (att, gain) = (0.0, if second { 10.0 } else { 0.0 });
        let mut r = Self { stream: Stream::none(), v, second, clock, gpio, att, gain };
        r.levels()?;
        r.v.out(ADC, 0, 0, &(clock as u32).to_le_bytes())?;
        let _ = r.v.i.clear_halt(0x81);
        // The transfers wait before the receiver starts.
        r.stream = Stream::start(&r.v.i, 0x81, 32, 1 << 17, 256);
        std::thread::sleep(Duration::from_millis(50));
        r.v.out(START, 0, 0, &zero)?;
        r.stream.moved();
        Ok(r)
    }

    fn levels(&mut self) -> Result<()> {
        let step = if self.second { 0 } else { STEPS[(self.att / 10.0).round().clamp(0.0, 2.0) as usize] };
        self.v.out(GPIO, 0, 0, &(self.gpio | step).to_le_bytes())?;
        if self.second {
            self.v.out(ARGUMENT, (self.att * 2.0).round() as u16, ATTENUATOR, &[0])?;
            self.v.out(ARGUMENT, u16::from(vga(self.gain).0), VGA, &[0])?;
        }
        Ok(())
    }
}

impl Radio for Rx888 {
    fn name(&self) -> String {
        if self.second { "RX-888 MkII".into() } else { "RX-888".into() }
    }
    fn rate(&self) -> f64 {
        self.clock
    }
    fn real(&self) -> bool {
        true
    }
    fn range(&self) -> (f64, f64) {
        (0.0, 0.0)
    }
    fn centre(&self) -> f64 {
        0.0
    }
    fn tune(&mut self, _hz: f64) -> Result<()> {
        Ok(())
    }
    fn read(&mut self, out: &mut Vec<C32>) -> Result<()> {
        let s = |b: &[u8]| f32::from(plain(i16::from_le_bytes([b[0], b[1]]))) / 32768.0;
        self.stream.read(|b| out.extend(b.chunks_exact(4).map(|p| C32::new(s(&p[..2]), s(&p[2..])))))
    }
    fn controls(&self) -> Vec<Control> {
        let mut c = vec![];
        if self.second {
            c.push(Control::slider("gain", "Gain", [-10.0, 34.0, 1.0], "dB", self.gain));
            c.push(Control::slider("att", "Attenuator", [0.0, 31.5, 0.5], "dB", self.att));
        } else {
            c.push(Control::slider("att", "Attenuator", [0.0, 20.0, 10.0], "dB", self.att));
        }
        c.push(Control::switch("dither", "Dither", self.gpio & DITHER != 0));
        c
    }
    fn set(&mut self, key: &str, value: f64) -> Result<()> {
        match key {
            "gain" => self.gain = value,
            "att" => self.att = value,
            "dither" => self.gpio = if value > 0.5 { self.gpio | DITHER } else { self.gpio & !DITHER },
            _ => return Ok(()),
        }
        self.levels()
    }
    fn lost(&self) -> u64 {
        self.stream.lost()
    }
}

impl Drop for Rx888 {
    fn drop(&mut self) {
        let _ = self.v.out(STOP, 0, 0, &[0; 4]);
        self.stream.stop();
        // A slow clock keeps the receiver cool.
        let _ = self.v.out(ADC, 0, 0, &10_000_000u32.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image() -> Vec<u8> {
        let mut b = b"CY\x1c\xb0".to_vec();
        let mut put = |w: &[u32]| w.iter().for_each(|w| b.extend(w.to_le_bytes()));
        put(&[2, 0x100, 0xffff_fff0, 0x20, 1, 0x4000_0000, 5, 0, 0x4001_2cfc, 0x15]);
        b
    }

    #[test]
    fn the_firmware_file_is_checked() {
        let f = firmware(&image()).unwrap();
        assert_eq!((f.entry, f.blocks.len(), f.blocks[1].0), (0x4001_2cfc, 2, 0x4000_0000));
        let mut b = image();
        b[12] ^= 1;
        assert!(firmware(&b).unwrap_err().contains("check sum"));
        for n in 0..image().len() {
            assert!(firmware(&image()[..n]).is_err());
        }
        // A length that does not fit in the file.
        let mut b = image();
        b[4..8].fill(0xff);
        assert!(firmware(&b).is_err());
    }

    #[test]
    fn gain_codes() {
        // ka9q-radio uses code 8 of the high range for 10 dB. The low range has smaller steps there.
        assert_eq!(vga(10.0).0, 57);
        assert!((20.0 * (8.0f64 * 0.055_744 * 7.079_458).log10() - 10.0).abs() < 0.1);
        assert!(vga(20.0).0 & 0x80 != 0);
        assert!((-10..=34).all(|g| (vga(f64::from(g)).1 - f64::from(g)).abs() < 1.2));
        assert_eq!(vga(-10.0).0, 6);
    }

    #[test]
    fn the_randomizer_is_undone() {
        for x in [0i16, 1, -1, 1234, 1235, -32768, 32767] {
            let sent = if x & 1 == 1 { x ^ -2 } else { x };
            assert_eq!(plain(sent), x);
        }
    }
}
