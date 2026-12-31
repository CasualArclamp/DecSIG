// made by CasualArclamp
//! HackRF, Airspy and SDRplay, with the drivers of DecDAB (same author).

use crate::{Control, Options, Radio, Result};
use decdab_io::{
    AirspyGains, AirspySettings, AirspySource, HackRfGains, HackRfSettings, HackRfSource, IqSource, SdrplayGains, SdrplaySettings,
    SdrplaySource,
};
use decsig_dsp::C32;

fn text(e: decdab_core::Error) -> String {
    // The messages name the first app of the driver.
    e.to_string().replace("DecDAB", "DecSIG")
}

/// `read` of the driver clears its buffer.
fn read(s: &mut impl IqSource, held: &mut Vec<C32>, out: &mut Vec<C32>) -> Result<()> {
    if s.read(held).map_err(text)? == 0 {
        return Err("it gives no samples".into());
    }
    out.extend_from_slice(held);
    Ok(())
}

pub struct HackRf {
    s: HackRfSource,
    held: Vec<C32>,
    ppm: f64,
}

impl HackRf {
    pub fn open(o: &Options) -> Result<Self> {
        let gains = HackRfGains { amp: false, lna_db: 24, vga_db: 20 };
        let s = HackRfSettings { center_hz: o.hz.max(1e6) as u64, sample_rate: o.rate() as u32, gains };
        Ok(Self { s: HackRfSource::open(s).map_err(text)?, held: vec![], ppm: 0.0 })
    }
}

impl Radio for HackRf {
    fn name(&self) -> String {
        "HackRF".into()
    }
    fn rate(&self) -> f64 {
        self.s.sample_rate()
    }
    fn range(&self) -> (f64, f64) {
        (1e6, 6e9)
    }
    fn centre(&self) -> f64 {
        self.s.center_freq()
    }
    fn tune(&mut self, hz: f64) -> Result<()> {
        self.s.retune(hz.max(1e6)).map(|_| ()).map_err(text)
    }
    fn read(&mut self, out: &mut Vec<C32>) -> Result<()> {
        read(&mut self.s, &mut self.held, out)
    }
    fn controls(&self) -> Vec<Control> {
        let g = self.s.control().settings().gains;
        vec![
            Control::switch("amp", "Amplifier", g.amp),
            Control::slider("lna", "IF gain", [0.0, 40.0, 8.0], "dB", f64::from(g.lna_db)),
            Control::slider("vga", "Baseband gain", [0.0, 62.0, 2.0], "dB", f64::from(g.vga_db)),
            Control::slider("ppm", "Correction", [-100.0, 100.0, 0.5], "ppm", self.ppm),
        ]
    }
    fn set(&mut self, key: &str, value: f64) -> Result<()> {
        let c = self.s.control();
        let mut g = c.settings().gains;
        match key {
            "amp" => g.amp = value > 0.5,
            "lna" => g.lna_db = value as u16,
            "vga" => g.vga_db = value as u16,
            "ppm" => {
                self.ppm = value;
                return c.set_ppm(value).map_err(text);
            }
            _ => return Ok(()),
        }
        c.set_gains(g).map_err(text)
    }
    fn lost(&self) -> u64 {
        self.s.control().overflows()
    }
}

pub struct Airspy {
    s: AirspySource,
    held: Vec<C32>,
    gain: u8,
    linear: bool,
}

impl Airspy {
    pub fn open(o: &Options) -> Result<Self> {
        if o.hz < 24e6 {
            return Err("this Airspy starts at 24 MHz. Connect an up-converter and set its frequency".into());
        }
        let s = AirspySettings { center_hz: o.hz as u64, gains: AirspyGains::linearity(12), ..Default::default() };
        Ok(Self { s: AirspySource::open(s).map_err(text)?, held: vec![], gain: 12, linear: true })
    }
}

impl Radio for Airspy {
    fn name(&self) -> String {
        "Airspy".into()
    }
    fn rate(&self) -> f64 {
        self.s.sample_rate()
    }
    fn range(&self) -> (f64, f64) {
        (24e6, 1.8e9)
    }
    fn centre(&self) -> f64 {
        self.s.center_freq()
    }
    fn tune(&mut self, hz: f64) -> Result<()> {
        self.s.retune(hz).map(|_| ()).map_err(text)
    }
    fn read(&mut self, out: &mut Vec<C32>) -> Result<()> {
        read(&mut self.s, &mut self.held, out)
    }
    fn controls(&self) -> Vec<Control> {
        vec![
            Control::choice("linear", "Gain for", &["Weak signals", "Strong signals"], usize::from(self.linear)),
            Control::slider("gain", "Gain", [0.0, 21.0, 1.0], "", f64::from(self.gain)),
        ]
    }
    fn set(&mut self, key: &str, value: f64) -> Result<()> {
        match key {
            "linear" => self.linear = value > 0.5,
            "gain" => self.gain = value as u8,
            _ => return Ok(()),
        }
        let g = if self.linear { AirspyGains::linearity(self.gain) } else { AirspyGains::sensitivity(self.gain) };
        self.s.control().set_gains(g).map_err(text)
    }
    fn lost(&self) -> u64 {
        self.s.control().overflows()
    }
}

pub struct SdrPlay {
    s: SdrplaySource,
    held: Vec<C32>,
}

impl SdrPlay {
    pub fn open(o: &Options) -> Result<Self> {
        let s = SdrplaySettings { center_hz: o.hz.max(1e3) as u64, sample_rate: o.rate() as u32, ..Default::default() };
        Ok(Self { s: SdrplaySource::open(s).map_err(text)?, held: vec![] })
    }
}

impl Radio for SdrPlay {
    fn name(&self) -> String {
        format!("SDRplay {}", self.s.control().info().model)
    }
    fn rate(&self) -> f64 {
        self.s.sample_rate()
    }
    fn range(&self) -> (f64, f64) {
        (1e3, 2e9)
    }
    fn centre(&self) -> f64 {
        self.s.center_freq()
    }
    fn tune(&mut self, hz: f64) -> Result<()> {
        self.s.retune(hz).map(|_| ()).map_err(text)
    }
    fn read(&mut self, out: &mut Vec<C32>) -> Result<()> {
        read(&mut self.s, &mut self.held, out)
    }
    fn controls(&self) -> Vec<Control> {
        let g = self.s.control().settings().gains;
        vec![
            Control::slider("lna", "RF reduction", [0.0, 27.0, 1.0], "step", f64::from(g.lna)),
            Control::slider("if", "IF reduction", [20.0, 59.0, 1.0], "dB", f64::from(g.gr)),
        ]
    }
    fn set(&mut self, key: &str, value: f64) -> Result<()> {
        let c = self.s.control();
        let g = c.settings().gains;
        let g = match key {
            "lna" => SdrplayGains { lna: value as u8, ..g },
            "if" => SdrplayGains { gr: value as u8, ..g },
            _ => return Ok(()),
        };
        c.set_gains(g).map_err(text)
    }
    fn lost(&self) -> u64 {
        self.s.control().overflows()
    }
}
