// made by CasualArclamp
//! Search for bursts that start with a known 8PSK sequence.

use crate::rls::psk;
use crate::serial::Bank;
use decsig_dsp::C32;

/// Symbols of one part of a sequence. The parts add as powers, so that fading and a
/// small tuning error have little effect.
const PART: usize = 64;

/// The symbols of a sequence that is written as digits.
pub fn symbols(s: &str) -> Vec<C32> {
    s.bytes().map(|b| psk((b - b'0').into(), 8)).collect()
}

/// The digits as numbers.
pub fn digits(s: &str) -> Vec<u8> {
    s.bytes().map(|b| b - b'0').collect()
}

#[derive(Clone, Debug)]
pub struct Hit {
    /// Which sequence.
    pub kind: usize,
    /// The place of its first symbol in `Bank::y`, half symbols.
    pub at: usize,
    pub hz: f64,
    /// Mean power of the parts. 1 = perfect.
    pub level: f32,
}

/// Find each burst. The search covers 120 Hz to each side.
pub fn hunt(bank: &Bank, kinds: &[&[C32]]) -> Vec<Hit> {
    let parts: Vec<Vec<Vec<C32>>> = kinds.iter().map(|k| k.chunks_exact(PART).take(6).map(<[C32]>::to_vec).collect()).collect();
    let flat: Vec<Vec<C32>> = parts.iter().flatten().cloned().collect();
    let seqs = bank.sequences(&flat);
    let one = |hz: f64| -> Vec<Hit> {
        let c = bank.at(&seqs, hz);
        let mut first = 0;
        let mut hits: Vec<Hit> = vec![];
        for (kind, p) in parts.iter().enumerate() {
            let c = &c[first..first + p.len()];
            first += p.len();
            let end = (c[0].len() + 1).saturating_sub(2 * PART * p.len());
            // Noise gives exponential values with a mean of 1 / PART. This limit is about
            // one false burst in 10^11 places.
            let n = p.len() as f32;
            let least = (27.0 + 4.0 * n) / (n * PART as f32);
            for at in 0..end {
                let level = c.iter().enumerate().map(|(j, c)| c[at + 2 * PART * j].norm_sqr()).sum::<f32>() / n;
                if level > least {
                    // Fine tuning from the turn between the parts.
                    let turn: C32 =
                        c.windows(2).enumerate().map(|(j, w)| w[1][at + 2 * PART * (j + 1)] * w[0][at + 2 * PART * j].conj()).sum();
                    let fine = f64::from(turn.arg()) / std::f64::consts::TAU * bank.baud / PART as f64;
                    match hits.last_mut() {
                        Some(h) if h.kind == kind && at < h.at + 40 => {
                            if level > h.level {
                                *h = Hit { kind, at, hz: hz + fine, level };
                            }
                        }
                        _ => hits.push(Hit { kind, at, hz: hz + fine, level }),
                    }
                }
            }
        }
        hits
    };
    let steps: Vec<f64> = (-7..=7).map(|k| f64::from(k) * bank.baud / 150.0).collect();
    let mut all: Vec<Hit> = std::thread::scope(|s| {
        let one = &one;
        let h: Vec<_> = steps.chunks(4).map(|c| s.spawn(move || c.iter().flat_map(|h| one(*h)).collect::<Vec<_>>())).collect();
        h.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    all.sort_by(|a, b| b.level.total_cmp(&a.level));
    let mut best: Vec<Hit> = vec![];
    for h in all {
        if best.iter().all(|b| b.at.abs_diff(h.at) > 2 * PART) {
            best.push(h);
        }
    }
    best.sort_by_key(|h| h.at);
    best
}

/// A burst at zero Hz and unit power: `count` symbols from the hit, with 32 half symbols
/// before them. Gives nothing when the burst does not fit.
pub fn cut(bank: &Bank, h: &Hit, count: usize) -> Option<Vec<C32>> {
    let from = h.at.checked_sub(32)?;
    let part = bank.y.get(from..h.at + 2 * count)?;
    let z = decsig_dsp::mix(part, -h.hz, 2.0 * bank.baud);
    let g = decsig_dsp::power(&z[32..]).sqrt().max(1e-9).recip();
    let mut z: Vec<C32> = z.iter().map(|v| v * g).collect();
    z.resize(z.len() + 32, C32::ZERO);
    Some(z)
}
