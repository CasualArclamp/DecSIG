// made by CasualArclamp
//! Second-generation automatic link establishment (MIL-STD-188-141 Appendix A):
//! 8 tones, 125 Bd, Golay (24, 12), each word sent three times.

use crate::ale_call::{self, Cell, chars, is_address, is_text};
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

/// A name as the words of an address.
fn name(kind: u32, text: &str) -> Vec<u32> {
    let kinds = std::iter::once(kind).chain([0, 7].into_iter().cycle());
    text.as_bytes().chunks(3).zip(kinds).map(|(c, k)| word(k, &format!("{:@<3}", String::from_utf8_lossy(c)))).collect()
}

/// A full call with a link quality word, a text message and its check.
pub fn call(to: &str, from: &str, text: &str) -> Vec<u32> {
    let mut v = vec![name(2, to)[0]; 4];
    v.extend(name(2, to).repeat(2));
    let first = v.len();
    v.push(6 << 21 | u32::from(b'a') << 14 | 1 << 13 | 1 << 10 | 14 << 5 | 1);
    let kinds = std::iter::once(6).chain([0, 7].into_iter().cycle());
    v.extend(text.as_bytes().chunks(3).zip(kinds).map(|(c, k)| word(k, &format!("{: <3}", String::from_utf8_lossy(c)))));
    v.push(0b110_11110 << 16 | u32::from(ale_call::check(&v[first..])));
    v.extend(name(5, from));
    v
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    const TEXT: [&str; 3] = ["TEST MESSAGE", "RADIO CHECK ON 8 MHZ", "ALL OK 73"];
    let mut w = vec![];
    while w.len() as f64 * 0.392 < secs {
        let to = ["ABC", "HQ1", "CS2", "K6PXYZ"][r.below(4)];
        w.extend(call(to, "NET7", TEXT[r.below(3)]));
    }
    let mut x = modulate(&w);
    x.truncate((secs * FS) as usize);
    x
}

const WORD: usize = 49 * SPS;

#[derive(Clone, Copy)]
struct Word {
    /// The start in samples.
    at: usize,
    errors: u32,
    w: u32,
}

impl Word {
    fn kind(&self) -> u32 {
        self.w >> 21
    }
    /// The standard permits these characters without a command word.
    fn plain(&self) -> bool {
        match self.kind() {
            ale_call::DATA | ale_call::REP | ale_call::CMD => is_text(self.w),
            _ => is_address(self.w),
        }
    }
}

/// Three soft bits for the tone levels of one symbol.
fn soft(v: &[f32; 8]) -> [f32; 3] {
    let sum = v.iter().sum::<f32>().max(1e-9);
    [2, 1, 0].map(|b| {
        let top = |want: u8| (0..8).filter(|&k| GRAY[k] >> b & 1 == want).map(|k| v[k]).fold(0.0, f32::max);
        (top(1) - top(0)) / sum
    })
}

/// The word in 147 soft bits, with the wrong bits of its two halves.
fn decode(b: &[f32]) -> Option<(u32, u32, u32)> {
    let bit = |i: usize| u32::from(b[i] + b[i + 49] + b[i + 98] > 0.0);
    let (mut c1, mut c2) = (0, 0);
    for i in 0..24 {
        c1 = c1 << 1 | bit(2 * i);
        c2 = c2 << 1 | bit(2 * i + 1);
    }
    let ((a, e1), (d, e2)) = (golay_decode(c1), golay_decode(c2 ^ 0xFFF));
    (bit(48) == 0).then_some((u32::from(a) << 12 | u32::from(d), e1, e2))
}

/// The tone levels at any time.
struct Tones(Vec<Slide>);

impl Tones {
    fn at(&self, n: usize) -> [f32; 8] {
        std::array::from_fn(|k| self.0[k].at(n, SPS))
    }

    /// How much one tone stands out in the symbols `from` of a word that starts at `at`.
    fn purity(&self, at: usize, from: std::ops::Range<usize>) -> f32 {
        let (mut top, mut all) = (0f32, 1e-9f32);
        for k in from {
            let v = self.at(at + k * SPS + SPS / 2);
            top += v.iter().copied().fold(0.0, f32::max);
            all += v.iter().sum::<f32>();
        }
        top / all
    }

    /// A word with more wrong bits, at a place where a word must be.
    fn weak(&self, at: usize, good: impl Fn(&Word) -> bool) -> Option<Word> {
        [0, SPS / 8, SPS / 4]
            .into_iter()
            .filter_map(|d| {
                let at = (at + d).checked_sub(SPS / 8)?;
                let b: Vec<f32> = (0..49).flat_map(|k| soft(&self.at(at + k * SPS + SPS / 2))).collect();
                let (w, e1, e2) = decode(&b)?;
                (e1 <= 3 && e2 <= 3).then_some(Word { at, errors: e1 + e2, w })
            })
            .filter(good)
            .min_by_key(|w| w.errors)
    }
}

/// The words of one transmission, with the empty places on its clock.
struct Chain {
    at: usize,
    cells: Vec<Option<Word>>,
    signal: Vec<bool>,
    /// The signal stops after the last cell.
    closed: bool,
}

impl Chain {
    fn end(&self) -> usize {
        self.at + self.cells.len() * WORD
    }
}

/// Put the words on the clocks of their transmissions, and look again at the empty places.
fn chains(t: &Tones, words: &[Word], len: usize) -> Vec<Chain> {
    // The largest number of words on one clock comes first.
    let mut groups: Vec<Vec<Word>> = vec![];
    for w in words {
        let near = |g: &&mut Vec<Word>| {
            let l = g.last().unwrap();
            let d = w.at - l.at;
            let n = (d + WORD / 2) / WORD;
            (1..=6).contains(&n) && d.abs_diff(n * WORD) < SPS / 2
        };
        match groups.iter_mut().filter(near).max_by_key(|g| g.len()) {
            Some(g) => g.push(*w),
            None => groups.push(vec![*w]),
        }
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.len()));
    let mut done: Vec<Chain> = vec![];
    for g in groups {
        let (first, last) = (g[0].at, g[g.len() - 1].at + WORD);
        let free = |a: usize, b: usize| done.iter().all(|c| a + WORD / 4 >= c.end() || b <= c.at + WORD / 4);
        // One word alone must be free of errors.
        if g.len() == 1 && (g[0].errors > 0 || !g[0].plain()) || !free(first, last) {
            continue;
        }
        let own = g.iter().map(|w| t.purity(w.at, 0..49)).sum::<f32>() / g.len() as f32;
        // Noise gives about 0.27.
        let signal = |at: usize| t.purity(at, 0..49) > (own + 0.27) / 2.0;
        // The short end of a signal is not a word.
        let whole = |at: usize| signal(at) && t.purity(at, 33..49) > (own + 0.27) / 2.0;
        let mut cells: Vec<Option<Word>> = vec![];
        let mut at = first;
        for w in &g {
            while w.at > at + WORD / 2 {
                cells.push(None);
                at += WORD;
            }
            cells.push(Some(*w));
            at = w.at + WORD;
        }
        // The word before gives the text rules for a weak word.
        let fits = |before: Option<&Word>, talk: bool, w: &Word| {
            if !w.plain() {
                return false;
            }
            match before.map(Word::kind) {
                Some(ale_call::CMD | ale_call::REP) if talk => !matches!(w.kind(), ale_call::REP | ale_call::TO | ale_call::THRU),
                Some(ale_call::DATA) if talk => !matches!(w.kind(), ale_call::DATA | ale_call::TO | ale_call::THRU),
                Some(_) if !talk => w.kind() != ale_call::DATA || is_address(w.w),
                _ => true,
            }
        };
        let mut talk = false;
        let mut start = first;
        let mut place = first;
        for i in 0..cells.len() {
            if cells[i].is_none() && signal(place) {
                let before = i.checked_sub(1).and_then(|k| cells[k]);
                cells[i] = t.weak(place, |w| fits(before.as_ref(), talk, w));
            }
            if let Some(w) = cells[i] {
                place = w.at;
                talk = matches!(w.kind(), ale_call::CMD) || talk && matches!(w.kind(), ale_call::DATA | ale_call::REP);
            }
            place += WORD;
        }
        // Go on at the two ends while there is a signal.
        let mut closed = false;
        let mut lost = 0;
        while g.len() > 1 {
            if place + WORD + SPS > len {
                break;
            }
            if !whole(place) || !free(place, place + WORD) {
                closed = true;
                break;
            }
            let w = t.weak(place, |w| fits(cells.last().unwrap().as_ref(), talk, w));
            lost = if w.is_some() { 0 } else { lost + 1 };
            if lost > 3 {
                closed = true;
                break;
            }
            if let Some(w) = w {
                place = w.at;
                talk = matches!(w.kind(), ale_call::CMD) || talk && matches!(w.kind(), ale_call::DATA | ale_call::REP);
            }
            cells.push(w);
            place += WORD;
        }
        // After a word without errors, a sudden loss is the start of something different.
        if lost > 0 && cells[..cells.len() - lost].last().is_some_and(|w| w.is_some_and(|w| w.errors <= 1)) {
            cells.truncate(cells.len() - lost);
            closed = true;
        }
        while g.len() > 1 && start >= WORD + SPS && signal(start - WORD) && free(start - WORD, start) {
            let Some(w) = t.weak(start - WORD, |w| w.kind() != ale_call::CMD && w.plain()) else { break };
            start = w.at;
            cells.insert(0, Some(w));
        }
        let signal = cells.iter().enumerate().map(|(i, c)| c.is_some() || signal(start + i * WORD)).collect();
        done.push(Chain { at: start, cells, signal, closed });
    }
    done.sort_by_key(|c| c.at);
    done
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
    let s = Tones((0..8).map(|k| Slide::new(x, off - 875.0 + 250.0 * f64::from(k))).collect());
    let mut words: Vec<Word> = vec![];
    for p in 0..8 {
        let soft: Vec<f32> = (p * hop + SPS / 2..x.len() - SPS / 2).step_by(SPS).flat_map(|n| soft(&s.at(n))).collect();
        for k in 0..(soft.len() / 3).saturating_sub(48) {
            let Some((w, e1, e2)) = decode(&soft[3 * k..3 * k + 147]) else { continue };
            let w = Word { at: p * hop + k * SPS, errors: e1 + e2, w };
            if w.errors <= 3 && (w.plain() || matches!(w.kind(), ale_call::DATA | ale_call::REP | ale_call::CMD)) {
                words.push(w);
            }
        }
    }
    // Keep the best word of each word time. A word with other values comes last.
    words.sort_by_key(|w| (w.errors + if w.plain() { 0 } else { 2 }, w.at));
    let mut keep: Vec<Word> = vec![];
    for w in words {
        if keep.iter().all(|k| k.at.abs_diff(w.at) > 40 * SPS) {
            keep.push(w);
        }
    }
    keep.sort_by_key(|w| w.at);
    let sure: Vec<&Word> = keep.iter().filter(|w| w.plain()).collect();
    let chained = sure.windows(2).filter(|w| (w[1].at - w[0].at).abs_diff(WORD) < SPS / 2).count();
    if sure.is_empty() || (chained == 0 && sure[0].errors > 0) {
        return None;
    }
    let chains = chains(&s, &keep, x.len());
    let mut items = vec![];
    let mut count = 0;
    for c in &chains {
        let time = |i: usize| (c.at + (i + 1) * WORD) as f64 / FS;
        for (i, w) in c.cells.iter().enumerate() {
            let Some(w) = w else { continue };
            count += 1;
            let text: String = chars(w.w).iter().map(|&b| if (0x20..0x7F).contains(&b) { b as char } else { '·' }).collect();
            items.push(Item { t: time(i), out: Out::Line(format!("[{}] {}", NAMES[w.kind() as usize], text.trim_end_matches('@'))) });
        }
        let cells: Vec<Cell> = c
            .cells
            .iter()
            .zip(&c.signal)
            .map(|(w, s)| match w {
                Some(w) => Cell::Word(w.w),
                None if *s => Cell::Lost,
                None => Cell::Quiet,
            })
            .collect();
        items.extend(ale_call::lines(&cells, c.closed).into_iter().map(|(i, l)| Item { t: time(i) + 0.002, out: Out::Line(l) }));
    }
    items.sort_by(|a, b| a.t.total_cmp(&b.t));
    let slots = (x.len() / WORD).max(1);
    let level = tone_level(x, off, 1750.0, BAUD);
    let first = (sure[0].at + SPS / 2) as f64;
    Some(Found {
        map: None,
        mode: "ale-2g",
        proved: chained >= 2,
        quality: (count as f32 / slots as f32).min(1.0),
        why: format!("{} words with a correct Golay code, {} in sequence", count, chained + 1),
        offset_hz: off,
        baud: BAUD,
        detail: "8 tones, 250 Hz apart, 125 Bd".into(),
        view: View::Eye,
        points: (0..level.len())
            .step_by(SPS / 12)
            .map(|n| Point { t: n as f64 / FS, v: C32::new(level[n], ((n as f64 - first) / SPS as f64 + 0.5).rem_euclid(2.0) as f32) })
            .collect(),
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    fn heard(f: &Found) -> Vec<String> {
        f.items
            .iter()
            .filter_map(|i| if let Out::Line(l) = &i.out { Some(l.clone()) } else { None })
            .filter(|l| !l.starts_with('['))
            .collect()
    }

    #[test]
    fn a_full_call_in_noise() {
        let mut x = vec![C32::ZERO; 9000];
        x.extend(modulate(&call("USMANQ7", "SHAEENQ2", "MEET ON 7 MHZ AT 1200")));
        x.extend(vec![C32::ZERO; 12_000]);
        let want = [
            "To: USMANQ7",
            "Link quality: SINAD 14 dB, bit errors 2.1 %, echoes 1 ms, asks for a report",
            "Message: MEET ON 7 MHZ AT 1200",
            "Check sum: correct",
            "From: SHAEENQ2, accepts an answer",
        ];
        for (snr, seed) in [(10.0, 1), (0.0, 2)] {
            let f = test(&chan::pass(&x, &chan::model("awgn").unwrap(), snr, 20.0, seed)).unwrap();
            assert_eq!(heard(&f), want, "{snr} dB");
        }
    }

    #[test]
    fn noise_has_no_call() {
        for seed in 0..3 {
            let x = chan::pass(&vec![C32::ZERO; 18 * 12_000], &chan::model("awgn").unwrap(), 0.0, 0.0, seed);
            if let Some(f) = test(&x) {
                assert!(!f.proved && heard(&f).is_empty(), "{:?}", f.items);
            }
        }
    }
}
