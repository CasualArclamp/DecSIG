// made by CasualArclamp
//! The frame headers of HomePlug AV, a network over the power lines of a house, from a part of its
//! band. The data of the frames is encrypted (AES-128), and this reader does not touch it.
//!
//! - A frame starts with 7.5 equal symbols of 5.12 us, and then the same with the opposite sign.
//! - One OFDM symbol of 40.96 us has the header: 128 bits, a turbo code of rate 1/2 and QPSK. Each
//!   code bit is on 7 or 8 tones, so that 90 tones of 917 (2.2 MHz) are sufficient.
//! - The last 24 bits are a CRC. Only headers with a correct one come out.
//!
//! The format is in the HomePlug Green PHY specification, chapter 3. gr-plc (GPL-3.0) helped to
//! understand it. Its tables of the tones in use are one tone early.

use crate::homeplug_tables::{PHASES, START, USED};
use decsig_dsp::{C32, C64, cis};
use std::f64::consts::{FRAC_PI_4, FRAC_PI_8, TAU};
use std::sync::LazyLock;

/// The distance of the tones, Hz, and the time of a symbol, s.
pub const TONE: f64 = 24_414.062_5;
const BODY: f64 = 1.0 / TONE;
/// One start symbol, s.
const SHORT: f64 = 5.12e-6;
/// The body of the header symbol after the start of the frame, s. A frame for HomePlug 1.0
/// stations has an old header between the two.
const HEADER: f64 = 102.85e-6;
/// The body of the symbol repeats before it, so the window can start earlier, s.
const EARLY: f64 = 3.0e-6;
/// The least rate that gives sufficient tones, and the rate that is enough, Hz.
pub const LEAST: f64 = 1.9e6;
pub const ENOUGH: f64 = 2.4e6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Beacon,
    Data,
    Ack,
    Request,
    Sound,
    Reverse,
    Other,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Beacon => "beacon",
            Kind::Data => "data",
            Kind::Ack => "ack",
            Kind::Request => "RTS/CTS",
            Kind::Sound => "sound",
            Kind::Reverse => "rev data",
            Kind::Other => "other",
        }
    }
}

/// The fields of one header. Nothing = this kind does not have the field.
#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    /// The start of the frame, s.
    pub t: f64,
    pub kind: Kind,
    /// The short number of the network.
    pub network: u8,
    pub from: Option<u8>,
    pub to: Option<u8>,
    /// The time of the data, us.
    pub long: Option<f64>,
    /// The symbols with data: 1, 2, or 3 and more.
    pub symbols: Option<u8>,
    /// The code for the bits in a symbol, and the number of the tone map.
    pub speed: Option<u8>,
    pub map: Option<u8>,
    /// The clock of the network in a beacon, 25 MHz.
    pub clock: Option<u32>,
    /// The symbols of the tones after the equaliser, in the order of `Slice::tones`.
    pub dots: Vec<C32>,
}

/// The headers in one part of the signal.
#[derive(Clone, Debug, Default)]
pub struct Slice {
    /// The time of the part, s, and its length.
    pub t: f64,
    pub long: f64,
    /// The frequency of each tone, Hz.
    pub tones: Vec<f64>,
    pub headers: Vec<Header>,
    /// The frame starts.
    pub starts: usize,
    /// The level of the signal round the densest headers: its start, the time of one value, values.
    pub level: (f64, f64, Vec<f32>),
    /// How much stronger a tone is in a header than in the noise between the frames.
    pub over: Vec<f32>,
}

/// The time on the time line, s, and its values.
pub const LINE: f64 = 6e-3;
const VALUES: usize = 1600;

// ---- The code ----

const DIBITS: usize = 64;
static SEED: [usize; 8] = [54, 23, 61, 12, 35, 2, 40, 25];
static TURN: LazyLock<[usize; DIBITS]> = LazyLock::new(|| std::array::from_fn(|x| (SEED[x % 8] + 64 - (x / 8) * 8) % 64));

/// The next state and the parity bit of the 8-state code. `u` has the first bit in bit 0.
const fn step(s: usize, u: usize) -> (usize, usize) {
    let (s1, s2, s3, u1, u2) = (s >> 2 & 1, s >> 1 & 1, s & 1, u & 1, u >> 1);
    let x = s3 ^ u1 ^ u2;
    (((u1 ^ u2 ^ x) << 2) | ((s1 ^ u1 ^ u2) << 1) | (s2 ^ u2 ^ x), x)
}

const CODE: [[(usize, usize); 4]; 8] = {
    let mut t = [[(0, 0); 4]; 8];
    let mut s = 0;
    while s < 8 {
        let mut u = 0;
        while u < 4 {
            t[s][u] = step(s, u);
            u += 1;
        }
        s += 1;
    }
    t
};

/// The place of each sent bit in the code word: data bits, then the two parity bits in turn.
static ORDER: LazyLock<[usize; 256]> = LazyLock::new(|| {
    let mut o = [0; 256];
    let mut n = 0;
    for a in 0..4 {
        for b in 0..8 {
            for (base, row) in [(0, a + 4 * b), (128, (16 + a + 4 * b) % 32)] {
                for i in 0..4 {
                    o[4 * n + i] = base + row + ((i + (n % 8) / 2) % 4) * 32;
                }
                n += 1;
            }
        }
    }
    o
});

/// The two bits change places at each even output of the interleaver.
fn swap(x: usize, u: usize) -> usize {
    if x.is_multiple_of(2) { (u >> 1) | ((u & 1) << 1) } else { u }
}

fn parity(u: &[usize]) -> Vec<u8> {
    // The start state is the one that is also the end state.
    (0..8)
        .find_map(|first| {
            let mut s = first;
            let p = u
                .iter()
                .map(|u| {
                    let (next, x) = CODE[s][*u];
                    s = next;
                    x as u8
                })
                .collect();
            (s == first).then_some(p)
        })
        .unwrap_or_else(|| vec![0; u.len()])
}

/// The 256 bits in the order of the tones.
fn encode(b: &[u8; 128]) -> [u8; 256] {
    let u: Vec<usize> = b.chunks(2).map(|c| usize::from(c[0]) | usize::from(c[1]) << 1).collect();
    let v: Vec<usize> = (0..DIBITS).map(|x| swap(x, u[TURN[x]])).collect();
    let (p, q) = (parity(&u), parity(&v));
    let word = |i: usize| match i {
        0..128 => b[i],
        _ if i.is_multiple_of(2) => p[(i - 128) / 2],
        _ => q[(i - 128) / 2],
    };
    std::array::from_fn(|i| word(ORDER[i]))
}

type Words = [[f32; 4]; DIBITS];

/// One decoder for one of the two codes: the value of each pair of bits, against 00.
fn siso(u: &Words, p: &[f32; DIBITS]) -> Words {
    let g = |t: usize, s: usize, k: usize| u[t][k] + if CODE[s][k].1 == 1 { p[t] } else { 0.0 };
    let calm = |a: &mut [f32; 8]| {
        let m = a.iter().copied().fold(f32::MIN, f32::max);
        a.iter_mut().for_each(|v| *v -= m);
    };
    let mut a = [[0f32; 8]; DIBITS];
    let mut b = [[0f32; 8]; DIBITS];
    // The code is a ring: the first turn finds the state at its start.
    let mut now = [0f32; 8];
    for _ in 0..2 {
        for t in 0..DIBITS {
            a[t] = now;
            let mut next = [f32::MIN; 8];
            for s in 0..8 {
                for k in 0..4 {
                    let n = CODE[s][k].0;
                    next[n] = next[n].max(now[s] + g(t, s, k));
                }
            }
            calm(&mut next);
            now = next;
        }
    }
    let mut now = [0f32; 8];
    for _ in 0..2 {
        for t in (0..DIBITS).rev() {
            b[t] = now;
            let mut next = [f32::MIN; 8];
            for (s, v) in next.iter_mut().enumerate() {
                for k in 0..4 {
                    *v = v.max(now[CODE[s][k].0] + g(t, s, k));
                }
            }
            calm(&mut next);
            now = next;
        }
    }
    std::array::from_fn(|t| {
        let m: [f32; 4] = std::array::from_fn(|k| (0..8).map(|s| a[t][s] + g(t, s, k) + b[t][CODE[s][k].0]).fold(f32::MIN, f32::max));
        m.map(|v| v - m[0])
    })
}

/// The header bits from the 256 values in the order of the tones, positive = 1. Nothing = the CRC
/// is not correct. The start of a frame has no sign, so the opposite bits are a result too.
fn decode(l: &[f32; 256]) -> Option<([u8; 128], bool)> {
    let mut c = [0f32; 256];
    ORDER.iter().zip(l).for_each(|(o, v)| c[*o] = *v);
    let u: Words = std::array::from_fn(|t| [0.0, c[2 * t], c[2 * t + 1], c[2 * t] + c[2 * t + 1]]);
    let p: [f32; DIBITS] = std::array::from_fn(|t| c[128 + 2 * t]);
    let q: [f32; DIBITS] = std::array::from_fn(|t| c[129 + 2 * t]);
    let mut extra: Words = [[0.0; 4]; DIBITS];
    for turn in 0..8 {
        let a: Words = std::array::from_fn(|t| std::array::from_fn(|k| u[t][k] + extra[t][k]));
        let m = siso(&a, &p);
        let e: Words = std::array::from_fn(|t| std::array::from_fn(|k| 0.75 * (m[t][k] - a[t][k])));
        let v: Words = std::array::from_fn(|x| std::array::from_fn(|k| u[TURN[x]][swap(x, k)] + e[TURN[x]][swap(x, k)]));
        let m = siso(&v, &q);
        for x in 0..DIBITS {
            for k in 0..4 {
                extra[TURN[x]][swap(x, k)] = 0.75 * (m[x][k] - v[x][k]);
            }
        }
        if turn == 0 {
            continue;
        }
        let mut b = [0u8; 128];
        for t in 0..DIBITS {
            let w = |k: usize| u[t][k] + e[t][k] + extra[t][k];
            let best = (0..4).max_by(|i, j| w(*i).total_cmp(&w(*j))).unwrap_or(0);
            (b[2 * t], b[2 * t + 1]) = ((best & 1) as u8, (best >> 1) as u8);
        }
        for other in [false, true] {
            let b = b.map(|v| v ^ u8::from(other));
            if crc(&b[..104]) == number(&b[104..], true) {
                return Some((b, other));
            }
        }
    }
    None
}

fn crc(b: &[u8]) -> u32 {
    let mut c = 0xFF_FFFFu32;
    for v in b {
        let f = (c >> 23) ^ u32::from(*v);
        c = ((c << 1) & 0xFF_FFFF) ^ if f == 1 { 0x80_0063 } else { 0 };
    }
    c ^ 0xFF_FFFF
}

/// A number from bits: the first bit is the lowest, or the highest for the CRC.
fn number(b: &[u8], high: bool) -> u32 {
    let one = |n: u32, v: &u8| n << 1 | u32::from(*v);
    if high { b.iter().fold(0, one) } else { b.iter().rev().fold(0, one) }
}

fn fields(b: &[u8; 128], t: f64, dots: Vec<C32>) -> Header {
    let n = |at: usize, count: usize| number(&b[at..at + count], false);
    let byte = |at: usize| Some(n(at, 8) as u8);
    let kind = match n(0, 3) {
        0 => Kind::Beacon,
        1 => Kind::Data,
        2 => Kind::Ack,
        3 => Kind::Request,
        4 => Kind::Sound,
        5 => Kind::Reverse,
        _ => Kind::Other,
    };
    let data = kind == Kind::Data;
    Header {
        t,
        kind,
        network: n(4, 4) as u8,
        from: if data || kind == Kind::Sound { byte(8) } else { None },
        to: if data || kind == Kind::Sound {
            byte(16)
        } else if kind == Kind::Ack {
            byte(8)
        } else {
            None
        },
        long: data.then(|| f64::from(n(64, 12)) * 1.28),
        symbols: data.then(|| n(57, 2) as u8),
        speed: if data { byte(48) } else { None },
        map: data.then(|| n(59, 5) as u8),
        clock: (kind == Kind::Beacon).then(|| n(8, 32)),
        dots,
    }
}

// ---- The signal ----

/// The tones of a part of the band.
struct Tones {
    rate: f64,
    centre: f64,
    /// The numbers of the tones and of the start tones, and the place of the tone in the bits.
    k: Vec<usize>,
    m: Vec<usize>,
    place: Vec<usize>,
    /// The turn of each tone in the header symbol.
    turn: Vec<C32>,
}

fn digit(table: &str, at: usize, base: u32) -> f64 {
    f64::from(table.as_bytes().get(at).and_then(|c| char::from(*c).to_digit(base)).unwrap_or(0))
}

impl Tones {
    fn new(rate: f64, centre: f64) -> Self {
        let inside = |k: usize| (k as f64 * TONE - centre).abs() < 0.46 * rate;
        let (mut k, mut place, mut n) = (vec![], vec![], 0);
        for (a, b) in USED {
            for i in a..=b {
                if inside(i) {
                    k.push(i);
                    place.push(n);
                }
                n += 1;
            }
        }
        let m = k.iter().filter(|k| k.is_multiple_of(8)).map(|k| k / 8).collect();
        let turn = k.iter().map(|k| cis(-FRAC_PI_4 * digit(PHASES, k - 74, 10) + TAU * (*k as f64 * TONE * HEADER).fract())).collect();
        Self { rate, centre, k, m, place, turn }
    }

    /// A frequency against the centre, in turns for each sample.
    fn step(&self, hz: f64) -> f64 {
        (hz - self.centre) / self.rate
    }
}

/// How well the start of a frame fits at each sample, 0 to 1. Each tone counts by itself, so the
/// wires have no effect.
fn starts(x: &[C32], s: &Tones) -> Vec<f32> {
    let (one, all) = ((7.5 * SHORT * s.rate).round() as usize, (10.0 * SHORT * s.rate).round() as usize);
    let n = x.len().saturating_sub(all);
    let mut fit = vec![0f32; n];
    let mut sum = vec![C64::ZERO; x.len() + 1];
    for m in &s.m {
        let w = C64::from_polar(1.0, -TAU * s.step((m * 8) as f64 * TONE));
        let mut c = C64::ONE;
        let mut a = C64::ZERO;
        for (i, v) in x.iter().enumerate() {
            a += C64::new(f64::from(v.re), f64::from(v.im)) * c;
            sum[i + 1] = a;
            c *= w;
            if i % 1024 == 0 {
                c /= c.norm();
            }
        }
        for (i, f) in fit.iter_mut().enumerate() {
            *f += (sum[i + one] * 2.0 - sum[i] - sum[i + all]).norm_sqr() as f32;
        }
    }
    let mut power = 0f64;
    for (i, v) in x.iter().enumerate() {
        power += f64::from(v.norm_sqr());
        if i >= all {
            power -= f64::from(x[i - all].norm_sqr());
        }
        if i + 1 >= all && i + 1 - all < n {
            fit[i + 1 - all] /= (power * all as f64) as f32 + 1e-20;
        }
    }
    fit
}

/// A frame: its first sample, the start tones and the tones of the header.
struct Frame {
    at: usize,
    start: Vec<C32>,
    tones: Vec<C32>,
}

/// One transmitter as it arrives here: its wires give each tone a level and a phase.
struct Path {
    start: Vec<C32>,
    tones: Vec<C32>,
    /// The channel comes from headers with a correct CRC.
    known: bool,
    used: u64,
}

#[derive(Default)]
pub struct Reader {
    tones: Option<Tones>,
    /// The projections: for each start tone, then for each tone.
    wave: (Vec<Vec<C32>>, Vec<Vec<C32>>),
    paths: Vec<Path>,
    count: u64,
}

/// The common phase and the phase for one tone step between two sets of start tones, and how
/// equal they are (0 to 1).
fn turn(a: &[C32], b: &[C32], m: &[usize]) -> (f64, f64, f32) {
    let r: Vec<C32> = a.iter().zip(b).map(|(a, b)| a * b.conj()).collect();
    let size = (a.iter().map(|v| v.norm_sqr()).sum::<f32>() * b.iter().map(|v| v.norm_sqr()).sum::<f32>()).sqrt().max(1e-20);
    let mid = m.iter().sum::<usize>() as f64 / m.len() as f64;
    let at = |slope: f64| r.iter().zip(m).map(|(r, m)| r * cis(-slope * 8.0 * (*m as f64 - mid))).sum::<C32>();
    // The start is at most 1.5 samples from its place.
    let best = (-60..=60).map(|i| f64::from(i) * 0.002).max_by(|a, b| at(*a).norm().total_cmp(&at(*b).norm())).unwrap_or(0.0);
    let v = at(best);
    (f64::from(v.arg()) - best * 8.0 * mid, best, v.norm() / size)
}

/// The phase and the slope that put the points on the four QPSK places, without the quarter turns.
fn settle(q: &mut [C32], k: &[usize], slopes: i32) -> f32 {
    let mid = k[k.len() / 2] as f64;
    let p: Vec<C32> = q
        .iter()
        .map(|v| {
            let u = v / v.norm().max(1e-20);
            -(u * u) * (u * u)
        })
        .collect();
    let at = |s: f64| p.iter().zip(k).map(|(p, k)| p * cis(-4.0 * s * (*k as f64 - mid))).sum::<C32>();
    let s = (-slopes..=slopes).map(|i| f64::from(i) * 0.001).max_by(|a, b| at(*a).norm().total_cmp(&at(*b).norm())).unwrap_or(0.0);
    let v = at(s);
    let phase = f64::from(v.arg()) / 4.0;
    q.iter_mut().zip(k).for_each(|(q, k)| *q *= cis(-phase - s * (*k as f64 - mid)));
    v.norm() / k.len() as f32
}

impl Reader {
    /// Headers in `x`. `centre` is the frequency of 0 Hz in it, and `t` the time of its start.
    pub fn read(&mut self, x: &[C32], rate: f64, centre: f64, t: f64) -> Option<Slice> {
        if self.tones.as_ref().is_none_or(|s| s.rate != rate || s.centre != centre) {
            *self = Self { tones: Some(Tones::new(rate, centre)), ..Default::default() };
            let s = self.tones.as_ref()?;
            let wave = |hz: f64, from: usize, count: usize| -> Vec<C32> {
                let w = s.step(hz);
                (from..from + count).map(|i| cis(-TAU * (w * i as f64).fract()) / count as f32).collect()
            };
            let at = |t: f64| (t * rate).round() as usize;
            let start = s.m.iter().map(|m| {
                let hz = (m * 8) as f64 * TONE;
                let u = cis(-FRAC_PI_8 * digit(START, m - 10, 16) - TAU * (hz * SHORT / 2.0).fract());
                wave(hz, at(SHORT), at(6.0 * SHORT)).into_iter().map(|v| v * u).collect()
            });
            let tones = s.k.iter().zip(&s.turn).map(|(k, u)| {
                // The header symbol has true time from the start of the frame.
                wave(*k as f64 * TONE, at(HEADER - EARLY), at(BODY)).into_iter().map(|v| v * u).collect()
            });
            self.wave = (start.collect(), tones.collect());
        }
        let s = self.tones.as_ref()?;
        // Two start tones at each side and a code that has all its bits.
        if s.m.len() < 6 || s.k.len() < 66 {
            return None;
        }
        let long = ((HEADER + BODY + 2e-6) * rate) as usize;
        if x.len() < 4 * long {
            return None;
        }
        let fit = starts(x, s);
        let mut top: Vec<usize> =
            (1..fit.len().min(x.len() - long) - 1).filter(|i| fit[*i] > 0.45 && fit[*i] > fit[i - 1] && fit[*i] >= fit[i + 1]).collect();
        top.sort_by(|a, b| fit[*b].total_cmp(&fit[*a]));
        let space = (62e-6 * rate) as usize;
        let mut taken = vec![false; x.len() / space + 2];
        // Cells of one space: a start takes its cell and the near part of the next ones.
        let mut at: Vec<usize> = vec![];
        for i in top {
            let c = i / space;
            let near = taken[c] || at_near(&at, &taken, i, space);
            if !near {
                taken[c] = true;
                at.push(i);
            }
        }
        at.sort_unstable();
        let mut out = Slice {
            t,
            long: x.len() as f64 / rate,
            tones: s.k.iter().map(|k| *k as f64 * TONE).collect(),
            starts: at.len(),
            ..Default::default()
        };
        if at.len() < 3 {
            return Some(out);
        }
        let project = |x: &[C32], w: &[Vec<C32>]| -> Vec<C32> { w.iter().map(|w| x.iter().zip(w).map(|(x, w)| x * w).sum()).collect() };
        let (a, b) = ((SHORT * rate).round() as usize, ((HEADER - EARLY) * rate).round() as usize);
        let frames: Vec<Frame> = at
            .iter()
            .map(|i| Frame { at: *i, start: project(&x[i + a..], &self.wave.0), tones: project(&x[i + b..], &self.wave.1) })
            .collect();
        // The frames of one transmitter have the same wires.
        let mut groups: Vec<Vec<usize>> = vec![vec![]; self.paths.len()];
        for (i, f) in frames.iter().enumerate() {
            let best = (0..self.paths.len()).map(|p| (turn(&f.start, &self.paths[p].start, &s.m).2, p)).max_by(|a, b| a.0.total_cmp(&b.0));
            match best {
                Some((e, p)) if e > 0.93 => {
                    self.paths[p].used = self.count;
                    groups[p].push(i);
                }
                _ if self.paths.len() < 24 => {
                    self.paths.push(Path { start: f.start.clone(), tones: vec![], known: false, used: self.count });
                    groups.push(vec![i]);
                }
                _ => {}
            }
        }
        for (p, g) in groups.iter().enumerate() {
            if !self.paths[p].known && !self.learn(p, g, &frames) {
                continue;
            }
            for i in g {
                let f = &frames[*i];
                if let Some((b, dots)) = self.header(p, f) {
                    out.headers.push(fields(&b, t + f.at as f64 / rate, dots));
                }
            }
        }
        self.count += 1;
        let now = self.count;
        self.paths.retain(|p| p.used + if p.known { 30 } else { 1 } > now);
        out.headers.sort_by(|a, b| a.t.total_cmp(&b.t));
        self.picture(x, &at, &mut out);
        Some(out)
    }

    /// The tones of a frame after the equaliser, with the four places still open.
    fn equal(&self, p: usize, f: &Frame, slopes: i32) -> (Vec<C32>, f32) {
        let (Some(s), path) = (&self.tones, &self.paths[p]) else { return (vec![], 0.0) };
        let (phase, slope, _) = turn(&f.start, &path.start, &s.m);
        let mut q: Vec<C32> =
            f.tones.iter().zip(&path.tones).zip(&s.k).map(|((z, c), k)| z * (c * cis(phase + slope * *k as f64)).conj()).collect();
        let good = settle(&mut q, &s.k, slopes);
        (q, good)
    }

    fn bits(&self, q: &[C32]) -> Option<([u8; 128], Vec<C32>)> {
        let s = self.tones.as_ref()?;
        let size = q.iter().map(|v| v.norm()).sum::<f32>() / q.len() as f32;
        let mut l = [0f32; 256];
        for (q, p) in q.iter().zip(&s.place) {
            l[p % 256] += 3.0 * q.re / size;
            l[(p + 128) % 256] += 3.0 * q.im / size;
        }
        let (b, other) = decode(&l)?;
        // The bits of a header that is not real do not agree with the signal.
        let sign = if other { -1.0 } else { 1.0 };
        let sent: Vec<C32> = symbols(&b, &s.place).iter().map(|v| v * sign).collect();
        let same = q.iter().zip(&sent).filter(|(q, v)| (q.re > 0.0) == (v.re > 0.0) && (q.im > 0.0) == (v.im > 0.0)).count();
        (same * 10 >= q.len() * 7).then_some((b, sent))
    }

    /// Read one header with a known path, and make the path better with it.
    fn header(&mut self, p: usize, f: &Frame) -> Option<([u8; 128], Vec<C32>)> {
        let (q, good) = self.equal(p, f, 12);
        if good < 0.25 {
            return None;
        }
        let quarter = [C32::ONE, C32::I].into_iter().find_map(|u| {
            let q: Vec<C32> = q.iter().map(|v| v * u).collect();
            self.bits(&q).map(|(b, sent)| (b, sent, q))
        });
        let (b, sent, q) = quarter?;
        self.improve(p, f, &sent);
        let level: Vec<f32> = self.paths[p].tones.iter().map(|c| c.norm_sqr().max(1e-20)).collect();
        let dots: Vec<C32> = q.iter().zip(&level).map(|(q, l)| q / l).collect();
        // The level of a frame is not always the same.
        let size = decsig_dsp::median(&mut dots.iter().map(|v| v.norm()).collect::<Vec<_>>()).max(1e-20);
        Some((b, dots.iter().map(|v| v / size).collect()))
    }

    /// Put the channel of a frame with known symbols into its path.
    fn improve(&mut self, p: usize, f: &Frame, sent: &[C32]) {
        let Some(s) = &self.tones else { return };
        let path = &mut self.paths[p];
        let (phase, slope, _) = turn(&f.start, &path.start, &s.m);
        let size = |v: &[C32]| (v.iter().map(|v| v.norm_sqr()).sum::<f32>() / v.len() as f32).sqrt().max(1e-20);
        let (a, b) = (size(&f.start), size(&path.start));
        let share = if path.known { 0.1 } else { 1.0 };
        for (i, k) in s.k.iter().enumerate() {
            let c = f.tones[i] * sent[i].conj() * cis(-phase - slope * *k as f64) * (b / a);
            // The sign of a header is free, so it follows the old channel.
            path.tones[i] = if path.known { path.tones[i] * (1.0 - share) + c * share } else { c };
        }
        path.known = true;
    }

    /// Find the channel of a transmitter without a known header. The start tones show each 8th
    /// tone, and the QPSK symbols of all frames correct the tones between them.
    fn learn(&mut self, p: usize, g: &[usize], frames: &[Frame]) -> bool {
        let Some(s) = &self.tones else { return false };
        if g.len() < 3 {
            return false;
        }
        // The mean of the start tones of all frames.
        let first = self.paths[p].start.clone();
        let mut mean = vec![C32::ZERO; first.len()];
        for i in g {
            let (phase, slope, _) = turn(&frames[*i].start, &first, &s.m);
            for ((v, f), m) in mean.iter_mut().zip(&frames[*i].start).zip(&s.m) {
                *v += f * cis(-phase - slope * 8.0 * *m as f64) / g.len() as f32;
            }
        }
        // Without the mean delay, a line between two start tones is near the channel.
        let step = |w: &[C32], d: f64| w[1] * w[0].conj() * cis(-d);
        let near: Vec<bool> = s.m.windows(2).map(|m| m[1] == m[0] + 1).collect();
        let slope = f64::from(mean.windows(2).zip(&near).filter(|(_, n)| **n).map(|(w, _)| step(w, 0.0)).sum::<C32>().arg()) / 8.0;
        let flat: Vec<C32> = mean.iter().zip(&s.m).map(|(v, m)| v * cis(-slope * 8.0 * *m as f64)).collect();
        let tones =
            s.k.iter()
                .map(|k| {
                    let i = s.m.partition_point(|m| m * 8 <= *k).clamp(1, s.m.len() - 1);
                    let (a, b) = (s.m[i - 1] * 8, s.m[i] * 8);
                    let w = ((*k as f32 - a as f32) / (b - a) as f32).clamp(0.0, 1.0);
                    (flat[i - 1] * (1.0 - w) + flat[i] * w) * cis(slope * *k as f64)
                })
                .collect();
        (self.paths[p].start, self.paths[p].tones) = (mean, tones);
        let most = &g[..g.len().min(200)];
        for _ in 0..4 {
            let mut e = vec![C32::ZERO; s.k.len()];
            for i in most {
                let (q, good) = self.equal(p, &frames[*i], 40);
                for (e, q) in e.iter_mut().zip(q) {
                    let u = q / q.norm().max(1e-20);
                    *e -= (u * u) * (u * u) * good * good;
                }
            }
            self.paths[p].tones.iter_mut().zip(&e).for_each(|(c, e)| *c *= C32::from_polar(1.0, e.arg() / 4.0));
        }
        // The best frames first. One correct CRC gives the channel exactly.
        let mut order: Vec<(f32, usize)> = most.iter().map(|i| (self.equal(p, &frames[*i], 40).1, *i)).collect();
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (good, i) in order.into_iter().take(24) {
            if good < 0.3 {
                break;
            }
            let (q, _) = self.equal(p, &frames[i], 40);
            for u in [C32::ONE, C32::I] {
                let q: Vec<C32> = q.iter().map(|v| v * u).collect();
                if let Some((_, sent)) = self.bits(&q) {
                    self.improve(p, &frames[i], &sent);
                    return true;
                }
            }
        }
        false
    }

    /// The time line, and the level of each tone over the noise.
    fn picture(&self, x: &[C32], at: &[usize], out: &mut Slice) {
        let Some(s) = &self.tones else { return };
        let h = &out.headers;
        let most = h.iter().map(|a| (h.iter().filter(|b| (a.t..a.t + 0.9 * LINE).contains(&b.t)).count(), a.t)).max_by(|a, b| {
            // The newest of equal parts.
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        });
        let first = most.map_or(out.t, |m| m.1 - 0.05 * LINE).clamp(out.t, (out.t + out.long - LINE).max(out.t));
        let (from, step) = ((first - out.t) * s.rate, LINE / VALUES as f64 * s.rate);
        let level = (0..VALUES).map(|i| {
            let (a, b) = ((from + i as f64 * step) as usize, (from + (i + 1) as f64 * step).ceil() as usize);
            x.get(a..b.min(x.len())).map_or(0.0, |x| x.iter().map(|v| v.norm()).fold(0.0, f32::max))
        });
        out.level = (first, LINE / VALUES as f64, level.collect());
        // The calm parts: the lowest 10 % of parts that are as long as the symbol.
        let long = (BODY * s.rate).round() as usize;
        let mut parts: Vec<(f32, usize)> =
            x.chunks_exact(long).enumerate().map(|(i, c)| (c.iter().map(|v| v.norm_sqr()).sum::<f32>(), i * long)).collect();
        parts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let calm: Vec<usize> = parts.iter().take((parts.len() / 10).clamp(1, 60)).map(|p| p.1).collect();
        let shift = ((HEADER - EARLY) * s.rate).round() as usize;
        let mean = |at: &mut dyn Iterator<Item = usize>, w: &[C32]| {
            let v: Vec<f32> = at.map(|i| x[i..].iter().zip(w).map(|(x, w)| x * w).sum::<C32>().norm_sqr()).collect();
            v.iter().sum::<f32>() / v.len().max(1) as f32
        };
        out.over = self
            .wave
            .1
            .iter()
            .map(|w| mean(&mut at.iter().take(60).map(|i| i + shift), w) / mean(&mut calm.iter().copied(), w).max(1e-20))
            .collect();
    }
}

/// Is a start already within `space` of `i`?
fn at_near(at: &[usize], taken: &[bool], i: usize, space: usize) -> bool {
    let c = i / space;
    let side = (c > 0 && taken[c - 1]) || taken.get(c + 1).copied().unwrap_or(false);
    side && at.iter().any(|a| a.abs_diff(i) < space)
}

/// The QPSK symbols of a header on the tones.
fn symbols(b: &[u8; 128], place: &[usize]) -> Vec<C32> {
    let c = encode(b);
    let v = |i: usize| f32::from(c[i % 256]) * 2.0 - 1.0;
    place.iter().map(|p| C32::new(v(*p), v(p + 128)) * std::f32::consts::FRAC_1_SQRT_2).collect()
}

/// A frame for the tests and the simulator, `at` samples after the start of `x`. `wires` gives the
/// level and the phase at a frequency.
pub fn add_frame(x: &mut [C32], rate: f64, centre: f64, at: f64, bits: &[u8; 128], wires: &dyn Fn(f64) -> C32) {
    let s = Tones::new(rate, centre);
    let t = |i: usize| (i as f64 - at) / rate;
    let part = |from: f64, to: f64, n: usize| ((at + from * rate).ceil().max(0.0) as usize)..((at + to * rate) as usize).min(n);
    let n = x.len();
    for m in &s.m {
        let hz = (m * 8) as f64 * TONE;
        let c = wires(hz) * 3.0 * cis(FRAC_PI_8 * digit(START, m - 10, 16));
        for i in part(0.0, 9.0 * SHORT, n) {
            let sign = if t(i) < 7.5 * SHORT { 1.0 } else { -1.0 };
            x[i] += c * sign * cis(TAU * (hz * (t(i) + SHORT / 2.0) - centre * t(i)).fract());
        }
    }
    for ((k, v), _) in s.k.iter().zip(symbols(bits, &s.place)).zip(&s.turn) {
        let hz = *k as f64 * TONE;
        let c = wires(hz) * v * cis(FRAC_PI_4 * digit(PHASES, k - 74, 10));
        for i in part(HEADER - 18.32e-6, HEADER + BODY, n) {
            x[i] += c * cis(TAU * (hz * (t(i) - HEADER) - centre * t(i)).fract());
        }
    }
}

/// A header with a correct CRC from its first 104 bits.
pub fn with_crc(mut b: [u8; 128]) -> [u8; 128] {
    let c = crc(&b[..104]);
    (0..24).for_each(|i| b[104 + i] = (c >> (23 - i) & 1) as u8);
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::Rng;

    fn data(r: &mut Rng, from: u8, to: u8) -> [u8; 128] {
        let mut b: [u8; 128] = std::array::from_fn(|_| r.bit());
        let mut put = |at: usize, n: usize, v: u32| (0..n).for_each(|i| b[at + i] = (v >> i & 1) as u8);
        put(0, 4, 1);
        put(4, 4, 12);
        put(8, 8, u32::from(from));
        put(16, 8, u32::from(to));
        with_crc(b)
    }

    #[test]
    fn the_code_and_the_crc() {
        let mut r = Rng::new(1);
        for _ in 0..20 {
            let b = data(&mut r, 6, 4);
            let c = encode(&b);
            let l: [f32; 256] = std::array::from_fn(|i| (f32::from(c[i]) * 2.0 - 1.0 + r.gauss().re) * 2.0);
            assert_eq!(decode(&l).map(|d| d.0), Some(b));
        }
        let l: [f32; 256] = std::array::from_fn(|_| r.gauss().re);
        assert_eq!(decode(&l), None);
    }

    #[test]
    fn two_adapters_in_a_part_of_the_band() {
        for (rate, centre) in [(2.4e6, 23.42e6), (2.048e6, 22.9e6)] {
            let mut r = Rng::new(5);
            let mut x: Vec<C32> = (0..(0.06 * rate) as usize).map(|_| r.gauss() * 1.2).collect();
            let wires = |f: f64, d: f64| cis(TAU * f * 1.3e-7 * d) + cis(TAU * f * -4.1e-7 * d + 1.0) * 0.5;
            for i in 0..60 {
                let (a, b, d) = if i % 2 == 0 { (6, 4, 1.0) } else { (4, 6, -1.7) };
                let bits = data(&mut r, a, b);
                add_frame(&mut x, rate, centre, (0.0005 + 0.00095 * f64::from(i)) * rate + 0.37 * f64::from(i), &bits, &|f| wires(f, d));
            }
            let s = Reader::default().read(&x, rate, centre, 10.0).unwrap();
            assert!(s.headers.len() >= 54, "{rate}: {} of {}", s.headers.len(), s.starts);
            assert!(s.headers.iter().all(|h| h.network == 12 && h.from.zip(h.to).is_some_and(|p| p == (6, 4) || p == (4, 6))));
        }
    }

    #[test]
    fn noise_has_no_header() {
        let mut r = Rng::new(9);
        let x: Vec<C32> = (0..240_000).map(|_| r.gauss()).collect();
        assert!(Reader::default().read(&x, 2.4e6, 23.42e6, 0.0).unwrap().headers.is_empty());
    }
}
