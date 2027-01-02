// made by CasualArclamp
//! Name a channel: the matched tests prove, the library parameters compare.

use crate::library::{Entry, entry, library};
use crate::measure::{Measured, measure};
use decsig_dsp::{C32, FS, lowpass, mix};
use decsig_modes::{Found, Item, Out, blind, mppt, plc, radar, telex, vdsl};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum State {
    #[default]
    Unknown,
    Probable,
    Proved,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Unknown => "unknown",
            State::Probable => "probable",
            State::Proved => "proved",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub entry: &'static Entry,
    /// 0 to 1.
    pub score: f32,
    pub state: State,
    /// One reason for the name, or against it.
    pub why: String,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub state: State,
    /// The best first.
    pub candidates: Vec<Candidate>,
    pub measured: Measured,
    /// The decoder result of the first candidate, when it has one.
    pub found: Option<Found>,
}

impl Report {
    pub fn top(&self) -> Option<&Candidate> {
        self.candidates.first().filter(|_| self.state != State::Unknown)
    }
}

/// Compare the library values of a mode with the measurement.
fn compare(e: &Entry, m: &Measured) -> (f32, bool, String) {
    let ratio = (m.width_hz / e.width_hz).max(e.width_hz / m.width_hz.max(1.0));
    let width = if ratio < 1.25 {
        1.0
    } else if ratio < 1.6 {
        0.5
    } else {
        0.0
    };
    let mut parts = vec![width * 0.3f32];
    let mut against = if width == 0.0 { format!("width {:.0} Hz", m.width_hz) } else { String::new() };
    let (mut hard, mut agree) = (0, 0);
    if !e.baud.is_empty() && e.baud[0] >= 20.0 {
        hard += 1;
        let v = e.baud.iter().map(|b| m.line_at(*b)).fold(0.0, f32::max);
        if v > 7.0 {
            agree += 1;
            parts.push(0.3);
        } else {
            against = format!("no {} Bd line", e.baud[0]);
        }
    }
    if let Some(t) = e.frame_ms {
        hard += 1;
        let (v, near) = m.peak_at(t);
        if v > 0.12 && v > 3.5 * near {
            agree += 1;
            parts.push(0.35);
        } else {
            against = format!("no {t} ms frame");
        }
    }
    // Two independent agreements and the width make a probable name.
    let probable = width == 1.0 && hard >= 2 && agree == hard;
    (parts.iter().sum::<f32>().min(0.95), probable, if against.is_empty() { "no proof yet".into() } else { against })
}

/// The part of a channel that a mode needs, at the measured centre.
fn part(x: &[C32], centre: f64, width: f64) -> Vec<C32> {
    let cut = (width / 2.0).min(5000.0);
    lowpass(&mix(x, -centre, FS), cut, (cut * 0.3).clamp(60.0, 500.0))
}

/// The width that the test of a mode gets, for a signal of a measured width.
fn room_for(mode: f64, measured: f64) -> f64 {
    (measured * 1.15 + 100.0).max(mode * 1.1 + 40.0)
}

/// A part of the channel (centre and width, Hz) that is made at its first use.
type Part = ((f64, f64), OnceLock<Vec<C32>>);

/// Run one matched test at a centre.
pub fn try_mode(x: &[C32], id: &str, centre: f64, width: f64) -> Option<Found> {
    let m = decsig_modes::mode(id)?;
    let mut f = (m.test)(&part(x, centre, room_for(m.width, width)))?;
    f.offset_hz += centre;
    Some(f)
}

/// Name the signal in a channel at 12 kHz. `hints` are more centres to try, Hz.
pub fn identify(x: &[C32], hints: &[f64]) -> Report {
    identify_in(x, hints, None)
}

/// The same for a box that the user made, `room` Hz wide: a name must fit in the box.
pub fn identify_in(x: &[C32], hints: &[f64], room: Option<f64>) -> Report {
    let inside = |c: f64| room.is_none_or(|r| c.abs() <= r / 2.0);
    let fits = |id: &str, f: &Found| inside(f.offset_hz) && room.is_none_or(|r| entry(id).is_none_or(|e| e.width_hz <= 1.5 * r + 60.0));
    let measured = measure(x);
    let mut centres = vec![measured.centre_hz];
    // The wide modes search 120 Hz to each side, so centres near each other are not necessary.
    for h in hints {
        if inside(*h) && centres.iter().all(|c: &f64| (c - h).abs() > 70.0) {
            centres.push(*h);
        }
    }
    for c in measured.cores() {
        if inside(c) && centres.iter().all(|o| (o - c).abs() > 150.0) {
            centres.push(c);
        }
    }
    // For a quick check of some modes on many files: DECSIG_MODES=xsl,yakhta
    let only = std::env::var("DECSIG_MODES").ok();
    let wanted = |id: &str| only.as_ref().is_none_or(|o| o.split(',').any(|v| v == id));
    let modes: Vec<_> =
        decsig_modes::all().iter().filter(|m| wanted(m.id) && !telex::IDS.contains(&m.id) && !radar::IDS.contains(&m.id)).collect();
    // Many modes use the same part of the channel, so each part is made one time.
    let mut parts: Vec<Part> = vec![];
    let mut jobs = vec![];
    for (i, m) in modes.iter().enumerate() {
        // Only the wide modes need more than one centre: the others search for it.
        let n = match m.width {
            // DRM fills the channel.
            w if w > 6000.0 => 1,
            // The parallel modes search the full channel.
            w if w > 3000.0 => centres.len().min(2),
            w if w > 1000.0 => centres.len(),
            _ => 1,
        };
        for c in &centres[..n] {
            let key = (*c, room_for(m.width, measured.width_hz));
            let k = parts.iter().position(|p| p.0 == key).unwrap_or_else(|| {
                parts.push((key, OnceLock::new()));
                parts.len() - 1
            });
            jobs.push((i, k));
        }
    }
    // A small number of threads: the other programs and the window need the processor too.
    let next = AtomicUsize::new(0);
    let times = std::env::var("DECSIG_TIME").is_ok();
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 6);
    let mut results: Vec<(usize, Found)> = std::thread::scope(|s| {
        let work = || {
            let mut v = vec![];
            while let Some(&(i, k)) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                let ((c, w), y) = &parts[k];
                let y = y.get_or_init(|| part(x, *c, *w));
                // A fault in one test must not stop the others.
                let clock = std::time::Instant::now();
                let found = std::panic::catch_unwind(|| (modes[i].test)(y));
                if times {
                    eprintln!("time {:.0} ms {}", clock.elapsed().as_secs_f64() * 1000.0, modes[i].id);
                }
                if let Ok(Some(mut f)) = found {
                    f.offset_hz += c;
                    v.push((i, f));
                }
            }
            v
        };
        let all: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        all.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
    });
    let mut tests: Vec<(&'static str, Option<Found>)> = modes
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let best = results.extract_if(.., |r| r.0 == i).map(|r| r.1).max_by(|a, b| {
                let key = |f: &Found| (f.proved, f.quality, -f.offset_hz.abs());
                key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal)
            });
            (m.id, best.filter(|f| fits(m.id, f)))
        })
        .collect();
    // One reader serves all radars.
    if tests.iter().all(|t| t.1.as_ref().is_none_or(|f| !f.proved))
        && let Some(f) = radar::read(x)
        && f.map.as_ref().and_then(|m| m.beat).is_none_or(|b| b.gain > 20.0 || b.mirror > 3.5 || !measured.is_data_frame(b.sweep.rate))
    {
        tests.push((f.mode, Some(f)));
    }
    // One reader serves all teleprinter systems, and also a signal without a name.
    let mut reader = None;
    if tests.iter().all(|t| t.1.as_ref().is_none_or(|f| !f.proved)) {
        reader = telex::read(x, measured.centre_hz, measured.width_hz);
        if let Some(f) = reader.take_if(|f| f.mode != "fsk") {
            tests.push((f.mode, Some(f)));
        }
    }
    let testable = |id: &str| tests.iter().any(|t| t.0 == id) || telex::IDS.contains(&id) || radar::IDS.contains(&id);
    let mut candidates: Vec<(Candidate, Option<Found>)> = library()
        .iter()
        // Interference has its own readers: one channel cannot show it.
        .filter(|e| e.group != "Interference")
        .map(|e| {
            let (score, probable, why) = compare(e, &measured);
            let found = tests.iter().find(|t| t.0 == e.id).and_then(|t| t.1.clone());
            let c = match &found {
                Some(f) if f.proved => Candidate {
                    entry: e,
                    score: 0.9 + 0.1 * f.quality * if matches!(e.id.as_str(), "psk31" | "cw") { 0.4 } else { 1.0 },
                    state: State::Proved,
                    why: f.why.clone(),
                },
                Some(f) => Candidate { entry: e, score: 0.4 + 0.4 * f.quality, state: State::Probable, why: f.why.clone() },
                // A mode with a test that failed is not probable.
                None if testable(&e.id) => Candidate {
                    entry: e,
                    score: score * 0.4,
                    state: State::Unknown,
                    why: if why == "no proof yet" { "its test did not pass".into() } else { why },
                },
                None => Candidate {
                    entry: e,
                    score: score * 0.8,
                    state: if probable { State::Probable } else { State::Unknown },
                    why: if probable { "the baud and the frame agree".into() } else { why },
                },
            };
            (c, found)
        })
        .collect();
    candidates.sort_by(|a, b| b.0.score.total_cmp(&a.0.score));
    let state = candidates.first().map_or(State::Unknown, |c| c.0.state);
    let mut found = candidates.first_mut().and_then(|c| c.1.take());
    // A signal without a name can still give its bits.
    if state == State::Unknown {
        // A clear phase-shift signal is not an FSK signal.
        let psk = blind::read(x, FS, measured.centre_hz, measured.width_hz);
        found = match (psk, reader) {
            (Some(p), Some(f)) if f.quality > 0.95 && p.quality < 0.6 => Some(f),
            (None, f) => f,
            (p, _) => p,
        };
    }
    Report { state, candidates: candidates.into_iter().map(|c| c.0).collect(), measured, found }
}

/// A signal that is wider than a channel, at the rate of the source. Only the blind reader
/// can read it.
pub fn identify_wide(x: &[C32], rate: f64, centre: f64, width: f64) -> Option<Report> {
    let mut f = blind::read(x, rate, centre, width)?;
    let near = |b: f64| (f.baud / b - 1.0).abs() < 2e-4;
    let known = f.detail.starts_with("OQPSK") && (near(48e3) || near(24e3) || near(12e3));
    let y = decsig_dsp::channel(x, rate, f.offset_hz, CHANNEL);
    let mut measured = measure(&y);
    (measured.centre_hz, measured.width_hz) = (0.0, width);
    // The lags of the full signal, in the steps of the 12 kHz view.
    let part = &x[x.len().saturating_sub((rate * 2.0) as usize)..];
    let new = (width * 1.6).min(rate);
    let z = decsig_dsp::resample(&mix(part, -centre, rate), rate, new, width * 0.6, width * 0.2);
    let n = measured.acf.len();
    let a = decsig_dsp::spec::acf(&z, (n as f64 / FS * new) as usize);
    measured.acf.fill(0.0);
    for (i, v) in a.iter().enumerate() {
        let k = (i as f64 / new * FS) as usize;
        if k < n {
            measured.acf[k] = measured.acf[k].max(*v);
        }
    }
    f.offset_hz = 0.0;
    let mut candidates = vec![];
    if known && let Some(e) = entry("hft-ull") {
        (f.mode, f.proved) = ("hft-ull", true);
        candidates.push(Candidate { entry: e, score: 0.95, state: State::Proved, why: f.why.clone() });
    }
    let state = if known { State::Proved } else { State::Unknown };
    Some(Report { state, candidates, measured, found: Some(f) })
}

/// Broadband that leaks from a telephone line. It fills the full source, so this comes only when
/// no other mode has a proof. `khz` is the frequency of the source.
pub fn identify_vdsl(x: &[C32], rate: f64, centre: f64, width: f64, khz: Option<f64>) -> Option<Report> {
    let (mut f, tones) = vdsl::read(x, rate, centre, width)?;
    let e = entry("vdsl2").filter(|_| f.proved)?;
    if let Some(khz) = khz {
        let here = khz + (centre + f.offset_hz) / 1000.0;
        f.detail = format!("tone {:.0} at {here:.1} kHz, {}", here * 1000.0 / vdsl::TONE, f.detail);
        // At the time of the last bits, so that no later bits are lost.
        let t = f.items.last().map_or(0.0, |i| i.t);
        f.items.push(Item { t, out: Out::Line(vdsl::table(&tones, khz)) });
    }
    let mut measured = measure(&decsig_dsp::channel(x, rate, centre + f.offset_hz, CHANNEL));
    (measured.centre_hz, measured.width_hz) = (f.offset_hz, e.width_hz);
    let candidates = vec![Candidate { entry: e, score: 0.95, state: State::Proved, why: f.why.clone() }];
    Some(Report { state: State::Proved, candidates, measured, found: Some(f) })
}

/// The power of a wide band: `from` is the frequency of its start, in the same Hz as the channel.
pub struct Scope {
    pub power: Vec<f32>,
    pub from: f64,
    pub bin: f64,
}

/// Switching noise: the same band comes again at equal distances in the full band, so the channel
/// alone cannot show it. `x` has the channel and more, and `at` is the channel centre in `scope`.
/// The band can be `reach` Hz from there.
pub fn identify_mppt(x: &[C32], rate: f64, centre: f64, scope: &Scope, at: f64, reach: f64) -> Option<Report> {
    let f = mppt::read(|d| decsig_dsp::channel(x, rate, centre + d, 4000.0), &scope.power, scope.bin, at - scope.from, reach)?;
    let e = entry("solar-mppt")?;
    let mut measured = measure(&decsig_dsp::channel(x, rate, centre, CHANNEL));
    (measured.centre_hz, measured.width_hz) = (f.offset_hz, e.width_hz);
    let (score, state) = if f.proved { (0.95, State::Proved) } else { (0.6, State::Probable) };
    let candidates = vec![Candidate { entry: e, score, state, why: f.why.clone() }];
    Some(Report { state, candidates, measured, found: Some(f) })
}

/// The noise of a network over the power lines. It fills the full source, and it must be at the
/// box itself. `reach` is how far the box can move to a place with no other signal, Hz.
pub fn identify_plc(x: &[C32], rate: f64, centre: f64, reach: f64) -> Option<Report> {
    let places: Vec<f64> = [0.0, 1.0, -1.0].iter().map(|k| centre + k * reach).take(if reach > 0.0 { 3 } else { 1 }).collect();
    let f = plc::read(x, rate, &places)?;
    let e = entry("power-line")?;
    let mut measured = measure(&decsig_dsp::channel(x, rate, centre, CHANNEL));
    (measured.centre_hz, measured.width_hz) = (f.offset_hz, e.width_hz);
    let (score, state) = if f.proved { (0.95, State::Proved) } else { (0.4 + 0.4 * f.quality, State::Probable) };
    let candidates = vec![Candidate { entry: e, score, state, why: f.why.clone() }];
    Some(Report { state, candidates, measured, found: Some(f) })
}

/// The usual width of a channel, and the width for a broadcast signal, Hz.
pub const CHANNEL: f64 = 8000.0;
pub const BROADCAST: f64 = 10_800.0;

/// The signal goes to the edges of the usual channel.
pub fn is_wide(r: &Report) -> bool {
    r.found.as_ref().map_or(r.measured.width_hz > 6500.0, |f| f.mode == "drm")
}

/// Usual audio centres of the wide modes in USB sound, Hz.
pub const AUDIO_CENTRES: [f64; 3] = [1800.0, 1440.0, 1500.0];

pub fn name(id: &str) -> &'static str {
    entry(id).map_or("", |e| e.name.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::{Rng, chan};

    #[test]
    fn a_name_must_fit_in_the_box() {
        let x = (decsig_modes::mode("cis-12").unwrap().generate)(&mut Rng::new(3), 8.0);
        let y = chan::pass(&x, &chan::model("awgn").unwrap(), 20.0, 0.0, 4);
        let top = |r: Report| r.found.map(|f| f.mode);
        assert_eq!(top(identify(&y, &[0.0])), Some("cis-12"));
        assert_eq!(top(identify_in(&y, &[0.0], Some(3000.0))), Some("cis-12"));
        // A box of 300 Hz in the same signal cannot have a signal of 2.6 kHz.
        assert_ne!(top(identify_in(&y, &[0.0], Some(300.0))), Some("cis-12"));
    }

    /// Noise on one side moved the centre of a strong signal by 700 Hz. Its test then failed, and
    /// the 106.67 ms frame got the name of a radar with 9.375 sweeps a second.
    #[test]
    fn noise_on_one_side_does_not_hide_a_signal() {
        for seed in 1..4 {
            let mut r = Rng::new(seed);
            let x = (decsig_modes::mode("stanag-4285").unwrap().generate)(&mut r, 6.0);
            let side: Vec<C32> = (0..x.len()).map(|_| r.gauss() * 0.15).collect();
            let side = mix(&lowpass(&side, 700.0, 200.0), -1500.0, FS);
            let y: Vec<C32> = mix(&x, 600.0, FS).iter().zip(&side).map(|(a, b)| a + b + r.gauss() * 0.02).collect();
            let m = measure(&y);
            assert!(m.width_hz > 3800.0 && m.centre_hz < 200.0, "{} {}", m.width_hz, m.centre_hz);
            let r = identify(&y, &[]);
            assert_eq!(r.found.map(|f| (f.mode, f.proved)), Some(("stanag-4285", true)));
            assert!(m.is_data_frame(9.375));
        }
        // A sweep of 40 times a second has all multiples of 40 Hz, and 2400 Hz is one of them.
        let x = (decsig_modes::mode("jorn").unwrap().generate)(&mut Rng::new(5), 6.0);
        let y = chan::pass(&x, &chan::model("awgn").unwrap(), 15.0, 0.0, 6);
        assert!([40.0, 25.0, 50.0].iter().all(|r| !measure(&y).is_data_frame(*r)));
    }
}
