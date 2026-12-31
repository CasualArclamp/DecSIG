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
    /// The bits from one character to the next, and if there are start and stop bits.
    fn lengths(self) -> &'static [(usize, bool)] {
        match self {
            Code::Ita1 | Code::Ita2 | Code::Mtk2 => &[(5, false), (7, true), (8, true)],
            // 8 without a start bit is 7 bits and parity.
            Code::Ascii7 => &[(7, false), (8, false), (9, true), (10, true), (11, true)],
            Code::Ascii8 => &[(8, false), (10, true), (11, true)],
            Code::Ccir476 => &[(7, false)],
            Code::Hex => &[(8, false)],
            Code::Binary => &[(1, false)],
        }
    }
}

/// How to read characters from bits.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Format {
    pub code: Code,
    /// Bits from one character to the next.
    pub length: usize,
    /// Each character has a start bit and a stop bit, and can follow a gap.
    pub framed: bool,
    /// The first bit on the air is the lowest bit.
    pub low_first: bool,
    pub inverted: bool,
    /// A change of the bit is a 1.
    pub differential: bool,
}

impl Format {
    pub fn label(&self) -> String {
        let n = self.code.bits();
        let mut s = self.code.name().to_string();
        let more = self.length - n - 2 * usize::from(self.framed);
        if self.framed {
            s += ", start + stop";
        }
        if more > 0 {
            s += if self.framed { ", parity or second stop bit" } else { ", parity bit" };
        }
        if !self.low_first {
            s += ", high bit first";
        }
        if self.inverted {
            s += ", inverted";
        }
        if self.differential {
            s += ", differential";
        }
        s
    }

    /// No character starts here: the line is idle before the next start bit.
    fn idle(&self, b: &[u8], at: usize) -> bool {
        self.framed && b[at] ^ u8::from(self.inverted) == 1
    }

    /// The code value at a place. `None` = the stop bit is wrong.
    fn value(&self, b: &[u8], at: usize) -> Option<u8> {
        let v = u8::from(self.inverted);
        let n = self.code.bits();
        let framed = self.framed;
        if framed && b[at + self.length - 1] ^ v == 0 {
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
    // From А to Я.
    const CYRILLIC: [f64; 32] = [
        8.0, 1.6, 4.5, 1.7, 3.0, 8.5, 0.9, 1.7, 7.4, 1.2, 3.5, 4.4, 3.2, 6.7, 11.0, 2.8, 4.7, 5.5, 6.3, 2.6, 0.3, 1.0, 0.5, 1.4, 0.7, 0.4,
        0.1, 1.9, 1.7, 0.3, 0.6, 2.0,
    ];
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
        'А'..='Я' => CYRILLIC[(c as u32 - 'А' as u32) as usize] / 100.0 * 0.72,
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
    let (was, before) = (s.figures, *s);
    let c = character(f.code, v, s);
    let framed = if f.framed { 2 } else { 0 };
    // A shift can start a string, so its weight is a little more than 0.
    let shift = (s.figures, s.cyrillic) != (before.figures, before.cyrillic) || v == 0 && f.code == Code::Mtk2;
    let p = if shift {
        0.035
    } else if v == 0 && f.code == Code::Ita2 {
        // A blank: rare in ITA2, but the shift to Cyrillic in MTK-2.
        0.002
    } else {
        share(c, f.code, was)
    };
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

/// A 1 for each change of the bit. The first bit has no value before it.
fn changes(b: &[u8]) -> Vec<u8> {
    let first = b.first().copied();
    first.into_iter().chain(b.windows(2).map(|w| w[0] ^ w[1])).collect()
}

/// All characters from a place on.
pub fn read(b: &[u8], f: Format, from: usize) -> String {
    if f.differential {
        return read(&changes(b), Format { differential: false, ..f }, from);
    }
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
    let (mut s, mut at) = (Shift::default(), from);
    while at + f.length <= b.len() {
        if f.idle(b, at) {
            at += 1;
            continue;
        }
        push(&mut out, f.value(b, at).map_or('\u{fffd}', |v| character(f.code, v, &mut s)));
        at += f.length;
    }
    out
}

fn formats(code: Code) -> impl Iterator<Item = Format> {
    code.lengths().iter().flat_map(move |&(length, framed)| {
        [(true, false), (true, true), (false, false), (false, true)].map(|(low_first, inverted)| Format {
            code,
            length,
            framed,
            low_first,
            inverted,
            differential: false,
        })
    })
}

/// The weight of a gap before a start bit.
const GAP: f64 = -4.0;

/// The best way to read bits with one code: the format and the first bit.
pub fn fit(b: &[u8], code: Code) -> (Format, usize) {
    let plain = Format { code, length: code.bits(), framed: false, low_first: code != Code::Hex, inverted: false, differential: false };
    if matches!(code, Code::Hex | Code::Binary) {
        return (plain, 0);
    }
    let mut best = (f64::MIN, plain, 0);
    for f in formats(code) {
        for from in 0..f.length.min(b.len()) {
            let (mut s, mut sum, mut last) = (Shift::default(), 0.0, None);
            let (mut at, mut gap) = (from, false);
            while at + f.length <= b.len() {
                if f.idle(b, at) {
                    sum += if gap { 0.0 } else { GAP };
                    gap = true;
                    at += 1;
                    continue;
                }
                let v = f.value(b, at);
                sum += weight(&f, v, last, &mut s).0;
                (last, gap) = (v, false);
                at += f.length;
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
    let changes = changes(b);
    let (mut hits, more) = std::thread::scope(|s| {
        let d = s.spawn(|| search(&changes));
        (search(b), d.join().unwrap_or_default())
    });
    hits.extend(more.into_iter().map(|h| Hit { format: Format { differential: true, ..h.format }, ..h }));
    hits.sort_by(|a, b| b.evidence.total_cmp(&a.evidence));
    // One string for each place: the strongest reading.
    let mut keep: Vec<Hit> = vec![];
    for h in hits {
        if idle_loop(b, &h) {
            continue;
        }
        let over = |k: &Hit| (k.at + k.bits).min(h.at + h.bits).saturating_sub(k.at.max(h.at));
        if keep.iter().all(|k| 3 * over(k) < h.bits.min(k.bits)) {
            keep.push(h);
        }
    }
    keep.iter_mut().for_each(|h| settle(b, &changes, h));
    // The final code can read a mark in a different way.
    keep.retain(|h| !idle_loop(b, h));
    keep.sort_by_key(|h| h.at);
    keep
}

/// A pattern that repeats, such as mains hum on a carrier or the idle signal of a modem. It
/// can look like one word many times. Only the usual test loops count as text then. A longer
/// cycle can be a call sign in a loop, so it must also have a character that calls do not use.
fn idle_loop(b: &[u8], h: &Hit) -> bool {
    let b = &b[h.at..(h.at + h.bits).min(b.len())];
    let cycle = |p: usize| {
        let same = b.iter().zip(&b[p..]).filter(|(a, b)| a == b).count();
        same * 100 >= 90 * (b.len() - p)
    };
    let strange = h.text.chars().any(|c| !c.is_ascii_alphanumeric() && !c.is_whitespace() && !".,/-+?:'()".contains(c));
    let longest = if strange { (b.len() / 3).min(224) } else { 40 };
    b.len() > 120 && marks(&h.text) == 0.0 && (1..=longest).any(cycle)
}

/// Words of test loops and message headers. Their letters are rare in usual text, so
/// the shares of the letters alone can select a wrong code.
const MARKS: [&str; 20] = [
    "RYRYRY",
    "YRYRYR",
    "SGSGSG",
    "TEST",
    "QUICK",
    "BROWN",
    "NNNN",
    "ZCZC",
    "VVV",
    " DE ",
    "INT ZBZ",
    "0123456789",
    "0987654321",
    "CQ CQ",
    " THE ",
    " AND ",
    " OF ",
    "MSG",
    "GMT",
    "UTC",
];

/// The evidence of the marks in a text, bits. A long pattern counts one time for each place.
fn marks(t: &str) -> f64 {
    // The numbers of a test loop can have spaces between them.
    let close: String = t.chars().filter(|c| *c != ' ').collect();
    let count = |w: &&str| {
        let n = t.matches(*w).count();
        if w.starts_with('0') { n.max(close.matches(*w).count()) } else { n }
    };
    MARKS.iter().map(|w| count(w) as f64 * 3.0 * w.trim().len() as f64).sum()
}

/// The weight of all characters in a range, with the text.
fn total(b: &[u8], f: Format, from: usize, end: usize) -> f64 {
    let (mut s, mut last, mut sum, mut gap) = (Shift::default(), None, 0.0, false);
    let mut at = from;
    while at + f.length <= end.min(b.len()) {
        if f.idle(b, at) {
            sum += if gap { 0.0 } else { GAP };
            gap = true;
            at += 1;
            continue;
        }
        let v = f.value(b, at);
        sum += weight(&f, v, last, &mut s).0;
        (last, gap) = (v, false);
        at += f.length;
    }
    sum
}

/// The 5-bit codes have the same characters on the air, so only the text can select one.
/// ITA1 is almost not in use now: it needs more evidence than the others.
fn settle(b: &[u8], changes: &[u8], h: &mut Hit) {
    const FIVE: [Code; 3] = [Code::Ita2, Code::Mtk2, Code::Ita1];
    if !FIVE.contains(&h.format.code) {
        h.evidence += marks(&h.text);
        return;
    }
    let old = h.format;
    let b = if old.differential { changes } else { b };
    let mut best = (f64::MIN, h.clone());
    for f in FIVE.into_iter().flat_map(formats).filter(|f| f.length == old.length && f.framed == old.framed) {
        let f = Format { differential: old.differential, ..f };
        // The polarity of a framed code is known from its start bit.
        if f.framed && f.inverted != old.inverted {
            continue;
        }
        let text = read(&b[..(h.at + h.bits).min(b.len())], Format { differential: false, ..f }, h.at);
        let evidence = total(b, Format { differential: false, ..f }, h.at, h.at + h.bits) + marks(&text);
        let rank = if f.code == Code::Ita1 { 0.85 * evidence - 5.0 } else { evidence };
        if rank > best.0 {
            best = (rank, Hit { format: f, text, evidence, ..*h });
        }
    }
    *h = best.1;
}

/// The text of a signal with the format that the strings show.
#[derive(Clone, Debug)]
pub struct Auto {
    pub format: Format,
    pub at: usize,
    pub strings: usize,
    pub evidence: f64,
    pub text: String,
}

/// Find the correct format and read all bits with it. `None` = no readable text.
pub fn auto(b: &[u8]) -> Option<Auto> {
    auto_after(b, None)
}

/// The same, for a signal that gets longer: the format before stays until a different
/// one is much better.
pub fn auto_after(b: &[u8], old: Option<Format>) -> Option<Auto> {
    let hits = strings(b);
    let sum = |f: Format| hits.iter().filter(|h| h.format == f).map(|h| h.evidence).sum::<f64>();
    let format = hits.iter().map(|h| h.format).max_by(|a, b| sum(*a).total_cmp(&sum(*b)))?;
    let format = old.filter(|o| sum(*o) > 0.4 * sum(format)).unwrap_or(format);
    let mine: Vec<&Hit> = hits.iter().filter(|h| h.format == format).collect();
    // Start and stop bits keep the place after a gap, so all bits up to the next string
    // are read. Without them, only the strings are sure.
    let part = |(i, h): (usize, &&Hit)| {
        let end = mine.get(i + 1).map_or(b.len(), |n| n.at.max(h.at + h.bits)).min(b.len());
        if format.framed { h.text.clone() + &readable(&read(&b[..end], format, h.at + h.bits)) } else { h.text.clone() }
    };
    let text = mine.iter().enumerate().map(part).collect::<Vec<_>>().join(if format.framed { "" } else { "\n" });
    Some(Auto { format, at: mine[0].at, strings: mine.len(), evidence: sum(format), text })
}

const CODES: [Code; 6] = [Code::Ascii8, Code::Ascii7, Code::Ita2, Code::Ita1, Code::Ccir476, Code::Mtk2];

fn search(b: &[u8]) -> Vec<Hit> {
    // The search reads the bits and also their changes.
    let ways: usize = 2 * CODES.iter().map(|c| c.lengths().len() * 4).sum::<usize>();
    let limit = ((b.len().max(100) * ways) as f64).log2() + 10.0;
    let mut hits: Vec<Hit> = vec![];
    for f in CODES.into_iter().flat_map(formats) {
        for from in 0..f.length {
            // The part with the largest sum; a sum below 0 starts again.
            let (mut s, mut last, mut sum) = (Shift::default(), None, 0.0);
            let (mut start, mut top, mut end) = (from, 0.0, from);
            let ends = (b.len() + 1).saturating_sub(f.length);
            let (mut at, mut gap) = (from, false);
            while at < ends || top >= limit {
                let done = at >= ends;
                let idle = !done && f.idle(b, at);
                // Without text yet, a gap would move all start points to one place.
                if idle && top < 12.0 {
                    at += (f.length + from - at % f.length - 1) % f.length + 1;
                    (s, last, sum, start, top, end) = (Shift::default(), None, 0.0, at, 0.0, at);
                    gap = false;
                    continue;
                }
                if idle {
                    sum += if gap { 0.0 } else { GAP };
                    gap = true;
                } else if !done {
                    gap = false;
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
                        at += if idle { 1 } else { f.length };
                    }
                    gap = false;
                    (s, last, sum, start, top, end) = (Shift::default(), None, 0.0, at, 0.0, at);
                    continue;
                }
                at += if idle { 1 } else { f.length };
            }
        }
    }
    hits
}

/// The lines that are mostly readable. Others are noise or a jump in the signal.
fn readable(t: &str) -> String {
    let good = |l: &&str| l.chars().filter(|c| *c == '·').count() * 5 < l.chars().count();
    t.split_inclusive('\n').filter(good).collect()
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

    const RUSSIAN: &str = "ШТОРМОВОЕ ПРЕДУПРЕЖДЕНИЕ В СЕВЕРНОМ МОРЕ ВЕТЕР СЕВЕРО ЗАПАДНЫЙ";

    #[test]
    fn hum_is_not_text() {
        // "DORNAP" came from a pattern of 18 bits.
        for seed in 0..40 {
            let mut r = decsig_dsp::Rng::new(seed);
            let p = 9 + r.below(27);
            let one: Vec<u8> = (0..p).map(|_| r.bit()).collect();
            let b: Vec<u8> = (0..2400).map(|i| one[i % p] ^ u8::from(r.below(100) == 0)).collect();
            let h: Vec<String> = strings(&b).into_iter().map(|h| h.text).filter(|t| marks(t) == 0.0).collect();
            assert!(h.is_empty(), "{h:?}");
        }
    }

    #[test]
    fn the_idle_signal_of_a_modem_is_not_text() {
        // The characters "TuE]QW" with a start bit and a stop bit, as XSL gave them.
        let word: Vec<u8> = b"TuE]QW".iter().flat_map(|c| std::iter::once(0).chain((0..7).map(move |i| c >> i & 1)).chain([1])).collect();
        let b: Vec<u8> = word.iter().copied().cycle().take(700).collect();
        for h in strings(&b) {
            assert!(!h.text.contains("E]QW"), "{}", h.text);
        }
    }

    #[test]
    fn auto_finds_the_format_with_gaps_and_differential_bits() {
        let mut r = Rng::new(9);
        for (length, framed, low_first, inverted, differential) in
            [(10, true, true, false, false), (10, true, true, true, true), (8, false, false, false, true), (11, true, true, false, false)]
        {
            let f = Format { code: Code::Ascii8, length, framed, low_first, inverted, differential };
            let mut b: Vec<u8> = (0..500).map(|_| r.bit()).collect();
            for word in TEXT.to_lowercase().repeat(3).split_inclusive(' ') {
                b.extend(bits(word, f));
                if framed {
                    // An operator types: a gap after each word.
                    b.extend(vec![u8::from(!inverted); r.below(30)]);
                }
            }
            if differential {
                let mut last = 0;
                b.iter_mut().for_each(|v| {
                    last ^= *v;
                    *v = last;
                });
            }
            let a = auto(&b).expect("text");
            assert_eq!(a.format, f, "{} {}", a.format.label(), a.text);
            assert!(a.text.matches("north sea wind northwest 8 to 9").count() == 3, "{}", a.text);
        }
    }

    /// The bits of a text, start and stop bits when the length asks for them.
    fn bits(text: &str, f: Format) -> Vec<u8> {
        let n = f.code.bits();
        let mut v: Vec<u8> = match f.code {
            Code::Ita2 => crate::rtty::encode(text),
            Code::Ita1 => {
                // Letters only: a figure shift is also a space.
                text.bytes().filter_map(|c| ITA1_L.iter().position(|v| *v == c)).map(|v| v as u8).collect()
            }
            // Real traffic repeats the shift to Cyrillic after numbers and lines. With one
            // shift only, ITA2 reads the same text in Latin letters almost as well.
            Code::Mtk2 => text
                .split_inclusive(' ')
                .flat_map(|w| std::iter::once('\0').chain(w.chars()))
                .filter_map(|c| MTK2.chars().position(|v| v == c))
                .map(|v| v as u8)
                .collect(),
            Code::Ccir476 => text.bytes().filter_map(|c| sitor::CODES.iter().find(|v| v.1 == c)).map(|v| v.0).collect(),
            _ => text.bytes().collect(),
        };
        v.drain(..)
            .flat_map(|c| {
                let mut d: Vec<u8> = (0..n).map(|i| c >> i & 1).collect();
                if !f.low_first {
                    d.reverse();
                }
                if f.framed {
                    d.insert(0, 0);
                }
                d.resize(f.length, 1);
                d
            })
            .map(|b| b ^ u8::from(f.inverted))
            .collect()
    }

    #[test]
    fn finds_a_string_in_random_bits_with_each_code() {
        let mut r = Rng::new(5);
        for code in CODES {
            for f in formats(code) {
                let mut b: Vec<u8> = (0..3001).map(|_| r.bit()).collect();
                let text = if code == Code::Mtk2 { RUSSIAN } else { TEXT };
                b.extend(bits(text, f));
                b.extend((0..2000).map(|_| r.bit()));
                let h = strings(&b);
                let ok = h.iter().any(|h| {
                    h.text.contains(if code == Code::Mtk2 {
                        "СЕВЕРНОМ МОРЕ ВЕТЕР"
                    } else {
                        "WARNING NORTH SEA WIND NORTHWEST"
                    })
                });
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
        let f = Format { code: Code::Ita2, length: 7, framed: true, low_first: true, inverted: true, differential: false };
        let mut b = vec![1, 0, 1];
        b.extend(bits(&TEXT.repeat(3), f));
        let (g, at) = fit(&b, Code::Ita2);
        assert_eq!((g, at), (f, 3));
        assert!(read(&b, g, at).starts_with("GALE WARNING"));
    }

    /// The bits of a real STANAG 4285 test loop: RY, SG and rows of numbers.
    #[test]
    fn a_test_loop_is_ita2() {
        let text = "VZCZCABC001\r\nALL DE FUE   ALL DE FUE    ALL DE FUE\r\n\n\nTESTING   TESTING    TESTING\r\n\n\nRYRYRYRYRYRYRYRYRYRYRYRYRYRYRYRY\r\nSGSGSGSGSGSGSGSGSGSGSGSGSGSGSGSG\r\n\n\n0 9 8 7 6 5 4 3 2 1\r\n0 1 2 3 4 5 6 7 8 9\r\n\nINT ZBZ INT ZBZ INT ZBZ\r\n\n NNNN\r\n\n";
        let mut b = vec![];
        let mut old = None;
        for turn in 0..6 {
            for c in crate::rtty::encode(text) {
                b.push(0);
                b.extend((0..5).map(|i| c >> i & 1));
                b.extend([1, 1]);
            }
            // The window sees a different part each time.
            let a = auto_after(&b[turn * 137..], old).expect("text");
            assert_eq!(a.format.code, Code::Ita2, "turn {turn}: {}", a.text);
            assert!(a.text.contains("RYRYRYRY") && a.text.contains("ALL DE FUE"), "{}", a.text);
            old = Some(a.format);
        }
    }

    #[test]
    fn tables_have_32_places() {
        assert_eq!(MTK2.chars().count(), 32);
        assert_eq!(MTK2_F.chars().count(), 32);
        assert_eq!(ITA1_L[1], b'A');
        assert_eq!(ITA1_F[15], b'0');
    }
}
