// made by CasualArclamp
//! MIL-STD-188-110 serial (single-tone) modem, and STANAG 4415, which is its 75 bit/s
//! waveform. 2400 Bd, 8PSK on the air. The data comes in frames with known probes, and
//! the scrambler repeats each 160 symbols, so the start of the signal is not necessary.
//! From MIL-STD-188-110C, 5.3.2. Checked against gr-digitalhf.

use crate::burst::{Hit, hunt};
use crate::fec::{conv_encode, parity, viterbi_open};
use crate::rls::psk;
use crate::serial::{
    Bank, Lock, Set, Slot, alone, corrected, equalise, follow, good_frames, psk_set, snr, soft_bits, step_hz, symbol, upright,
};
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, Rng, shape};

const BAUD: f64 = 2400.0;
const TURN: usize = 160;
/// The channel symbols of the probes and of the 75 bit/s waveform, one bit a chip.
/// Rows 0 to 3 repeat after 4 chips; rows 4 to 7 invert.
const WALSH: [u8; 8] = [0x00, 0xAA, 0xCC, 0x66, 0xF0, 0x5A, 0x3C, 0x96];

fn chip(row: usize, i: usize) -> bool {
    WALSH[row] >> (i % 8) & 1 == 1
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Kind {
    d: (usize, usize),
    rate: u32,
    bits: usize,
    /// Data and probe symbols of a frame. No probe = 75 bit/s.
    data: usize,
    probe: usize,
    /// Rows and columns of the interleaver. 0 = none.
    rows: usize,
    cols: usize,
    /// How often each pair of code bits comes. 0 = no code.
    rep: usize,
}

#[allow(clippy::too_many_arguments)]
const fn kind(d1: usize, d2: usize, rate: u32, bits: usize, data: usize, probe: usize, rows: usize, cols: usize, rep: usize) -> Kind {
    Kind { d: (d1, d2), rate, bits, data, probe, rows, cols, rep }
}

const KINDS: [Kind; 14] = [
    kind(7, 6, 4800, 3, 32, 16, 0, 0, 0),
    kind(7, 7, 2400, 3, 32, 16, 0, 0, 1),
    kind(6, 4, 2400, 3, 32, 16, 40, 72, 1),
    kind(4, 4, 2400, 3, 32, 16, 40, 576, 1),
    kind(6, 5, 1200, 2, 20, 20, 40, 36, 1),
    kind(4, 5, 1200, 2, 20, 20, 40, 288, 1),
    kind(6, 6, 600, 1, 20, 20, 40, 18, 1),
    kind(4, 6, 600, 1, 20, 20, 40, 144, 1),
    kind(6, 7, 300, 1, 20, 20, 40, 18, 2),
    kind(4, 7, 300, 1, 20, 20, 40, 144, 2),
    kind(7, 4, 150, 1, 20, 20, 40, 18, 4),
    kind(5, 4, 150, 1, 20, 20, 40, 144, 4),
    kind(7, 5, 75, 2, 32, 0, 10, 9, 1),
    kind(5, 5, 75, 2, 32, 0, 20, 36, 1),
];

impl Kind {
    fn frame(&self) -> usize {
        self.data + self.probe
    }
    fn long(&self) -> bool {
        self.d.0 < 6
    }
    /// Frames of one interleaver block.
    fn block(&self) -> usize {
        if self.long() { 11520 / self.frame() } else { 1440 / self.frame() }
    }
    fn name(&self) -> String {
        let i = match (self.rows, self.long()) {
            (0, _) => "no interleaver",
            (_, true) => "long interleaver",
            _ => "short interleaver",
        };
        format!("{} bit/s, {i}", self.rate)
    }
    /// For each bit on the air: its place in the code bits.
    fn order(&self) -> Vec<usize> {
        let (step, back) = if self.rate == 75 { (7, 7) } else { (9, 17) };
        let (r, c) = (self.rows, self.cols);
        // The place of each row in the load sequence.
        let mut nth = vec![0; r];
        (0..r).for_each(|n| nth[step * n % r] = n);
        (0..r * c)
            .map(|i| {
                let (row, first) = (i % r, i / r);
                let col = (first + (c * back) - back * row % c) % c;
                col * r + nth[row]
            })
            .collect()
    }
}

/// The scrambler numbers of the data.
pub fn scramble() -> [u8; TURN] {
    let mut s = 0xBADu16;
    std::array::from_fn(|_| {
        for _ in 0..8 {
            let top = s >> 11 & 1;
            s = s << 1 & 0xFFF ^ if top == 1 { 0x053 } else { 0 };
        }
        (s & 7) as u8
    })
}

pub const START: [u8; 32] = [7, 4, 3, 0, 5, 1, 5, 0, 2, 2, 1, 1, 5, 7, 4, 3, 5, 0, 2, 6, 2, 1, 6, 2, 0, 0, 5, 0, 5, 2, 6, 6];

/// Bits to send: text in asynchronous 8-bit characters, then the code and the
/// interleaver. `frames` whole blocks.
fn message(k: &Kind, blocks: usize) -> Vec<u8> {
    let each = k.block() * k.data * if k.rate == 75 { 1 } else { k.bits } / if k.rate == 75 { 16 } else { 1 };
    let need = blocks * each;
    let mut data = vec![];
    while data.len() < need {
        for c in b"The quick brown fox jumps over the lazy dog 0123456789\r\n" {
            data.push(0);
            data.extend((0..8).map(|i| c >> i & 1));
            data.push(1);
        }
    }
    if k.rep == 0 {
        data.truncate(need);
        return data;
    }
    let code: Vec<u8> = conv_encode(&data[..need / 2 / k.rep]).chunks_exact(2).flat_map(|p| p.repeat(k.rep)).collect();
    if k.rows == 0 {
        return code;
    }
    let order = k.order();
    code.chunks_exact(each).flat_map(|b| order.iter().map(|&i| b[i])).collect()
}

fn make(k: &Kind, r: &mut Rng, secs: f64) -> Vec<C32> {
    let n = (secs * BAUD) as usize;
    let scr = scramble();
    let t = |b: bool| if b { 4 } else { 0u8 };
    let mut s: Vec<C32> = vec![];
    let segments = if k.long() { 24 } else { 3 };
    for count in (0..segments).rev() {
        let c = [count >> 4 & 3 | 4, count >> 2 & 3 | 4, count & 3 | 4];
        for v in [0, 1, 3, 0, 1, 3, 1, 2, 0, k.d.0, k.d.1, c[0], c[1], c[2], 0] {
            s.extend((0..32).map(|i| psk((START[i] + t(chip(v, i))).into(), 8)));
        }
    }
    let head = s.len();
    let blocks = n.div_ceil(k.block() * k.frame()) + 1;
    let air = message(k, blocks);
    let mut bits = air.chunks_exact(k.bits);
    for f in 0..blocks * k.block() {
        let at = |i: usize| scr[(f * k.frame() + i) % TURN];
        let place = f % k.block();
        if k.rate == 75 {
            let b = bits.next().unwrap();
            let row = usize::from(b[0]) << 1 | usize::from(b[0] ^ b[1]);
            let row = if place + 1 == k.block() { row + 4 } else { row };
            s.extend((0..32).map(|i| psk((at(i) + t(chip(row, i))).into(), 8)));
            continue;
        }
        s.extend((0..k.data).map(|i| symbol(Set::Psk(k.bits), at(i), bits.next().unwrap())));
        let d = [k.d.0, k.d.1].get((place + 2).wrapping_sub(k.block())).copied().unwrap_or(0);
        s.extend((0..k.probe).map(|i| psk((at(k.data + i) + t(i < 16 && chip(d, i))).into(), 8)));
    }
    // Start in the preamble or in the data.
    let skip = r.below(head + if k.long() { 11520 } else { 1440 });
    shape(&s[skip..(skip + n).min(s.len())], BAUD, 0.25)
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    let k = KINDS[r.below(12)];
    make(&k, r, secs)
}

pub fn generate_4415(r: &mut Rng, secs: f64) -> Vec<C32> {
    let k = KINDS[12 + r.below(2)];
    make(&k, r, secs)
}

/// Symbols of one segment of the start, and the part of it that is always the same.
const SEGMENT: usize = 480;
const SAME: [usize; 9] = [0, 1, 3, 0, 1, 3, 1, 2, 0];

fn segment(rows: &[usize]) -> Vec<C32> {
    rows.iter().flat_map(|&v| (0..32).map(move |i| psk((START[i] + if chip(v, i) { 4 } else { 0 }).into(), 8))).collect()
}

/// The start of one transmission. It gives the rate, the interleaver and the place of
/// the first data symbol, before the data comes.
struct Start {
    kind: Kind,
    /// The first data symbol, half symbols in `Bank::y`.
    data: i64,
    /// The clock error, when the start is long enough to show it.
    slip: Option<f64>,
    hits: Vec<Hit>,
}

fn starts(bank: &Bank) -> Vec<Start> {
    let hits = hunt(bank, &[&segment(&SAME)]);
    let mut groups: Vec<Vec<Hit>> = vec![];
    let step = 2 * SEGMENT;
    // The sequence is similar to itself 96 symbols later: a weak hit near a strong one is that.
    let strong = |h: &Hit| h.level > 0.15 && hits.iter().all(|o| o.at.abs_diff(h.at) > step * 5 / 8 || o.level < 1.6 * h.level);
    for h in hits.iter().filter(|h| strong(h)).cloned() {
        let fits = |g: &Vec<Hit>| {
            let d = h.at - g[g.len() - 1].at;
            let off = d % step;
            d < 6 * step && off.min(step - off) < 24
        };
        match groups.last_mut().filter(|g| fits(g)) {
            Some(g) => g.push(h),
            None => groups.push(vec![h]),
        }
    }
    groups
        .into_iter()
        .filter_map(|hits| {
            // The power of each of the 8 rows in the parts that carry the rate and the count.
            let rows: Vec<[[f32; 8]; 5]> = hits
                .iter()
                .map(|h| {
                    std::array::from_fn(|p| {
                        std::array::from_fn(|v| {
                            let from = h.at + 2 * 32 * (SAME.len() + p);
                            let y: C32 = segment(&[v])
                                .iter()
                                .enumerate()
                                .filter_map(|(i, s)| {
                                    let turn = -h.hz * (2 * i) as f64 / (2.0 * BAUD) * std::f64::consts::TAU;
                                    Some(bank.y.get(from + 2 * i)? * s.conj() * decsig_dsp::cis(turn))
                                })
                                .sum();
                            y.norm()
                        })
                    })
                })
                .collect();
            let all: f32 = rows.iter().flat_map(|r| r.iter().map(|p| p.iter().copied().fold(0.0, f32::max))).sum();
            let (kind, fit) = KINDS
                .iter()
                .map(|k| (*k, rows.iter().map(|r| r[0][k.d.0] + r[1][k.d.1]).sum::<f32>()))
                .max_by(|a, b| a.1.total_cmp(&b.1))?;
            // How many segments follow the first hit.
            let nth = |h: &Hit| (h.at - hits[0].at + step / 2) / step;
            let count = |c: usize| -> f32 {
                let one = |(h, r): (&Hit, &[[f32; 8]; 5])| {
                    let c = c - nth(h);
                    r[2][c >> 4 & 3 | 4] + r[3][c >> 2 & 3 | 4] + r[4][c & 3 | 4]
                };
                hits.iter().zip(&rows).map(one).sum()
            };
            let left = (nth(hits.last()?)..if kind.long() { 24 } else { 3 }).max_by(|a, b| count(*a).total_cmp(&count(*b)))?;
            // Data can look like the fixed part. Then the rate and the counter do not agree.
            let fit = fit + count(left);
            let last = hits.last()?;
            let slip = (nth(last) >= 6).then(|| (last.at - hits[0].at) as f64 / (nth(last) * step) as f64 - 1.0);
            let rest = (step * (left - nth(last) + 1)) as f64;
            let data = last.at as i64 + (rest * (1.0 + slip.unwrap_or(0.0))).round() as i64;
            (fit > 0.8 * all).then_some(Start { kind, data, slip, hits })
        })
        .collect()
}

/// The result while only the start is there.
fn beginning(bank: &Bank, mode: &'static str, starts: &[Start]) -> Option<Found> {
    let s = starts.last()?;
    let best = s.hits.iter().max_by(|a, b| a.level.total_cmp(&b.level))?;
    let known = segment(&SAME);
    let mut points = vec![];
    for h in &s.hits {
        // One phase for each part of 32 symbols.
        for (p, k) in known.chunks_exact(32).enumerate() {
            let at = |i: usize| h.at + 2 * (32 * p + i);
            let v: Vec<C32> = k
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    let turn = -h.hz * at(i) as f64 / (2.0 * BAUD) * std::f64::consts::TAU;
                    Some(bank.y.get(at(i))? * s.conj() * decsig_dsp::cis(turn))
                })
                .collect();
            let mean = v.iter().sum::<C32>() / v.len().max(1) as f32;
            let unit = mean.conj() / mean.norm_sqr().max(1e-12);
            points.extend(v.iter().enumerate().map(|(i, v)| Point { t: at(i) as f64 / (2.0 * BAUD), v: v * unit }));
        }
    }
    Some(Found {
        map: None,
        mode,
        proved: s.hits.len() >= 2 || best.level > 0.4,
        quality: best.level.clamp(0.0, 1.0).sqrt(),
        why: format!("{} start sequences, {:.0} % of a perfect match", s.hits.len(), best.level * 100.0),
        offset_hz: best.hz,
        baud: BAUD,
        detail: format!("Start of a transmission, {}", s.kind.name()),
        view: View::Constellation,
        points,
        items: vec![],
    })
}

/// The start that belongs to a part of the signal.
fn before(starts: &[Start], place: f64) -> Option<&Start> {
    starts.iter().rfind(|s| (s.data as f64) < place)
}

/// The end of the block that holds frame `to`, when the input has all of it. A fade at the
/// end of a message must not remove its last block.
fn whole(first: i64, to: i64, block: usize, have: i64) -> i64 {
    let block = block as i64;
    let end = first + (to - first + block - 1).div_euclid(block) * block;
    if to > first && end <= have { end } else { to }
}

/// The standard end mark. Only fill comes after it.
const END: u32 = 0x4B65_A5B2;

/// Cut the data at the end mark: true when it is there.
fn end_mark(blocks: &mut Vec<Vec<u8>>) -> bool {
    let all: Vec<u8> = blocks.concat();
    let Some(n) = all.windows(32).position(|w| w.iter().fold(0u32, |a, b| a << 1 | u32::from(*b)) == END) else { return false };
    let mut left = n;
    for b in blocks.iter_mut() {
        b.truncate(left);
        left -= b.len();
    }
    blocks.retain(|b| !b.is_empty());
    true
}

/// Find frames of `data` + `probe` symbols from the power of the probes.
fn find(bank: &Bank, data: usize, probe: usize) -> Option<Lock> {
    let frame = data + probe;
    let scr = scramble();
    // The probes repeat their scrambler numbers after this many frames.
    let kinds = (1..).find(|k| (k * frame).is_multiple_of(TURN)).unwrap();
    let seqs: Vec<Vec<C32>> = (0..kinds).map(|j| (0..probe).map(|i| psk(scr[(j * frame + data + i) % TURN].into(), 8)).collect()).collect();
    let (quick, skip) = bank.strongest(2 * kinds * frame, 32);
    let some = quick.sequences(&seqs);
    let seqs = bank.sequences(&seqs);
    let chance = 1.0 / probe as f32;
    let period = 2 * kinds * frame;
    let place = |phase: usize, j: usize| phase + 2 * (j * frame + data);
    // About 2.5 s.
    let part = 6000 / frame;
    let one = |hz: f64| {
        let c = quick.at(&some, hz);
        let end = c[0].len();
        let mut best = (0.0f32, 0.0f32, 0usize, 0i64);
        for phase in 0..period {
            let h: Vec<f32> =
                (0..).map(|j| (j, place(phase, j))).take_while(|v| v.1 < end).map(|(j, p)| c[j % kinds][p].norm_sqr()).collect();
            for (i, w) in h.chunks(part).enumerate() {
                if w.len() < 25 {
                    continue;
                }
                let m = w.iter().sum::<f32>() / w.len() as f32;
                let z = (m / chance - 1.0) * (w.len() as f32).sqrt();
                if z > best.0 {
                    best = (z, m, phase, (i * part) as i64);
                }
            }
        }
        (hz, best)
    };
    let steps: Vec<f64> = (-6..=6).map(|k| f64::from(k) * 20.0).collect();
    let all: Vec<_> = std::thread::scope(|s| {
        let one = &one;
        let h: Vec<_> = steps.chunks(4).map(|c| s.spawn(move || c.iter().map(|h| one(*h)).collect::<Vec<_>>())).collect();
        h.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    let (hz, (sigma, level, phase, first)) = all.into_iter().max_by(|a, b| a.1.0.total_cmp(&b.1.0))?;
    if sigma < 7.0 {
        return None;
    }
    let first = first + (skip / (2 * frame)) as i64;
    let c = bank.at(&seqs, hz);
    let mean = |phase: usize| {
        let h = (first as usize..first as usize + part).filter_map(|j| c[j % kinds].get(place(phase, j)));
        h.clone().map(|v| v.norm_sqr()).sum::<f32>() / h.count().max(1) as f32
    };
    if !alone(phase, period, chance, mean) {
        return None;
    }
    let value = |f: i64, shift: i64| -> Option<C32> {
        let p = phase as i64 + 2 * (f * frame as i64 + data as i64) + shift;
        c[f.rem_euclid(kinds as i64) as usize].get(usize::try_from(p).ok()?).copied()
    };
    let (start, slip, from, to) =
        follow((first, first + part as i64), phase as f64, frame as f64, chance, |f, s| value(f, s).map(|v| v.norm_sqr()));
    let shift = |f: i64| (start - phase as f64 + slip * (2 * f * frame as i64) as f64).round() as i64;
    let steps = (from..to - 1).filter_map(|f| Some(value(f + 1, shift(f + 1))? * value(f, shift(f))?.conj()));
    let hz = hz + step_hz(steps, frame as f64 / BAUD);
    Some(Lock { hz, start, slip, from, to, sigma, level })
}

/// The rate, the interleaver and the start of a block from the probes before each block.
/// The probes with a message are the last two of a block.
fn block(probes: &[Vec<f32>], data: usize) -> Option<(Kind, usize)> {
    let row = |f: usize, d: usize| -> f32 { (0..16).map(|i| if chip(d, i) { -probes[f][i] } else { probes[f][i] }).sum::<f32>() / 16.0 };
    let mut best: Option<(f32, Kind, usize)> = None;
    for k in KINDS.iter().filter(|k| k.data == data && k.probe > 0) {
        let n = k.block();
        for last in 1..n {
            // Frame `last` has D2, and frame `last - 1` has D1.
            let v: Vec<f32> =
                (last..probes.len()).step_by(n).map(|f| row(f, k.d.1) + row(f - 1, k.d.0) - row(f, 0) - row(f - 1, 0)).collect();
            if v.is_empty() {
                continue;
            }
            let m = v.iter().sum::<f32>() / (v.len() as f32).sqrt();
            // The mean must also be good: a long block is not many short blocks.
            if v.iter().sum::<f32>() / v.len() as f32 > 1.1 && best.as_ref().is_none_or(|b| m > b.0) {
                best = Some((m, *k, (last + 1) % n));
            }
        }
    }
    best.map(|b| (b.1, b.2))
}

/// Remove the interleaver and the code. Gives the data of each block.
fn correct(k: &Kind, soft: &[f32], frames: usize) -> Option<(Vec<Vec<u8>>, bool)> {
    if frames < k.block() {
        return None;
    }
    let each = soft.len() / frames * k.block();
    let whole = soft.len() / each;
    if whole == 0 {
        return None;
    }
    let soft = &soft[..whole * each];
    if k.rep == 0 {
        return Some((soft.chunks_exact(each).map(|b| b.iter().map(|v| u8::from(*v > 0.0)).collect()).collect(), true));
    }
    let join = |x: &[f32]| -> Vec<f32> {
        x.chunks_exact(2 * k.rep).flat_map(|g| [0, 1].map(|b| g.iter().skip(b).step_by(2).sum::<f32>())).collect()
    };
    // The short setting can also mean no interleaver.
    let mut ways = vec![];
    if k.rows > 0 {
        let order = k.order();
        let mut x = vec![0.0; soft.len()];
        for (b, y) in soft.chunks_exact(each).enumerate() {
            y.iter().zip(&order).for_each(|(v, &i)| x[b * each + i] = *v);
        }
        ways.push((join(&x), true));
    }
    if !k.long() {
        ways.push((join(soft), false));
    }
    let (code, inter) = ways.into_iter().max_by(|a, b| parity(&a.0).total_cmp(&parity(&b.0)))?;
    if parity(&code) < 5.0 {
        return None;
    }
    let (bits, _) = viterbi_open(&code);
    Some((bits.chunks_exact(bits.len() / whole).map(<[u8]>::to_vec).collect(), inter))
}

pub fn test(x: &[C32]) -> Option<Found> {
    let bank = Bank::new(x, BAUD, 32);
    if bank.y.len() < 4000 {
        return None;
    }
    let starts = starts(&bank);
    let new = |s: &&Start| s.kind.rate != 75;
    if !starts.is_empty() && !starts.iter().any(|s| s.kind.rate != 75) {
        return None;
    }
    let found = [32, 20]
        .into_iter()
        .filter_map(|d| Some((d, find(&bank, d, if d == 32 { 16 } else { 20 })?)))
        .max_by(|a, b| a.1.sigma.total_cmp(&b.1.sigma));
    // A known start gives the place of the probes, also for a very short transmission.
    let from_start = |s: &Start| -> Option<(usize, Lock)> {
        let frame = s.kind.frame();
        let slip = s.slip.unwrap_or(0.0);
        let to = (bank.y.len() as i64 - s.data) / (2 * frame) as i64;
        let hz = s.hits.iter().map(|h| h.hz * f64::from(h.level)).sum::<f64>() / s.hits.iter().map(|h| f64::from(h.level)).sum::<f64>();
        let level = s.hits.iter().map(|h| h.level).fold(0.0, f32::max);
        let sigma = (level * 288.0 - 1.0) * (s.hits.len() as f32).sqrt();
        (to >= 20).then_some((s.kind.data, Lock { hz, start: s.data as f64, slip, from: 0, to, sigma, level }))
    };
    let last = starts.last().filter(new);
    let covers = |v: &(usize, Lock)| {
        let end = v.1.start + (2 * (v.0 + if v.0 == 32 { 16 } else { 20 })) as f64 * v.1.to as f64;
        last.is_none_or(|s| s.kind.data == v.0 && end > s.data as f64 + 4800.0)
    };
    // A long start gives a better clock than the search in the data.
    let long = last.is_some_and(|s| s.slip.is_some());
    let found = match found {
        Some(v) if covers(&v) && !long => Some(v),
        old => last.and_then(from_start).or(old),
    };
    // The data of a new transmission is still too short.
    if last.is_some_and(|s| s.data + (40 * s.kind.frame()) as i64 > bank.y.len() as i64) {
        return beginning(&bank, "mil-188-110", &starts);
    }
    let Some((data, lock)) = found else {
        last?;
        return beginning(&bank, "mil-188-110", &starts);
    };
    let probe = if data == 32 { 16 } else { 20 };
    let frame = data + probe;
    let scr = scramble();
    let z = corrected(x, BAUD, lock.slip, lock.hz);
    let (from, to) = (lock.from.max(((-lock.start) / (2 * frame) as f64).ceil() as i64), lock.to);
    let to = to.min(((z.len() as f64 - lock.start) / (2 * frame) as f64) as i64);
    let start_of = |f: i64| lock.start + (2 * frame) as f64 * f as f64 * (1.0 + lock.slip);
    let begun = starts.last().filter(|s| (s.data as f64) < start_of(to)).or_else(|| before(&starts, start_of((from + to) / 2)));
    // The 75 bit/s waveform has the same scrambler, but no probes.
    if begun.is_some_and(|s| s.kind.rate == 75) {
        return if last.is_some() { beginning(&bank, "mil-188-110", &starts) } else { None };
    }
    // A new transmission starts after the data of the old one.
    if starts.last().filter(new).is_some_and(|s| (s.data as f64) > start_of(to)) {
        return beginning(&bank, "mil-188-110", &starts);
    }
    let begun = begun.filter(|s| s.kind.data == data);
    let first_frame = begun.map(|s| ((s.data as f64 - lock.start) / (2.0 * frame as f64 * (1.0 + lock.slip))).round() as i64);
    let from = first_frame.map_or(from, |f| f.max(from));
    let Some(frames) = usize::try_from(to - from).ok().filter(|n| *n >= 20) else {
        last?;
        return beginning(&bank, "mil-188-110", &starts);
    };
    let start = (lock.start / (1.0 + lock.slip)).round() as i64 + 2 * from * frame as i64;
    // The probes before the end of a block carry the message, so their signs are known
    // when the block is known.
    let make_slots = |found: Option<(Kind, usize)>| -> Vec<Slot> {
        (0..frames * frame)
            .map(|k| {
                let s = scr[((from * frame as i64).rem_euclid(TURN as i64) as usize + k) % TURN];
                let (f, i) = (k / frame, k % frame);
                if i < data {
                    return Slot::Data(s);
                }
                let Some((kind, p)) = found else { return Slot::Known(psk(s.into(), 8)) };
                let place = (f + kind.block() - p) % kind.block();
                let d = [kind.d.0, kind.d.1].get((place + 2).wrapping_sub(kind.block())).copied().unwrap_or(0);
                let turn = i - data < 16 && chip(d, i - data);
                Slot::Sure(psk((s + if turn { 4 } else { 0 }).into(), 8))
            })
            .collect()
    };
    let begin = match (begun, first_frame) {
        (Some(s), Some(f)) => Some((s.kind, (f - from).rem_euclid(s.kind.block() as i64) as usize)),
        _ => None,
    };
    let slots = make_slots(begin);
    let learn = 480;
    let first = equalise(&z, start, &slots, Set::Psk(0), learn);
    let rough = psk_set(&first);
    let probes = |s: &[crate::serial::Symbol]| -> Vec<Vec<f32>> {
        s.chunks_exact(frame).map(|f| f[data..].iter().map(|v| v.v.re.clamp(-1.5, 1.5)).collect()).collect()
    };
    let mut out = upright(equalise(&z, start, &slots, rough, learn));
    let mut set = rough;
    // The start of a block in the good frames, then in all frames.
    let look = |out: &[crate::serial::Symbol]| {
        let (a, b) = good_frames(out, frame);
        block(&probes(&out[a * frame..b * frame]), data).map(|(k, p)| (k, (p + a) % k.block()))
    };
    let found = begin.or_else(|| look(&out));
    if let Some((k, _)) = &found {
        set = Set::Psk(k.bits);
        out = equalise(&z, start, &make_slots(found), set, learn);
    }
    let bits = set.bits();
    let (head, tail) = good_frames(&out, frame);
    let tail = found.map_or(tail, |(k, p)| whole(p as i64, tail as i64, k.block(), frames as i64) as usize);
    let at = |k: usize| (start as f64 + 2.0 * k as f64) * (1.0 + lock.slip) / (2.0 * BAUD);
    let points: Vec<Point> = out[head * frame..tail * frame].iter().filter(|v| v.data).map(|v| Point { t: at(v.k), v: v.v }).collect();
    let soft: Vec<f32> = out.iter().filter(|v| v.data).flat_map(|v| soft_bits(set, v)).collect();
    let mut items: Vec<Item> = soft
        .chunks_exact(data * bits)
        .enumerate()
        .take(tail)
        .skip(head)
        .map(|(f, b)| Item { t: at((f + 1) * frame), out: Out::Bits(b.iter().map(|v| u8::from(*v > 0.0)).collect()) })
        .collect();
    let mut detail = set.name().to_string();
    if let Some((k, p)) = found {
        // The first whole block after the start of the signal.
        let p = p + (head.saturating_sub(p + 1)).div_ceil(k.block()) * k.block();
        let skip = p * data * bits;
        detail += &format!(", {}", k.name());
        if let Some((mut blocks, inter)) = soft
            .get(skip..)
            .filter(|s| !s.is_empty())
            .and_then(|s| correct(&k, &s[..s.len().min((tail - p.min(tail)) * data * bits)], tail - p.min(tail)))
        {
            if !inter && k.rows > 0 {
                detail = format!("{}, {} bit/s, no interleaver", set.name(), k.rate);
            }
            if end_mark(&mut blocks) {
                detail += ", end mark";
            }
            items.extend(blocks.into_iter().enumerate().map(|(i, b)| Item { t: at((p + (i + 1) * k.block()) * frame), out: Out::Data(b) }));
        }
    }
    Some(Found {
        map: None,
        mode: "mil-188-110",
        proved: lock.sigma > 25.0 && lock.level * probe as f32 > 1.6 || begun.is_some_and(|s| s.hits.len() >= 2),
        // Without the message in the probes, a STANAG 4415 signal can look the same.
        quality: lock.level.sqrt().min(1.0) * if found.is_some() { 1.0 } else { 0.7 },
        why: format!("{frames} known probes of {probe} symbols, {:.0} sigma over the noise", lock.sigma),
        offset_hz: lock.hz,
        baud: BAUD,
        detail: format!("{detail}, symbol SNR {:.0} dB", snr(&out)),
        view: View::Constellation,
        points,
        items,
    })
}

/// STANAG 4415: each pair of bits is one of four sequences of 32 chips.
pub fn test_4415(x: &[C32]) -> Option<Found> {
    let bank = Bank::new(x, BAUD, 32);
    if bank.y.len() < 4000 {
        return None;
    }
    let starts = starts(&bank);
    let found_other = !starts.is_empty();
    let starts: Vec<Start> = starts.into_iter().filter(|s| s.kind.rate == 75).collect();
    if found_other && starts.is_empty() {
        return None;
    }
    let early = || beginning(&bank, "stanag-4415", &starts);
    let data_soon = starts.last().is_some_and(|s| s.data + 2000 > bank.y.len() as i64);
    if bank.y.len() < 8000 || data_soon {
        return early();
    }
    let scr = scramble();
    let seqs: Vec<Vec<C32>> =
        (0..5 * 8).map(|j| (0..32).map(|i| psk((scr[j / 8 * 32 + i] + if chip(j % 8, i) { 4 } else { 0 }).into(), 8)).collect()).collect();
    let (quick, skip) = bank.strongest(2 * TURN, 32);
    let usual: Vec<_> = (0..5).flat_map(|s| (0..4).map(move |w| s * 8 + w)).map(|i| seqs[i].clone()).collect();
    let usual = quick.sequences(&usual);
    let seqs = bank.sequences(&seqs);
    let part = 200;
    // The largest of four noise values has a mean of 25/12 and a variance of 205/144.
    let (mean, dev) = (25.0 / 12.0 / 32.0, (205.0f32 / 144.0).sqrt() / 32.0);
    let one = |hz: f64| {
        let c = quick.at(&usual, hz);
        let end = c[0].len();
        // The power of the best sequence at each place, for each of the 5 scrambler parts.
        let top: Vec<Vec<f32>> =
            (0..5).map(|s| (0..end).map(|p| (0..4).map(|w| c[s * 4 + w][p].norm_sqr()).fold(0.0, f32::max)).collect()).collect();
        let mut best = (0.0f32, 0.0f32, 0usize, 0i64);
        for phase in 0..2 * TURN {
            let h: Vec<f32> = (0..).map(|j| (j, phase + 64 * j)).take_while(|v| v.1 < end).map(|(j, p)| top[j % 5][p]).collect();
            for (i, w) in h.chunks(part).enumerate().filter(|w| w.1.len() >= 60) {
                let m = w.iter().sum::<f32>() / w.len() as f32;
                let z = (m - mean) / dev * (w.len() as f32).sqrt();
                if z > best.0 {
                    best = (z, m, phase, (i * part) as i64);
                }
            }
        }
        (hz, best)
    };
    let steps: Vec<f64> = (-8..=8).map(|k| f64::from(k) * 15.0).collect();
    let all: Vec<_> = std::thread::scope(|s| {
        let one = &one;
        let h: Vec<_> = steps.chunks(5).map(|c| s.spawn(move || c.iter().map(|h| one(*h)).collect::<Vec<_>>())).collect();
        h.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    let (hz, (sigma, level, phase, first)) = all.into_iter().max_by(|a, b| a.1.0.total_cmp(&b.1.0))?;
    if sigma < 8.0 {
        return early();
    }
    let first = first + (skip / 64) as i64;
    let c = bank.at(&seqs, hz);
    let part_mean = |phase: usize| {
        let h = (first as usize..first as usize + part)
            .filter_map(|j| (0..4).filter_map(|w| c[j % 5 * 8 + w].get(phase + 64 * j)).map(|v| v.norm_sqr()).max_by(f32::total_cmp));
        h.clone().sum::<f32>() / h.count().max(1) as f32
    };
    if !alone(phase, 2 * TURN, mean, part_mean) {
        return None;
    }
    let power = |f: i64, row: usize, shift: i64| -> Option<C32> {
        c[f.rem_euclid(5) as usize * 8 + row].get(usize::try_from(phase as i64 + 64 * f + shift).ok()?).copied()
    };
    let top = |f: i64, s: i64| (0..8).filter_map(|w| power(f, w, s)).map(|v| v.norm_sqr()).max_by(f32::total_cmp);
    let (start, slip, from, to) = follow((first, first + part as i64), phase as f64, 32.0, 2.72 / 32.0, top);
    let place = |f: i64| start + 64.0 * f as f64 * (1.0 + slip);
    if starts.last().is_some_and(|s| (s.data as f64) > place(to)) {
        return early();
    }
    let begun = starts.last();
    let first_frame = begun.map(|s| ((s.data as f64 - start) / (64.0 * (1.0 + slip))).round() as i64);
    let from = first_frame.map_or(from, |f| f.max(from));
    let have = ((bank.y.len() as f64 - start) / (64.0 * (1.0 + slip))) as i64 - 1;
    let to = begun.zip(first_frame).map_or(to, |(s, f)| whole(f, to, s.kind.block(), have));
    let Some(frames) = usize::try_from(to - from).ok().filter(|n| *n >= 20) else { return early() };
    let shift = |f: i64| (start - phase as f64 + slip * (64 * f) as f64).round() as i64;
    // The power of each row, with the energy of late paths (up to 5 ms) added.
    let rows: Vec<[f32; 8]> = (from..to)
        .map(|f| {
            std::array::from_fn(|w| {
                (-8..=24).step_by(2).filter_map(|d| power(f, w, shift(f) + d)).map(|v| v.norm_sqr().powi(2)).sum::<f32>().sqrt()
            })
        })
        .collect();
    // The last frame of each block uses rows 4 to 7.
    let max = |r: &[f32]| r.iter().copied().fold(0.0, f32::max);
    let other: Vec<f32> = rows.iter().map(|r| max(&r[4..]) - max(&r[..4])).collect();
    let scale = rows.iter().map(|r| max(r)).sum::<f32>() / frames as f32;
    let mut found: Option<(Kind, usize)> = None;
    for k in &KINDS[12..] {
        let n = k.block();
        let v = (0..n.min(frames))
            .map(|p| (other[p..].iter().step_by(n).sum::<f32>() / other[p..].iter().step_by(n).count() as f32, p))
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((m, p)) = v
            && m > 0.3 * scale
            && (found.is_none() || k.d.0 > 5)
        {
            found = Some((*k, (p + 1) % n));
        }
    }
    if let (Some(s), Some(f)) = (begun, first_frame) {
        found = Some((s.kind, (f - from).rem_euclid(s.kind.block() as i64) as usize));
    }
    let soft: Vec<f32> = rows
        .iter()
        .enumerate()
        .flat_map(|(f, r)| {
            let special = found.is_some_and(|(k, p)| (f + k.block() - p) % k.block() + 1 == k.block());
            let r = if special { &r[4..] } else { &r[..4] };
            // The modified Gray step of the standard: 11 is row 2, and 10 is row 3.
            [max(&r[2..]) - max(&r[..2]), r[1].max(r[2]) - r[0].max(r[3])]
        })
        .collect();
    let at = |f: usize| (start + slip * (64 * (from + f as i64)) as f64 + (64 * (from + f as i64)) as f64) / (2.0 * BAUD);
    let row = |f: usize| (0..8).max_by(|a, b| rows[f][*a].total_cmp(&rows[f][*b])).unwrap();
    // The turn from one sequence to the next shows the quality: all points near 1.
    let turn: Vec<(usize, C32)> = (1..frames)
        .filter_map(|f| {
            let v = |f: usize| power(from + f as i64, row(f), shift(from + f as i64));
            Some((f, v(f)? * v(f - 1)?.conj()))
        })
        .collect();
    let fine = turn.iter().map(|v| v.1).sum::<C32>();
    let scale = turn.iter().map(|v| v.1.norm()).sum::<f32>() / turn.len().max(1) as f32;
    let unit = fine / fine.norm().max(1e-9);
    let points = turn.iter().map(|(f, v)| Point { t: at(*f), v: v * unit.conj() / scale.max(1e-9) }).collect();
    let mut items: Vec<Item> = soft
        .chunks_exact(16)
        .enumerate()
        .map(|(i, b)| Item { t: at((i + 1) * 8), out: Out::Bits(b.iter().map(|v| u8::from(*v > 0.0)).collect()) })
        .collect();
    let mut detail = "4 sequences of 32 chips, 75 bit/s".to_string();
    if let Some((k, p)) = found {
        detail += if k.long() { ", long interleaver" } else { ", short interleaver" };
        if let Some((mut blocks, _)) = soft.get(2 * p..).filter(|s| !s.is_empty()).and_then(|s| correct(&k, s, frames - p)) {
            if end_mark(&mut blocks) {
                detail += ", end mark";
            }
            items.extend(blocks.into_iter().enumerate().map(|(i, b)| Item { t: at(p + (i + 1) * k.block()), out: Out::Data(b) }));
        }
    }
    Some(Found {
        map: None,
        mode: "stanag-4415",
        proved: sigma > 25.0 && (found.is_some() || level > 0.6) || begun.is_some_and(|s| s.hits.len() >= 2),
        // The parity rule of the code is a second proof.
        quality: if items.iter().any(|i| matches!(i.out, Out::Data(_))) { 1.0 } else { level.sqrt().min(1.0) },
        why: format!("{frames} known sequences of 32 chips, {sigma:.0} sigma over the noise"),
        offset_hz: hz + f64::from(fine.arg()) / std::f64::consts::TAU * BAUD / 32.0,
        baud: BAUD,
        detail,
        view: View::Constellation,
        points,
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn each_rate_gives_its_text() {
        for (i, k) in KINDS.iter().enumerate() {
            let mut r = Rng::new(i as u64 + 1);
            let x = make(k, &mut r, if k.long() { 16.0 } else { 8.0 });
            let y = chan::pass(&x, &chan::model("awgn").unwrap(), if k.rep == 0 { 25.0 } else { 17.0 }, 23.0, 5);
            let f = if k.rate == 75 { test_4415(&y) } else { test(&y) }.unwrap_or_else(|| panic!("{}", k.name()));
            let data: Vec<u8> =
                f.items.iter().filter_map(|i| if let Out::Data(d) = &i.out { Some(d.clone()) } else { None }).flatten().collect();
            println!("{} | {} | {} | {:.1} Hz | {} bits", k.name(), f.detail, f.why, f.offset_hz, data.len());
            assert!(f.proved && (f.offset_hz - 23.0).abs() < 1.0, "{f:?}");
            let text = crate::codes::auto(&data).map_or(String::new(), |a| a.text);
            assert!(text.contains(if k.rate > 150 { "brown fox jumps" } else { "fox" }), "{}: {} {text}", k.name(), f.detail);
        }
    }

    fn data(f: &Found) -> Vec<u8> {
        f.items.iter().filter_map(|i| if let Out::Data(d) = &i.out { Some(d.clone()) } else { None }).flatten().collect()
    }

    /// The input grows from the start of a message. Its rate must be correct at once.
    #[test]
    fn a_new_message_shows_its_rate_early() {
        for k in KINDS.iter().filter(|k| k.long() && k.rate <= 600) {
            let mut r = Rng::new(8);
            // A generator starts at any place, so take one that starts early.
            let x = (0..40)
                .map(|_| make(k, &mut r, 14.0))
                .find(|x| starts(&Bank::new(x, BAUD, 32)).iter().any(|s| s.hits.len() >= 12))
                .expect("a long start");
            let y = chan::pass(&x, &chan::model("awgn").unwrap(), 5.0, 10.0, 3);
            for secs in [2.0, 5.0, 8.0, 11.0] {
                let part = &y[..(secs * decsig_dsp::FS) as usize];
                let f = if k.rate == 75 { test_4415(part) } else { test(part) }.unwrap_or_else(|| panic!("{} {secs} s", k.name()));
                println!("{} {secs} s: {}", k.name(), f.detail);
                assert!(f.proved && f.detail.contains(&k.name()), "{} {secs} s: {}", k.name(), f.detail);
            }
        }
    }

    /// The end mark cuts the data, also with zeros after it.
    #[test]
    fn the_end_mark_ends_the_data() {
        let mark: Vec<u8> = (0..32).rev().map(|i| (END >> i & 1) as u8).collect();
        let mut all = vec![1u8, 0, 1, 1, 0, 0, 1];
        all.extend(&mark);
        all.extend([0; 41]);
        let mut blocks: Vec<Vec<u8>> = all.chunks(40).map(<[u8]>::to_vec).collect();
        assert!(end_mark(&mut blocks));
        assert_eq!(blocks.concat(), [1, 0, 1, 1, 0, 0, 1]);
        assert!(!end_mark(&mut vec![vec![0; 100]]));
        assert!(data(&Found::default()).is_empty());
    }
}
