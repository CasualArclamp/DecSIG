// made by CasualArclamp
//! Reads the frame headers of a power-line network from the full band of a radio, next to the
//! analyser. It takes a part of each second, and a short one when the line has much traffic.

use crate::identify::{CHANNEL, Candidate, Report, State};
use crate::library::entry;
use crate::measure::measure;
use decsig_dsp::C32;
use decsig_dsp::wide::Wide;
use decsig_modes::homeplug::{ENOUGH, Kind, LEAST, Reader, Slice, TONE};
use decsig_modes::{Found, View};
use std::collections::{BTreeSet, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The time between two parts, and the longest and the shortest part, s.
const EACH: f64 = 1.0;
const MOST: f64 = 0.5;
const SHORTEST: f64 = 0.08;
/// The work for one second of signal, s.
const WORK: f64 = 0.25;
/// Headers from this time give the name, s, and the least number of them.
const PROOF: f64 = 5.0;
const ENOUGH_HEADERS: usize = 3;

/// The full band of the radio, as it arrives.
#[derive(Default)]
pub struct Raw {
    x: Vec<C32>,
    /// The samples that the reader wants. 0 = it has a full part.
    want: usize,
    rate: f64,
    real: bool,
    centre: f64,
    t: f64,
}

#[derive(Default)]
pub struct Network {
    raw: Mutex<Raw>,
    /// The parts of the last seconds.
    last: Mutex<VecDeque<Slice>>,
}

impl Network {
    /// Samples of the radio. `t` is the time of the first one.
    pub fn push(&self, x: &[C32], rate: f64, real: bool, centre: f64, t: f64) {
        let mut r = self.raw.lock().unwrap();
        if r.want == 0 {
            return;
        }
        if r.x.is_empty() || (r.rate, r.centre) != (rate, centre) {
            r.x.clear();
            (r.rate, r.real, r.centre, r.t) = (rate, real, centre, t);
        }
        let n = (r.want - r.x.len().min(r.want)).min(x.len());
        r.x.extend_from_slice(&x[..n]);
    }

    /// The frequency moved: the old samples and headers are from a different band.
    pub fn clear(&self) {
        self.raw.lock().unwrap().x.clear();
        self.last.lock().unwrap().clear();
    }

    /// Read until `stop`. Each part goes to `out`. `dial` gives the frequency of the channel, Hz.
    pub fn run(&self, rate: f64, real: bool, stop: &AtomicBool, dial: impl Fn() -> f64, out: impl Fn(Slice)) {
        // Two real samples are in one value.
        if (if real { rate / 2.0 } else { rate }) < LEAST {
            return;
        }
        let flow = if real { rate / 2.0 } else { rate };
        let mut reader = Reader::default();
        let mut long = 0.2;
        while !stop.load(Ordering::Relaxed) {
            let round = Instant::now();
            self.raw.lock().unwrap().want = (long * flow) as usize;
            let raw = loop {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
                let mut r = self.raw.lock().unwrap();
                if r.x.len() >= r.want {
                    r.want = 0;
                    break std::mem::take(&mut *r);
                }
            };
            let clock = Instant::now();
            let mut part = raw;
            if real || part.rate > 1.3 * ENOUGH {
                part = cut(&part, dial());
            }
            if let Some(s) = reader.read(&part.x, part.rate, part.centre, part.t) {
                let mut last = self.last.lock().unwrap();
                last.push_back(Slice { level: Default::default(), ..s.clone() });
                while last.front().is_some_and(|l| l.t < s.t - PROOF || l.t > s.t) {
                    last.pop_front();
                }
                drop(last);
                out(s);
            }
            // Much traffic is much work: then a shorter part is sufficient.
            let cost = clock.elapsed().as_secs_f64();
            long = (long * (WORK / cost.max(1e-3)).clamp(0.5, 1.5)).clamp(SHORTEST, MOST);
            while round.elapsed().as_secs_f64() < EACH && !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    /// The name from the headers, for a box at `hz` in a channel `x`. Nothing = there are too few
    /// headers, or a different signal is stronger at the box.
    pub fn report(&self, now: f64, hz: f64, x: impl FnOnce() -> Vec<C32>, rate: f64, centre: f64) -> Option<Report> {
        let last = self.last.lock().unwrap();
        let fresh: Vec<&Slice> = last.iter().filter(|s| now - s.t < PROOF + EACH).collect();
        let count: usize = fresh.iter().map(|s| s.headers.len()).sum();
        if count < ENOUGH_HEADERS {
            return None;
        }
        // 6 dB over the calm line at the two tones next to the box.
        let near: Vec<f32> = fresh
            .iter()
            .filter(|s| !s.headers.is_empty())
            .flat_map(|s| s.tones.iter().zip(&s.over))
            .filter(|(f, _)| (*f - hz).abs() < TONE)
            .map(|(_, o)| *o)
            .collect();
        if near.is_empty() || near.iter().sum::<f32>() / (near.len() as f32) < 4.0 {
            return None;
        }
        let headers = || fresh.iter().flat_map(|s| &s.headers);
        let list = |v: BTreeSet<u8>| v.iter().map(u8::to_string).collect::<Vec<_>>().join(", ");
        let nets = list(headers().map(|h| h.network).collect());
        let nodes: BTreeSet<u8> = headers().flat_map(|h| [h.from, h.to]).flatten().filter(|n| !matches!(n, 0 | 255)).collect();
        let beacons = headers().filter(|h| h.kind == Kind::Beacon).count();
        let mut detail = format!("HomePlug AV, network {nets}");
        if !nodes.is_empty() {
            detail += &format!(", adapters {}", list(nodes));
        }
        let e = entry("power-line")?;
        let why = format!(
            "{count} frame headers with a correct CRC-24 in the last {PROOF:.0} s, {beacons} of them beacons. The data is encrypted."
        );
        let found = Found {
            mode: "power-line",
            proved: true,
            quality: 1.0,
            why: why.clone(),
            detail,
            view: View::Constellation,
            ..Default::default()
        };
        drop(last);
        let mut measured = measure(&decsig_dsp::channel(&x(), rate, centre, CHANNEL));
        (measured.centre_hz, measured.width_hz) = (0.0, e.width_hz);
        let candidates = vec![Candidate { entry: e, score: 1.0, state: State::Proved, why }];
        Some(Report { state: State::Proved, candidates, measured, found: Some(found) })
    }
}

/// A part of a wider band, round `dial`.
fn cut(r: &Raw, dial: f64) -> Raw {
    let (low, high) = if r.real { (0.0, r.rate / 2.0) } else { (r.centre - r.rate / 2.0, r.centre + r.rate / 2.0) };
    let half = ENOUGH / 2.0;
    // Steps of 0.5 MHz, so that a small move of the dial does not start the reader again.
    let centre = ((dial / 5e5).round() * 5e5).clamp(low + half, (high - half).max(low + half));
    let mut w = Wide::new(r.rate, r.real, ENOUGH, 1.0);
    w.set_centre(if r.real { centre } else { centre - r.centre });
    let mut x = vec![];
    w.push(&r.x, &mut x);
    Raw { x, want: 0, rate: w.out_rate(), real: false, centre, t: r.t }
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::Rng;
    use decsig_modes::homeplug::{add_frame, with_crc};

    /// Three beacons of network 12 in a part of 8 MS/s, and a name only where the line is stronger.
    #[test]
    fn headers_in_a_wide_band_give_the_name() {
        let (rate, centre) = (8e6, 23e6);
        let mut r = Rng::new(4);
        let mut x: Vec<C32> = (0..(0.06 * rate) as usize).map(|_| r.gauss() * 2.0).collect();
        for i in 0..24 {
            let mut b: [u8; 128] = std::array::from_fn(|_| r.bit());
            [0, 0, 0, 0, 0, 0, 1, 1].iter().enumerate().for_each(|(k, v)| b[k] = *v);
            add_frame(&mut x, rate, centre, (0.002 + 0.0023 * f64::from(i)) * rate, &with_crc(b), &|_| C32::ONE);
        }
        let n = Network::default();
        let raw = Raw { x, want: 0, rate, real: false, centre, t: 3.0 };
        let part = cut(&raw, 23.3e6);
        assert_eq!(part.centre, 23.5e6);
        let s = Reader::default().read(&part.x, part.rate, part.centre, part.t).unwrap();
        assert!(s.headers.len() > 18, "{} of {}", s.headers.len(), s.starts);
        n.last.lock().unwrap().push_back(s);
        let name = |now: f64, hz: f64| n.report(now, hz, || vec![C32::ONE; 48_000], 48_000.0, 0.0);
        let found = name(4.0, 23.4e6).unwrap().found.unwrap();
        assert_eq!(found.detail, "HomePlug AV, network 12");
        // The 12 m amateur band has no tones, and old headers do not count.
        assert!(name(4.0, 21.0e6).is_none() && name(20.0, 23.4e6).is_none());
    }
}
