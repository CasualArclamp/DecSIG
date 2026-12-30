// made by CasualArclamp
//! Teleprinter links that send short blocks and wait for an answer: SITOR-A, ARQ6-90,
//! ARQ6-98 and SWED-ARQ. All use the CCIR 476 characters, with four ones in seven bits.
//!
//! The block sizes and the cycles are from real signals.

use crate::fsk::{Slide, eye, find_pair};
use crate::sitor::{CODES, FIGURES, LETTERS};
use crate::{Found, Item, Out, View};
use decsig_dsp::{C32, FS, Rng, fsk};

/// A link with a fixed cycle.
struct Cycle {
    id: &'static str,
    baud: f64,
    /// Characters in a block.
    block: usize,
    /// Seconds from one block to the next.
    cycle: f64,
    shifts: &'static [f64],
}

const SITOR_A: Cycle = Cycle { id: "sitor-a", baud: 100.0, block: 3, cycle: 0.45, shifts: &[170.0] };
const ARQ6_90: Cycle = Cycle { id: "arq6-90", baud: 200.0, block: 6, cycle: 0.45, shifts: &[400.0, 190.0] };
const ARQ6_98: Cycle = Cycle { id: "arq6-98", baud: 200.0, block: 6, cycle: 0.49, shifts: &[190.0, 400.0] };

/// SWED-ARQ has blocks of three sizes, and changes the size with the quality of the link.
const SWED_BLOCKS: [usize; 3] = [22, 9, 3];
const SWED_BAUD: f64 = 100.0;
const SWED_SHIFT: f64 = 400.0;

/// The tones can be far from the centre of a channel that also has wide noise, Hz.
const RANGE: f64 = 1200.0;

/// The upper tone minus the lower tone for one bit that starts at each sample.
struct Tones {
    d: Vec<f32>,
    /// The level of the stronger tone.
    top: Vec<f32>,
}

fn tones(x: &[C32], centre: f64, shift: f64, baud: f64) -> Tones {
    let w = (FS / baud).round() as usize;
    let (hi, lo) = (Slide::new(x, centre + shift / 2.0), Slide::new(x, centre - shift / 2.0));
    let v = |n: usize| (hi.at(n + w / 2, w), lo.at(n + w / 2, w));
    let (mut d, mut top) = (Vec::with_capacity(x.len()), Vec::with_capacity(x.len()));
    for n in 0..x.len().saturating_sub(w) {
        let (a, b) = v(n);
        d.push(a - b);
        top.push(a.max(b));
    }
    Tones { d, top }
}

/// The level that most of the strong parts reach.
fn strong(v: &[f32]) -> f32 {
    let mut s = v.to_vec();
    s.sort_unstable_by(f32::total_cmp);
    s.get(s.len() * 9 / 10).copied().unwrap_or(0.0)
}

/// One block: its start (samples), and the characters with the first bit lowest.
struct Block {
    at: f64,
    words: Vec<u8>,
}

/// Read a block. `None` = no signal there, or not in the input.
fn block(t: &Tones, at: f64, step: f64, count: usize, floor: f32) -> Option<Block> {
    let v = |i: usize| t.d.get((at + i as f64 * step).round() as usize).copied();
    v(7 * count - 1)?;
    let level = (0..7 * count).filter_map(v).map(f32::abs).sum::<f32>() / (7 * count) as f32;
    let word = |k: usize| (0..7).map(|i| u8::from(v(7 * k + i).unwrap_or(0.0) > 0.0) << i).sum::<u8>();
    (level > floor).then(|| Block { at, words: (0..count).map(word).collect() })
}

/// The share of characters with `ones` ones.
fn share(b: &[Block], ones: u32) -> f32 {
    let all = b.iter().map(|b| b.words.len()).sum::<usize>();
    b.iter().flat_map(|b| &b.words).filter(|w| w.count_ones() == ones).count() as f32 / all.max(1) as f32
}

/// The share of bits in the blocks with one of the two tones. A signal with more tones
/// (TWINPLEX) is silent on this pair for some of its bits.
fn filled(t: &Tones, b: &[Block], step: f64) -> f32 {
    let (mut on, mut all) = (0, 0);
    for b in b {
        let v: Vec<f32> = (0..7 * b.words.len()).filter_map(|i| t.top.get((b.at + i as f64 * step).round() as usize).copied()).collect();
        let usual = strong(&v);
        on += v.iter().filter(|v| **v > 0.35 * usual).count();
        all += v.len();
    }
    on as f32 / all.max(1) as f32
}

/// Text from the blocks. A block that comes again is a repeat after an error.
fn text(blocks: &[Block], step: f64) -> Vec<Item> {
    let mut figures = false;
    let mut out = vec![];
    for (i, b) in blocks.iter().enumerate() {
        if i > 0 && blocks[i - 1].words == b.words {
            continue;
        }
        for (k, w) in b.words.iter().enumerate() {
            if *w == LETTERS || *w == FIGURES {
                figures = *w == FIGURES;
            }
            let Some(c) = CODES.iter().find(|c| c.0 == *w).map(|c| if figures { c.2 } else { c.1 }) else { continue };
            if c == b'\n' || (32..127).contains(&c) {
                out.push(Item { t: (b.at + (7 * (k + 1)) as f64 * step) / FS, out: Out::Text(char::from(c).into()) });
            }
        }
    }
    out
}

/// Common end of the tests: the rule, the output and the picture.
fn finish(
    id: &'static str,
    mut blocks: Vec<Block>,
    t: &Tones,
    (centre, shift, baud): (f64, f64, f64),
    step: f64,
    // The layout of the blocks permits a proof, also with few different characters.
    (sure, idle): (bool, bool),
    sort: &str,
) -> Option<Found> {
    let ones = if share(&blocks, 4) >= share(&blocks, 3) { 4 } else { 3 };
    let good = share(&blocks, ones);
    if ones == 3 {
        blocks.iter_mut().flat_map(|b| &mut b.words).for_each(|w| *w ^= 0x7F);
    }
    let mut all: Vec<u8> = blocks.iter().flat_map(|b| b.words.iter().copied()).collect();
    let count = all.len();
    if count < 24 || good < 0.8 {
        return None;
    }
    let bits: Vec<Item> = blocks
        .iter()
        .map(|b| Item {
            t: (b.at + (7 * b.words.len()) as f64 * step) / FS,
            out: Out::Bits(b.words.iter().flat_map(|w| (0..7).map(move |i| w >> i & 1)).collect()),
        })
        .collect();
    let mut items = text(&blocks, step);
    items.extend(bits);
    items.sort_by(|a, b| a.t.total_cmp(&b.t));
    all.retain(|w| w.count_ones() == 4);
    all.sort_unstable();
    all.dedup();
    let top = strong(&t.top).max(1e-9);
    let level: Vec<f32> = t.d.iter().map(|d| (d / top).clamp(-1.3, 1.3)).collect();
    Some(Found {
        map: None,
        mode: id,
        proved: sure && good > 0.9 && filled(t, &blocks, step) > if idle { 0.97 } else { 0.85 } && (all.len() >= 8 || idle && good > 0.95),
        quality: good,
        why: format!("{:.0} % of {count} characters have four ones, {} different, in {} blocks", good * 100.0, all.len(), blocks.len()),
        offset_hz: centre,
        baud,
        detail: format!("FSK, {baud:.0} Bd, shift {shift:.0} Hz, {sort}"),
        view: View::Eye,
        // The value at a sample is for the bit that starts there.
        points: eye(&level, blocks[0].at, FS / step),
        items,
    })
}

/// A link with a fixed cycle: lay all cycles on each other and find the best start.
fn cycle(x: &[C32], c: &Cycle) -> Option<Found> {
    let one = |shift: f64| {
        let (centre, _) = find_pair(x, shift, c.baud, RANGE)?;
        let t = tones(x, centre, shift, c.baud);
        let top = strong(&t.top);
        let floor = 0.4 * top;
        // Recordings can have a clock error of some parts in a thousand.
        let read = |start: f64, slow: f64| -> Vec<Block> {
            let (turn, step) = (c.cycle * FS * slow, FS / c.baud * slow);
            let n = ((t.d.len() as f64 - start) / turn).max(0.0) as usize + 1;
            (0..n).filter_map(|k| block(&t, start + k as f64 * turn, step, c.block, floor)).collect()
        };
        let width = FS / c.baud / 8.0;
        let count = (c.cycle * FS / width) as usize;
        let least = 8;
        let best = (-10..=10)
            .flat_map(|s| (0..count).map(move |p| (p as f64 * width, 1.0 + f64::from(s) * 2e-4)))
            .filter_map(|(start, slow)| {
                // Too many wrong characters: the rest of the blocks cannot help.
                let (turn, step) = (c.cycle * FS * slow, FS / c.baud * slow);
                let n = ((t.d.len() as f64 - start) / turn).max(0.0) as usize + 1;
                let most = n * c.block / 5 + 1;
                let mut b = Vec::with_capacity(n);
                let (mut not4, mut not3) = (0, 0);
                for new in (0..n).filter_map(|k| block(&t, start + k as f64 * turn, step, c.block, floor)) {
                    not4 += new.words.iter().filter(|w| w.count_ones() != 4).count();
                    not3 += new.words.iter().filter(|w| w.count_ones() != 3).count();
                    if not4.min(not3) > most {
                        return None;
                    }
                    b.push(new);
                }
                let good = share(&b, 4).max(share(&b, 3));
                // Most of the cycles from the first block to the last must have a block.
                let turns = b.last().zip(b.first()).map_or(0.0, |(l, f)| (l.at - f.at) / (c.cycle * FS));
                (b.len() >= least && b.len() as f64 > 0.5 * turns).then_some((good, b.len(), start, slow))
            })
            // Equal shares: the strongest bits are in the middle of the good starts.
            .fold((0.0f32, vec![]), |mut a: (f32, Vec<(usize, f64, f64)>), v| {
                if v.0 > a.0 + 1e-4 {
                    a = (v.0, vec![]);
                }
                if v.0 > a.0 - 1e-4 {
                    a.1.push((v.1, v.2, v.3));
                }
                a
            });
        let level = |start: f64, slow: f64| -> f32 {
            let (turn, step) = (c.cycle * FS * slow, FS / c.baud * slow);
            (0..)
                .map(|k| start + k as f64 * turn)
                .take_while(|s| *s < t.d.len() as f64)
                .flat_map(|s| (0..7 * c.block).map(move |i| s + i as f64 * step))
                .filter_map(|n| t.d.get(n as usize))
                .map(|d| d.abs())
                .sum()
        };
        let (_, start, slow) = best.1.into_iter().max_by(|a, b| level(a.1, a.2).total_cmp(&level(b.1, b.2)))?;
        let blocks = read(start, slow);
        let step = FS / c.baud * slow;
        // The link is silent after each block. Before a block, some links send more bits.
        let quiet = blocks
            .iter()
            .filter(|b| {
                [0.8, 1.6].iter().all(|bits| {
                    let n = b.at + ((7 * c.block) as f64 + bits) * step;
                    t.top.get(n as usize).copied().unwrap_or(0.0) < 0.5 * top
                })
            })
            .count();
        let idle = blocks.len() >= 10 && 5 * quiet > 4 * blocks.len();
        let sure = 2 * quiet > blocks.len();
        let sort = format!("blocks of {} characters each {:.0} ms", c.block, c.cycle * 1000.0);
        finish(c.id, blocks, &t, (centre, shift, c.baud), step, (sure, idle), &sort)
    };
    c.shifts.iter().filter_map(|s| one(*s)).max_by(|a, b| a.quality.total_cmp(&b.quality))
}

pub fn test_sitor_a(x: &[C32]) -> Option<Found> {
    cycle(x, &SITOR_A)
}
pub fn test_arq6_90(x: &[C32]) -> Option<Found> {
    cycle(x, &ARQ6_90)
}
pub fn test_arq6_98(x: &[C32]) -> Option<Found> {
    cycle(x, &ARQ6_98)
}

/// SWED-ARQ: each block starts after a silent time.
pub fn test_swed(x: &[C32]) -> Option<Found> {
    let (centre, _) = find_pair(x, SWED_SHIFT, SWED_BAUD, RANGE)?;
    let t = tones(x, centre, SWED_SHIFT, SWED_BAUD);
    let floor = 0.4 * strong(&t.top);
    let step = FS / SWED_BAUD;
    let quiet = (3.0 * step) as usize;
    let mut blocks: Vec<Block> = vec![];
    let mut since = 0;
    let mut n = 0;
    while n < t.top.len() {
        if t.top[n] < floor {
            since += 1;
            n += 1;
            continue;
        }
        let start = n;
        let fresh = since >= quiet;
        since = 0;
        if fresh {
            let good = |b: &Block| {
                let c = |ones| b.words.iter().filter(|w| w.count_ones() == ones).count();
                c(4).max(c(3)) as f32 / b.words.len() as f32
            };
            // At a wrong symbol rate, many bits hold a change and have no clear tone.
            let clear = |b: &Block| {
                let at = |v: &[f32]| {
                    (0..7 * b.words.len()).filter_map(|i| v.get((b.at + i as f64 * step).round() as usize)).map(|v| v.abs()).sum::<f32>()
                };
                at(&t.d) > 0.8 * at(&t.top)
            };
            let end =
                |b: &Block| t.top.get((b.at + (7 * b.words.len()) as f64 * step + 1.2 * step) as usize).is_none_or(|v| *v < 1.3 * floor);
            // The longest block that fits, and that ends in silence.
            let found = SWED_BLOCKS.into_iter().find_map(|count| {
                (-8..=12)
                    .filter_map(|k| block(&t, (start as f64 + f64::from(k) * step / 10.0).max(0.0), step, count, floor))
                    .filter(|b| good(b) > 0.8 && end(b) && clear(b))
                    .max_by(|a, b| {
                        let level = |b: &Block| {
                            (0..7 * b.words.len()).filter_map(|i| t.d.get((b.at + i as f64 * step) as usize)).map(|v| v.abs()).sum::<f32>()
                        };
                        good(a).total_cmp(&good(b)).then(level(a).total_cmp(&level(b)))
                    })
            });
            if let Some(b) = found {
                n = (b.at + (7 * b.words.len()) as f64 * step) as usize;
                blocks.push(b);
                continue;
            }
        }
        n += 1;
    }
    // The answers and the noise also give short blocks, so long ones must be there.
    let long = blocks.iter().filter(|b| b.words.len() > 3).count();
    // Three characters in each 450 ms is the layout of SITOR-A and TWINPLEX.
    let mut turns: Vec<f64> = blocks.windows(2).map(|b| (b[1].at - b[0].at) / FS).collect();
    turns.sort_unstable_by(f64::total_cmp);
    let sitor = turns.get(turns.len() / 2).is_some_and(|t| (t - 0.45).abs() < 0.01);
    if long < 2 && (blocks.len() < 10 || sitor) {
        return None;
    }
    let sizes: Vec<String> =
        SWED_BLOCKS.iter().rev().filter(|n| blocks.iter().any(|b| b.words.len() == **n)).map(ToString::to_string).collect();
    let sort = format!("blocks of {} characters", sizes.join(", "));
    finish("swed-arq", blocks, &t, (centre, SWED_SHIFT, SWED_BAUD), step, (long >= 2, false), &sort)
}

const TEXT: &[u8] = b"CQ DE STATION ONE K THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG\r\n";

/// Blocks of characters with silence between them. `next` gives the size and the wait.
fn make(r: &mut Rng, secs: f64, baud: f64, shift: f64, mut next: impl FnMut(&mut Rng) -> (usize, f64)) -> Vec<C32> {
    let total = (secs * FS) as usize;
    let mut x = vec![C32::ZERO; total];
    let mut at = r.below((0.3 * FS) as usize);
    let mut place = r.below(TEXT.len());
    while at < total {
        let (count, turn) = next(r);
        let words = (0..count).map(|i| {
            let c = TEXT[(place + i) % TEXT.len()];
            CODES.iter().find(|v| v.1 == c && c != b'\r').map_or(LETTERS, |v| v.0)
        });
        let tones: Vec<f64> = words.flat_map(|w| (0..7).map(move |i| if w >> i & 1 == 1 { shift / 2.0 } else { -shift / 2.0 })).collect();
        place += count;
        for (o, v) in x[at..].iter_mut().zip(fsk(&tones, baud)) {
            *o = v;
        }
        at += (turn * FS).round() as usize;
    }
    x
}

fn make_cycle(c: &Cycle, r: &mut Rng, secs: f64) -> Vec<C32> {
    make(r, secs, c.baud, c.shifts[0], |_| (c.block, c.cycle))
}

pub fn sitor_a(r: &mut Rng, secs: f64) -> Vec<C32> {
    make_cycle(&SITOR_A, r, secs)
}
pub fn arq6_90(r: &mut Rng, secs: f64) -> Vec<C32> {
    make_cycle(&ARQ6_90, r, secs)
}
pub fn arq6_98(r: &mut Rng, secs: f64) -> Vec<C32> {
    make_cycle(&ARQ6_98, r, secs)
}
pub fn swed(r: &mut Rng, secs: f64) -> Vec<C32> {
    make(r, secs, SWED_BAUD, SWED_SHIFT, |r| {
        let n = [22, 9][r.below(2)];
        (n, n as f64 * 0.07 + 0.26)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    type Pair = (fn(&mut Rng, f64) -> Vec<C32>, fn(&[C32]) -> Option<Found>);
    const ALL: [Pair; 4] = [(sitor_a, test_sitor_a), (arq6_90, test_arq6_90), (arq6_98, test_arq6_98), (swed, test_swed)];

    #[test]
    fn each_link_gives_its_text() {
        for (i, (make, test)) in ALL.iter().enumerate() {
            let y = chan::pass(&make(&mut Rng::new(i as u64 + 1), 24.0), &chan::model("awgn").unwrap(), 12.0, 20.0, 5);
            let f = test(&y).unwrap_or_else(|| panic!("link {i}"));
            println!("{} | {} | {}", f.mode, f.detail, f.why);
            let text: String = f.items.iter().filter_map(|i| if let Out::Text(t) = &i.out { Some(t.as_str()) } else { None }).collect();
            assert!(f.proved && text.contains("STATION ONE K THE QUICK BROWN FOX"), "{text}");
        }
    }

    /// Each test must reject the other links and a continuous signal.
    #[test]
    fn a_link_has_only_its_own_name() {
        let mut r = Rng::new(3);
        let mut all: Vec<(String, Vec<C32>)> = ALL.iter().enumerate().map(|(i, m)| (i.to_string(), m.0(&mut r, 18.0))).collect();
        for id in ["sitor-b", "dsc", "rtty", "pol-arq", "arq-e3", "fsk-async"] {
            all.push((id.into(), (crate::mode(id).unwrap().generate)(&mut r, 18.0)));
        }
        for (name, x) in &all {
            let y = chan::pass(x, &chan::model("awgn").unwrap(), 12.0, 0.0, 6);
            for (i, m) in ALL.iter().enumerate().filter(|m| m.0.to_string() != *name) {
                assert!(!m.1(&y).is_some_and(|f| f.proved), "test {i} on {name}");
            }
        }
    }
}
