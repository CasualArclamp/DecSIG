// made by CasualArclamp
//! RTL-SDR over USB, with HF reception.

use crate::rtl_chip::{Blog, Direct, ENDPOINT_IN, GAINS_DB10, Rtl2832, RtlBus, RtlGains, RtlSettings, TRANSFER_BYTES};
use crate::usb::{Stream, Vendor, claim};
use crate::{Control, Options, Radio, Result, rtl_chip};
use decdab_core::Error;
use decsig_dsp::C32;
use std::time::Duration;

/// The digital mixer is before the filter, thus direct sampling is good to the crystal frequency.
/// Below this limit the tuner does not receive.
pub const DIRECT_BELOW: f64 = 24e6;
/// Automatic, tuner, I input, Q input.
pub const PATHS: [&str; 4] = ["Automatic", "Tuner", "Direct I", "Direct Q"];

struct Bus(Vendor);

impl Bus {
    /// A Blog V4 on Windows refuses a write that is the first request after about 250 ms. It is
    /// good again after one read. All requests are register values, thus a second one is safe.
    fn again<T>(&self, f: impl Fn(&Vendor) -> Result<T>) -> decdab_core::Result<T> {
        f(&self.0)
            .or_else(|_| {
                self.0.get(0, 0x2000, 0x0100, 1)?;
                f(&self.0)
            })
            .map_err(Error::Other)
    }
}

impl RtlBus for Bus {
    fn control_out(&mut self, value: u16, index: u16, data: &[u8]) -> decdab_core::Result<()> {
        self.again(|v| v.out(0, value, index, data))
    }
    fn control_in(&mut self, value: u16, index: u16, len: u16) -> decdab_core::Result<Vec<u8>> {
        self.again(|v| v.get(0, value, index, len))
    }
    fn sleep(&mut self, d: Duration) {
        std::thread::sleep(d);
    }
}

pub struct Rtl {
    stream: Stream,
    chip: Rtl2832<Bus>,
    name: String,
    path: usize,
    digital: bool,
    ppm: f64,
}

/// The input for a frequency.
pub fn direct(path: usize, converter: bool, hz: f64) -> Direct {
    match path {
        2 => Direct::I,
        3 => Direct::Q,
        0 if !converter && hz < DIRECT_BELOW => Direct::Q,
        _ => Direct::Off,
    }
}

fn text(e: Error) -> String {
    e.to_string()
}

impl Rtl {
    pub fn open(o: &Options) -> Result<Self> {
        let (info, i) = claim("RTL-SDR", |v, p| rtl_chip::DEVICES.contains(&(v, p)))?;
        // Windows does not always give the maker of the Blog V4.
        let blog = match (info.manufacturer_string().unwrap_or("RTLSDRBlog"), info.product_string().unwrap_or("")) {
            ("RTLSDRBlog" | "", "Blog V4") => Blog::V4,
            ("RTLSDRBlog" | "", "Blog V4L") => Blog::V4l,
            _ => Blog::Other,
        };
        let name = info.product_string().unwrap_or("RTL-SDR").to_string();
        let mut chip = Rtl2832::open(Bus(Vendor { i: i.clone(), timeout: Duration::from_secs(1) }), blog).map_err(text)?;
        let s = RtlSettings { center_hz: 100_000_000, sample_rate: o.rate() as u32, gains: RtlGains { agc: false, db10: 297 }, ppm: 0.0 };
        chip.start(&s).map_err(text)?;
        let stream = Stream::start(&i, ENDPOINT_IN, 8, TRANSFER_BYTES, 64);
        let mut r = Self { stream, chip, name, path: 0, digital: false, ppm: 0.0 };
        r.tune(o.hz)?;
        Ok(r)
    }
}

impl Radio for Rtl {
    fn name(&self) -> String {
        let how = match self.chip.direct() {
            Direct::Off => "tuner",
            _ => "direct sampling",
        };
        format!("{} ({how})", self.name)
    }
    fn rate(&self) -> f64 {
        f64::from(self.chip.settings().sample_rate)
    }
    fn range(&self) -> (f64, f64) {
        match self.path {
            // The tuner code uses 0 Hz for "not tuned".
            2 | 3 => (1e3, 28.8e6),
            1 if !self.chip.has_converter() => (24e6, 1766e6),
            _ => (1e3, 1766e6),
        }
    }
    fn centre(&self) -> f64 {
        self.chip.settings().center_hz as f64
    }
    fn tune(&mut self, hz: f64) -> Result<()> {
        let d = direct(self.path, self.chip.has_converter(), hz);
        self.chip.set_direct(d).map_err(text)?;
        self.chip.set_center(hz.round() as u64).map_err(text)?;
        if d == Direct::Off && !self.chip.locked() {
            return Err(format!("the tuner has no lock at {:.3} MHz", hz / 1e6));
        }
        self.stream.moved();
        Ok(())
    }
    fn read(&mut self, out: &mut Vec<C32>) -> Result<()> {
        self.stream.read(|b| out.extend(b.chunks_exact(2).map(|p| C32::new(f32::from(p[0]) - 127.5, f32::from(p[1]) - 127.5) / 128.0)))
    }
    fn controls(&self) -> Vec<Control> {
        let g = self.chip.settings().gains;
        let i = GAINS_DB10.iter().position(|x| *x == g.db10).unwrap_or(0);
        let gains: Vec<String> = GAINS_DB10.iter().map(|g| format!("{:.1} dB", f64::from(*g) / 10.0)).collect();
        let mut v = vec![Control::choice("path", "HF input", &PATHS, self.path)];
        if self.chip.direct() == Direct::Off {
            v.push(Control::switch("agc", "Tuner AGC", g.agc));
            v.push(Control::choice("gain", "Gain", &gains.iter().map(String::as_str).collect::<Vec<_>>(), i));
        }
        v.push(Control::switch("digital", "Digital AGC", self.digital));
        v.push(Control::slider("ppm", "Correction", [-100.0, 100.0, 0.5], "ppm", self.ppm));
        v
    }
    fn set(&mut self, key: &str, value: f64) -> Result<()> {
        let mut g = self.chip.settings().gains;
        match key {
            "path" => {
                let hz = self.centre();
                self.path = value as usize;
                let (a, b) = self.range();
                return self.tune(hz.clamp(a, b));
            }
            "agc" => g.agc = value > 0.5,
            "gain" => g = RtlGains { agc: false, db10: GAINS_DB10[(value as usize).min(GAINS_DB10.len() - 1)] },
            "digital" => {
                self.digital = value > 0.5;
                return self.chip.set_digital_agc(self.digital).map_err(text);
            }
            "ppm" => {
                self.ppm = value;
                return self.chip.set_ppm(value).map_err(text);
            }
            _ => return Ok(()),
        }
        self.chip.set_gains(g).map_err(text)
    }
    fn lost(&self) -> u64 {
        self.stream.lost()
    }
}

impl Drop for Rtl {
    fn drop(&mut self) {
        self.stream.stop();
        let _ = self.chip.close();
    }
}
