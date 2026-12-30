// made by CasualArclamp
//! Character codes for raw bits: ASCII, ITA1, ITA2 and others, and a search for
//! readable strings.

use crate::rtty::{FIGS, LTRS};
use crate::sitor;

/// ITA1 with the first element as the lowest bit. The two shift codes are also spaces.
const ITA1_L: &[u8; 32] = b"\0AE\rYUIO\x0eJGHBCFD \nXZSTWV\x7fKMLRQNP";
const ITA1_F: &[u8; 32] = b"\x0012\r34\x005 67+89\x000\x0f\n,:.\0?'\x7f()=-/\0%";
/// MTK-2, the Russian form of ITA2: code 0 shifts to Cyrillic.
const MTK2: &str = "\0Е\nА СИУ\rДРЙНФЦКТЗЛВХЫПЯОБГ\0МЬЖ\0";
const MTK2_F: &str = "\x003\n- '87\r\x05Ч\x07,!:(5\")2#6019?&\0./;\0";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Code {
    Ascii7,
    Ascii8,
    Ita1,
    Ita2,
    Mtk2,
    Ccir476,
    Hex,
    Binary,
}

pub const ALL: [(Code, &str); 8] = [
    (Code::Ascii7, "ASCII 7 bit"),
    (Code::Ascii8, "ASCII 8 bit"),
    (Code::Ita1, "ITA1"),
    (Code::Ita2, "ITA2"),
    (Code::Mtk2, "MTK-2"),
    (Code::Ccir476, "CCIR 476"),
    (Code::Hex, "Hex"),
    (Code::Binary, "Binary"),
];

impl Code {
    pub fn name(self) -> &'static str {
        ALL.iter().find(|v| v.0 == self).map_or("", |v| v.1)
    }
    fn bits(self) -> usize {
        match self {
            Code::Ita1 | Code::Ita2 | Code::Mtk2 => 5,
            Code::Ascii7 | Code::Ccir476 => 7,
            Code::Ascii8 | Code::Hex => 8,
            Code::Binary => 1,
        }
    }
    /// The bits from one character to the next. More than `bits` = start and stop bits.
    fn lengths(self) -> &'static [usize] {
        match self {
            Code::Ita1 | Code::Ita2 | Code::Mtk2 => &[5, 7, 8],
            Code::Ascii7 => &[7, 9, 10, 11],
            Code::Ascii8 => &[8, 10, 11],
            Code::Ccir476 => &[7],
            Code::Hex => &[8],
            Code::Binary => &[1],
        }
    }
}

/// How to read characters from bits.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Format {
    pub code: Code,
    /// Bits from one character to the next.
    pub length: usize,
    /// The first bit on the air is the lowest bit.
    pub low_first: bool,
    pub inverted: bool,
}

impl Format {
    pub fn label(&self) -> String {
        let n = self.code.bits();
        let mut s = self.code.name().to_string();
        if self.length > n {
            s += &format!(", start + {}", if self.length - n == 2 { "stop".into() } else { format!("{} more", self.length - n - 1) });
        }
        if !self.low_first {
            s += ", high bit first";
        }
        if self.inverted {
            s += ", inverted";
        }
        s
    }

    /// The code value at a place. `None` = the start or the stop bit is wrong.
    fn value(&self, b: &[u8], at: usize) -> Option<u8> {
        let v = u8::from(self.inverted);
        let n = self.code.bits();
        let framed = self.length > n;
        if framed && (b[at] ^ v == 1 || b[at + self.length - 1] ^ v == 0) {
            return None;
        }
        let d = &b[at + usize::from(framed)..][..n];
        let add = |a: u8, x: &u8| a << 1 | (x ^ v);
        Some(if self.low_first { d.iter().rev().fold(0, add) } else { d.iter().fold(0, add) })
    }
}

/// The state of a reader: letters or figures.
#[derive(Clone, Copy, Default)]
struct Shift {
    figures: bool,
    cyrillic: bool,
}

/// A character: '\0' = nothing to print, and '\u{fffd}' = not possible in the code.
fn character(code: Code, v: u8, s: &mut Shift) -> char {
    let set = |f: bool, s: &mut Shift| {
        s.figures = f;
        '\0'
    };
    match code {
        Code::Ascii7 | Code::Ascii8 => match v {
            b'\r' | 0 | 7 | 0x7F => '\0',
            b'\n' | b'\t' | 32..=126 => v as char,
            _ => '\u{fffd}',
        },
        Code::Ita1 => match if s.figures { ITA1_F } else { ITA1_L }[v as usize] {
            0x0E => {
                s.figures = true;
                ' '
            }
            0x0F => {
                s.figures = false;
                ' '
            }
            b'\r' | 0 | 0x7F => '\0',
            c => c as char,
        },
        Code::Ita2 | Code::Mtk2 => match v {
            31 => {
                s.cyrillic = false;
                set(false, s)
            }
            27 => set(true, s),
            0 if code == Code::Mtk2 => {
                s.cyrillic = true;
                set(false, s)
            }
            _ => {
                let c = if s.figures {
                    if code == Code::Mtk2 { MTK2_F.chars().nth(v as usize).unwrap() } else { FIGS[v as usize] as char }
                } else if s.cyrillic {
                    MTK2.chars().nth(v as usize).unwrap()
                } else {
                    LTRS[v as usize] as char
                };
                if matches!(c, '\r' | '\x05' | '\x07') { '\0' } else { c }
            }
        },
        Code::Ccir476 => match v {
            sitor::LETTERS => set(false, s),
            sitor::FIGURES => set(true, s),
            // Idle and request signals.
            0x0F | 0x33 | 0x66 => '\0',
            _ => match sitor::CODES.iter().find(|c| c.0 == v) {
                Some(c) => match if s.figures { c.2 } else { c.1 } {
                    b'\r' | 7 => '\0',
                    c => c as char,
                },
                None => '\u{fffd}',
            },
        },
        Code::Hex | Code::Binary => v as char,
    }
}

/// The share of a character in usual text, against all characters.
fn share(c: char, code: Code, figures: bool) -> f64 {
    const LETTERS: [f64; 26] =
        [8.2, 1.5, 2.8, 4.3, 12.7, 2.2, 2.0, 6.1, 7.0, 0.2, 0.8, 4.0, 2.4, 6.7, 7.5, 1.9, 0.1, 6.0, 6.3, 9.1, 2.8, 1.0, 2.4, 0.2, 2.0, 0.1];
    let ascii = matches!(code, Code::Ascii7 | Code::Ascii8);
    match c {
        ' ' => 0.16,
        '\n' => 0.01,
        '\0' => 0.01,
        'A'..='Z' | 'a'..='z' => {
            let p = LETTERS[(c.to_ascii_uppercase() as u8 - b'A') as usize] / 100.0 * 0.72;
            // Upper and lower case each have a part of the letters.
            if ascii { p * 0.5 } else { p }
        }
        '0'..='9' => {
            if figures {
                0.065
            } else {
                0.006
            }
        }
        '\u{fffd}' => 1e-4,
        _ if c.is_ascii() => {
            if figures {
                0.012
            } else {
                0.0012
            }
        }
        _ => 1e-4,
    }
}

/// Weight of evidence for text, in bits, for one character.
fn weight(f: &Format, v: Option<u8>, last: Option<u8>, s: &mut Shift) -> (f64, char) {
    let Some(v) = v else { return (-4.0, '\u{fffd}') };
    let was = s.figures;
    let c = character(f.code, v, s);
    let framed = if f.length > f.code.bits() { 2 } else { 0 };
    let shift = c == '\0' && s.figures != was;
    let p = if shift { 0.03 } else { share(c, f.code, was) };
    let mut w = (p * 2f64.powi((f.code.bits() + framed) as i32)).log2().max(-6.0);
    // The same character again is idle, not text. Double letters lose only a little.
    if last == Some(v) {
        w = w.min(-1.5);
    }
    (w, c)
}

fn push(out: &mut String, c: char) {
    match c {
        '\0' => {}
        '\u{fffd}' => out.push('·'),
        c => out.push(c),
    }
}

/// All characters from a place on.
pub fn read(b: &[u8], f: Format, from: usize) -> String {
    let mut out = String::new();
    match f.code {
        Code::Binary => return b[from.min(b.len())..].iter().map(|v| char::from(b'0' + v)).collect(),
        Code::Hex => {
            for (i, at) in (from..b.len().saturating_sub(7)).step_by(8).enumerate() {
                out += &format!("{:02X}{}", f.value(b, at).unwrap_or(0), if i % 16 == 15 { '\n' } else { ' ' });
            }
            return out;
        }
        _ => {}
    }
    let mut s = Shift::default();
    for at in (from..(b.len() + 1).saturating_sub(f.length)).step_by(f.length) {
        push(&mut out, f.value(b, at).map_or('\u{fffd}', |v| character(f.code, v, &mut s)));
    }
    out
}

fn formats(code: Code) -> impl Iterator<Item = Format> {
    code.lengths().iter().flat_map(move |&length| {
        [(true, false), (true, true), (false, false), (false, true)].map(|(low_first, inverted)| Format {
            code,
            length,
            low_first,
            inverted,
        })
    })
}

/// The best way to read bits with one code: the format and the first bit.
pub fn fit(b: &[u8], code: Code) -> (Format, usize) {
    let plain = Format { code, length: code.bits(), low_first: code != Code::Hex, inverted: false };
    if matches!(code, Code::Hex | Code::Binary) {
        return (plain, 0);
    }
    let mut best = (f64::MIN, plain, 0);
    for f in formats(code) {
        for from in 0..f.length.min(b.len()) {
            let (mut s, mut sum, mut last) = (Shift::default(), 0.0, None);
            for at in (from..(b.len() + 1).saturating_sub(f.length)).step_by(f.length) {
                let v = f.value(b, at);
                sum += weight(&f, v, last, &mut s).0;
                last = v;
            }
            // Weight for each bit of input: long and short characters compare fairly.
            if sum > best.0 {
                best = (sum, f, from);
            }
        }
    }
    (best.1, best.2)
}

/// A readable string in the bits.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub format: Format,
    /// The first bit, and the number of bits.
    pub at: usize,
    pub bits: usize,
    pub text: String,
    /// The evidence for text, in bits. 10 more = 1000 times less likely by chance.
    pub evidence: f64,
}

/// Search for readable strings with each code, bit offset, bit order and polarity.
/// The limit rises with the number of places, so that random bits give about one
/// false string in 1000 searches.
pub fn strings(b: &[u8]) -> Vec<Hit> {
    const CODES: [Code; 5] = [Code::Ascii8, Code::Ascii7, Code::Ita2, Code::Ita1, Code::Ccir476];
    let ways: usize = CODES.iter().map(|c| c.lengths().len() * 4).sum();
    let limit = ((b.len().max(100) * ways) as f64).log2() + 10.0;
    let mut hits: Vec<Hit> = vec![];
    for f in CODES.into_iter().flat_map(formats) {
        for from in 0..f.length {
            // The part with the largest sum; a sum below 0 starts again.
            let (mut s, mut last, mut sum) = (Shift::default(), None, 0.0);
            let (mut start, mut top, mut end) = (from, 0.0, from);
            let ends = (b.len() + 1).saturating_sub(f.length);
            let mut at = from;
            while at < ends || top >= limit {
                let done = at >= ends;
                if !done {
                    let v = f.value(b, at);
                    sum += weight(&f, v, last, &mut s).0;
                    last = v;
                    if sum > top {
                        (top, end) = (sum, at + f.length);
                    }
                }
                if done || sum <= 0.0 || sum < top - 25.0 {
                    if top >= limit {
                        let text = read(&b[..end], f, start);
                        if varied(&text) {
                            hits.push(Hit { format: f, at: start, bits: end - start, text, evidence: top });
                        }
                        // Go on after the string.
                        at = end;
                    } else {
                        at += f.length;
                    }
                    (s, last, sum, start, top, end) = (Shift::default(), None, 0.0, at, 0.0, at);
                    continue;
                }
                at += f.length;
            }
        }
    }
    hits.sort_by(|a, b| b.evidence.total_cmp(&a.evidence));
    // One string for each place: the strongest reading.
    let mut keep: Vec<Hit> = vec![];
    for h in hits {
        let over = |k: &Hit| (k.at + k.bits).min(h.at + h.bits).saturating_sub(k.at.max(h.at));
        if keep.iter().all(|k| 3 * over(k) < h.bits.min(k.bits)) {
            keep.push(h);
        }
    }
    keep.sort_by_key(|h| h.at);
    keep
}

/// A short pattern that repeats is not a string.
fn varied(t: &str) -> bool {
    let mut n = std::collections::BTreeMap::new();
    t.chars().for_each(|c| *n.entry(c).or_insert(0usize) += 1);
    n.len() >= 6 && n.values().max().is_some_and(|m| m * 5 < t.chars().count() * 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::Rng;

    const TEXT: &str = "GALE WARNING NORTH SEA WIND NORTHWEST 8 TO 9 SEA STATE VERY ROUGH EXPECTED SOON";

    /// The bits of a text, start and stop bits when the length asks for them.
    fn bits(text: &str, f: Format) -> Vec<u8> {
        let n = f.code.bits();
        let mut v: Vec<u8> = match f.code {
            Code::Ita2 => crate::rtty::encode(text),
            Code::Ita1 => {
                // Letters only: a figure shift is also a space.
                text.bytes().filter_map(|c| ITA1_L.iter().position(|v| *v == c)).map(|v| v as u8).collect()
            }
            Code::Ccir476 => text.bytes().filter_map(|c| sitor::CODES.iter().find(|v| v.1 == c)).map(|v| v.0).collect(),
            _ => text.bytes().collect(),
        };
        v.drain(..)
            .flat_map(|c| {
                let mut d: Vec<u8> = (0..n).map(|i| c >> i & 1).collect();
                if !f.low_first {
                    d.reverse();
                }
                if f.length > n {
                    d.insert(0, 0);
                    d.resize(f.length, 1);
                }
                d
            })
            .map(|b| b ^ u8::from(f.inverted))
            .collect()
    }

    #[test]
    fn finds_a_string_in_random_bits_with_each_code() {
        let mut r = Rng::new(5);
        for code in [Code::Ascii7, Code::Ascii8, Code::Ita1, Code::Ita2, Code::Ccir476] {
            for f in formats(code) {
                let mut b: Vec<u8> = (0..3001).map(|_| r.bit()).collect();
                b.extend(bits(TEXT, f));
                b.extend((0..2000).map(|_| r.bit()));
                let h = strings(&b);
                let ok = h.iter().any(|h| h.text.contains("WARNING NORTH SEA WIND NORTHWEST"));
                assert!(ok, "{}: {h:?}", f.label());
            }
        }
    }

    #[test]
    fn random_and_idle_bits_have_no_strings() {
        for seed in 0..12 {
            let mut r = Rng::new(seed);
            let b: Vec<u8> = (0..20_000).map(|_| r.bit()).collect();
            assert_eq!(strings(&b), vec![], "seed {seed}");
        }
        for p in [&[0u8][..], &[1], &[0, 1], &[0, 1, 1], &[1, 1, 0, 1, 0], &[0, 0, 1, 0, 1, 1, 1]] {
            let b: Vec<u8> = p.iter().copied().cycle().take(20_000).collect();
            assert_eq!(strings(&b), vec![], "pattern {p:?}");
        }
    }

    #[test]
    fn fit_finds_the_format() {
        let f = Format { code: Code::Ita2, length: 7, low_first: true, inverted: true };
        let mut b = vec![1, 0, 1];
        b.extend(bits(&TEXT.repeat(3), f));
        let (g, at) = fit(&b, Code::Ita2);
        assert_eq!((g, at), (f, 3));
        assert!(read(&b, g, at).starts_with("GALE WARNING"));
    }

    #[test]
    fn tables_have_32_places() {
        assert_eq!(MTK2.chars().count(), 32);
        assert_eq!(MTK2_F.chars().count(), 32);
        assert_eq!(ITA1_L[1], b'A');
        assert_eq!(ITA1_F[15], b'0');
    }
}
