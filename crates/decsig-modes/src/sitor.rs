// made by CasualArclamp
//! SITOR-B (ITU-R M.476/M.625): 7-bit characters with four B elements, each sent
//! two times, 5 characters apart.

use crate::fsk::{clock, eye, find_pair, level, sample};
use crate::{Found, Item, Out, View};
use decsig_dsp::{C32, FS, Rng, fsk};

const BAUD: f64 = 100.0;
const SHIFT: f64 = 170.0;
/// Bit 0 is sent first.
pub(crate) const CODES: &[(u8, u8, u8)] = &[
    (0x47, b'A', b'-'),
    (0x72, b'B', b'?'),
    (0x1D, b'C', b':'),
    (0x53, b'D', b'$'),
    (0x56, b'E', b'3'),
    (0x1B, b'F', b'!'),
    (0x35, b'G', b'&'),
    (0x69, b'H', b'#'),
    (0x4D, b'I', b'8'),
    (0x17, b'J', b'\''),
    (0x1E, b'K', b'('),
    (0x65, b'L', b')'),
    (0x39, b'M', b'.'),
    (0x59, b'N', b','),
    (0x71, b'O', b'9'),
    (0x2D, b'P', b'0'),
    (0x2E, b'Q', b'1'),
    (0x55, b'R', b'4'),
    (0x4B, b'S', 7),
    (0x74, b'T', b'5'),
    (0x4E, b'U', b'7'),
    (0x3C, b'V', b';'),
    (0x27, b'W', b'2'),
    (0x3A, b'X', b'/'),
    (0x2B, b'Y', b'6'),
    (0x63, b'Z', b'"'),
    (0x5C, b' ', b' '),
    (0x6C, b'\n', b'\n'),
    (0x78, b'\r', b'\r'),
];
pub(crate) const LETTERS: u8 = 0x5A;
pub(crate) const FIGURES: u8 = 0x36;
const ALPHA: u8 = 0x0F;
const RQ: u8 = 0x66;

fn codes(text: &str) -> Vec<u8> {
    let mut out = vec![LETTERS];
    let mut figs = false;
    for c in text.bytes() {
        let Some(&(code, l, f)) = CODES.iter().find(|v| v.1 == c || v.2 == c) else { continue };
        if l != f && (f == c) != figs {
            figs = f == c;
            out.push(if figs { FIGURES } else { LETTERS });
        }
        out.push(code);
    }
    out
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    let mut text = String::from("ZCZC GA12\r\n");
    while (text.len() as f64) * 0.14 < secs {
        text += ["GALE WARNING 251200 UTC\r\n", "NAVAREA ONE 145/26. ", "NORTH SEA FORTIES WIND NW 7 TO 8. "][r.below(3)];
    }
    let c = codes(&text);
    // Phasing first: RQ on the first path, ALPHA on the repeat.
    let dx: Vec<u8> = std::iter::repeat_n(RQ, 12).chain(c).collect();
    let mut slots = vec![];
    for (i, &v) in dx.iter().enumerate() {
        slots.push(v);
        // The repeat of DX slot 2k is at slot 2k + 5.
        slots.push(if i >= 2 && dx[i - 2] != RQ { dx[i - 2] } else { ALPHA });
    }
    let tones: Vec<f64> =
        slots.iter().flat_map(|c| (0..7).map(move |i| if c >> i & 1 == 1 { SHIFT / 2.0 } else { -SHIFT / 2.0 })).collect();
    let mut x = fsk(&tones, BAUD);
    x.truncate((secs * FS) as usize);
    x
}

/// The code word nearest to seven soft bits.
fn nearest(s: &[f32]) -> u8 {
    let all = CODES.iter().map(|c| c.0).chain([LETTERS, FIGURES, ALPHA, RQ, 0x33, 0x6A]);
    let fit = |c: u8| -> f32 { (0..7).map(|i| if c >> i & 1 == 1 { s[i] } else { -s[i] }).sum() };
    all.max_by(|a, b| fit(*a).total_cmp(&fit(*b))).unwrap()
}

pub fn test(x: &[C32]) -> Option<Found> {
    let (f, _) = find_pair(x, SHIFT, BAUD, 1200.0)?;
    let d = level(x, f, SHIFT, BAUD);
    let first = clock(&d, BAUD);
    let s = sample(&d, first, BAUD);
    if s.len() < 210 {
        return None;
    }
    let mut best = (0.0f32, 0usize, 1.0f32, 0usize);
    for sign in [1.0f32, -1.0] {
        for phase in 0..14 {
            let ch: Vec<u8> =
                s[phase..].chunks_exact(7).map(|c| c.iter().enumerate().map(|(i, v)| u8::from(v * sign > 0.0) << i).sum()).collect();
            let good = ch.iter().filter(|c| c.count_ones() == 4).count() as f32 / ch.len() as f32;
            let pairs = ch.len().saturating_sub(5) / 2;
            // Equal characters that carry no change (idle) do not count as a repeat.
            let same = (0..pairs).filter(|&k| ch[2 * k] == ch[2 * k + 5] && ch[2 * k].count_ones() == 4).count();
            let score = good + same as f32 / pairs.max(1) as f32;
            if score > best.0 {
                best = (score, phase, sign, ch.len());
            }
        }
    }
    let (score, phase, sign, n) = best;
    if score < 1.2 || n < 30 {
        return None;
    }
    let c: Vec<&[f32]> = s[phase..].chunks_exact(7).collect();
    let mut figs = false;
    let mut items = vec![];
    let mut codes = vec![];
    for k in 0..(c.len().saturating_sub(5)) / 2 {
        let soft: Vec<f32> = c[2 * k].iter().zip(c[2 * k + 5]).map(|(a, b)| (a + b) * sign).collect();
        let t = (first + ((phase + 14 * k) as f64) * FS / BAUD) / FS;
        match nearest(&soft) {
            LETTERS => figs = false,
            FIGURES => figs = true,
            code => {
                codes.push(code);
                if let Some(v) = CODES.iter().find(|v| v.0 == code) {
                    let ch = if figs { v.2 } else { v.1 };
                    if ch != b'\r' && ch != 7 {
                        items.push(Item { t, out: Out::Text((ch as char).to_string()) });
                    }
                }
            }
        }
    }
    let quality = score / 2.0;
    let kinds = codes.iter().collect::<std::collections::BTreeSet<_>>().len();
    let turns = (1..=6).any(|p| codes.len() > 3 * p && codes.windows(p + 1).filter(|w| w[0] == w[p]).count() * 10 > 7 * (codes.len() - p));
    Some(Found {
        map: None,
        mode: "sitor-b",
        // An idle signal of another mode can repeat a few characters.
        proved: quality > 0.75 && kinds >= 6 && !turns,
        quality,
        why: format!("{:.0} % of the 4-of-7 characters and their repeats agree", quality * 100.0),
        offset_hz: f,
        baud: BAUD,
        detail: format!("100 Bd, 170 Hz shift{}", if sign < 0.0 { ", inverted" } else { "" }),
        view: View::Eye,
        points: eye(&d, first, BAUD),
        items,
    })
}
