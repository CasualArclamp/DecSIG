// made by CasualArclamp
//! Two-tone teleprinter systems. One reader gives the bits of any FSK signal. Then the
//! rule of the characters names the system: a fixed number of ones, a parity bit, or
//! start and stop bits, with the pattern of inverted characters.
//!
//! The patterns are from real signals. The code tables are ITA3 and CCIR 476.

use crate::rtty::{FIGS, LTRS};
use crate::sitor::{CODES, FIGURES, LETTERS};
use crate::twotone;
use crate::{Found, Item, Out};
use decsig_dsp::{C32, FS, Rng, fsk, median, spec::psd};

/// ITA3 with the first bit on the air as the highest bit. Each code has three ones.
const ITA3: &[(u8, u8)] = &[
    (0b0011010, b'A'),
    (0b0011001, b'B'),
    (0b1001100, b'C'),
    (0b0011100, b'D'),
    (0b0111000, b'E'),
    (0b0010011, b'F'),
    (0b1100001, b'G'),
    (0b1010010, b'H'),
    (0b1110000, b'I'),
    (0b0100011, b'J'),
    (0b0001011, b'K'),
    (0b1100010, b'L'),
    (0b1010001, b'M'),
    (0b1010100, b'N'),
    (0b1000110, b'O'),
    (0b1001010, b'P'),
    (0b0001101, b'Q'),
    (0b1100100, b'R'),
    (0b0101010, b'S'),
    (0b1000101, b'T'),
    (0b0110010, b'U'),
    (0b1001001, b'V'),
    (0b0100101, b'W'),
    (0b0010110, b'X'),
    (0b0010101, b'Y'),
    (0b0110001, b'Z'),
    (0b1101000, b' '),
    (0b1000011, b'\r'),
    (0b1011000, b'\n'),
];
const ITA3_LETTERS: u8 = 0b0001110;
const ITA3_FIGURES: u8 = 0b0100110;
/// Idle characters: alpha, beta and the blank.
const ITA3_IDLE: [u8; 3] = [0b0101001, 0b0101100, 0b0000111];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Code {
    Ita3,
    Ccir476,
    /// Five bits of ITA2 with more bits: the parity is known, the text is not.
    Parity,
    /// Four ones in each character. The letters are not known.
    Four,
}

/// A system: each character of 7 bits has 3 or 4 ones, in this pattern. With a parity
/// code, 3 is odd and 4 is even.
struct System {
    id: &'static str,
    code: Code,
    /// The bits of this many characters go out in turn.
    mixed: usize,
    pattern: &'static [u8],
    channels: usize,
    /// For the generator: baud and shift.
    baud: f64,
    shift: f64,
}

const fn system(id: &'static str, code: Code, mixed: usize, pattern: &'static [u8], channels: usize, baud: f64, shift: f64) -> System {
    System { id, code, mixed, pattern, channels, baud, shift }
}

const SYSTEMS: &[System] = &[
    system("pol-arq", Code::Ccir476, 1, &[4], 1, 100.0, 250.0),
    system("cis-50-50", Code::Ccir476, 1, &[4], 1, 50.0, 500.0),
    system("cis-36-50", Code::Four, 1, &[4], 1, 50.0, 200.0),
    system("arq-e3", Code::Ita3, 1, &[3, 3, 3, 3, 3, 3, 3, 4], 1, 192.0, 400.0),
    system("arq-e3", Code::Ita3, 1, &[3, 3, 3, 4], 1, 100.0, 400.0),
    system("arq-m2-242", Code::Ita3, 1, &[3, 4], 2, 96.15, 400.0),
    system("si-fec", Code::Ita3, 1, &[3, 4], 1, 96.15, 400.0),
    system("arq-m2-342", Code::Ita3, 1, &[3, 3, 4, 4, 4, 3, 4, 3], 2, 96.15, 400.0),
    system("arq-m4-242", Code::Ita3, 2, &[4, 4, 3, 3], 4, 192.3, 400.0),
    system("arq-m4-342", Code::Ita3, 2, &[4, 3, 4, 4, 3, 4, 3, 3, 3, 4, 4, 3, 3, 4, 4, 3], 4, 192.3, 400.0),
    system("arq-n", Code::Parity, 1, &[3], 1, 96.0, 400.0),
    system("arq-e", Code::Parity, 1, &[3, 3, 3, 3, 3, 3, 3, 4], 1, 96.0, 400.0),
    system("arq-e", Code::Parity, 1, &[3, 3, 3, 4], 1, 72.0, 400.0),
];

/// The modes of this family. One run of `name` tests all of them.
pub const IDS: &[&str] = &[
    "pol-arq",
    "cis-50-50",
    "cis-36-50",
    "arq-e3",
    "arq-m2-242",
    "si-fec",
    "arq-m2-342",
    "arq-m4-242",
    "arq-m4-342",
    "arq-n",
    "arq-e",
    "fsk-async",
];

/// The distance of a repeated character in SI-FEC: 15 characters later, inverted.
const REPEAT: usize = 105;

/// Signals with an unusual speed and shift, but no rule that proves them:
/// (mode, baud, lowest and highest shift, period of the bits).
const NEAR: &[(&str, f64, f64, f64, usize)] = &[
    ("rum-fec", 164.5, 370.0, 460.0, 16),
    ("rum-fec", 218.0, 370.0, 460.0, 16),
    ("stanag-4481", 75.0, 780.0, 880.0, 1),
    ("hng-fec", 100.05, 380.0, 440.0, 15),
    ("fec-a", 144.0, 370.0, 880.0, 14),
    ("fec-a", 192.0, 370.0, 880.0, 14),
    ("datawell-buoy", 81.92, 110.0, 250.0, 64),
    ("dprk-fsk-600", 600.0, 530.0, 640.0, 1),
];

/// How well the bits agree with a system.
struct Fit {
    share: f32,
    from: usize,
    inverted: u8,
    /// Different characters, each place in the pattern on its own.
    different: usize,
    words: usize,
}

/// The character `k` after `from`, first bit highest.
fn word(b: &[u8], mixed: usize, from: usize, k: usize) -> Option<u8> {
    let at = from + k / mixed * 7 * mixed + k % mixed;
    (0..7).try_fold(0u8, |a, i| Some(a << 1 | b.get(at + i * mixed)?))
}

fn words<'a>(b: &'a [u8], s: &'a System, from: usize, inverted: u8) -> impl Iterator<Item = (usize, u8)> + 'a {
    (0..(b.len() - from.min(b.len())) / 7).filter_map(move |k| Some((k, word(b, s.mixed, from, k)? ^ (inverted * 0x7F))))
}

fn fit(b: &[u8], s: &System) -> Option<Fit> {
    let n = s.pattern.len();
    let good = |k: usize, w: u8| {
        let (ones, want) = (w.count_ones(), u32::from(s.pattern[k % n]));
        if s.code == Code::Parity { ones % 2 == want % 2 } else { ones == want }
    };
    let try_one = |from: usize, inverted: u8| {
        let (all, right) = words(b, s, from, inverted).fold((0, 0), |a, (k, w)| (a.0 + 1, a.1 + usize::from(good(k, w))));
        (right as f32 / all.max(1) as f32, from, inverted, all)
    };
    let (share, from, inverted, all) =
        (0..7 * n.max(s.mixed)).flat_map(|p| [(p, 0), (p, 1)]).map(|(p, i)| try_one(p, i)).max_by(|a, b| a.0.total_cmp(&b.0))?;
    let mut seen: Vec<(usize, u8)> = words(b, s, from, inverted).filter(|(k, w)| good(*k, *w)).map(|(k, w)| (k % n, w)).collect();
    seen.sort_unstable();
    seen.dedup();
    Some(Fit { share, from, inverted, different: seen.len(), words: all })
}

/// One character. '\0' = nothing to print.
fn letter(code: Code, w: u8, figures: &mut bool) -> char {
    let (letters, shift) = if code == Code::Ita3 { (ITA3_LETTERS, ITA3_FIGURES) } else { (LETTERS, FIGURES) };
    if w == letters || w == shift {
        *figures = w == shift;
        return '\0';
    }
    let c = match code {
        Code::Ita3 => ITA3.iter().find(|v| v.0 == w).map(|v| {
            let place = LTRS.iter().position(|l| *l == v.1);
            if *figures { place.map_or(v.1, |p| FIGS[p]) } else { v.1 }
        }),
        Code::Ccir476 => CODES.iter().find(|v| v.0 == w).map(|v| if *figures { v.2 } else { v.1 }),
        Code::Parity | Code::Four => None,
    };
    c.filter(|c| *c == b'\n' || (32..127).contains(c)).map_or('\0', char::from)
}

/// The text of each channel: single characters, or full lines when there are more.
fn text(b: &[u8], s: &System, f: &Fit, time: impl Fn(usize) -> f64) -> Vec<Item> {
    if matches!(s.code, Code::Parity | Code::Four) {
        return vec![];
    }
    let n = s.pattern.len();
    let slots = if s.id == "si-fec" { 2 } else { s.channels };
    let mut figures = vec![false; slots];
    let mut lines = vec![(String::new(), false); slots];
    let mut out = vec![];
    for (k, w) in words(b, s, f.from, f.inverted) {
        let slot = k % slots;
        let ones = u32::from(s.pattern[k % n]);
        // The second time slot of SI-FEC has the repeats.
        if w.count_ones() != ones || s.id == "si-fec" && slot == 1 {
            continue;
        }
        let w = match s.code {
            Code::Ita3 if ones == 4 => w ^ 0x7F,
            Code::Ita3 => w,
            // CCIR 476 values have the first bit lowest.
            _ => w.reverse_bits() >> 1,
        };
        let c = letter(s.code, w, &mut figures[slot]);
        if c == '\0' {
            continue;
        }
        let t = time(f.from + (k / s.mixed + 1) * 7 * s.mixed - 1);
        if s.channels == 1 {
            out.push(Item { t, out: Out::Text(c.into()) });
            continue;
        }
        let (line, whole) = &mut lines[slot];
        if c == '\n' {
            let l = line.trim();
            // The start of the first line can be before the input.
            if l.len() > 1 {
                let more = if *whole { "" } else { "... " };
                out.push(Item { t, out: Out::Line(format!("{}: {more}{l}", char::from(b'A' + slot as u8))) });
            }
            *whole = true;
            line.clear();
        } else {
            line.push(c);
        }
    }
    out
}

fn same(b: &[u8], d: usize) -> f32 {
    b.iter().zip(b.get(d..).unwrap_or(&[])).filter(|(a, b)| a == b).count() as f32 / b.len().saturating_sub(d).max(1) as f32
}

/// Characters with a start bit and a stop bit: (bits, share, different characters, words).
fn framed(b: &[u8]) -> Option<(usize, f32, usize, usize)> {
    [10usize, 11]
        .into_iter()
        .flat_map(|n| (0..n).flat_map(move |p| [(n, p, 0u8), (n, p, 1)]))
        .map(|(n, p, start)| {
            let w = || b[p.min(b.len())..].chunks_exact(n);
            let good = w().filter(|c| c[0] == start && c[n - 1] != start);
            let mut seen: Vec<&[u8]> = good.clone().collect();
            let share = seen.len() as f32 / w().count().max(1) as f32;
            seen.sort_unstable();
            // Idle repeats one pattern, which can look like start and stop bits.
            let most = seen.chunk_by(|a, b| a == b).map(<[_]>::len).max().unwrap_or(0);
            let share = if 2 * most > seen.len() { 0.0 } else { share };
            seen.dedup();
            (n, share, seen.len(), w().count())
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

/// Give a name to the bits of the FSK reader. Without one, the input comes back.
pub fn name(mut found: Found, shift: f64) -> Found {
    let mut bits = vec![];
    let mut first = None;
    for i in &found.items {
        if let Out::Bits(b) = &i.out {
            first.get_or_insert(i.t - (b.len() - 1) as f64 / found.baud);
            bits.extend_from_slice(b);
        }
    }
    let baud = found.baud;
    let start = first.unwrap_or(0.0);
    let time = |bit: usize| start + bit as f64 / baud;
    let near = |b: f64| (baud / b - 1.0).abs() < 0.006;
    let usual = |id: &str| match id {
        // SITOR has the same characters at 100 Bd and 170 Hz.
        "pol-arq" => [100.0, 150.0, 200.0].into_iter().any(near) && shift > 190.0,
        "cis-50-50" => near(50.0) && shift > 380.0,
        "cis-36-50" => [36.0, 50.0, 75.0].into_iter().any(near) && shift < 330.0,
        "si-fec" => bits.len() > 3 * REPEAT && same(&bits, REPEAT) < 0.35,
        "arq-m2-242" => bits.len() <= 3 * REPEAT || same(&bits, REPEAT) >= 0.35,
        _ => true,
    };
    let limit = |s: &System| if s.code == Code::Parity { 0.93 } else { 0.85 };
    // A fixed number of ones says more than a parity.
    let best = SYSTEMS
        .iter()
        .filter(|s| usual(s.id))
        .filter_map(|s| Some((s, fit(&bits, s)?)))
        .filter(|(s, f)| f.share > limit(s) && f.words >= 24)
        .max_by(|a, b| (a.0.code != Code::Parity, a.1.share).partial_cmp(&(b.0.code != Code::Parity, b.1.share)).unwrap());
    let numbers = format!("FSK, {baud:.1} Bd, shift {shift:.0} Hz");
    if let Some((s, f)) = best {
        // The same few characters can agree by chance.
        let need = if s.code == Code::Parity { 14 } else { 8 };
        if f.different >= need.min(4) {
            found.mode = s.id;
            found.proved = f.different >= need && f.words >= 30;
            found.quality = f.share;
            let rule = if s.code == Code::Parity { "the parity" } else { "the number of ones" };
            found.why = format!("{rule} is correct in {:.0} % of {} characters, {} different", f.share * 100.0, f.words, f.different);
            let sort = match s.channels {
                1 => String::new(),
                n => format!(", {n} channels"),
            };
            found.detail = format!("{numbers}{sort}, {} bits in a cycle", 7 * s.pattern.len().max(s.mixed));
            found.items.extend(text(&bits, s, &f, time));
            found.items.sort_by(|a, b| a.t.total_cmp(&b.t));
            return found;
        }
    }
    if let Some((n, share, different, words)) = framed(&bits)
        && share > 0.9
        && different >= 8
        && words >= 30
        && baud > 60.0
        // This one is CIS-11.
        && !((baud / 100.72 - 1.0).abs() < 0.0025 && (470.0..540.0).contains(&shift))
    {
        found.mode = "fsk-async";
        found.proved = true;
        found.quality = share;
        found.why = format!("start and stop bits are correct in {:.0} % of {words} characters", share * 100.0);
        found.detail = format!("{numbers}, characters of {n} bits with start and stop");
        return found;
    }
    let repeats = |p: usize| p == 1 || (same(&bits, p) - 0.5).abs() > 0.06 || (same(&bits, 2 * p) - 0.5).abs() > 0.06;
    if let Some(v) = NEAR.iter().find(|v| (baud / v.1 - 1.0).abs() < 0.0025 && (v.2..v.3).contains(&shift) && repeats(v.4)) {
        found.mode = v.0;
        found.quality *= 0.7;
        found.why = "only the baud, the shift and the period agree".into();
    }
    found
}

/// The width of the signal: 90 % of the power above the noise.
fn width(x: &[C32]) -> Option<(f64, f64)> {
    const N: usize = 1200;
    if x.len() < 2 * N {
        return None;
    }
    let mut p = psd(x, N);
    let floor = median(&mut p.clone()) * 1.6;
    p.iter_mut().for_each(|v| *v = (*v - floor).max(0.0));
    let all: f32 = p.iter().sum();
    let at = |part: f32| {
        let mut s = 0.0;
        p.iter().position(|v| {
            s += v;
            s > all * part
        })
    };
    let hz = |i: usize| (i as f64 - (N / 2) as f64) * FS / N as f64;
    let (a, b) = (hz(at(0.05)?), hz(at(0.95)?));
    Some(((a + b) / 2.0, b - a))
}

/// Read and name a channel.
pub fn read(x: &[C32], centre: f64, width: f64) -> Option<Found> {
    let (f, shift) = twotone::read_shift(x, centre, width)?;
    Some(name(f, shift))
}

fn test(x: &[C32], id: &str) -> Option<Found> {
    let (centre, w) = width(x)?;
    [w * 1.5, w * 2.2].into_iter().filter_map(|w| read(x, centre, w.max(120.0))).find(|f| f.mode == id)
}

/// Traffic for a system: letters, with some idle characters.
fn make(s: &System, r: &mut Rng, secs: f64) -> Vec<C32> {
    let count = (secs * s.baud / 7.0) as usize + 32;
    let line = b"THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG\r\nCQ DE STATION ONE K\r\n";
    let begin = r.below(line.len());
    let slots = if s.id == "si-fec" { 2 } else { s.channels };
    let mut sent: Vec<u8> = vec![];
    for k in 0..count {
        let ones = s.pattern[k % s.pattern.len()];
        let c = line[(begin + k / slots + 7 * (k % slots)) % line.len()];
        let w = match s.code {
            // A repeat has the inverted form of the character 15 places before.
            _ if s.id == "si-fec" && k % 2 == 1 => sent.get(k.wrapping_sub(15)).map_or(ITA3_IDLE[0] ^ 0x7F, |w| w ^ 0x7F),
            Code::Ita3 => {
                // Each line starts with the shift to letters.
                let w = if c == b'\r' { Some(&(ITA3_LETTERS, 0)) } else { ITA3.iter().find(|v| v.1 == c) };
                let w = w.map_or(ITA3_IDLE[1], |v| v.0);
                if ones == 4 { w ^ 0x7F } else { w }
            }
            Code::Ccir476 | Code::Four => CODES.iter().find(|v| v.1 == c && c != b'\r').map_or(LETTERS, |v| v.0).reverse_bits() >> 1,
            Code::Parity => {
                let v = LTRS.iter().position(|l| *l == c).unwrap_or(0) as u8;
                let w = v << 1;
                w | u8::from(w.count_ones() % 2 != u32::from(ones) % 2)
            }
        };
        sent.push(w);
    }
    let bits = sent.chunks_exact(s.mixed).flat_map(|g| (0..7).flat_map(move |i| g.iter().map(move |w| w >> (6 - i) & 1)));
    send(bits.collect(), s.baud, s.shift, secs)
}

fn send(bits: Vec<u8>, baud: f64, shift: f64, secs: f64) -> Vec<C32> {
    let tones: Vec<f64> = bits.iter().map(|b| if *b == 1 { shift / 2.0 } else { -shift / 2.0 }).collect();
    let mut x = fsk(&tones, baud);
    x.truncate((secs * FS) as usize);
    x
}

fn make_id(id: &str, r: &mut Rng, secs: f64) -> Vec<C32> {
    let all: Vec<&System> = SYSTEMS.iter().filter(|s| s.id == id).collect();
    make(all[r.below(all.len())], r, secs)
}

fn make_async(r: &mut Rng, secs: f64) -> Vec<C32> {
    let (baud, shift) = [(200.0, 200.0), (300.0, 480.0), (100.0, 400.0)][r.below(3)];
    let n = (secs * baud / 11.0) as usize + 1;
    let bits = (0..n)
        .flat_map(|_| {
            let mut c = [1u8; 11];
            c[0] = 0;
            c[1..9].iter_mut().for_each(|b| *b = r.bit());
            c
        })
        .collect();
    send(bits, baud, shift, secs)
}

macro_rules! modes {
    ($($id:literal $make:ident $test:ident)*) => { $(
        pub fn $make(r: &mut Rng, secs: f64) -> Vec<C32> {
            make_id($id, r, secs)
        }
        pub fn $test(x: &[C32]) -> Option<Found> {
            test(x, $id)
        }
    )* };
}

modes! {
    "pol-arq" pol_arq test_pol_arq
    "cis-50-50" cis_50 test_cis_50
    "cis-36-50" cis_36 test_cis_36
    "arq-e3" arq_e3 test_arq_e3
    "arq-m2-242" m2_242 test_m2_242
    "si-fec" si_fec test_si_fec
    "arq-m2-342" m2_342 test_m2_342
    "arq-m4-242" m4_242 test_m4_242
    "arq-m4-342" m4_342 test_m4_342
    "arq-n" arq_n test_arq_n
    "arq-e" arq_e test_arq_e
}

pub fn fsk_async(r: &mut Rng, secs: f64) -> Vec<C32> {
    make_async(r, secs)
}
pub fn test_async(x: &[C32]) -> Option<Found> {
    test(x, "fsk-async")
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn the_ita3_table_has_each_code_once() {
        let mut all: Vec<u8> = ITA3.iter().map(|v| v.0).chain(ITA3_IDLE).chain([ITA3_LETTERS, ITA3_FIGURES, 0b0110100]).collect();
        assert!(all.iter().all(|c| c.count_ones() == 3));
        all.sort_unstable();
        all.dedup();
        // 7 bits with three ones give 35 codes.
        assert_eq!(all.len(), 35);
    }

    #[test]
    fn each_system_gives_its_text() {
        for (i, s) in SYSTEMS.iter().enumerate() {
            let y = chan::pass(&make(s, &mut Rng::new(i as u64 + 1), 25.0), &chan::model("awgn").unwrap(), 10.0, 40.0, 5);
            let f = test(&y, s.id).unwrap_or_else(|| panic!("{} {:?}", s.id, s.pattern));
            println!("{} | {} | {}", f.mode, f.detail, f.why);
            assert!(f.proved && (f.offset_hz - 40.0).abs() < 12.0, "{}", f.offset_hz);
            let text: String = f
                .items
                .iter()
                .filter_map(|i| match &i.out {
                    Out::Text(t) => Some(t.clone()),
                    Out::Line(l) => Some(l.clone() + "\n"),
                    _ => None,
                })
                .collect();
            if !matches!(s.code, Code::Parity | Code::Four) {
                assert!(text.contains("CQ DE STATION ONE K"), "{}: {text}", s.id);
            }
        }
    }

    #[test]
    fn random_bits_have_no_name() {
        let mut r = Rng::new(2);
        for (baud, shift) in [(50.0, 200.0), (100.0, 400.0), (192.0, 400.0), (300.0, 300.0)] {
            let bits = (0..(20.0 * baud) as usize).map(|_| r.bit()).collect();
            let y = chan::pass(&send(bits, baud, shift, 20.0), &chan::model("awgn").unwrap(), 15.0, 0.0, 5);
            let f = read(&y, 0.0, shift + 2.0 * baud).unwrap();
            assert!(f.mode == "fsk" && !f.proved, "{} {}", f.mode, f.why);
        }
    }
}
