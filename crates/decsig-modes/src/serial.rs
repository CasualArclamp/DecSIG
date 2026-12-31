// made by CasualArclamp
//! Parts that the serial modem modes with known probes share: the search for the
//! probes, the clock and tuning corrections, the equaliser loop and the constellations.

use crate::rls::{Rls, psk, slice, soft};
use decsig_dsp::{C32, C64, FS, mix, resample, spec};

/// One symbol of the frame.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Slot {
    /// Known, but its sign can carry a message.
    Known(C32),
    /// Known with its sign, so the phase cannot lock upside down.
    Sure(C32),
    /// Data with a scrambler value.
    Data(u8),
    /// Not used.
    Skip,
}

/// The set of the data symbols.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Set {
    /// The scrambler turns the phase in steps of 45 degrees. The value is the number of
    /// bits. 0 = not known: a turn of 45 degrees is the only structure.
    Psk(usize),
    /// The scrambler changes the bits of the symbol number (16, 32 or 64 points).
    Qam(usize),
}

impl Set {
    pub fn bits(self) -> usize {
        match self {
            Set::Psk(b) | Set::Qam(b) => b,
        }
    }
    /// Learn from decisions that are nearer than this: 0.7 of the way to the limit.
    fn sure(self) -> f32 {
        match self {
            Set::Psk(b) => 0.7 * (std::f32::consts::PI / (1 << b.max(1)) as f32).sin(),
            Set::Qam(4) => 0.18,
            Set::Qam(5) => 0.12,
            Set::Qam(_) => 0.082,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Set::Psk(1) => "BPSK",
            Set::Psk(2) => "QPSK",
            Set::Psk(_) => "8PSK",
            Set::Qam(4) => "16QAM",
            Set::Qam(5) => "32QAM",
            Set::Qam(_) => "64QAM",
        }
    }
}

/// The points of MIL-STD-188-110C Appendix C, in the sequence of the symbol numbers.
pub fn qam(bits: usize) -> &'static [C32] {
    static SETS: std::sync::OnceLock<[Vec<C32>; 3]> = std::sync::OnceLock::new();
    let all = SETS.get_or_init(|| {
        // 16 points: two rings of 4 and 12.
        const A: f32 = 0.866025;
        const B: f32 = 0.258819;
        const Q16: [(f32, f32); 16] = [
            (A, 0.5),
            (0.5, A),
            (1.0, 0.0),
            (B, B),
            (-0.5, A),
            (0.0, 1.0),
            (-A, 0.5),
            (-B, B),
            (0.5, -A),
            (0.0, -1.0),
            (A, -0.5),
            (B, -B),
            (-A, -0.5),
            (-0.5, -A),
            (-1.0, 0.0),
            (-B, -B),
        ];
        const Q32: [(f32, f32); 8] = [
            (0.866380, 0.499386),
            (0.984849, 0.173415),
            (0.499386, 0.866380),
            (0.173415, 0.984849),
            (0.520246, 0.520246),
            (0.520246, 0.173415),
            (0.173415, 0.520246),
            (0.173415, 0.173415),
        ];
        // The other quadrants of the 64 points change signs only, but for the first point.
        const Q64: [(f32, f32); 16] = [
            (1.0, 0.0),
            (0.822878, 0.568218),
            (0.821137, 0.152996),
            (0.932897, 0.360142),
            (0.0, -1.0),
            (0.822878, -0.568218),
            (0.821137, -0.152996),
            (0.932897, -0.360142),
            (0.568218, 0.822878),
            (0.588429, 0.588429),
            (0.588429, 0.117686),
            (0.588429, 0.353057),
            (0.568218, -0.822878),
            (0.588429, -0.588429),
            (0.588429, -0.117686),
            (0.588429, -0.353057),
        ];
        const Q64B: [(f32, f32); 16] = [
            (0.152996, 0.821137),
            (0.117686, 0.588429),
            (0.117686, 0.117686),
            (0.117686, 0.353057),
            (0.152996, -0.821137),
            (0.117686, -0.588429),
            (0.117686, -0.117686),
            (0.117686, -0.353057),
            (0.360142, 0.932897),
            (0.353057, 0.588429),
            (0.353057, 0.117686),
            (0.353057, 0.353057),
            (0.360142, -0.932897),
            (0.353057, -0.588429),
            (0.353057, -0.117686),
            (0.353057, -0.353057),
        ];
        let c = |v: (f32, f32), a: f32, b: f32| C32::new(v.0 * a, v.1 * b);
        let q16 = Q16.iter().map(|v| c(*v, 1.0, 1.0)).collect();
        let q32 = [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)].iter().flat_map(|s| Q32.map(|v| c(v, s.0, s.1))).collect();
        let right: Vec<C32> = Q64.iter().chain(&Q64B).map(|v| c(*v, 1.0, 1.0)).collect();
        let mut q64 = right.clone();
        q64.extend(right.iter().map(|v| C32::new(-v.re, v.im)));
        q64[32] = C32::new(0.0, 1.0);
        q64[36] = C32::new(-1.0, 0.0);
        [q16, q32, q64]
    });
    &all[bits - 4]
}

/// The transmitted symbol for data bits, first bit first.
pub fn symbol(set: Set, scr: u8, bits: &[u8]) -> C32 {
    let v = bits.iter().fold(0usize, |a, b| a << 1 | usize::from(*b));
    match set {
        Set::Psk(b) => psk((0..1 << b).find(|p| p ^ p >> 1 == v).unwrap(), 1 << b) * psk(scr.into(), 8),
        Set::Qam(b) => qam(b)[v ^ usize::from(scr)],
    }
}

/// The nearest transmitted symbol.
fn decide(set: Set, scr: u8, v: C32) -> C32 {
    match set {
        Set::Psk(b) => {
            let (m, t) = (if b == 0 { 8 } else { 1 << b }, psk(scr.into(), 8));
            psk(slice(v * t.conj(), m), m) * t
        }
        Set::Qam(b) => *qam(b).iter().min_by(|x, y| (*x - v).norm_sqr().total_cmp(&(*y - v).norm_sqr())).unwrap(),
    }
}

/// Soft bits of an equalised symbol (positive = 1), first bit first.
pub fn soft_bits(set: Set, s: &Symbol) -> Vec<f32> {
    match set {
        Set::Psk(b) => soft(s.v, b),
        Set::Qam(b) => {
            let near = |bit: usize, want: usize| {
                qam(b)
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| (i ^ usize::from(s.scr)) >> (b - 1 - bit) & 1 == want)
                    .map(|(_, p)| (p - s.v).norm_sqr())
                    .fold(9.0, f32::min)
            };
            (0..b).map(|i| near(i, 0) - near(i, 1)).collect()
        }
    }
}

/// A symbol after the equaliser.
#[derive(Clone, Copy, Debug)]
pub struct Symbol {
    /// The place in the slots.
    pub k: usize,
    /// Without its scrambler. A known symbol is near 1, or near -1 with a sign.
    pub v: C32,
    pub data: bool,
    pub scr: u8,
}

/// Equalise the symbols that the slots describe. Symbol k is at half symbol
/// `start + 2k` of `z`, which must have unit power.
pub fn equalise(z: &[C32], start: i64, slots: &[Slot], set: Set, learn: usize) -> Vec<Symbol> {
    let mut q = Rls::new(8, 3, 0.995);
    let n = slots.len();
    let mut dec = vec![C32::ZERO; n];
    let mut out = Vec::with_capacity(n);
    let first = learn.min(n);
    let open = set.bits() == 0;
    // Learn on the first symbols, then start again.
    for (turn, k) in (0..first).map(|k| (0, k)).chain((0..n).map(|k| (1, k))) {
        let v = q.output(z, start + 2 * k as i64, |i| if k >= i { dec[k - i] } else { C32::ZERO });
        let (want, sure, clean, scr) = match slots[k] {
            Slot::Known(s) => {
                // The first pass has no phase yet, so it takes the usual sign.
                let flip = turn == 1 && (v * s.conj()).re < 0.0;
                (if flip { -s } else { s }, true, v * s.conj(), 0)
            }
            Slot::Sure(s) => (s, true, v * s.conj(), 0),
            Slot::Skip => (C32::ZERO, false, C32::ONE, 0),
            Slot::Data(scr) => {
                let clean = if matches!(set, Set::Psk(_)) { v * psk(scr.into(), 8).conj() } else { v };
                let want = decide(set, scr, v);
                // A decision near a limit can be wrong, and the filter must not learn it.
                (want, !open && turn == 1 && (v - want).norm() < set.sure(), clean, scr)
            }
        };
        dec[k] = want;
        if sure {
            q.learn(v, want);
        }
        if turn == 1 {
            out.push(Symbol { k, v: clean, data: matches!(slots[k], Slot::Data(_)), scr });
        }
    }
    out
}

/// Turn a signal that locked upside down. Most probes must be positive.
pub fn upright(mut s: Vec<Symbol>) -> Vec<Symbol> {
    if s.iter().filter(|v| !v.data).map(|v| v.v.re.clamp(-1.0, 1.0)).sum::<f32>() < 0.0 {
        s.iter_mut().for_each(|v| v.v = -v.v);
    }
    s
}

/// The PSK set of the data symbols, from the mean of their powers.
pub fn psk_set(s: &[Symbol]) -> Set {
    let d: Vec<C32> = s.iter().filter(|v| v.data).map(|v| v.v / v.v.norm().max(1e-9)).collect();
    let mean = |m: i32| (d.iter().map(|v| v.powi(m)).sum::<C32>() / d.len().max(1) as f32).norm();
    Set::Psk(if mean(2) > 0.35 {
        1
    } else if mean(4) > 0.2 {
        2
    } else {
        3
    })
}

/// SNR of the known symbols, dB. From the median, so a fade or a bad start has no effect.
pub fn snr(s: &[Symbol]) -> f32 {
    let mut p: Vec<f32> = s.iter().filter(|v| !v.data).map(|v| (v.v - C32::ONE).norm_sqr().min((v.v + C32::ONE).norm_sqr())).collect();
    p.sort_by(f32::total_cmp);
    -10.0 * (p.get(p.len() / 2).copied().unwrap_or(1.0) / std::f32::consts::LN_2).max(1e-6).log10()
}

/// The frames from the first good one to the last good one. The search for the signal
/// has steps of many frames.
pub fn good_frames(s: &[Symbol], frame: usize) -> (usize, usize) {
    let bad: Vec<f32> = s
        .chunks(frame)
        .map(|f| {
            let e = f.iter().filter(|v| !v.data).map(|v| (v.v - C32::ONE).norm_sqr().min((v.v + C32::ONE).norm_sqr()));
            e.sum::<f32>() / f.iter().filter(|v| !v.data).count().max(1) as f32
        })
        .collect();
    let ok = |w: &[f32]| w.iter().sum::<f32>() < 0.5 * w.len() as f32;
    let from = bad.windows(4).position(ok).unwrap_or(0);
    let to = bad.windows(4).rposition(ok).map_or(bad.len(), |p| p + 4);
    (from, to)
}

/// A signal with two samples a symbol, and the correlation with known sequences.
pub struct Bank {
    pub y: Vec<C32>,
    pub baud: f64,
    energy: Vec<f64>,
    n: usize,
}

impl Bank {
    pub fn new(x: &[C32], baud: f64, len: usize) -> Self {
        Self::over(resample(x, FS, 2.0 * baud, baud * 0.6, baud * 0.2), baud, len)
    }

    fn over(y: Vec<C32>, baud: f64, len: usize) -> Self {
        let mut energy = vec![0.0; y.len() + 1];
        y.iter().enumerate().for_each(|(i, v)| energy[i + 1] = energy[i] + f64::from(v.norm_sqr()));
        // Short parts stay in the fast memory of the processor.
        let n = (16 * len).next_power_of_two().max(1024);
        Self { y, baud, energy, n }
    }

    /// The strongest part of about 8 s, for a quick search. It starts at a multiple of
    /// `period`, which is the second value.
    pub fn strongest(&self, period: usize, len: usize) -> (Self, usize) {
        let part = (16.0 * self.baud) as usize;
        let power = |a: usize| self.energy[a + part] - self.energy[a];
        let at = (0..(self.y.len() + 1).saturating_sub(part)).step_by(period).max_by(|a, b| power(*a).total_cmp(&power(*b))).unwrap_or(0);
        (Self::over(self.y[at..(at + part).min(self.y.len())].to_vec(), self.baud, len), at)
    }

    /// The spectra of the sequences.
    pub fn sequences(&self, seqs: &[Vec<C32>]) -> Vec<(usize, Vec<C32>)> {
        seqs.iter()
            .map(|s| {
                let mut f = vec![C32::ZERO; self.n];
                s.iter().enumerate().for_each(|(i, v)| f[2 * i] = *v);
                spec::fft(&mut f);
                (s.len(), f)
            })
            .collect()
    }

    /// Correlation with each sequence at one tuning. The square of a value is 1 for a
    /// perfect match.
    pub fn at(&self, seqs: &[(usize, Vec<C32>)], hz: f64) -> Vec<Vec<C32>> {
        let y = mix(&self.y, -hz, 2.0 * self.baud);
        let mean = self.energy[y.len()] / y.len() as f64;
        let longest = seqs.iter().map(|s| 2 * s.0).max().unwrap_or(0);
        let hop = self.n - longest;
        let blocks: Vec<Vec<C32>> = (0..y.len())
            .step_by(hop)
            .map(|a| {
                let mut f = vec![C32::ZERO; self.n];
                let part = &y[a..(a + self.n).min(y.len())];
                f[..part.len()].copy_from_slice(part);
                spec::fft(&mut f);
                f
            })
            .collect();
        // The level of the signal, one time for each length.
        let mut levels: Vec<(usize, Vec<f32>)> = vec![];
        for (len, _) in seqs {
            if levels.iter().all(|l| l.0 != *len) {
                let least = mean * *len as f64 * 0.05;
                let v = self.energy.windows(2 * len + 1).take(y.len().saturating_sub(2 * len));
                let gain = 1.0 / self.n as f64;
                levels.push((
                    *len,
                    v.map(|w| (gain / (((w[2 * len] - w[0]) / 2.0).max(least) * *len as f64).sqrt().max(1e-10)) as f32).collect(),
                ));
            }
        }
        let mut b = vec![C32::ZERO; self.n];
        seqs.iter()
            .map(|(len, s)| {
                let level = &levels.iter().find(|l| l.0 == *len).unwrap().1;
                let mut out = Vec::with_capacity(level.len() + hop);
                for f in &blocks {
                    b.iter_mut().zip(f).zip(s).for_each(|((b, a), s)| *b = a * s.conj());
                    spec::ifft_raw(&mut b);
                    out.extend_from_slice(&b[..hop]);
                }
                out.truncate(level.len());
                out.iter_mut().zip(level).for_each(|(v, l)| *v *= l);
                out
            })
            .collect()
    }
}

/// The angle of the sum of the squares of phase steps, halved: a sign has no effect.
pub fn step_hz(steps: impl Iterator<Item = C32>, seconds: f64) -> f64 {
    let s: C64 = steps
        .map(|d| {
            let d = C64::new(d.re.into(), d.im.into());
            d * d / d.norm().max(1e-9)
        })
        .sum();
    s.arg() / 2.0 / std::f64::consts::TAU / seconds
}

/// Take a slow clock error and the tuning out of the input: two samples a symbol,
/// unit power.
pub fn corrected(x: &[C32], baud: f64, slip: f64, hz: f64) -> Vec<C32> {
    let y = resample(x, FS, 2.0 * baud / (1.0 + slip), baud * 0.6, baud * 0.2);
    let z = mix(&y, -hz, 2.0 * baud);
    let g = decsig_dsp::power(&z).sqrt().max(1e-9).recip();
    z.iter().map(|v| v * g).collect()
}

/// Where the probes of a signal are.
#[derive(Clone, Debug)]
pub struct Lock {
    pub hz: f64,
    /// The place of frame 0 in `Bank::y`, half symbols.
    pub start: f64,
    /// The clock error, against 1.
    pub slip: f64,
    /// The frames with a signal: first, and one after the last.
    pub from: i64,
    pub to: i64,
    /// Power of the probes against noise, in standard deviations of noise.
    pub sigma: f32,
    /// Mean power of the probes. 1 = perfect.
    pub level: f32,
}

/// True when only one place in the frame fits the probes. Steady tones fit many places.
/// `power(place)` is the mean power of the probes in the best part.
pub fn alone(best: usize, places: usize, chance: f32, power: impl Fn(usize) -> f32) -> bool {
    let far = |p: usize| {
        let d = p.abs_diff(best);
        d.min(places - d) > 40
    };
    let other = (0..places).filter(|p| far(*p)).map(&power).fold(0.0, f32::max);
    power(best) - chance > 2.0 * (other - chance)
}

/// Follow the frames from a sure part to both sides, with the clock error.
/// `hit(frame, half symbols of shift)` is the power of the probe of a frame.
pub fn follow(sure: (i64, i64), start: f64, frame: f64, chance: f32, hit: impl Fn(i64, i64) -> Option<f32>) -> (f64, f64, i64, i64) {
    // Look at groups of about 0.4 s, and permit a fade of about 1.2 s.
    let group = 20i64.min((2000.0 / frame).ceil() as i64).max(3);
    let look = |at: i64, shift: i64| {
        let (mut s, mut n) = (0.0, 0);
        for f in at..at + group {
            if let Some(h) = hit(f, shift) {
                (s, n) = (s + h, n + 1);
            }
        }
        (n * 2 >= group).then_some(s / n as f32)
    };
    let mid = (sure.0 + sure.1) / 2;
    let mut good = vec![];
    for way in [-1i64, 1] {
        let (mut at, mut shift, mut fade) = (mid, 0i64, 0);
        while let Some(v) = (-1..=1).filter_map(|d| look(at, shift + d).map(|v| (v, d))).max_by(|a, b| a.0.total_cmp(&b.0)) {
            // The largest of three noise values is a little higher than the mean.
            if v.0 > chance * (1.0 + 3.5 / (group as f32).sqrt()) {
                shift += v.1;
                good.push((at, shift));
                fade = 0;
            } else {
                fade += 1;
                if fade > 3 {
                    break;
                }
            }
            at += way * group;
        }
    }
    if good.is_empty() {
        return (start, 0.0, sure.0, sure.1);
    }
    let from = good.iter().map(|v| v.0).min().unwrap();
    let to = good.iter().map(|v| v.0).max().unwrap() + group;
    let n = good.len() as f64;
    let x = |v: &(i64, i64)| (v.0 as f64 + group as f64 / 2.0) * 2.0 * frame;
    let (mx, my) = (good.iter().map(&x).sum::<f64>() / n, good.iter().map(|v| v.1 as f64).sum::<f64>() / n);
    let xx: f64 = good.iter().map(|v| (x(v) - mx).powi(2)).sum();
    let xy: f64 = good.iter().map(|v| (x(v) - mx) * (v.1 as f64 - my)).sum();
    let slip = if xx > 0.0 { (xy / xx).clamp(-1.5e-3, 1.5e-3) } else { 0.0 };
    (start + my - slip * mx, slip, from, to)
}
