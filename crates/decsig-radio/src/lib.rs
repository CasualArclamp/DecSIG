// made by CasualArclamp
//! The receivers of DecSIG.
//!
//! Each receiver is a [`Radio`]: a stream of samples, a frequency, and a list of controls that
//! the window can draw without knowledge of the receiver. DecSIG only receives, and it never
//! switches the antenna power (bias tee) of a receiver on.

mod hfplus;
mod net;
mod rtl;
// The chip code is a copy from DecDAB, and it keeps its shape.
#[allow(dead_code)]
mod rtl_chip;
mod rx888;
mod shared;
mod sim;
mod usb;

pub use rx888::{Firmware, firmware};

use decsig_dsp::C32;
use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Slider {
        min: f64,
        max: f64,
        step: f64,
        unit: &'static str,
    },
    /// The value is the number of the selected text.
    Choice(Vec<String>),
    Switch,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub key: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    pub value: f64,
}

impl Control {
    fn slider(key: &'static str, name: &'static str, range: [f64; 3], unit: &'static str, value: f64) -> Self {
        Self { key, name, kind: Kind::Slider { min: range[0], max: range[1], step: range[2], unit }, value }
    }
    fn switch(key: &'static str, name: &'static str, on: bool) -> Self {
        Self { key, name, kind: Kind::Switch, value: f64::from(u8::from(on)) }
    }
    fn choice(key: &'static str, name: &'static str, of: &[&str], value: usize) -> Self {
        Self { key, name, kind: Kind::Choice(of.iter().map(|s| s.to_string()).collect()), value: value as f64 }
    }
}

pub trait Radio: Send {
    fn name(&self) -> String;
    /// Samples each second. Real samples count one at a time.
    fn rate(&self) -> f64;
    /// Real samples: the band starts at 0 Hz, and one `C32` holds two samples.
    fn real(&self) -> bool {
        false
    }
    /// The limits of [`Radio::tune`], Hz.
    fn range(&self) -> (f64, f64);
    /// The true frequency of the band centre, Hz. For real samples: the frequency of 0 Hz.
    fn centre(&self) -> f64;
    fn tune(&mut self, hz: f64) -> Result<()>;
    /// Wait for the next block and add it to `out`.
    fn read(&mut self, out: &mut Vec<C32>) -> Result<()>;
    fn controls(&self) -> Vec<Control>;
    fn set(&mut self, key: &str, value: f64) -> Result<()>;
    /// Blocks that did not get to the decoder in time.
    fn lost(&self) -> u64 {
        0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Model {
    #[default]
    RtlSdr,
    Rx888,
    AirspyHf,
    Airspy,
    HackRf,
    SdrPlay,
    RtlTcp,
    SdrPp,
    /// A recording in a simulated band, for tests.
    Test,
}

impl Model {
    pub const ALL: [Self; 8] =
        [Self::RtlSdr, Self::Rx888, Self::AirspyHf, Self::Airspy, Self::HackRf, Self::SdrPlay, Self::RtlTcp, Self::SdrPp];

    pub fn name(self) -> &'static str {
        match self {
            Self::RtlSdr => "RTL-SDR",
            Self::Rx888 => "RX-888",
            Self::AirspyHf => "Airspy HF+",
            Self::Airspy => "Airspy R2, Mini, HydraSDR",
            Self::HackRf => "HackRF",
            Self::SdrPlay => "SDRplay RSP",
            Self::RtlTcp => "rtl_tcp server",
            Self::SdrPp => "SDR++ server",
            Self::Test => "Test band",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::RtlSdr => "rtlsdr",
            Self::Rx888 => "rx888",
            Self::AirspyHf => "airspyhf",
            Self::Airspy => "airspy",
            Self::HackRf => "hackrf",
            Self::SdrPlay => "sdrplay",
            Self::RtlTcp => "rtltcp",
            Self::SdrPp => "sdrpp",
            Self::Test => "test",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().chain([Self::Test]).find(|m| m.key() == s)
    }

    /// The receiver is on a different computer.
    pub fn network(self) -> bool {
        matches!(self, Self::RtlTcp | Self::SdrPp)
    }

    /// The sample rates to select from, and the usual one first.
    pub fn rates(self) -> &'static [f64] {
        match self {
            Self::RtlSdr | Self::RtlTcp => &[2.048e6, 1.024e6, 2.4e6],
            Self::Rx888 => &[64e6, 32e6, 128e6],
            Self::HackRf => &[8e6, 4e6, 10e6, 16e6, 20e6],
            Self::SdrPlay => &[2e6, 4e6, 6e6, 8e6, 10e6],
            // The device or the server gives the rate.
            Self::AirspyHf | Self::Airspy | Self::SdrPp => &[],
            Self::Test => &[2.048e6, 64e6],
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    pub model: Model,
    /// The first frequency, Hz.
    pub hz: f64,
    /// 0 = the usual one.
    pub rate: f64,
    /// host:port of a server.
    pub address: String,
    /// The RX-888 firmware file, or the recording of the test band.
    pub file: Option<PathBuf>,
    /// The frequency of an external up-converter, Hz. 0 = none.
    pub converter: f64,
}

impl Options {
    fn rate(&self) -> f64 {
        if self.rate > 0.0 { self.rate } else { self.model.rates().first().copied().unwrap_or(0.0) }
    }
}

/// Open a receiver and start its stream.
pub fn open(o: &Options) -> Result<Box<dyn Radio>> {
    let inner = Options { hz: o.hz + o.converter, ..o.clone() };
    let r: Box<dyn Radio> = match o.model {
        Model::RtlSdr => Box::new(rtl::Rtl::open(&inner)?),
        Model::Rx888 => return Ok(Box::new(rx888::Rx888::open(o)?)),
        Model::AirspyHf => Box::new(hfplus::HfPlus::open(&inner)?),
        Model::Airspy => Box::new(shared::Airspy::open(&inner)?),
        Model::HackRf => Box::new(shared::HackRf::open(&inner)?),
        Model::SdrPlay => Box::new(shared::SdrPlay::open(&inner)?),
        Model::RtlTcp => Box::new(net::RtlTcp::open(&inner)?),
        Model::SdrPp => Box::new(net::SdrPp::open(&inner)?),
        Model::Test => return Ok(Box::new(sim::Sim::open(o)?)),
    };
    Ok(if o.converter == 0.0 { r } else { Box::new(Converted { r, up: o.converter }) })
}

/// The USB receivers that are connected now. An SDRplay does not show here: its own service has it.
pub fn connected() -> Vec<Model> {
    let Ok(all) = nusb::list_devices() else { return vec![] };
    let mut v: Vec<Model> = all
        .filter_map(|d| {
            let id = (d.vendor_id(), d.product_id());
            match id {
                _ if rtl_chip::DEVICES.contains(&id) => Some(Model::RtlSdr),
                (rx888::VID, rx888::BOOT | rx888::RUN) => Some(Model::Rx888),
                (hfplus::VID, hfplus::PID) => Some(Model::AirspyHf),
                (0x1d50, 0x60a1) | (0x38af, 0x0001) => Some(Model::Airspy),
                (0x1d50, 0x6089 | 0x604b | 0xcc15) => Some(Model::HackRf),
                (0x1df7, _) => Some(Model::SdrPlay),
                _ => None,
            }
        })
        .collect();
    v.dedup();
    v
}

/// A receiver behind an up-converter: HF is at `up` + the frequency.
struct Converted {
    r: Box<dyn Radio>,
    up: f64,
}

impl Radio for Converted {
    fn name(&self) -> String {
        self.r.name()
    }
    fn rate(&self) -> f64 {
        self.r.rate()
    }
    fn range(&self) -> (f64, f64) {
        let (a, b) = self.r.range();
        ((a - self.up).max(0.0), (b - self.up).max(0.0))
    }
    fn centre(&self) -> f64 {
        self.r.centre() - self.up
    }
    fn tune(&mut self, hz: f64) -> Result<()> {
        self.r.tune(hz + self.up)
    }
    fn read(&mut self, out: &mut Vec<C32>) -> Result<()> {
        self.r.read(out)
    }
    fn controls(&self) -> Vec<Control> {
        self.r.controls()
    }
    fn set(&mut self, key: &str, value: f64) -> Result<()> {
        self.r.set(key, value)
    }
    fn lost(&self) -> u64 {
        self.r.lost()
    }
}
