// made by CasualArclamp
//! The mode library: one TOML file for each mode, compiled in from `library/`.

use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    #[serde(skip)]
    pub id: String,
    pub name: String,
    pub group: String,
    pub modulation: String,
    pub width_hz: f64,
    #[serde(default)]
    pub baud: Vec<f64>,
    #[serde(default)]
    pub shift_hz: Vec<f64>,
    /// The period of the autocorrelation peaks.
    pub frame_ms: Option<f64>,
    pub users: String,
    pub description: String,
    pub wiki: String,
    /// The wiki lists the signal as inactive. The network does not train on it.
    #[serde(default)]
    pub inactive: bool,
    /// The raw bits are coded or encrypted, so text in them is always false.
    #[serde(default)]
    pub coded: bool,
}

macro_rules! files {
    ($($id:literal)*) => { &[$(($id, include_str!(concat!("../../../library/", $id, ".toml")))),*] };
}

const FILES: &[(&str, &str)] = files!(
    "cw" "rtty" "psk31" "ft8" "sitor-b" "dsc" "ale-2g" "hfdl" "stanag-4285" "wefax"
    "mil-188-110" "stanag-4415" "stanag-4529" "stanag-4539" "sitor-a" "cis-50-50" "f06" "cis-12" "mil-188-110-16" "mil-188-110-39" "jt65"
    "ale-3g" "ale-4g" "link-11-slew" "link-11-clew" "link-22" "xsl" "stanag-5069" "panther-h" "codan-16" "jpn-fsk-8" "yakhta" "ru-fsk-7k" "chinese-64" "mhf-50" "cis-1200" "cis-3000" "cis-20" "cis-45" "cis-60" "cis-93" "cis-112" "cis-128" "cis-ofdm-121" "cis-mfsk-11" "cis-mfsk-16" "cis-mfsk-20" "cis-mfsk-21-13" "cis-mfsk-68" "crowd36" "cis-16" "cis-11" "cis-14" "cis-40-5" "cis-81-81" "cis-3x144" "cis-3xbaudot" "alis" "chn-4+4" "chn-ofdm-30" "skyofdm" "jpn-ofdm-30" "clover-ii" "clover-2000" "clover-2500" "cis-36-50" "drm"
    "pol-arq" "arq-e3" "arq-e" "arq-n" "arq-m2-242" "arq-m2-342" "arq-m4-242" "arq-m4-342" "si-fec" "fsk-async" "rum-fec" "stanag-4481" "hng-fec" "fec-a" "datawell-buoy" "dprk-fsk-600"
    "arq6-90" "arq6-98" "swed-arq" "packet-300" "packet-1200"
    "pluto-ii" "kontayner" "foghorn" "rothr" "jorn" "sunflower" "hft-fmcw" "superdarn" "hft-comb" "hft-ull" "vdsl2" "solar-mppt" "power-line" "chirpsounder" "oth-fmcw"
);

pub fn library() -> &'static [Entry] {
    static LIB: OnceLock<Vec<Entry>> = OnceLock::new();
    LIB.get_or_init(|| {
        FILES
            .iter()
            .map(|(id, text)| {
                let mut e: Entry = toml::from_str(text).unwrap_or_else(|e| panic!("library/{id}.toml: {e}"));
                e.id = (*id).to_string();
                e
            })
            .collect()
    })
}

pub fn entry(id: &str) -> Option<&'static Entry> {
    library().iter().find(|e| e.id == id)
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_mode_has_an_entry() {
        for m in decsig_modes::all() {
            assert!(super::entry(m.id).is_some(), "{}", m.id);
        }
    }
}
