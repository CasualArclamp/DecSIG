// made by CasualArclamp
//! The modes of DecSIG. Each mode has a generator, and a matched test that also
//! decodes. A test takes one channel at 12 kHz with the signal near 0 Hz.

pub mod ale;
pub mod ale3g;
pub mod ale4g;
pub mod ale_call;
pub mod alis;
pub mod arq;
pub mod blind;
pub mod burst;
pub mod chn30;
pub mod chn44;
pub mod cis;
pub mod cisfsk;
pub mod clover;
pub mod codes;
pub mod cw;
pub mod drm;
pub mod dsc;
pub mod fax;
pub mod fec;
pub mod fleet;
pub mod fsk;
pub mod ft8;
pub mod hfdl;
pub mod homeplug;
mod homeplug_tables;
pub mod link11;
pub mod link22;
pub mod m110a;
pub mod mfsk;
pub mod milfsk;
pub mod mppt;
pub mod ofdm;
pub mod packet;
pub mod packet_radio;
pub mod panther;
pub mod parallel;
pub mod plc;
pub mod probe;
pub mod psk31;
pub mod radar;
pub mod rls;
pub mod rtty;
pub mod s4285;
pub mod s4539;
pub mod sequences;
pub mod serial;
pub mod sitor;
pub mod tables;
pub mod telex;
pub mod twotone;
pub mod vdsl;

use decsig_dsp::{C32, Rng};

/// Which picture shows the symbols of a mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum View {
    #[default]
    Constellation,
    Eye,
    Envelope,
    Picture,
    /// `im` is the place in the period (0 to 1), `re` the frequency (-1 to 1 = 8 kHz).
    Sweep,
}

/// Something that a decoder gave, at `t` seconds of the input.
#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub t: f64,
    pub out: Out,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Out {
    /// Part of a running text.
    Text(String),
    /// One full message or call.
    Line(String),
    /// Bits from the air: the interleaver and the error correction are still on them.
    Bits(Vec<u8>),
    /// Bits after the error correction.
    Data(Vec<u8>),
    /// One line of a picture, black = 0.
    Row(Vec<u8>),
    /// An aircraft of a message.
    Plane(Box<fleet::Plane>),
}

/// One point of the symbol picture. Constellation: an equalised symbol.
/// Eye: `re` is the tone level (-1 to 1), `im` the place in the symbol pair (0 to 2).
/// Envelope: `re` is the level.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Point {
    pub t: f64,
    pub v: C32,
}

/// The result of a matched test.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub mode: &'static str,
    /// The test passed: a known sequence, a parity rule or a CRC agrees.
    pub proved: bool,
    /// 0 to 1: the share of the checks that passed.
    pub quality: f32,
    pub why: String,
    /// The centre of the signal against the centre of the channel.
    pub offset_hz: f64,
    pub baud: f64,
    pub detail: String,
    pub view: View,
    pub points: Vec<Point>,
    pub items: Vec<Item>,
    /// Radars only.
    pub map: Option<radar::Map>,
}

pub struct Mode {
    pub id: &'static str,
    /// Occupied width, Hz: the channel filter for the test.
    pub width: f64,
    /// At least this many seconds of signal for a fair test.
    pub seconds: f64,
    pub generate: fn(&mut Rng, f64) -> Vec<C32>,
    pub test: fn(&[C32]) -> Option<Found>,
}

pub fn all() -> &'static [Mode] {
    const M: &[Mode] = &[
        Mode { id: "cw", width: 200.0, seconds: 8.0, generate: cw::generate, test: cw::test },
        Mode { id: "rtty", width: 400.0, seconds: 8.0, generate: rtty::generate, test: rtty::test },
        Mode { id: "psk31", width: 80.0, seconds: 8.0, generate: psk31::generate, test: psk31::test },
        Mode { id: "ft8", width: 60.0, seconds: 13.0, generate: ft8::generate, test: ft8::test },
        Mode { id: "sitor-b", width: 300.0, seconds: 6.0, generate: sitor::generate, test: sitor::test },
        Mode { id: "dsc", width: 300.0, seconds: 7.0, generate: dsc::generate, test: dsc::test },
        Mode { id: "ale-2g", width: 2000.0, seconds: 3.0, generate: ale::generate, test: ale::test },
        Mode { id: "hfdl", width: 2400.0, seconds: 3.0, generate: hfdl::generate, test: hfdl::test },
        Mode { id: "stanag-4285", width: 2750.0, seconds: 3.0, generate: s4285::generate, test: s4285::test },
        Mode { id: "stanag-4529", width: 1400.0, seconds: 5.0, generate: s4285::generate_4529, test: s4285::test_4529 },
        Mode { id: "mil-188-110", width: 2750.0, seconds: 3.0, generate: m110a::generate, test: m110a::test },
        Mode { id: "stanag-4415", width: 2750.0, seconds: 4.0, generate: m110a::generate_4415, test: m110a::test_4415 },
        Mode { id: "stanag-4539", width: 2750.0, seconds: 4.0, generate: s4539::generate, test: s4539::test },
        Mode { id: "cis-12", width: 3300.0, seconds: 4.0, generate: parallel::generate_cis12, test: parallel::test_cis12 },
        Mode { id: "mil-188-110-16", width: 3300.0, seconds: 4.0, generate: parallel::generate_16, test: parallel::test_16 },
        Mode { id: "mil-188-110-39", width: 3300.0, seconds: 5.0, generate: parallel::generate_39, test: parallel::test_39 },
        Mode { id: "ale-3g", width: 2750.0, seconds: 2.0, generate: ale3g::generate, test: ale3g::test },
        Mode { id: "ale-4g", width: 2900.0, seconds: 2.0, generate: ale4g::generate, test: ale4g::test },
        Mode { id: "link-22", width: 2900.0, seconds: 1.5, generate: link22::generate, test: link22::test },
        Mode { id: "xsl", width: 2100.0, seconds: 3.0, generate: probe::xsl, test: probe::test_xsl },
        Mode { id: "stanag-5069", width: 2900.0, seconds: 4.0, generate: probe::s5069, test: probe::test_5069 },
        Mode { id: "panther-h", width: 2900.0, seconds: 4.0, generate: panther::generate, test: panther::test },
        Mode { id: "codan-16", width: 3300.0, seconds: 4.0, generate: parallel::generate_codan, test: parallel::test_codan },
        Mode { id: "jpn-fsk-8", width: 2600.0, seconds: 4.0, generate: milfsk::japan8, test: milfsk::test_japan8 },
        Mode { id: "yakhta", width: 400.0, seconds: 8.0, generate: milfsk::yakhta, test: milfsk::test_yakhta },
        Mode { id: "ru-fsk-7k", width: 120.0, seconds: 8.0, generate: milfsk::slow7k, test: milfsk::test_slow7k },
        Mode { id: "link-11-slew", width: 2750.0, seconds: 1.0, generate: link11::generate_slew, test: link11::test_slew },
        Mode { id: "link-11-clew", width: 2750.0, seconds: 3.0, generate: link11::generate_clew, test: link11::test_clew },
        Mode { id: "cis-1200", width: 1600.0, seconds: 3.0, generate: cis::generate_1200, test: cis::test_1200 },
        Mode { id: "cis-3000", width: 3600.0, seconds: 1.5, generate: cis::generate_3000, test: cis::test_3000 },
        Mode { id: "cis-20", width: 2800.0, seconds: 5.0, generate: ofdm::cis20, test: ofdm::test_20 },
        Mode { id: "cis-45", width: 3000.0, seconds: 5.0, generate: ofdm::cis45, test: ofdm::test_45 },
        Mode { id: "cis-60", width: 3000.0, seconds: 5.0, generate: ofdm::cis60, test: ofdm::test_60 },
        Mode { id: "cis-93", width: 3000.0, seconds: 5.0, generate: ofdm::cis93, test: ofdm::test_93 },
        Mode { id: "cis-112", width: 3000.0, seconds: 5.0, generate: ofdm::cis112, test: ofdm::test_112 },
        Mode { id: "cis-128", width: 3100.0, seconds: 5.0, generate: ofdm::cis128, test: ofdm::test_128 },
        Mode { id: "cis-ofdm-121", width: 3100.0, seconds: 5.0, generate: ofdm::ofdm121, test: ofdm::test_121 },
        Mode { id: "cis-mfsk-11", width: 2900.0, seconds: 5.0, generate: mfsk::mfsk11, test: mfsk::test_11 },
        Mode { id: "cis-mfsk-16", width: 2900.0, seconds: 5.0, generate: mfsk::mfsk16, test: mfsk::test_16 },
        Mode { id: "cis-mfsk-20", width: 900.0, seconds: 8.0, generate: mfsk::mfsk20, test: mfsk::test_20 },
        Mode { id: "cis-mfsk-21-13", width: 3200.0, seconds: 6.0, generate: mfsk::mfsk21, test: mfsk::test_21 },
        Mode { id: "cis-mfsk-68", width: 3300.0, seconds: 5.0, generate: mfsk::mfsk68, test: mfsk::test_68 },
        Mode { id: "chinese-64", width: 2700.0, seconds: 6.0, generate: mfsk::chinese64, test: mfsk::test_chinese },
        Mode { id: "mhf-50", width: 2400.0, seconds: 6.0, generate: mfsk::mhf50, test: mfsk::test_mhf },
        Mode { id: "crowd36", width: 1500.0, seconds: 8.0, generate: mfsk::crowd36, test: mfsk::test_crowd },
        Mode { id: "cis-16", width: 2700.0, seconds: 5.0, generate: ofdm::cis16, test: ofdm::test_16 },
        Mode { id: "cis-11", width: 1000.0, seconds: 6.0, generate: cisfsk::cis11, test: cisfsk::test_11 },
        Mode { id: "cis-14", width: 1000.0, seconds: 6.0, generate: cisfsk::cis14, test: cisfsk::test_14 },
        Mode { id: "cis-40-5", width: 800.0, seconds: 8.0, generate: cisfsk::cis40, test: cisfsk::test_40 },
        Mode { id: "cis-81-81", width: 900.0, seconds: 6.0, generate: cisfsk::cis81, test: cisfsk::test_81 },
        Mode { id: "cis-3x144", width: 2600.0, seconds: 5.0, generate: cisfsk::cis3x144, test: cisfsk::test_3x144 },
        Mode { id: "cis-3xbaudot", width: 2500.0, seconds: 5.0, generate: cisfsk::cis3xbaudot, test: cisfsk::test_3xbaudot },
        Mode { id: "cis-36-50", width: 500.0, seconds: 10.0, generate: telex::cis_36, test: telex::test_cis_36 },
        Mode { id: "drm", width: 10_000.0, seconds: 3.0, generate: drm::generate, test: drm::test },
        Mode { id: "wefax", width: 1200.0, seconds: 8.0, generate: fax::generate, test: fax::test },
        Mode { id: "pol-arq", width: 450.0, seconds: 8.0, generate: telex::pol_arq, test: telex::test_pol_arq },
        Mode { id: "cis-50-50", width: 700.0, seconds: 8.0, generate: telex::cis_50, test: telex::test_cis_50 },
        Mode { id: "arq-e3", width: 700.0, seconds: 8.0, generate: telex::arq_e3, test: telex::test_arq_e3 },
        Mode { id: "arq-m2-242", width: 600.0, seconds: 8.0, generate: telex::m2_242, test: telex::test_m2_242 },
        Mode { id: "si-fec", width: 600.0, seconds: 8.0, generate: telex::si_fec, test: telex::test_si_fec },
        Mode { id: "arq-m2-342", width: 600.0, seconds: 8.0, generate: telex::m2_342, test: telex::test_m2_342 },
        Mode { id: "arq-m4-242", width: 700.0, seconds: 6.0, generate: telex::m4_242, test: telex::test_m4_242 },
        Mode { id: "arq-m4-342", width: 700.0, seconds: 6.0, generate: telex::m4_342, test: telex::test_m4_342 },
        Mode { id: "arq-n", width: 600.0, seconds: 8.0, generate: telex::arq_n, test: telex::test_arq_n },
        Mode { id: "arq-e", width: 600.0, seconds: 8.0, generate: telex::arq_e, test: telex::test_arq_e },
        Mode { id: "fsk-async", width: 800.0, seconds: 8.0, generate: telex::fsk_async, test: telex::test_async },
        Mode { id: "sitor-a", width: 350.0, seconds: 8.0, generate: arq::sitor_a, test: arq::test_sitor_a },
        Mode { id: "arq6-90", width: 700.0, seconds: 6.0, generate: arq::arq6_90, test: arq::test_arq6_90 },
        Mode { id: "arq6-98", width: 700.0, seconds: 6.0, generate: arq::arq6_98, test: arq::test_arq6_98 },
        Mode { id: "swed-arq", width: 600.0, seconds: 8.0, generate: arq::swed, test: arq::test_swed },
        Mode { id: "packet-300", width: 500.0, seconds: 5.0, generate: packet_radio::generate_300, test: packet_radio::test_300 },
        Mode { id: "packet-1200", width: 2600.0, seconds: 3.0, generate: packet_radio::generate_1200, test: packet_radio::test_1200 },
        Mode { id: "alis", width: 600.0, seconds: 5.0, generate: alis::generate, test: alis::test },
        Mode { id: "chn-4+4", width: 2900.0, seconds: 4.0, generate: chn44::generate, test: chn44::test },
        Mode { id: "chn-ofdm-30", width: 2900.0, seconds: 4.0, generate: chn30::make, test: chn30::test },
        Mode { id: "skyofdm", width: 2900.0, seconds: 7.0, generate: ofdm::sky28, test: ofdm::test_sky },
        Mode { id: "jpn-ofdm-30", width: 2900.0, seconds: 7.0, generate: ofdm::jpn30, test: ofdm::test_jpn30 },
        Mode { id: "clover-ii", width: 1000.0, seconds: 4.0, generate: clover::clover_ii, test: clover::test_ii },
        Mode { id: "clover-2000", width: 2800.0, seconds: 4.0, generate: clover::clover_2000, test: clover::test_2000 },
        Mode { id: "clover-2500", width: 3200.0, seconds: 4.0, generate: clover::clover_2500, test: clover::test_2500 },
        Mode { id: "pluto-ii", width: 9000.0, seconds: 5.0, generate: radar::pluto, test: radar::test_pluto },
        Mode { id: "kontayner", width: 9000.0, seconds: 5.0, generate: radar::kontayner, test: radar::test_kontayner },
        Mode { id: "foghorn", width: 9000.0, seconds: 5.0, generate: radar::foghorn, test: radar::test_foghorn },
        Mode { id: "rothr", width: 8200.0, seconds: 5.0, generate: radar::rothr, test: radar::test_rothr },
        Mode { id: "jorn", width: 9000.0, seconds: 5.0, generate: radar::jorn, test: radar::test_jorn },
        Mode { id: "sunflower", width: 9000.0, seconds: 5.0, generate: radar::sunflower, test: radar::test_sunflower },
        Mode { id: "hft-fmcw", width: 9000.0, seconds: 5.0, generate: radar::hft, test: radar::test_hft },
        Mode { id: "hft-comb", width: 9000.0, seconds: 5.0, generate: radar::comb_make, test: radar::test_comb },
        Mode { id: "superdarn", width: 9000.0, seconds: 5.0, generate: radar::superdarn, test: radar::test_darn },
        Mode { id: "chirpsounder", width: 9000.0, seconds: 5.0, generate: radar::chirp, test: radar::test_chirp },
        Mode { id: "oth-fmcw", width: 9000.0, seconds: 5.0, generate: radar::oth, test: radar::test_oth },
    ];
    M
}

pub fn mode(id: &str) -> Option<&'static Mode> {
    all().iter().find(|m| m.id == id)
}
