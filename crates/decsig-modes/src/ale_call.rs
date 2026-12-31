// made by CasualArclamp
//! The contents of a 2G ALE transmission (MIL-STD-188-141C, Appendix A): the called and
//! the calling station, the text messages, and the command words.

pub const DATA: u32 = 0;
pub const THRU: u32 = 1;
pub const TO: u32 = 2;
pub const TWAS: u32 = 3;
pub const FROM: u32 = 4;
pub const TIS: u32 = 5;
pub const CMD: u32 = 6;
pub const REP: u32 = 7;

/// The mark for one lost word of three characters.
const LOST: &str = "···";

pub fn chars(w: u32) -> [u8; 3] {
    [14, 7, 0].map(|s| (w >> s & 0x7F) as u8)
}

/// All characters can be in an address.
pub fn is_address(w: u32) -> bool {
    chars(w).iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || b"@?".contains(c))
}

/// All characters can be in a text message.
pub fn is_text(w: u32) -> bool {
    chars(w).iter().all(|c| (0x20..0x60).contains(c))
}

/// The place of one word on the clock of a transmission.
#[derive(Clone, Copy, Debug)]
pub enum Cell {
    Word(u32),
    /// There is a signal, but no correct word.
    Lost,
    /// No signal.
    Quiet,
}
use Cell::{Lost, Quiet, Word};

fn kind(c: Option<&Cell>) -> Option<u32> {
    match c {
        Some(Word(w)) => Some(w >> 21),
        _ => None,
    }
}

struct Address {
    text: String,
    /// The first place after it.
    next: usize,
    /// No part is missing.
    full: bool,
    /// The last word has a stuff character, so nothing can follow.
    ends: bool,
}

/// The address that starts at `i`. Its next words are DATA and REP in turn.
fn address(cells: &[Cell], i: usize) -> Address {
    let Word(first) = cells[i] else { unreachable!() };
    let c = chars(first);
    let mut a = Address { text: String::new(), next: i + 1, full: true, ends: c.contains(&b'@') };
    let add = |a: &mut Address, w: u32| {
        let c = chars(w);
        a.text.extend(c.iter().map(|c| *c as char));
        a.ends = c.contains(&b'@');
    };
    add(&mut a, first);
    let mut want = DATA;
    while !a.ends && a.next < cells.len() {
        let fits = |c: Option<&Cell>, want: u32| matches!(c, Some(Word(w)) if w >> 21 == want && is_address(*w));
        match cells[a.next] {
            Word(w) if fits(cells.get(a.next), want) => add(&mut a, w),
            Lost => {
                a.full = false;
                a.text += LOST;
                if !fits(cells.get(a.next + 1), want ^ REP) {
                    a.next += 1;
                    break;
                }
            }
            _ => break,
        }
        a.next += 1;
        want ^= REP;
    }
    // A special address keeps its pattern.
    if !a.text.starts_with('@') && a.text != "?@?" {
        a.text.truncate(a.text.trim_end_matches('@').len());
    }
    a
}

/// The name of a called address.
fn called(a: &str) -> String {
    let b = a.as_bytes();
    match b {
        b"@?@" => "all stations".into(),
        b"@@?" => "any station, with an answer".into(),
        b"?@?" => "all stations of the link".into(),
        b"@@@" => "no station (test)".into(),
        [b'@', c, b'@'] => format!("all stations that end with {}", *c as char),
        [b'@', b'@', c] => format!("any station that ends with {}, with an answer", *c as char),
        [b'@', c, d] => format!("any station that ends with {}{}, with an answer", *c as char, *d as char),
        _ => a.into(),
    }
}

/// The frame check of A.5.6.1.
pub fn check(words: &[u32]) -> u16 {
    let c = words
        .iter()
        .flat_map(|w| (0..24).rev().map(move |i| (w >> i & 1) as u16))
        .fold(0xFFFFu16, |c, b| if c >> 15 ^ b == 1 { c << 1 ^ 0x1021 } else { c << 1 });
    !c
}

/// A time value of table A-XX.
fn span(v: u32) -> String {
    let n = v & 31;
    match v >> 5 {
        _ if v == 127 => "at a date".into(),
        _ if v == 126 => "no limit".into(),
        0 => format!("{:.1} s", f64::from(n) * 0.13066),
        1 => format!("{:.0} s", f64::from(n) * 1.176),
        2 => format!("{n} min"),
        _ => format!("{n} h"),
    }
}

fn modem(v: u32) -> String {
    const NAMES: [&str; 8] = ["", "ALE modem", "188-110 serial", "188-110 16-tone", "188-110 39-tone", "ANDVT", "FSK 170 Hz", "FSK 850 Hz"];
    const RATE: [u32; 8] = [75, 150, 300, 600, 1200, 2400, 4800, 0];
    match v {
        1..=7 => NAMES[v as usize].into(),
        127 => "a list follows".into(),
        _ if (v >> 4 == 2 || v >> 4 == 3) && v & 7 != 7 => {
            let name = if v >> 4 == 2 { "STANAG 4285" } else { "STANAG 4529" };
            format!("{name} {} bit/s, {} interleaver", RATE[(v & 7) as usize], if v & 8 == 0 { "short" } else { "long" })
        }
        _ => format!("code {v}"),
    }
}

/// A command word that is not a text message. `next` is the word after it. `None` is a
/// value that the standard does not define.
fn command(w: u32, next: Option<u32>) -> Option<String> {
    let [a, b, c] = chars(w);
    let low = |from: u32, len: u32| w >> from & ((1 << len) - 1);
    let next = next.filter(|n| n >> 21 == DATA && n >> 20 & 1 == 0);
    let c = u32::from(c);
    Some(match a {
        b'a' => {
            let (echo, sinad, errors) = (low(10, 3), low(5, 5), low(0, 5));
            let mut s = String::from("Link quality: ");
            s += &if sinad == 31 { "SINAD not measured".into() } else { format!("SINAD {sinad} dB") };
            const BER: [f32; 15] = [0.7, 2.1, 3.6, 5.1, 6.7, 8.3, 10.0, 11.8, 13.7, 15.6, 17.7, 20.0, 22.4, 25.0, 28.0];
            s += &match errors {
                0 => ", bit errors less than 1 %".into(),
                31 => String::new(),
                e if e < 15 => format!(", bit errors {} %", BER[e as usize]),
                _ => ", bit errors 30 % or more".into(),
            };
            s += &match echo {
                7 => String::new(),
                6 => ", echoes 6 ms or more".into(),
                e => format!(", echoes {e} ms"),
            };
            s + if low(13, 1) == 1 { ", asks for a report" } else { "" }
        }
        b'n' => {
            let level = |v: u32| if v == 127 { "not known".into() } else { format!("{v} dB") };
            format!("Noise report: maximum {}, mean {}", level(low(7, 7)), level(c))
        }
        b't' => {
            let what = match b {
                b'a' => "make the answer slots longer",
                b'b' => "station busy",
                b'c' => "channel busy",
                b'd' => "set the dwell time",
                b'h' => "stop and wait",
                b'l' => "contact later",
                b'm' => "meet me",
                b'n' => "ask the operator, or answer no",
                b'o' => "ask the operator for an answer",
                b'p' => "do again at intervals",
                b'q' => "quiet contact",
                b'r' => "answer and wait",
                b's' => "set the sounding interval",
                b't' => "tune and wait",
                b'w' => "set the answer slots",
                b'x' => return Some("Command: do not answer".into()),
                b'y' => return Some("Command: year and date".into()),
                b'z' => return Some("Command: Zulu time".into()),
                _ => return None,
            };
            format!("Command: {what}, {}", span(c))
        }
        b'm' => match b {
            b'n' => format!("Modem: {}", modem(c)),
            b'c' => format!("Encryption device: code {c}"),
            b'a' => format!("Analogue port: {c}"),
            b'd' => format!("Data port: {c}"),
            b'q' => format!("Digital squelch: {c}"),
            _ => return None,
        },
        b'v' => match b {
            b's' => "Command: report the version".into(),
            b'c' => "Command: report the capabilities".into(),
            _ => return None,
        },
        b'p' => {
            let (ask, relative, up, v) = (low(13, 1) == 1, low(12, 1) == 1, low(11, 1) == 1, low(5, 6));
            let value = if relative { format!("{}{v} dB", if up { "+" } else { "-" }) } else { format!("{v} dBW") };
            format!("Power: {}{value}", if ask { "change to " } else { "is " })
        }
        b'f' => {
            // Five decimal digits of kHz in the next word, then 100 Hz and 10 Hz.
            let digits: Vec<u32> = (0..5).rev().map(|i| next.map(|n| n >> (4 * i) & 15)).collect::<Option<_>>()?;
            let (kind, d1, d2) = (low(8, 6), low(4, 4), low(0, 4));
            if digits.iter().chain([&d1, &d2]).any(|d| *d > 9) {
                return None;
            }
            let khz = digits.iter().fold(0, |a, d| a * 10 + d);
            let sign = match kind {
                0 => "",
                0b10_0000 => "+",
                0b11_0000 => "-",
                _ => return None,
            };
            format!("Frequency: {sign}{khz}.{d1}{d2} kHz")
        }
        b'~' => {
            const DOUBT: [&str; 8] = ["none", "20 ms", "100 ms", "500 ms", "2 s", "10 s", "60 s", "not known"];
            let (q, sec, tick) = (low(11, 3), low(5, 6), low(0, 5));
            if sec == 63 {
                return Some(if tick == 30 { "Time: asks for the time" } else { "Time: not known" }.into());
            }
            if sec > 59 || tick > 24 {
                return None;
            }
            const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
            let date = next.map(|n| (n >> 16 & 15, n >> 11 & 31, n & 2047)).filter(|d| (1..13).contains(&d.0) && d.1 > 0 && d.2 < 1440);
            let doubt = DOUBT[q as usize];
            match date {
                Some((m, d, min)) => {
                    let month = MONTHS[m as usize - 1];
                    format!("Time: {d} {month} {:02}:{:02}:{sec:02}, uncertainty {doubt}", min / 60, min % 60)
                }
                None => format!("Time: second {sec}.{:02}, uncertainty {doubt}", tick * 4),
            }
        }
        b'|' => format!("Special function of a maker: {:04X}", low(0, 14)),
        b'b' => "Data block message (not read)".into(),
        b'c' => "Command: channels".into(),
        b'l' => "Command: location".into(),
        b'r' => "Command: link quality report".into(),
        b'`' => "Command: advanced link quality".into(),
        _ => return None,
    })
}

/// The characters of the words from `i` until the section ends. `None` shows that the
/// end is not here yet.
fn message(cells: &[Cell], mut i: usize, mut want: u32, closed: bool, fits: impl Fn(u32) -> bool) -> Option<(String, usize)> {
    let mut s = String::new();
    while i < cells.len() {
        match cells[i] {
            Word(w) if w >> 21 == want && fits(w) => s.extend(chars(w).iter().map(|c| *c as char)),
            Word(w) if !matches!(w >> 21, DATA | REP) => return Some((s, i)),
            _ => s += LOST,
        }
        want ^= REP;
        i += 1;
    }
    closed.then_some((s, i))
}

/// The lines for the cells of one transmission, with the place that ends each one.
/// `closed` shows that the signal stops after the last cell.
pub fn lines(cells: &[Cell], closed: bool) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = vec![];
    let mut to: Vec<Address> = vec![];
    // The words that the next frame check covers, when none is lost.
    let mut sum: Option<Vec<u32>> = None;
    let mut i = 0;
    while i < cells.len() {
        let k = kind(cells.get(i));
        let after = i > 0 && !to.is_empty();
        // All the addresses are known when the calling part is over.
        if matches!(k, Some(CMD | FROM | TIS | TWAS)) && after {
            if matches!(cells[i - 1], Lost | Quiet)
                && let Some(a) = to.last_mut()
                && a.full
                && !a.ends
            {
                a.full = false;
                a.text += LOST;
            }
            let all: Vec<&Address> = to.iter().filter(|a| a.full).collect();
            let mut names: Vec<&str> = vec![];
            for a in &to {
                let head = a.text.trim_end_matches('·');
                // A scanning call has only the first three characters of a long address.
                let part = all.iter().any(|b| b.text.len() > head.len() && b.text.starts_with(head) && head.len() == 3)
                    || !a.full && all.iter().any(|b| b.text.starts_with(head));
                if !part && !names.contains(&a.text.as_str()) {
                    names.push(&a.text);
                }
            }
            if !names.is_empty() {
                let list: Vec<String> = names.iter().map(|n| called(n)).collect();
                out.push((i - 1, format!("To: {}", list.join(", "))));
            }
            to.clear();
            sum = Some(vec![]);
        }
        let Word(w) = cells[i] else {
            sum = None;
            // The start of a message can be lost.
            let run = cells[i + 1..].iter().take(3).filter(|c| matches!(c, Word(w) if matches!(w >> 21, DATA | REP) && is_text(*w)));
            if matches!(cells[i], Lost)
                && i > 0
                && matches!(cells[i - 1], Word(_))
                && run.count() == 3
                && let Some(first) = kind(cells.get(i + 1))
                && let Some((s, next)) = message(cells, i + 1, first, closed, is_text)
            {
                out.push((next - 1, format!("Message: {LOST}{}", s.trim_end())));
                i = next;
                to.clear();
                continue;
            }
            i += 1;
            continue;
        };
        match w >> 21 {
            TO | THRU => {
                let a = address(cells, i);
                i = a.next;
                to.push(a);
            }
            // The first word of one more called address.
            REP if after && is_address(w) => {
                let a = address(cells, i);
                i = a.next;
                to.push(a);
            }
            FROM => {
                let a = address(cells, i);
                if a.next < cells.len() || closed || a.ends {
                    out.push((a.next - 1, format!("From: {}", a.text)));
                }
                i = a.next;
            }
            t @ (TIS | TWAS) => {
                let first = address(cells, i);
                let (mut end, mut turns, mut ends) = (first.next, 1, first.ends);
                while kind(cells.get(end)) == Some(t) {
                    let a = address(cells, end);
                    if a.text != first.text {
                        break;
                    }
                    (end, turns, ends) = (a.next, turns + 1, a.ends);
                }
                // At the end of the samples, more of it can come.
                let call = out.iter().any(|l| l.1.starts_with("To: "));
                if end < cells.len() || closed || ends && call && turns == 1 {
                    let what = if turns > 1 { "Sounding" } else { "From" };
                    let link = if t == TIS { "accepts an answer" } else { "wants no answer" };
                    out.push((end - 1, format!("{what}: {}, {link}", first.text)));
                }
                sum = None;
                i = end;
            }
            CMD if is_text(w) => {
                let Some((s, next)) = message(cells, i + 1, DATA, closed, is_text) else { break };
                let head: String = chars(w).iter().map(|c| *c as char).collect();
                out.push((next - 1, format!("Message: {}", format!("{head}{s}").trim())));
                add(&mut sum, &cells[i..next]);
                i = next;
            }
            CMD if (b'x'..=b'{').contains(&chars(w)[0]) => {
                if let Some(s) = sum.as_ref().filter(|s| !s.is_empty()) {
                    let good = u32::from(check(s)) == w & 0xFFFF;
                    out.push((i, format!("Check sum: {}", if good { "correct" } else { "not correct" })));
                }
                sum = Some(vec![]);
                i += 1;
            }
            CMD if chars(w)[0] == b'd' => {
                let Some((s, next)) = message(cells, i + 1, DATA, closed, |_| true) else { break };
                let text = s.trim_end_matches('\0');
                let plain = text.chars().all(|c| !c.is_ascii_control() || "\r\n\t".contains(c));
                if !text.is_empty() {
                    let size = (next - i - 1) * 21;
                    let what =
                        if plain { text.replace(['\r', '\n', '\t'], " ").trim().to_string() } else { format!("{size} bits, not text") };
                    out.push((next - 1, format!("Data message: {what}")));
                }
                add(&mut sum, &cells[i..next]);
                i = next;
            }
            CMD => {
                let next = match cells.get(i + 1) {
                    Some(Word(n)) => Some(*n),
                    // The value can need the next word.
                    None if !closed && b"f~".contains(&chars(w)[0]) => break,
                    _ => None,
                };
                if let Some(s) = command(w, next) {
                    let long = b"f~".contains(&chars(w)[0]) && next.is_some_and(|n| n >> 21 == DATA);
                    out.push((i + usize::from(long), s));
                }
                add(&mut sum, &cells[i..=i]);
                i += 1;
            }
            _ => {
                add(&mut sum, &cells[i..=i]);
                i += 1;
            }
        }
    }
    out
}

fn add(sum: &mut Option<Vec<u32>>, cells: &[Cell]) {
    for c in cells {
        match (c, sum.as_mut()) {
            (Word(w), Some(s)) => s.push(*w),
            _ => *sum = None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(kind: u32, text: &str) -> Cell {
        Word(text.bytes().fold(kind, |a, c| a << 7 | u32::from(c)))
    }
    fn read(cells: &[Cell], closed: bool) -> Vec<String> {
        lines(cells, closed).into_iter().map(|l| l.1).collect()
    }

    #[test]
    fn the_check_of_the_standard() {
        assert_eq!(check(&[0xD5_2449, 0x14_D049, 0xF4_D041, 0x13_6220]), 0x7D25);
    }

    #[test]
    fn a_call_with_a_message() {
        let mut c = vec![word(TO, "USM"), word(TO, "USM"), word(TO, "USM"), word(DATA, "ANQ"), word(REP, "7@@")];
        c.extend([word(CMD, "THI"), word(DATA, "S I"), word(REP, "S A"), word(DATA, "MD ")]);
        c.push(Word(0xDE_7D25));
        c.extend([word(TIS, "SHA"), word(DATA, "EEN"), word(REP, "Q2@")]);
        let want = ["To: USMANQ7", "Message: THIS IS AMD", "Check sum: correct", "From: SHAEENQ2, accepts an answer"];
        assert_eq!(read(&c, true), want);
        // A lost word shows its place, and the check cannot run.
        c[7] = Lost;
        let got = read(&c, true);
        assert_eq!(got[1], "Message: THIS I···MD");
        assert!(got.iter().all(|l| !l.starts_with("Check")));
        // Without its end, the message stays out.
        assert_eq!(read(&c[..9], false), ["To: USMANQ7"]);
        assert_eq!(read(&c[..11], false).last().unwrap(), "Message: THIS I···MD");
    }

    #[test]
    fn soundings_and_groups() {
        let s = [word(TWAS, "NET"), word(DATA, "7@@"), word(TWAS, "NET"), word(DATA, "7@@")];
        assert_eq!(read(&s, true), ["Sounding: NET7, wants no answer"]);
        assert!(read(&s, false).is_empty());
        let g = [word(THRU, "ABC"), word(REP, "DEF"), word(TO, "ABC"), word(REP, "DEF"), word(TIS, "HQ1")];
        assert_eq!(read(&g, true), ["To: ABC, DEF", "From: HQ1, accepts an answer"]);
        // A long name whose end is not known.
        let l = [word(TO, "ABC"), word(TIS, "SHA"), Lost];
        assert_eq!(read(&l, true), ["To: ABC", "From: SHA···, accepts an answer"]);
        assert_eq!(read(&[word(TO, "@?@"), word(TWAS, "HQ1")], true)[0], "To: all stations");
    }

    #[test]
    fn command_words() {
        let q = CMD << 21 | u32::from(b'a') << 14 | 1 << 13 | 2 << 10 | 17 << 5 | 1;
        assert_eq!(command(q, None).unwrap(), "Link quality: SINAD 17 dB, bit errors 2.1 %, echoes 2 ms, asks for a report");
        // The example of figures A-38 and A-39.
        let t = CMD << 21 | u32::from(b'~') << 14 | 4 << 11 | 34 << 5 | 3;
        let d = 5 << 16 | 8 << 11 | (15 * 60 + 57);
        assert_eq!(command(t, Some(d)).unwrap(), "Time: 8 May 15:57:34, uncertainty 2 s");
        let f = CMD << 21 | u32::from(b'f') << 14 | 5 << 4;
        assert_eq!(command(f, Some(0x0_8453)).unwrap(), "Frequency: 8453.50 kHz");
        assert!(command(f, None).is_none());
    }
}
