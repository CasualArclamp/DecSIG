// made by CasualArclamp
//! VDSL2 broadband that leaks from a telephone line. Tones each 4312.5 Hz carry 4000 symbols
//! each second. Each symbol repeats its end in a guard time, and each 257th symbol is a sync
//! symbol (ITU-T G.993.2). The values agree with a real signal on 9 to 12 MHz.
//!
//! This reader measures the tones. It does not decode the traffic of the line.

use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, Rng, cis, median, mix, resample, spec};
use std::f64::consts::TAU;

/// The distance of the tones, Hz.
pub const TONE: f64 = 4312.5;
const BAUD: f64 = 4000.0;
/// The symbols of a superframe, the sync symbol included.
const FRAME: usize = 257;
/// The rate of the reader, and the part of the band that it uses, Hz.
const RATE: f64 = 192_000.0;
const HALF: f64 = 21_000.0;
/// The least source rate.
pub const LEAST: f64 = 47_000.0;
/// Symbols of one phase estimate, each side.
const SIDE: usize = 40;

/// How a tone carries its bits.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    /// The modem does not use this tone.
    Off,
    Bpsk,
    Qpsk,
    /// More states, or too weak to see them.
    Other,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Off => "off",
            Kind::Bpsk => "BPSK",
            Kind::Qpsk => "QPSK",
            Kind::Other => "?",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Tone {
    /// The place in the source, Hz.
    pub hz: f64,
    pub kind: Kind,
}

/// The numbers and the modulation of the tones. `khz` is the frequency of the source.
pub fn table(tones: &[Tone], khz: f64) -> String {
    let number = |t: &Tone| ((khz * 1000.0 + t.hz) / TONE).round();
    let list: Vec<String> = tones.iter().map(|t| format!("{} {}", number(t), t.kind.word())).collect();
    format!("Tones: {}", list.join(", "))
}

/// `x` has the source rate. `centre` and `width` are the box, Hz.
pub fn read(x: &[C32], rate: f64, centre: f64, width: f64) -> Option<(Found, Vec<Tone>)> {
    if rate < LEAST || (x.len() as f64) < 0.9 * rate {
        return None;
    }
    let room = (rate / 2.0 - 24_000.0).max(0.0);
    let middle = centre.clamp(-room, room);
    let y = resample(&mix(x, -middle, rate), rate, RATE, HALF + 1000.0, 2000.0);
    // The product of the signal and its copy one tone period later.
    let late = RATE / TONE;
    let (l, f) = (late as usize, late.fract() as f32);
    let w: Vec<C32> = (0..y.len() - l - 1).map(|n| (y[n + l] * (1.0 - f) + y[n + l + 1] * f) * y[n].conj()).collect();
    // The guard time makes a line at the symbol rate.
    let mut s = w.clone();
    let len = spec::fast_len(2 * s.len());
    s.resize(len, C32::ZERO);
    spec::fft(&mut s);
    let bin = RATE / len as f64;
    let at = |k: usize| s[k].norm();
    let range = |a: f64, b: f64| ((BAUD + a) / bin) as usize..=((BAUD + b) / bin) as usize;
    let k = range(-1.0, 1.0).max_by(|a, b| at(*a).total_cmp(&at(*b)))?;
    let mut noise: Vec<f32> = range(-400.0, -10.0).chain(range(10.0, 400.0)).map(at).collect();
    let line = at(k) / median(&mut noise).max(1e-20);
    if line < 12.0 {
        return None;
    }
    let (a, b, c) = (at(k - 1), at(k), at(k + 1));
    let baud = (k as f64 + f64::from((c - a) / (2.0 * b - a - c).max(1e-20) / 2.0).clamp(-0.5, 0.5)) * bin;
    let period = RATE / baud;
    // The middle of the guard time, and the place of the tones.
    let (mut turn, mut sum) = (C32::ZERO, C32::ZERO);
    for (n, v) in w.iter().enumerate() {
        turn += *v * cis(TAU * n as f64 / period);
        sum += *v;
    }
    // All products of the guard time have the same angle: this gives the place of the tones.
    let turn = turn * sum.conj();
    let first = (f64::from(turn.arg()) / TAU).rem_euclid(1.0) * period;
    let clean: C32 = (0..((y.len() as f64 - first) / period) as usize - 1)
        .flat_map(|m| {
            let n = (first + m as f64 * period) as usize;
            &w[n.saturating_sub(2)..(n + 3).min(w.len())]
        })
        .sum();
    let grid = f64::from(clean.arg()) / TAU * TONE;
    let tones: Vec<f64> = (-6..=6).map(|k| grid + f64::from(k) * TONE).filter(|f| f.abs() < HALF - 1000.0).collect();
    let count = ((y.len() as f64 - first - late - 2.0) / period) as usize;
    let n = l + 1;
    let raw: Vec<Vec<C32>> = tones
        .iter()
        .map(|f| {
            let e: Vec<C32> = (0..n).map(|i| cis(-TAU * f * i as f64 / RATE)).collect();
            (0..count)
                .map(|m| {
                    let t = first + m as f64 * period;
                    let (i, d) = (t as usize, t.fract());
                    // The window starts at a full sample. The phase goes back to the exact time.
                    let v: C32 = y[i..i + n].iter().zip(&e).map(|(a, b)| a * b).sum();
                    v * cis(TAU * f * d / RATE)
                })
                .collect()
        })
        .collect();
    let power: Vec<f32> = raw.iter().map(|t| t.iter().map(|v| v.norm_sqr()).sum::<f32>() / count as f32).collect();
    // All tones turn at the same speed, from the frequency of the receiver.
    let unit = |v: &C32| *v / v.norm().max(1e-12);
    let size = spec::fast_len(4 * count);
    let mut speed = vec![0f32; size];
    for t in &raw {
        let mut q: Vec<C32> = t.iter().map(|v| unit(v).powu(4)).collect();
        q.resize(size, C32::ZERO);
        spec::fft(&mut q);
        speed.iter_mut().zip(&q).for_each(|(s, v)| *s += v.norm_sqr());
    }
    let best = (0..size).max_by(|a, b| speed[*a].total_cmp(&speed[*b]))?;
    let step = best as f64 / size as f64 / 4.0;
    let mut kinds = vec![];
    let symbols: Vec<Vec<C32>> = raw
        .iter()
        .zip(&power)
        .map(|(t, p)| {
            let z: Vec<C32> = t.iter().enumerate().map(|(m, v)| *v * cis(-TAU * (step * m as f64).fract()) / p.sqrt().max(1e-12)).collect();
            let (z, four) = steady(&z);
            let two = z.iter().map(|v| unit(v).powu(2)).sum::<C32>().norm() / count as f32;
            kinds.push(match (four, two) {
                (f, t) if f > 0.3 && t > 0.5 => Kind::Bpsk,
                (f, _) if f > 0.3 => Kind::Qpsk,
                _ => Kind::Other,
            });
            z
        })
        .collect();
    let clear: Vec<usize> = (0..tones.len()).filter(|i| matches!(kinds[*i], Kind::Bpsk | Kind::Qpsk)).collect();
    // A tone with no states and much less power than the clear ones is off.
    let mut levels: Vec<f32> = clear.iter().map(|i| power[*i]).collect();
    let level = if levels.is_empty() { 0.0 } else { median(&mut levels) };
    for (k, p) in kinds.iter_mut().zip(&power) {
        if *k == Kind::Other && *p < level * 0.35 {
            *k = Kind::Off;
        }
    }
    // The sync symbols are equal, or the opposite, on the tones of the line.
    let state = |v: C32| C32::new(v.re.signum(), v.im.signum());
    let mut same = vec![(0f32, 0usize); FRAME];
    for m in 0..count.saturating_sub(FRAME) {
        let v: C32 = clear.iter().map(|i| state(symbols[*i][m + FRAME]) * state(symbols[*i][m]).conj() / 2.0).sum();
        let s = &mut same[m % FRAME];
        *s = (s.0 + v.norm() / clear.len().max(1) as f32, s.1 + 1);
    }
    let same: Vec<f32> = same.iter().map(|s| s.0 / s.1.max(1) as f32).collect();
    let sync = (0..FRAME).max_by(|a, b| same[*a].total_cmp(&same[*b]))?;
    let mean = same.iter().sum::<f32>() / FRAME as f32;
    let spread = (same.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / FRAME as f32).sqrt().max(1e-6);
    let peak = (same[sync] - mean) / spread;
    // Without its own peak, 256 random values stay below 5 in almost all cases.
    let proved = clear.len() >= 3 && count >= 4 * FRAME && peak > 7.0;

    // The tone that is nearest to the middle of the box has the views.
    let near = |i: &usize| (tones[*i] + middle - centre).abs();
    let pick = clear.iter().copied().min_by(|a, b| near(a).total_cmp(&near(b)))?;
    if near(&pick) > width / 2.0 + TONE {
        return None;
    }
    let time = |m: usize| (first + m as f64 * period) / RATE;
    let points = symbols[pick].iter().enumerate().map(|(m, v)| Point { t: time(m), v: *v }).collect();
    // One superframe in each row, the sync symbol first.
    let items = (sync..count)
        .step_by(FRAME)
        .filter(|m| m + FRAME <= count)
        .map(|m| {
            let b = symbols[pick][m..m + FRAME].iter().flat_map(|v| [u8::from(v.re > 0.0), u8::from(v.im > 0.0)]);
            Item { t: time(m + FRAME), out: Out::Bits(b.collect()) }
        })
        .collect();
    let list: Vec<Tone> = tones.iter().zip(&kinds).map(|(f, k)| Tone { hz: f + middle, kind: *k }).collect();
    let many = |k: Kind| list.iter().filter(|t| t.kind == k).count();
    let found = Found {
        mode: "vdsl2",
        proved,
        quality: (peak / 14.0).clamp(0.0, 1.0),
        why: format!("Tones 4312.5 Hz apart, guard time {line:.0} times over the noise, sync symbol each 257 symbols ({peak:.0} sigma)"),
        offset_hz: tones[pick] + middle - centre,
        baud,
        detail: format!(
            "{} tones: {} QPSK, {} BPSK, {} off, {baud:.2} Bd",
            list.len(),
            many(Kind::Qpsk),
            many(Kind::Bpsk),
            many(Kind::Off)
        ),
        view: View::Constellation,
        points,
        items,
        ..Default::default()
    };
    Some((found, list))
}

/// Stop the slow turn of a tone. Also gives how clear its four states are.
fn steady(z: &[C32]) -> (Vec<C32>, f32) {
    let four: Vec<C32> = z.iter().map(|v| (*v / v.norm().max(1e-12)).powu(4)).collect();
    let mut sum: C32 = four.iter().take(SIDE).sum();
    let (mut last, mut clear) = (0f32, 0f32);
    let out = (0..z.len())
        .map(|m| {
            if let Some(v) = four.get(m + SIDE) {
                sum += v;
            }
            if m > SIDE {
                sum -= four[m - SIDE - 1];
            }
            let turn = (sum * cis(-f64::from(last))).arg();
            last += turn;
            clear += sum.norm() / (2 * SIDE + 1) as f32;
            // The states go to 45 degrees.
            z[m] * cis(f64::from(std::f32::consts::PI - last) / 4.0)
        })
        .collect();
    (out, clear / z.len().max(1) as f32)
}

/// Ten tones of a line, at 48 kHz. The second one is off and the fourth one is BPSK.
pub fn generate(r: &mut Rng, seconds: f64) -> Vec<C32> {
    let long = 48_000.0 / BAUD;
    let n = (seconds * 48_000.0) as usize;
    // The guard time is 5/64 of the tone period, and the receiver is 700 Hz off.
    let tones: Vec<f64> = (-5..=4).map(|k| 700.0 + f64::from(k) * TONE).collect();
    let mut bits = |k: usize| {
        let mut b = || f32::from(r.bit()) * 2.0 - 1.0;
        let v = C32::new(b(), b());
        if k == 3 { C32::new(v.re, v.re) } else { v }
    };
    let sync: Vec<C32> = (0..tones.len()).map(&mut bits).collect();
    let mut x = vec![C32::ZERO; n];
    let symbols = (n as f64 / long) as usize + 1;
    for m in 0..symbols {
        let data: Vec<C32> = (0..tones.len()).map(&mut bits).collect();
        let data = if m % FRAME == 40 { &sync } else { &data };
        let (from, to) = ((m as f64 * long).ceil() as usize, (((m + 1) as f64) * long).ceil() as usize);
        for (i, v) in x.iter_mut().enumerate().take(to.min(n)).skip(from) {
            // The phase starts again at each symbol. The 700 Hz go on.
            let t = i as f64 / 48_000.0;
            let local = t - m as f64 / BAUD;
            for (k, d) in data.iter().enumerate().filter(|(k, _)| *k != 1) {
                *v += *d * cis(TAU * ((k as f64 - 5.0) * TONE * local + 700.0 * t).fract()) * 0.2;
            }
        }
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_gets_its_name_and_its_tones() {
        let mut r = Rng::new(4);
        for (noise, need) in [(0.05, true), (0.35, true)] {
            let x: Vec<C32> = generate(&mut r, 1.6).iter().map(|v| v + r.gauss() * noise).collect();
            let (f, tones) = read(&x, 48_000.0, 0.0, 40_000.0).unwrap();
            println!("{} | {}", f.detail, f.why);
            assert_eq!(f.proved, need);
            assert!((f.baud - BAUD).abs() < 0.1, "{}", f.baud);
            assert!(tones.iter().any(|t| (t.hz - 700.0).abs() < 60.0 && t.kind == Kind::Qpsk), "{tones:?}");
            assert!(tones.iter().any(|t| (t.hz - 700.0 + 2.0 * TONE).abs() < 60.0 && t.kind == Kind::Bpsk), "{tones:?}");
            assert!(tones.iter().any(|t| (t.hz - 700.0 + 4.0 * TONE).abs() < 60.0 && t.kind == Kind::Off), "{tones:?}");
        }
    }

    /// A real recording, only on the computer of the author:
    /// `DECSIG_VDSL="a.wav b.wav" cargo test vdsl -- --nocapture`
    #[test]
    fn real_recordings() {
        for f in std::env::var("DECSIG_VDSL").unwrap_or_default().split_whitespace() {
            let b = std::fs::read(f).unwrap();
            let v = |c: &[u8]| f32::from(i16::from_le_bytes([c[0], c[1]])) / 3000.0;
            let x: Vec<C32> = b[44..].chunks_exact(4).map(|c| C32::new(v(c), v(&c[2..]))).collect();
            for part in x.chunks_exact(72_000) {
                match read(part, 48_000.0, 0.0, 40_000.0) {
                    Some((f, t)) => println!("{} {} | {} | {}", f.proved, f.detail, f.why, table(&t, 0.0)),
                    None => println!("no"),
                }
            }
        }
    }

    #[test]
    fn noise_and_other_signals_have_no_name() {
        let mut r = Rng::new(9);
        let noise: Vec<C32> = (0..72_000).map(|_| r.gauss()).collect();
        assert!(read(&noise, 48_000.0, 0.0, 40_000.0).is_none());
        // 4000 Bd QPSK has the same baud, but no guard time.
        let one: Vec<C32> = (0..6000).map(|_| C32::new(f32::from(r.bit()) - 0.5, f32::from(r.bit()) - 0.5)).collect();
        let x: Vec<C32> = (0..72_000).map(|i| one[i / 12] + r.gauss() * 0.1).collect();
        assert!(read(&x, 48_000.0, 0.0, 8000.0).is_none_or(|f| !f.0.proved));
    }
}
