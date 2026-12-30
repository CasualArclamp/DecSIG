// made by CasualArclamp
//! Second-generation automatic link establishment (MIL-STD-188-141 Appendix A):
//! 8 tones, 125 Bd, Golay (24, 12), each word sent three times.

use crate::fec::{golay_decode, golay_parity};
use crate::fsk::{Slide, tone_level};
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, FS, Rng, fsk};

const BAUD: f64 = 125.0;
const SPS: usize = 96;
/// Bits of the tones 750, 1000 … 2500 Hz.
const GRAY: [u8; 8] = [0, 1, 3, 2, 6, 7, 5, 4];
const NAMES: [&str; 8] = ["DATA", "THRU", "TO", "TWAS", "FROM", "TIS", "CMD", "REP"];

/// 49 bits of one word: the two code words mixed, then a 0.
fn word_bits(w: u32) -> Vec<u8> {
    let (a, b) = ((w >> 12) as u16, (w & 0xFFF) as u16);
    let c = [u32::from(a) << 12 | u32::from(golay_parity(a)), u32::from(b) << 12 | u32::from(golay_parity(b) ^ 0xFFF)];
    let mut v: Vec<u8> = (0..24).rev().flat_map(|i| [(c[0] >> i & 1) as u8, (c[1] >> i & 1) as u8]).collect();
    v.push(0);
    v
}

fn word(kind: u32, text: &str) -> u32 {
    text.bytes().fold(kind, |a, c| a << 7 | u32::from(c))
}

pub fn modulate(words: &[u32]) -> Vec<C32> {
    let bits: Vec<u8> = words.iter().flat_map(|&w| word_bits(w).repeat(3)).collect();
    let t: Vec<f64> = bits
        .chunks_exact(3)
        .map(|b| {
            let v = b[0] << 2 | b[1] << 1 | b[2];
            GRAY.iter().position(|g| *g == v).unwrap() as f64 * 250.0 - 875.0
        })
        .collect();
    fsk(&t, BAUD)
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    let mut w = vec![];
    while w.len() as f64 * 0.392 < secs {
        let to = ["ABC", "HQ1", "CS2", "K6P"][r.below(4)];
        w.extend([word(2, to), word(2, to), word(5, "NET"), word(0, "7@@")]);
    }
    let mut x = modulate(&w);
    x.truncate((secs * FS) as usize);
    x
}

struct Word {
    at: usize,
    errors: u32,
    kind: usize,
    text: String,
}

pub fn test(x: &[C32]) -> Option<Found> {
    if x.len() < 2 * SPS * 49 {
        return None;
    }
    // Find the tuning error and the symbol clock on the strongest part.
    let part = 40 * SPS;
    let at = (0..=(x.len() - part) / part)
        .map(|i| i * part)
        .max_by(|a, b| decsig_dsp::power(&x[*a..a + part]).total_cmp(&decsig_dsp::power(&x[*b..b + part])))?;
    let seg = &x[at..(at + 2 * part).min(x.len())];
    let hop = SPS / 8;
    let mut best = (0f32, 0f64, 0usize);
    for i in -12..=12 {
        let off = f64::from(i) * 12.5;
        let s: Vec<Slide> = (0..8).map(|k| Slide::new(seg, off - 875.0 + 250.0 * f64::from(k))).collect();
        for p in 0..8 {
            let (mut top, mut all) = (0f32, 0f32);
            for n in (p * hop + SPS / 2..seg.len() - SPS / 2).step_by(SPS) {
                let v: Vec<f32> = s.iter().map(|t| t.at(n, SPS)).collect();
                top += v.iter().copied().fold(0.0, f32::max);
                all += v.iter().sum::<f32>();
            }
            if top / all.max(1e-9) > best.0 {
                best = (top / all.max(1e-9), off, p);
            }
        }
    }
    let (purity, off, _) = best;
    if purity < 0.25 {
        return None;
    }
    let s: Vec<Slide> = (0..8).map(|k| Slide::new(x, off - 875.0 + 250.0 * f64::from(k))).collect();
    let mut words: Vec<Word> = vec![];
    for p in 0..8 {
        let soft: Vec<f32> = (p * hop + SPS / 2..x.len() - SPS / 2)
            .step_by(SPS)
            .flat_map(|n| {
                let v: Vec<f32> = s.iter().map(|t| t.at(n, SPS)).collect();
                let sum = v.iter().sum::<f32>().max(1e-9);
                (0..3).map(move |b| {
                    let top = |want: u8| (0..8).filter(|&k| GRAY[k] >> (2 - b) & 1 == want).map(|k| v[k]).fold(0.0, f32::max);
                    (top(1) - top(0)) / sum
                })
            })
            .collect();
        for k in 0..(soft.len() / 3).saturating_sub(48) {
            let b = &soft[3 * k..3 * k + 147];
            let bit = |i: usize| u32::from(b[i] + b[i + 49] + b[i + 98] > 0.0);
            let (mut c1, mut c2) = (0, 0);
            for i in 0..24 {
                c1 = c1 << 1 | bit(2 * i);
                c2 = c2 << 1 | bit(2 * i + 1);
            }
            let ((a, e1), (d, e2)) = (golay_decode(c1), golay_decode(c2 ^ 0xFFF));
            if e1 + e2 > 3 || bit(48) == 1 {
                continue;
            }
            let w = u32::from(a) << 12 | u32::from(d);
            let text: String = [14, 7, 0].iter().map(|s| (w >> s & 0x7F) as u8 as char).collect();
            if text.chars().any(|c| !(c.is_ascii_alphanumeric() || "@?".contains(c))) && w >> 21 != 6 && w >> 21 != 0 {
                continue;
            }
            if text.chars().any(|c| c.is_ascii_control()) {
                continue;
            }
            words.push(Word { at: (p * hop) + k * SPS, errors: e1 + e2, kind: (w >> 21) as usize, text });
        }
    }
    // Keep the best word of each word time.
    words.sort_by_key(|w| (w.errors, w.at));
    let mut keep: Vec<Word> = vec![];
    for w in words {
        if keep.iter().all(|k| k.at.abs_diff(w.at) > 40 * SPS) {
            keep.push(w);
        }
    }
    keep.sort_by_key(|w| w.at);
    let word_len = 49 * SPS;
    let chained = keep.windows(2).filter(|w| (w[1].at - w[0].at).abs_diff(word_len) < SPS / 2).count();
    if keep.is_empty() || (chained == 0 && keep[0].errors > 0) {
        return None;
    }
    let slots = (x.len() / word_len).max(1);
    let level = tone_level(x, off, 1750.0, BAUD);
    let first = (keep[0].at + SPS / 2) as f64;
    Some(Found {
        map: None,
        mode: "ale-2g",
        proved: chained >= 2,
        quality: (keep.len() as f32 / slots as f32).min(1.0),
        why: format!("{} words with a correct Golay code, {} in sequence", keep.len(), chained + 1),
        offset_hz: off,
        baud: BAUD,
        detail: "8 tones, 250 Hz apart, 125 Bd".into(),
        view: View::Eye,
        points: (0..level.len())
            .step_by(SPS / 12)
            .map(|n| Point { t: n as f64 / FS, v: C32::new(level[n], ((n as f64 - first) / SPS as f64 + 0.5).rem_euclid(2.0) as f32) })
            .collect(),
        items: keep
            .iter()
            .map(|w| Item {
                t: (w.at + 3 * word_len / 3) as f64 / FS,
                out: Out::Line(format!("[{}] {}", NAMES[w.kind], w.text.trim_end_matches('@'))),
            })
            .collect(),
    })
}
