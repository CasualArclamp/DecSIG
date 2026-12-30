// made by CasualArclamp
//! Digital Radio Mondiale (ETSI ES 201 980), up to 10 kHz wide. The receiver is the
//! core of DecDRM. Each FAC block has a CRC, and some good blocks are the proof. The
//! audio is not decoded here: DecDRM does that.

use crate::{Found, Item, Out, Point, View};
use decdrm_core::fac::{ChannelParams, Fac, Interleaving, MscMode, SdcMode, ServiceParams};
use decdrm_core::mux::sdc::{EntityBody, Label, SdcEntity, encode_sdc_data};
use decdrm_core::mux::service::Ensemble;
use decdrm_core::params::SpectrumOccupancy;
use decdrm_core::rx::{InputFormat, Receiver, ReceiverConfig, ReceiverEvent};
use decdrm_core::tx::{
    Transmitter, TxConfig,
    output::{OutputConfig, OutputStage},
};
use decsig_dsp::{C32, FS, Rng, resample};

const RATE: f64 = 48_000.0;
/// The useful symbol time of the modes A to D in samples at 12 kHz.
const USEFUL: [usize; 4] = [288, 256, 176, 112];
/// Samples in one MSC frame of 400 ms at 48 kHz.
const FRAME: usize = 19_200;

/// The guard interval repeats a part of each symbol. This is the strongest repeat of the
/// four modes; other signals and noise give about 0.
fn repeat(x: &[C32]) -> f32 {
    let p = decsig_dsp::power(x) * x.len() as f32;
    USEFUL
        .iter()
        .map(|&d| x.iter().zip(&x[d.min(x.len())..]).map(|(a, b)| a * b.conj()).sum::<C32>().norm() / p.max(1e-20))
        .fold(0.0, f32::max)
}

pub fn test(x: &[C32]) -> Option<Found> {
    if x.len() < 24_000 || repeat(x) < 0.015 {
        return None;
    }
    let level = decsig_dsp::power(x).sqrt().max(1e-9).recip() * 0.1;
    let y: Vec<f32> = resample(x, FS, RATE, 5600.0, 700.0).iter().flat_map(|v| [v.re * level, v.im * level]).collect();
    let mut rx =
        Receiver::new(ReceiverConfig { input: InputFormat::Iq { swap: false }, channels: 2, auto_flip: true, ..Default::default() });
    let mut net = Ensemble::new();
    let (mut good, mut bad, mut channel) = (0, 0, None::<ChannelParams>);
    let (mut points, mut items) = (vec![], vec![]);
    let mut told: Vec<String> = vec![];
    for (i, part) in y.chunks(2 * FRAME).enumerate() {
        let t = (i + 1) as f64 * FRAME as f64 / RATE;
        let mut new = false;
        for e in rx.push(part) {
            match e {
                ReceiverEvent::Fac(f) => {
                    good += 1;
                    new = true;
                    channel = Some(f.channel);
                    net.update_fac(&f);
                }
                ReceiverEvent::FacError => bad += 1,
                ReceiverEvent::Sdc(b) if b.crc_ok => {
                    net.update_sdc(&b.data);
                }
                _ => {}
            }
        }
        for s in net.services().filter(|_| good >= 3) {
            let Some(id) = s.service_id() else { continue };
            let mut l = format!("Service {id:06X}");
            if let Some(n) = &s.label {
                l += &format!(" \"{n}\"");
            }
            if s.is_data() {
                l += ", data";
            }
            if let Some(a) = &s.audio {
                l += &format!(", {:?} audio {} Hz", a.codec, a.sample_rate_hz);
            }
            for w in [s.fac_language(), s.programme_type()].into_iter().flatten() {
                l += &format!(", {w}");
            }
            if !told.contains(&l) {
                told.push(l.clone());
                items.push(Item { t: t.min(x.len() as f64 / FS), out: Out::Line(l) });
            }
        }
        if new {
            let c = rx.msc_cells();
            let n = c.len().max(1) as f64;
            points.extend(
                c.iter().enumerate().map(|(k, v)| Point { t: t - 0.4 + 0.4 * k as f64 / n, v: C32::new(v.re as f32, v.im as f32) }),
            );
        }
    }
    let s = rx.status();
    let (Some(c), Some(mode), Some(hz)) = (channel, s.mode, s.dc_frequency_hz) else { return None };
    // The CRC has 8 bits: noise passes one block in 256.
    let proved = good >= 3 && good * 5 > bad;
    let qam = match c.msc_mode {
        MscMode::Qam16Sm => "16QAM",
        MscMode::Qam64Sm => "64QAM",
        _ => "64QAM hierarchical",
    };
    Some(Found {
        map: None,
        mode: "drm",
        proved,
        quality: (good as f32 / (good + bad).max(1) as f32).sqrt(),
        why: format!("{good} of {} control blocks have a correct CRC", good + bad),
        offset_hz: hz,
        baud: 0.0,
        detail: format!("Mode {mode}, {} kHz, {qam}, SNR {:.0} dB", c.occupancy.bandwidth_khz(), s.snr_db.unwrap_or(0.0)),
        view: View::Constellation,
        points,
        items,
    })
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    let msc_mode = if r.below(2) == 0 { MscMode::Qam16Sm } else { MscMode::Qam64Sm };
    let cfg = TxConfig { msc_mode, occupancy: SpectrumOccupancy::SO_3, ..Default::default() };
    let mut tx = Transmitter::new(cfg).expect("a valid layout");
    let mut out = OutputStage::new(tx.layout(), OutputConfig::iq(0.0)).expect("a valid output");
    let label = SdcEntity::new(false, EntityBody::Label(Label::new(0, "DecSIG test")));
    let sdc = encode_sdc_data(&[label], tx.sdc_capacity_bytes()).expect("a valid label").data;
    let fac = Fac {
        channel: ChannelParams {
            enhancement: false,
            frame_index: 0,
            afs_valid: false,
            occupancy: cfg.occupancy,
            interleaving: Interleaving::Long,
            msc_mode,
            sdc_mode: SdcMode::Qam16,
            num_audio: 1,
            num_data: 0,
            reconfiguration_index: 0,
            toggle: false,
        },
        service: ServiceParams {
            service_id: 0xDEC516,
            short_id: 0,
            audio_ca: false,
            language: 5,
            is_data: false,
            descriptor: 10,
            data_ca: false,
        },
    };
    let bits = tx.msc_capacity().total_bits();
    let mut y = vec![];
    for _ in 0..(secs / 0.4).ceil() as usize + 1 {
        let msc: Vec<u8> = (0..bits).map(|_| r.bit()).collect();
        let f = tx.fac_for_next_frame(&fac);
        let s = (tx.frame_index() == 0).then_some(sdc.as_slice());
        out.process(&tx.transmit_frame(&f, &msc, s).expect("a valid frame"), &mut y);
    }
    let y: Vec<C32> = y.chunks_exact(2).map(|v| C32::new(v[0], v[1])).collect();
    let mut x = resample(&y, RATE, FS, 5400.0, 500.0);
    x.truncate((secs * FS) as usize);
    let g = decsig_dsp::power(&x).sqrt().recip();
    x.iter_mut().for_each(|v| *v *= g);
    x
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn a_broadcast_gives_its_label() {
        let y = chan::pass(&generate(&mut Rng::new(4), 8.0), &chan::model("awgn").unwrap(), 20.0, 33.0, 3);
        let f = test(&y).expect("DRM");
        println!("{} | {} | {:.1} Hz | {:?} | {} points", f.why, f.detail, f.offset_hz, f.items, f.points.len());
        assert!(f.proved && (f.offset_hz - 33.0).abs() < 2.0);
        assert!(f.items.iter().any(|i| matches!(&i.out, Out::Line(l) if l.contains("DecSIG test"))));
        let noise: Vec<C32> = (0..96_000).scan(Rng::new(9), |r, _| Some(r.gauss())).collect();
        assert!(repeat(&noise) < 0.015);
    }
}
