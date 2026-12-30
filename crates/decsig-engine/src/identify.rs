// made by CasualArclamp
//! Name a channel: the matched tests prove, the library parameters compare.

use crate::library::{Entry, entry, library};
use crate::measure::{Measured, measure};
use decsig_dsp::{C32, FS, lowpass, mix};
use decsig_modes::{Found, telex};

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

/// Run one matched test at a centre.
pub fn try_mode(x: &[C32], id: &str, centre: f64, width: f64) -> Option<Found> {
    let m = decsig_modes::mode(id)?;
    let mut f = (m.test)(&part(x, centre, (width * 1.15 + 100.0).max(m.width * 1.1 + 40.0)))?;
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
    let mut tests: Vec<(&'static str, Option<Found>)> = std::thread::scope(|s| {
        let jobs: Vec<_> = decsig_modes::all()
            .iter()
            .filter(|m| !telex::IDS.contains(&m.id))
            .map(|m| {
                let (measured, centres) = (&measured, &centres);
                let job = s.spawn(move || {
                    // Only the wide modes need more than one centre: the others search for it.
                    let n = match m.width {
                        // DRM fills the channel.
                        w if w > 6000.0 => 1,
                        // The parallel modes search the full channel.
                        w if w > 3000.0 => centres.len().min(2),
                        w if w > 1000.0 => centres.len(),
                        _ => 1,
                    };
                    centres[..n]
                        .iter()
                        .filter_map(|c| try_mode(x, m.id, *c, measured.width_hz))
                        .max_by(|a, b| (a.proved, a.quality).partial_cmp(&(b.proved, b.quality)).unwrap())
                });
                (m.id, job)
            })
            .collect();
        jobs.into_iter().map(|(id, j)| (id, j.join().unwrap_or(None).filter(|f| fits(id, f)))).collect()
    });
    // One reader serves all teleprinter systems, and also a signal without a name.
    let mut reader = None;
    if tests.iter().all(|t| t.1.as_ref().is_none_or(|f| !f.proved)) {
        reader = telex::read(x, measured.centre_hz, measured.width_hz);
        if let Some(f) = reader.take_if(|f| f.mode != "fsk") {
            tests.push((f.mode, Some(f)));
        }
    }
    let testable = |id: &str| tests.iter().any(|t| t.0 == id) || telex::IDS.contains(&id);
    let mut candidates: Vec<(Candidate, Option<Found>)> = library()
        .iter()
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
        found = reader;
    }
    Report { state, candidates: candidates.into_iter().map(|c| c.0).collect(), measured, found }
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
}
