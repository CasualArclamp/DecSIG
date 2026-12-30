// made by CasualArclamp
//! Radio teletype: ITA2 characters with start and stop bits.

use crate::fsk::{eye, find_pair, level};
use crate::{Found, Item, Out, View};
use decsig_dsp::{C32, FS, Rng, fsk};

pub(crate) const LTRS: &[u8; 32] = b"\0E\nA SIU\rDRJNFCKTZLWHYPQOBG\0MXV\0";
pub(crate) const FIGS: &[u8; 32] = b"\x003\n- '87\r$4\x07,!:(5\")2#6019?&\0./;\0";

/// Baud and shift pairs in common use.
const KINDS: [(f64, f64); 8] =
    [(45.45, 170.0), (50.0, 450.0), (50.0, 170.0), (50.0, 85.0), (50.0, 850.0), (75.0, 170.0), (75.0, 450.0), (75.0, 850.0)];

pub fn encode(text: &str) -> Vec<u8> {
    let mut out = vec![31];
    let mut figs = false;
    for c in text.bytes() {
        let (l, f) = (LTRS.iter().position(|&v| v == c && v != 0), FIGS.iter().position(|&v| v == c && v != 0));
        let (code, want) = match (l, f) {
            (Some(l), Some(_)) => (l, figs),
            (Some(l), None) => (l, false),
            (None, Some(f)) => (f, true),
            _ => continue,
        };
        if want != figs {
            out.push(if want { 27 } else { 31 });
            figs = want;
        }
        out.push(code as u8);
    }
    out
}

pub fn modulate(text: &str, baud: f64, shift: f64) -> Vec<C32> {
    // Half-bit steps, for a stop bit of 1.5.
    let mut t = vec![shift / 2.0; 20];
    for c in encode(text) {
        t.extend([-shift / 2.0; 2]);
        for i in 0..5 {
            t.extend([if c >> i & 1 == 1 { shift / 2.0 } else { -shift / 2.0 }; 2]);
        }
        t.extend([shift / 2.0; 3]);
    }
    fsk(&t, baud * 2.0)
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    let (baud, shift) = if r.bit() == 1 { KINDS[0] } else { KINDS[1] };
    let mut text = String::from("RYRYRYRY ");
    while text.len() as f64 * 7.5 / baud < secs {
        text += ["CQ CQ DE DL1ABC DL1ABC K\r\n", "SHIP 12015 34702 11/// 10015\r\n", "THE QUICK BROWN FOX "][r.below(3)];
    }
    let mut x = modulate(&text, baud, shift);
    x.truncate((secs * FS) as usize);
    x
}

struct Run {
    good: usize,
    total: usize,
    chars: Vec<(f64, u8)>,
    first: f64,
}

fn frames(d: &[f32], sign: f32, baud: f64) -> Run {
    let sps = FS / baud;
    let mut r = Run { good: 0, total: 0, chars: vec![], first: 0.0 };
    let at = |n: f64| d.get(n as usize).map_or(0.0, |v| v * sign);
    let mut n = 1.0;
    while n + 7.5 * sps < d.len() as f64 {
        if !(at(n - 1.0) > 0.0 && at(n) <= 0.0) {
            n += 1.0;
            continue;
        }
        // The level is a mean over one bit: it crosses 0 at the edge.
        let start = n;
        if at(start + 0.5 * sps) >= 0.0 {
            n += 1.0;
            continue;
        }
        r.total += 1;
        if at(start + 6.5 * sps) > 0.25 && at(start + 0.5 * sps) < -0.25 {
            r.good += 1;
            let c = (0..5).map(|i| u8::from(at(start + (1.5 + f64::from(i)) * sps) > 0.0) << i).sum();
            r.chars.push((start / FS, c));
            r.first = start + 0.5 * sps;
            n = start + 6.6 * sps;
        } else {
            n = start + sps;
        }
    }
    r
}

pub fn text(chars: &[(f64, u8)]) -> Vec<Item> {
    let mut figs = false;
    let mut out = vec![];
    for &(t, c) in chars {
        match c {
            31 => figs = false,
            27 => figs = true,
            c => {
                let v = if figs { FIGS } else { LTRS }[c as usize];
                if v != 0 && v != b'\r' && v != 7 {
                    out.push(Item { t, out: Out::Text((v as char).to_string()) });
                }
            }
        }
    }
    out
}

pub fn test(x: &[C32]) -> Option<Found> {
    let mut best: Option<(f32, Found)> = None;
    for (baud, shift) in KINDS {
        let Some((f, _)) = find_pair(x, shift, baud, 1200.0) else { continue };
        let d = level(x, f, shift, baud);
        for sign in [1.0, -1.0] {
            let r = frames(&d, sign, baud);
            let share = r.good as f32 / r.total.max(1) as f32;
            // Characters that carry nothing (all one code) prove nothing.
            let kinds = (0..32).filter(|c| r.chars.iter().any(|v| v.1 == *c)).count();
            // One code many times is a tone call or a bit pattern. The letter shift is a usual idle code.
            let most = (0..31).map(|c| r.chars.iter().filter(|v| v.1 == c).count()).max().unwrap_or(0);
            let varied = 5 * most <= 3 * r.chars.iter().filter(|v| v.1 != 31).count();
            let fill = r.good as f64 * 7.0 / baud / (x.len() as f64 / FS);
            // Continuous text starts a character each 7.5 bits. A synchronous signal does not.
            let step = |w: &[(f64, u8)]| ((w[1].0 - w[0].0) * baud - 7.5).abs() < 0.2;
            let chain = r.chars.windows(2).filter(|w| step(w)).count() as f32 / r.chars.len().max(2) as f32;
            if r.good < 15 || share < if chain > 0.5 { 0.75 } else { 0.85 } || kinds < 4 || fill < 0.3 {
                continue;
            }
            // A signal that starts inside a character gives false ones first, and one of them
            // can look like a shift to figures. The text starts where 6 steps in a row agree.
            let first = r.chars.windows(7).take(40).position(|w| w.windows(2).all(step)).unwrap_or(0);
            let score = share * fill as f32;
            if best.as_ref().is_none_or(|b| score > b.0) {
                best = Some((
                    score,
                    Found {
                        map: None,
                        mode: "rtty",
                        proved: (share > 0.92 || share > 0.8 && chain > 0.55) && r.good >= 25 && kinds >= 6 && varied,
                        quality: share,
                        why: format!("{} of {} start and stop bits agree", r.good, r.total),
                        offset_hz: f,
                        baud,
                        detail: format!("{baud} Bd, {shift} Hz shift{}", if sign < 0.0 { ", inverted" } else { "" }),
                        view: View::Eye,
                        points: eye(&d, r.first, baud),
                        items: text(&r.chars[first..]),
                    },
                ));
            }
        }
    }
    best.map(|b| b.1)
}
