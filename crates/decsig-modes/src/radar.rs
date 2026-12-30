// made by CasualArclamp
//! HF radars and sounders. A radar repeats one linear sweep. The autocorrelation gives the
//! repetition, and the product of the signal with a delayed copy gives the slope: for a
//! sweep this product is one tone. The two values name the radar. A matched filter then
//! gives the delay and the Doppler shift of each path, against the strongest one.

use crate::{Found, Point, View};
use decsig_dsp::{C32, FS, Rng, cis, median, spec};
use std::f64::consts::{PI, TAU};

/// The picture in place of the bits: delay to the right, Doppler shift upward.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Map {
    pub wide: usize,
    pub high: usize,
    /// ms against the strongest path, at the two sides.
    pub delay: (f64, f64),
    /// Hz to each side of the strongest path.
    pub doppler: f64,
    /// dB under the strongest path, the highest Doppler shift first.
    pub db: Vec<f32>,
}

/// What the signal does.
#[derive(Clone, Copy, Debug)]
pub struct Sweep {
    /// Repeats each second. 0 = one sweep only.
    pub rate: f64,
    /// Hz each second.
    pub slope: f64,
    /// Height of the autocorrelation peak, and of the slope line over the level round it.
    pub peak: f32,
    pub line: f32,
}

impl Sweep {
    /// The width of a sweep that fills the full period, kHz.
    pub fn khz(&self) -> f64 {
        self.slope.abs() / self.rate / 1000.0
    }
}

pub const IDS: &[&str] =
    &["pluto-ii", "kontayner", "foghorn", "rothr", "jorn", "sunflower", "hft-fmcw", "hft-comb", "superdarn", "chirpsounder", "oth-fmcw"];

/// One length of the search, seconds.
const PART: f64 = 4.0;

/// The repetition: samples in a period, and the height of the peak.
fn period(x: &[C32]) -> Option<(f64, f32)> {
    let most = (x.len() * 2 / 3).min((1.6 * FS) as usize);
    let a = spec::acf(x, most);
    let from = (0.0035 * FS) as usize;
    let end = (0.32 * FS) as usize;
    let v = a.get(from..end.min(a.len()))?;
    let top = v.iter().copied().fold(0.0, f32::max);
    let mut s = v.to_vec();
    if top < 0.2 || top < 3.0 * median(&mut s) {
        return None;
    }
    let best = |c: f64, r: usize| {
        let c = c.round() as usize;
        let k = (c.saturating_sub(r)..=c + r).filter(|k| k + 1 < a.len()).max_by(|p, q| a[*p].total_cmp(&a[*q]))?;
        // The top of a parabola through three values.
        let (l, m, h) = (a[k - 1], a[k], a[k + 1]);
        let d = f64::from((l - h) / (2.0 * (l - 2.0 * m + h)).min(-1e-9));
        Some((k as f64 + d.clamp(-0.5, 0.5), m))
    };
    let k = from + v.iter().position(|p| *p > 0.75 * top)?;
    let (mut t, peak) = best(k as f64 + 3.0, 5)?;
    for m in [2.0, 3.0, 5.0, 8.0, 13.0, 21.0, 34.0, 55.0, 89.0] {
        match best(t * m, 3) {
            Some((k, h)) if h > 0.3 * peak && (k / m - t).abs() < 2.5 / m => t = k / m,
            _ => break,
        }
    }
    Some((t, peak))
}

/// The slope, Hz each second, and the strength of its line.
fn slope(x: &[C32]) -> Option<(f64, f32)> {
    const N: usize = 1024;
    let hz = FS / N as f64;
    let lines: Vec<(usize, Vec<f32>)> = [4usize, 8, 16, 32]
        .iter()
        .map(|&d| {
            let z: Vec<C32> = x.iter().zip(&x[d..]).map(|(a, b)| b * a.conj()).collect();
            let mut p = spec::psd(&z, N);
            let m = median(&mut p.clone()).max(1e-20);
            // A constant tone gives the line at zero.
            p.iter_mut().enumerate().for_each(|(i, v)| *v = if i.abs_diff(N / 2) < 4 { 0.0 } else { *v / m });
            (d, p)
        })
        .collect();
    let at = |j: usize, k: f64| {
        let (d, p) = &lines[j];
        let f = k * *d as f64 / FS;
        if f.abs() > FS / 2.0 - 100.0 {
            return None;
        }
        let i = (f / hz + (N / 2) as f64).round() as usize;
        (i.saturating_sub(1)..=i + 1).filter_map(|i| p.get(i).copied()).reduce(f32::max)
    };
    let mut best: Option<(f64, f32)> = None;
    for j in 1..4 {
        let (d, p) = &lines[j];
        let mut order: Vec<usize> = (0..N).collect();
        order.sort_by(|a, b| p[*b].total_cmp(&p[*a]));
        for &i in order.iter().take(8) {
            // The centre of the line.
            let (a, b) = (i.saturating_sub(2), (i + 2).min(N - 1));
            let sum: f32 = p[a..=b].iter().sum();
            let c = p[a..=b].iter().enumerate().map(|(k, v)| (a + k) as f64 * f64::from(*v)).sum::<f64>() / f64::from(sum);
            let k = (c - (N / 2) as f64) * hz * FS / *d as f64;
            // The same slope must show at the shorter delay also. A modem line does not move.
            let Some(other) = at(j - 1, k) else { continue };
            let near = (k * lines[j - 1].0 as f64 / FS).abs() / hz;
            if near < 4.0 || k.abs() < 4e4 {
                // Too near to zero at the shorter delay: ask for the longer one.
                let Some(o) = lines.get(j + 1).and_then(|_| at(j + 1, k)) else { continue };
                let v = p[i].min(o);
                if best.is_none_or(|b| v > b.1 * 1.3) && k.abs() > 4e4 {
                    best = Some((k, v));
                }
                continue;
            }
            // A longer delay gives a finer value.
            let v = p[i].min(other);
            if best.is_none_or(|b| v > b.1 * if (k / b.0 - 1.0).abs() < 0.1 { 0.25 } else { 1.3 }) {
                best = Some((k, v));
            }
        }
    }
    best.filter(|b| b.1 > 6.0)
}

/// Compress the sweeps: the output has two values for each sample.
fn compress(x: &[C32], slope: f64, len: usize) -> Vec<C32> {
    let mid = (len - 1) as f64 / 2.0;
    let n = spec::fast_len(x.len() + len);
    let mut h = vec![C32::ZERO; n];
    for i in 0..len {
        let t = (i as f64 - mid) / FS;
        let w = 0.5 + 0.5 * (PI * (i as f64 - mid) / (mid + 1.0)).cos();
        h[(i + n - len / 2) % n] = cis(PI * slope * t * t) * (w / len as f64 * 2.0) as f32;
    }
    let mut y = x.to_vec();
    y.resize(n, C32::ZERO);
    spec::fft(&mut y);
    spec::fft(&mut h);
    let mut z = vec![C32::ZERO; 2 * n];
    for i in 0..n {
        let j = if i < n / 2 { i } else { i + n };
        z[j] = y[i] * h[i].conj() * 2.0;
    }
    spec::ifft(&mut z);
    z.truncate(2 * x.len());
    z
}

/// Samples of a sweep in the channel.
fn length(x: &[C32], slope: f64, width: f64) -> usize {
    ((width / slope.abs() * FS) as usize).clamp(8, x.len() / 2)
}

fn value(z: &[C32], at: f64) -> C32 {
    let i = at.floor();
    let f = (at - i) as f32;
    match usize::try_from(i as i64).ok().and_then(|i| z.get(i..i + 2)) {
        Some(v) => v[0] * (1.0 - f) + v[1] * f,
        None => C32::ZERO,
    }
}

/// The mean power for each place in the period, in half samples.
fn profile(z: &[C32], t: f64) -> Vec<f32> {
    let n = (z.len() as f64 / (2.0 * t)) as usize;
    (0..(2.0 * t) as usize)
        .map(|i| (0..n).map(|k| value(z, i as f64 + k as f64 * 2.0 * t).norm_sqr()).sum::<f32>() / n.max(1) as f32)
        .collect()
}

fn top(v: &[f32]) -> usize {
    (0..v.len()).max_by(|a, b| v[*a].total_cmp(&v[*b])).unwrap_or(0)
}

/// Delay against Doppler for a period of `t` samples.
fn map(z: &[C32], t: f64) -> Map {
    const WIDE: usize = 256;
    const HIGH: usize = 128;
    let p = profile(z, t);
    let first = top(&p) as f64;
    let ms = t / FS * 1000.0;
    let span = (ms * 0.98).min(10.0);
    let left = -0.2 * span;
    let n = ((z.len() as f64 - first) / (2.0 * t)).floor() as usize;
    let w: Vec<f32> = (0..n).map(|k| 0.5 - 0.5 * (TAU * (k as f64 + 0.5) / n as f64).cos() as f32).collect();
    let column = |ms: f64| -> Vec<C32> {
        let at = first + ms / 1000.0 * 2.0 * FS;
        (0..n).map(|k| value(z, at + k as f64 * 2.0 * t) * w[k]).collect()
    };
    // The strongest path has no Doppler shift, by definition.
    let m = (8 * n).max(64).next_power_of_two();
    let mut s = column(0.0);
    s.resize(m, C32::ZERO);
    spec::fft(&mut s);
    let zero = top(&s.iter().map(|v| v.norm_sqr()).collect::<Vec<_>>()) as f64 / m as f64;
    let rate = FS / t;
    let doppler = (rate / 2.0).min(10.0);
    let turn: Vec<Vec<C32>> = (0..HIGH)
        .map(|y| {
            let f = zero + doppler * (1.0 - 2.0 * (y as f64 + 0.5) / HIGH as f64) / rate;
            (0..n).map(|k| cis(-TAU * f * k as f64)).collect()
        })
        .collect();
    let mut db = vec![0f32; WIDE * HIGH];
    for x in 0..WIDE {
        let c = column(left + span * x as f64 / (WIDE - 1) as f64);
        for (y, r) in turn.iter().enumerate() {
            db[y * WIDE + x] = c.iter().zip(r).map(|(a, b)| a * b).sum::<C32>().norm_sqr();
        }
    }
    let most = db.iter().copied().fold(1e-20, f32::max);
    db.iter_mut().for_each(|v| *v = 10.0 * (*v / most).max(1e-9).log10());
    Map { wide: WIDE, high: HIGH, delay: (left, left + span), doppler, db }
}

/// The name for the values, and if they prove it.
fn name(s: &Sweep) -> (&'static str, bool) {
    let rate = |v: &[f64]| v.iter().any(|r| (s.rate / r - 1.0).abs() < 8e-4);
    // Many paths make the width less exact than the rate.
    let within = |w: f64, part: f64| (s.khz() / w - 1.0).abs() < part;
    let khz = |v: &[f64]| v.iter().any(|w| within(*w, 0.05));
    let fast = (1.6e6..4.8e6).contains(&s.slope.abs());
    if s.rate == 0.0 {
        return ("chirpsounder", true);
    }
    // The last one is three beams, one after the other.
    if rate(&[50.0, 25.0]) && within(20.0, 0.1) || rate(&[25.0, 12.5]) && within(40.0, 0.1) || rate(&[25.0 / 3.0]) && khz(&[60.0]) {
        ("pluto-ii", true)
    } else if rate(&[118.52, 120.0]) && within(10.0, 0.13)
        || rate(&[237.04, 240.0]) && within(18.0, 0.2)
        || rate(&[96.0]) && within(2.5, 0.1)
    {
        ("hft-fmcw", true)
    } else if fast && rate(&[40.0, 50.0]) || s.slope < -1.9e6 && rate(&[10.0]) {
        // Short pulses: the slope is much too high for the width of 14 kHz.
        ("kontayner", true)
    } else if khz(&[10.0]) && rate(&[1000.0 / 24.0]) || within(10.0, 0.13) && rate(&[1000.0 / 21.0, 50.0, 1000.0 / 15.0, 1000.0 / 12.0]) {
        ("foghorn", true)
    } else if khz(&[8.2]) && rate(&[1000.0 / 38.4, 31.25, 1000.0 / 24.0]) {
        ("rothr", true)
    } else if khz(&[50.0]) && (s.rate / 43.0 - 1.0).abs() < 0.02 {
        ("sunflower", false)
    } else if s.slope > 0.0 && (3.5..75.0).contains(&s.rate) && khz(&[8.0, 10.0, 12.0, 15.0, 30.0]) {
        ("jorn", false)
    } else {
        ("oth-fmcw", true)
    }
}

/// The pulse tables of SuperDARN: the place of each pulse, in steps.
const TABLES: [(&[usize], &[f64]); 2] = [(&[0, 14, 22, 24, 27, 31, 42, 43], &[1.5, 2.1, 2.4]), (&[0, 9, 12, 20, 22, 26, 27], &[2.4])];

/// SuperDARN sends sets of 7 or 8 short pulses. All pulses of the table must be there, and
/// nothing between them.
fn darn(x: &[C32]) -> Option<Found> {
    let e: Vec<f32> = x.windows(5).map(|w| w.iter().map(|v| v.norm_sqr()).sum()).collect();
    let floor = e.iter().copied().fold(0.0, f32::max) * 1e-3;
    let mut best: Option<(f32, Vec<usize>, &[usize], f64)> = None;
    for (table, steps) in TABLES {
        for ms in steps {
            let step = ms / 1000.0 * FS;
            let last = *table.last().unwrap();
            let len = (last as f64 * step) as usize + 2;
            let at = |n: usize, k: usize| e[n + (k as f64 * step).round() as usize];
            let ratio: Vec<f32> = (0..e.len().checked_sub(len)?)
                .map(|n| {
                    let low = table.iter().map(|k| at(n, *k)).fold(f32::MAX, f32::min);
                    if low < 4.0 * floor {
                        return 0.0;
                    }
                    let off: f32 =
                        (0..last).filter(|k| !table.contains(k)).map(|k| at(n, k)).sum::<f32>() / (last + 1 - table.len()) as f32;
                    low / (off + floor)
                })
                .collect();
            let mut starts = vec![];
            let mut n = 0;
            while n < ratio.len() {
                if ratio[n] > 10.0 {
                    let end = (n + 40).min(ratio.len());
                    starts.push(n + top(&ratio[n..end]));
                    n += len;
                }
                n += 1;
            }
            let mut v: Vec<f32> = starts.iter().map(|n| ratio[*n]).collect();
            let m = median(&mut v);
            if starts.len() >= 4 && best.as_ref().is_none_or(|b| m > b.0) {
                best = Some((m, starts, table, *ms));
            }
        }
    }
    let (_, starts, table, ms) = best?;
    let mut gaps: Vec<f32> = starts.windows(2).map(|w| (w[1] - w[0]) as f32).collect();
    let near = median(&mut gaps);
    // The sets that follow each other with no gap give the exact period.
    let mut run = (0, 0);
    let mut from = 0;
    for i in 1..=starts.len() {
        if i == starts.len() || ((starts[i] - starts[i - 1]) as f32 - near).abs() > 6.0 {
            if i - 1 - from >= run.1 - run.0 {
                run = (from, i - 1);
            }
            from = i;
        }
    }
    let n = run.1 - run.0;
    let map = (n >= 6).then(|| {
        let t = (starts[run.1] - starts[run.0]) as f64 / n as f64;
        let part = &x[starts[run.0].saturating_sub(200)..];
        let z: Vec<C32> = (0..2 * ((n as f64 * t) as usize + 400).min(part.len()))
            .map(|i| table.iter().map(|k| value(part, i as f64 / 2.0 + *k as f64 * ms / 1000.0 * FS)).sum())
            .collect();
        map(&z, t)
    });
    let most = x.iter().map(|v| v.norm()).fold(1e-9, f32::max);
    Some(Found {
        mode: "superdarn",
        proved: true,
        quality: 0.95,
        why: format!("{} sets of {} pulses agree with the pulse table", starts.len(), table.len()),
        detail: format!("{} pulses, step {ms:.1} ms, a set each {:.1} ms", table.len(), f64::from(near) / FS * 1000.0),
        view: View::Envelope,
        points: (0..x.len()).step_by(12).map(|i| Point { t: i as f64 / FS, v: C32::new(x[i].norm() / most, 0.0) }).collect(),
        map,
        ..Default::default()
    })
}

/// The other idle signal of the trading links: a comb of equal lines.
fn comb(x: &[C32]) -> Option<Found> {
    let part = &x[x.len().saturating_sub((8.0 * FS) as usize)..];
    const N: usize = 12_000;
    let p = spec::psd(part, N);
    let hz = FS / N as f64;
    let db: Vec<f32> = p.iter().map(|v| 10.0 * v.max(1e-20).log10()).collect();
    // A line: the top of its place, 8 dB over the values round it.
    let line = |c: f64| -> Option<(f64, f32)> {
        let c = c.round() as usize;
        let v = db.get(c.checked_sub(40)?..c + 41)?;
        let k = 36 + top(&v[36..45]);
        (v[k] > median(&mut v.to_vec()) + 8.0).then_some(((c + k - 40) as f64, v[k]))
    };
    for space in [347.222, 279.02, 474.05] {
        // The comb can start at any frequency.
        let step = space / hz;
        let places = (N as f64 / step) as usize - 1;
        let tops: Vec<usize> = {
            let mut o: Vec<usize> = (0..N).collect();
            o.sort_by(|a, b| p[*b].total_cmp(&p[*a]));
            o.truncate(3);
            o
        };
        for first in tops {
            let base = first as f64 % step;
            let hits: Vec<(f64, f32)> =
                (0..places).filter_map(|k| line(base + k as f64 * step).map(|l| (l.0 - k as f64 * step, l.1))).collect();
            let mut level: Vec<f32> = hits.iter().map(|h| h.1).collect();
            if hits.len() < 12 {
                continue;
            }
            let m = median(&mut level);
            let same = hits.iter().filter(|h| (h.1 - m).abs() < 7.0 && (h.0 - base).abs() < 3.0).count();
            // Between the lines there must be nothing of the same level.
            let half = (0..places).filter(|k| line(base + (*k as f64 + 0.5) * step).is_some_and(|l| l.1 > m - 5.0)).count();
            if same >= 12 && same * 10 >= hits.len() * 7 && half <= 2 {
                return Some(Found {
                    mode: "hft-comb",
                    proved: true,
                    quality: 0.9,
                    why: format!("{same} equal lines, {space:.1} Hz between them"),
                    detail: format!("Comb of {space:.1} Hz"),
                    view: View::Sweep,
                    points: points(part, x.len() - part.len(), FS / space),
                    ..Default::default()
                });
            }
        }
    }
    None
}

/// Read a radar in a channel at 12 kHz.
pub fn read(x: &[C32]) -> Option<Found> {
    repeats(x).or_else(|| single(x))
}

fn repeats(x: &[C32]) -> Option<Found> {
    if let Some(f) = darn(x) {
        return Some(f);
    }
    if let Some(f) = comb(x) {
        return Some(f);
    }
    let len = ((PART * FS) as usize).min(x.len());
    if len < (0.8 * FS) as usize {
        return None;
    }
    // The newest good part: a radar can change its rate between two bursts.
    let hop = len / 2;
    let mut best: Option<(usize, Sweep, f64)> = None;
    for k in 0..=(x.len() - len) / hop {
        let from = x.len() - len - k * hop;
        let part = &x[from..from + len];
        let Some((line, strong)) = slope(part) else { continue };
        let Some((t, peak)) = period(part) else { continue };
        let s = Sweep { rate: FS / t, slope: line, peak, line: strong };
        if best.as_ref().is_none_or(|b| peak > 1.4 * b.1.peak) {
            best = Some((from, s, t));
        }
    }
    let (from, mut s, t) = best.filter(|b| b.1.khz() > 1.8 && b.1.khz() < 700.0)?;
    let part = &x[from..from + len];
    // The width that the channel lets through.
    let width = 7000.0f64.min(s.khz() * 1000.0);
    // A finer slope: the sharpest pulse.
    let quick = &part[..part.len().min((1.5 * FS) as usize)];
    // The same length for all slopes: a longer pulse must not win.
    let sharp = |k: f64, n: usize| {
        let p = profile(&compress(quick, k, n), t);
        p[top(&p)]
    };
    // The lines are only as fine as the repeat rate, so the first search is wide.
    let full = width * width / s.slope.abs();
    let short = full.min(150.0);
    for (product, range) in [(short, 0.25), (full, 3.0 / short)] {
        let n = length(quick, s.slope, (product * s.slope.abs()).sqrt());
        let step = 1.0 / product;
        let count = (range / step).ceil() as i32;
        let v: Vec<f32> = (-count..=count).map(|i| sharp(s.slope * (1.0 + step * f64::from(i)), n)).collect();
        let i = top(&v);
        let part = if i > 0 && i + 1 < v.len() {
            let (l, m, h) = (v[i - 1], v[i], v[i + 1]);
            f64::from((l - h) / (2.0 * (l - 2.0 * m + h)).min(-1e-20)).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        s.slope *= 1.0 + step * (i as f64 + part - f64::from(count));
    }
    let n = length(quick, s.slope, width);
    // A short pulse with no sweep fits the opposite slope equally well.
    let mirror = sharp(s.slope, n) / sharp(-s.slope, n).max(1e-20);
    let z = compress(part, s.slope, length(part, s.slope, width));
    let p = profile(&z, t);
    let gain = p[top(&p)] / median(&mut p.clone()).max(1e-20);
    if std::env::var("DECSIG_RADAR").is_ok() {
        eprintln!("{s:?} {:.2} kHz, gain {gain:.1}, mirror {mirror:.1}", s.khz());
    }
    if gain < 5.0 || s.peak < 0.2 || mirror < 1.6 {
        return None;
    }
    let (mode, sure) = name(&s);
    let (count, word) = if s.slope > 0.0 { (s.rate, "up") } else { (s.rate, "down") };
    let pulsed = mode == "kontayner";
    let detail = if pulsed {
        format!("{count:.2} pulses/s, {word}, {:.2} MHz/s", s.slope.abs() / 1e6)
    } else {
        format!("{count:.2} sweeps/s, {word}, {:.1} kHz", s.khz())
    };
    Some(Found {
        mode,
        // A data signal that repeats can look like a weak sweep with no known name.
        proved: sure && s.line > 8.0 && if mode == "oth-fmcw" { gain > 20.0 && mirror > 5.0 } else { gain > 7.0 },
        quality: (s.peak * 0.6 + 0.4).min(1.0),
        why: format!("One sweep repeats each {:.2} ms, {:.0} times over the noise", 1000.0 / s.rate, gain),
        detail,
        view: View::Sweep,
        points: points(part, from, t),
        map: Some(map(&z, t)),
        ..Default::default()
    })
}

/// The frequency at each place in the period, for the strong samples.
fn points(x: &[C32], from: usize, t: f64) -> Vec<Point> {
    let mut e: Vec<f32> = x.iter().map(|v| v.norm_sqr()).collect();
    let k = e.len() * 9 / 10;
    let limit = *e.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1 * 0.35;
    (0..x.len().saturating_sub(4))
        .step_by(2)
        .filter(|i| x[i + 1].norm_sqr() > limit && x[i + 3].norm_sqr() > limit)
        .map(|i| {
            let d: C32 = (0..4).map(|k| x[i + k + 1] * x[i + k].conj()).sum();
            let place = ((i as f64 + 2.0) / t).fract() as f32;
            Point { t: (from + i) as f64 / FS, v: C32::new(d.arg() / PI as f32 * 1.5, place) }
        })
        .collect()
}

/// A sounder that goes through the full band: one line of 100 kHz each second.
fn single(x: &[C32]) -> Option<Found> {
    let len = (0.5 * FS) as usize;
    let hop = len / 2;
    // The top over the usual level, with the usual slope and with the opposite one.
    let gain = |part: &[C32], k: f64| {
        let e: Vec<f32> = compress(part, k, 300).iter().map(|v| v.norm_sqr()).collect();
        e[top(&e)] / median(&mut e.clone()).max(1e-20)
    };
    let hits: Vec<(usize, f32)> = (0..=(x.len().checked_sub(len)?) / hop)
        .map(|k| (k * hop, &x[k * hop..k * hop + len]))
        .filter_map(|(at, part)| {
            let g = gain(part, 1e5);
            (g > 30.0 && g > 3.0 * gain(part, -1e5)).then_some((at, g))
        })
        .collect();
    let (from, most) = *hits.iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    // One line only: a second one at a different time is a radar or a modem.
    if hits.iter().any(|h| h.0.abs_diff(from) > 2 * hop && h.1 > 0.1 * most) {
        return None;
    }
    let part = &x[from..from + len];
    let sharp = |k: f64| compress(part, k, 300).iter().map(|v| v.norm_sqr()).fold(0.0, f32::max);
    let v: Vec<f32> = (-20..=20).map(|i| sharp(1e5 * (1.0 + 0.004 * f64::from(i)))).collect();
    let best = 1e5 * (1.0 + 0.004 * (top(&v) as f64 - 20.0));
    let z = compress(part, best, 300);
    let e: Vec<f32> = z.iter().map(|v| v.norm_sqr()).collect();
    let (k, gain) = (top(&e), e[top(&e)] / median(&mut e.clone()).max(1e-20));
    if std::env::var("DECSIG_RADAR").is_ok() {
        eprintln!("single {best:.0} gain {gain:.0}");
    }
    if gain < 30.0 || (best / 1e5 - 1.0).abs() > 0.015 {
        return None;
    }
    // The share of the signal in the line: a straight line has almost all of it.
    let same = {
        let c = from + k / 2;
        let y = x.get(c.checked_sub(250)?..c + 250)?;
        let all = y.iter().map(|v| v.norm_sqr()).sum::<f32>() * y.len() as f32;
        (-60..=60)
            .map(|o| {
                let t = |i: usize| (i as f64 - 250.0 + f64::from(o)) / FS;
                y.iter().enumerate().map(|(i, v)| v * cis(-PI * best * t(i) * t(i))).sum::<C32>().norm_sqr() / all.max(1e-20)
            })
            .fold(0.0, f32::max)
    };
    if std::env::var("DECSIG_RADAR").is_ok() {
        eprintln!("single: share {same:.2}");
    }
    if same < 0.4 {
        return None;
    }
    let mid = (from + k / 2) as f64 / FS;
    let a = (from + k / 2).saturating_sub(480).min(x.len().saturating_sub(960));
    let s = Sweep { rate: 0.0, slope: best, peak: 0.0, line: 0.0 };
    Some(Found {
        mode: name(&s).0,
        proved: true,
        quality: 0.9,
        why: format!("One straight line of {:.1} kHz/s", best / 1000.0),
        detail: format!("{:.0} kHz/s, in the centre at {mid:.2} s", best / 1000.0),
        view: View::Sweep,
        points: points(&x[a..(a + 960).min(x.len())], a, 960.0),
        ..Default::default()
    })
}

/// A test for one name only.
fn only(x: &[C32], id: &str) -> Option<Found> {
    read(x).filter(|f| f.mode == id)
}

macro_rules! tests {
    ($($f:ident $id:literal),*) => { $(pub fn $f(x: &[C32]) -> Option<Found> { only(x, $id) })* };
}
tests!(test_pluto "pluto-ii", test_kontayner "kontayner", test_foghorn "foghorn", test_rothr "rothr", test_jorn "jorn",
    test_sunflower "sunflower", test_hft "hft-fmcw", test_chirp "chirpsounder", test_oth "oth-fmcw", test_darn "superdarn", test_comb "hft-comb");

/// Sweeps of `on` seconds and `width` Hz, `rate` times a second. The channel lets only a
/// part of a wide sweep through.
fn sweeps(seconds: f64, rate: f64, width: f64, on: f64) -> Vec<C32> {
    let mut a = 0.0;
    (0..(seconds * FS) as usize)
        .map(|i| {
            let t = (i as f64 / FS * rate).fract() / rate;
            let f = width * (t / on - 0.5);
            if t > on || f.abs() > 4300.0 {
                return C32::ZERO;
            }
            // The same phase in each sweep.
            a = PI * width / on * (t - on / 2.0).powi(2);
            cis(a)
        })
        .collect()
}

pub fn pluto(r: &mut Rng, s: f64) -> Vec<C32> {
    let (rate, w) = [(50.0, 20e3), (25.0, 20e3), (12.5, 40e3)][r.below(3)];
    sweeps(s, rate, w, 1.0 / rate)
}
pub fn kontayner(_: &mut Rng, s: f64) -> Vec<C32> {
    sweeps(s, 40.0, 14e3, 0.0042)
}
pub fn foghorn(r: &mut Rng, s: f64) -> Vec<C32> {
    let ms = [24.0, 21.0, 20.0, 15.0, 12.0][r.below(5)];
    sweeps(s, 1000.0 / ms, 10e3, ms / 1000.0)
}
pub fn rothr(r: &mut Rng, s: f64) -> Vec<C32> {
    let ms = [38.4, 32.0, 24.0][r.below(3)];
    sweeps(s, 1000.0 / ms, 8.2e3, ms / 1000.0)
}
pub fn jorn(_: &mut Rng, s: f64) -> Vec<C32> {
    sweeps(s, 36.172, 10e3, 1.0 / 36.172)
}
pub fn sunflower(_: &mut Rng, s: f64) -> Vec<C32> {
    sweeps(s, 43.0, 50e3, 1.0 / 43.0)
}
pub fn hft(_: &mut Rng, s: f64) -> Vec<C32> {
    sweeps(s, 120.0, 10e3, 1.0 / 120.0)
}
pub fn oth(_: &mut Rng, s: f64) -> Vec<C32> {
    sweeps(s, 17.3, 25e3, 1.0 / 17.3)
}
pub fn superdarn(r: &mut Rng, s: f64) -> Vec<C32> {
    let (table, steps) = TABLES[r.below(2)];
    let step = steps[r.below(steps.len())] / 1000.0 * FS;
    let mut x = vec![C32::ZERO; (s * FS) as usize];
    for n in (0..x.len()).step_by(1236) {
        for k in table {
            let a = n + (*k as f64 * step).round() as usize;
            x.iter_mut().skip(a).take(4).for_each(|v| *v = C32::ONE);
        }
    }
    x
}
pub fn comb_make(r: &mut Rng, s: f64) -> Vec<C32> {
    let phase: Vec<f64> = (0..23).map(|_| r.unit() * TAU).collect();
    (0..(s * FS) as usize)
        .map(|i| (0..23).map(|k| cis(TAU * (k as f64 - 11.0) * 347.222 * i as f64 / FS + phase[k])).sum::<C32>() * 0.2)
        .collect()
}
pub fn chirp(_: &mut Rng, s: f64) -> Vec<C32> {
    let mut x = vec![C32::ZERO; (s * FS) as usize];
    let mid = x.len() * 3 / 4;
    for i in mid - 500..mid + 500 {
        let t = (i as f64 - mid as f64) / FS;
        x[i] = cis(PI * 1e5 * t * t);
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn one_chirp_has_a_name() {
        for seed in 1..9 {
            let x = chan::pass(&chirp(&mut Rng::new(1), 16.0), &chan::model("awgn").unwrap(), 15.0, 7.0, seed);
            assert_eq!(read(&x).map(|f| f.mode), Some("chirpsounder"), "{seed}");
        }
    }

    #[test]
    fn the_map_shows_a_second_path() {
        // A path 2 ms later with 3 Hz more, 10 dB weaker.
        let x = sweeps(5.0, 50.0, 20e3, 0.02);
        let y: Vec<C32> =
            (0..x.len()).map(|i| x[i] + if i < 24 { C32::ZERO } else { x[i - 24] * cis(TAU * 3.0 * i as f64 / FS) * 0.316 }).collect();
        let y = chan::pass(&y, &chan::model("awgn").unwrap(), 20.0, 0.0, 3);
        let m = read(&y).unwrap().map.unwrap();
        let at = |ms: f64, hz: f64| {
            let c = ((ms - m.delay.0) / (m.delay.1 - m.delay.0) * (m.wide - 1) as f64).round() as usize;
            let r = ((1.0 - hz / m.doppler) / 2.0 * m.high as f64) as usize;
            m.db[r * m.wide + c]
        };
        assert!(at(0.0, 0.0) > -1.5, "{}", at(0.0, 0.0));
        assert!((at(2.0, 3.0) + 10.0).abs() < 2.5, "{}", at(2.0, 3.0));
        assert!(at(2.0, -3.0) < -25.0 && at(4.0, 3.0) < -25.0, "{} {}", at(2.0, -3.0), at(4.0, 3.0));
    }
}
