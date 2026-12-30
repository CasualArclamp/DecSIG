// made by CasualArclamp
//! A reader for any two-tone FSK signal. It has no known sequence, so it cannot name a
//! mode: it measures the shift and the baud, and gives the bits.

use crate::fsk::{clock, eye, level, sample};
use crate::{Found, Item, Out, View};
use decsig_dsp::{C32, C64, FS, lowpass, mix, spec};
use std::f64::consts::TAU;

/// The instantaneous frequency, smoothed over `w` samples, Hz.
fn frequency(x: &[C32], w: usize) -> Vec<f32> {
    let mut acc = vec![C64::new(0.0, 0.0)];
    for p in x.windows(2) {
        let d = p[1] * p[0].conj();
        acc.push(acc[acc.len() - 1] + C64::new(d.re.into(), d.im.into()));
    }
    (0..x.len())
        .map(|n| {
            let d = acc[(n + w / 2 + 1).min(acc.len() - 1)] - acc[n.saturating_sub(w / 2)];
            (d.arg() / TAU * FS) as f32
        })
        .collect()
}

/// The two tones: (low, high, share of the time near a tone).
fn tones(f: &[f32]) -> Option<(f32, f32, f32)> {
    let mut s = f.to_vec();
    s.sort_unstable_by(f32::total_cmp);
    let (mut lo, mut hi) = (s[s.len() / 10], s[s.len() * 9 / 10]);
    for _ in 0..12 {
        let mid = s.partition_point(|v| *v < (lo + hi) / 2.0);
        if mid < s.len() / 12 || mid > s.len() * 11 / 12 {
            return None;
        }
        // The middle value of each group ignores the edges between the bits.
        (lo, hi) = (s[mid / 2], s[(mid + s.len()) / 2]);
    }
    let near = 0.25 * (hi - lo);
    let n = f.iter().filter(|v| (**v - lo).abs() < near || (**v - hi).abs() < near).count();
    Some((lo, hi, n as f32 / f.len() as f32))
}

/// The times where the level changes its sign, samples.
fn edges(d: &[f32]) -> Vec<f64> {
    d.windows(2)
        .enumerate()
        .filter(|(_, w)| (w[0] < 0.0) != (w[1] < 0.0))
        .map(|(i, w)| i as f64 + f64::from(w[0] / (w[0] - w[1])))
        .collect()
}

/// How well the edges agree with a clock: 1 = perfect.
fn agree(e: &[f64], baud: f64) -> f32 {
    (e.iter().map(|t| C64::from_polar(1.0, TAU * t * baud / FS)).sum::<C64>().norm() / e.len() as f64) as f32
}

/// The baud and its agreement. The true clock also agrees at its multiples, so the
/// lowest good value counts.
fn baud(e: &[f64], most: f64) -> Option<(f64, f32)> {
    let start = *e.first()?;
    let n = spec::fast_len(2 * (e.last()? - start) as usize + 4096);
    let mut v = vec![C32::ZERO; n];
    e.iter().for_each(|t| v[(t - start).round() as usize] += C32::ONE);
    spec::fft(&mut v);
    let step = FS / n as f64;
    let from = (15.0 / step) as usize;
    let to = ((most * 1.02 / step) as usize).clamp(from + 1, n / 2);
    let all: Vec<f32> = v[from..to].iter().map(|v| v.norm() / e.len() as f32).collect();
    let top = all.iter().copied().fold(0.0, f32::max);
    let first = all.iter().position(|v| *v > 0.85 * top)?;
    // The top of this peak.
    let near = (first..(first + 6).min(all.len())).max_by(|a, b| all[*a].total_cmp(&all[*b]))?;
    let b = (-10..=10).map(|i| ((from + near) as f64 + f64::from(i) * 0.1) * step).max_by(|a, b| agree(e, *a).total_cmp(&agree(e, *b)))?;
    Some((b, agree(e, b)))
}

/// The distance after which the bits repeat, for a frame or a character.
fn period(b: &[u8]) -> Option<(usize, f32)> {
    let n = b.len();
    let same = |d: usize| b.iter().zip(&b[d..]).filter(|(a, b)| a == b).count() as f32 / (n - d) as f32;
    let ones = b.iter().filter(|b| **b == 1).count() as f32 / n as f32;
    let chance = ones * ones + (1.0 - ones) * (1.0 - ones);
    let all: Vec<(usize, f32)> = (4..n / 4).map(|d| (d, (same(d) - chance) / (1.0 - chance).max(0.05))).collect();
    let top = all.iter().map(|v| v.1).fold(0.0, f32::max);
    // Random bits give a deviation of 1 / sqrt(n).
    let (d, v) = *all.iter().find(|v| v.1 > 0.7 * top && v.1 * ((n - v.0) as f32).sqrt() > 4.5)?;
    // A part of this distance can be the true one.
    let part = all.iter().find(|p| d % p.0 == 0 && p.1 > 0.5 * v)?;
    Some(*part)
}

/// Read a channel. `centre` and `width` are the measured values.
pub fn read(x: &[C32], centre: f64, width: f64) -> Option<Found> {
    Some(read_shift(x, centre, width)?.0)
}

/// The same, with the shift.
pub fn read_shift(x: &[C32], centre: f64, width: f64) -> Option<(Found, f64)> {
    if x.len() < 24_000 || !(40.0..=2400.0).contains(&width) {
        return None;
    }
    let half = width * 0.6 + 30.0;
    let y = lowpass(&mix(x, -centre, FS), half, half * 0.4);
    let mut f = frequency(&y, ((FS / width * 0.8) as usize).max(3));
    let (mut lo, mut hi, _) = tones(&f)?;
    // Longer windows after the first baud value make the tones clear.
    let mut b = 0.0;
    for _ in 0..2 {
        let mid = (lo + hi) / 2.0;
        f.iter_mut().for_each(|v| *v -= mid);
        b = baud(&edges(&f), width.min(1300.0))?.0;
        f = frequency(&y, ((FS / b * 0.5) as usize).max(3));
        (lo, hi, _) = tones(&f)?;
    }
    let near = tones(&f)?.2;
    let (shift, mid) = (f64::from(hi - lo), f64::from(hi + lo) / 2.0);
    // The two tone filters need a shift of about one baud or more.
    let d: Vec<f32> = if shift > 0.9 * b {
        level(&y, mid, shift, b)
    } else {
        f.iter().map(|v| ((v - mid as f32) / (shift as f32 / 2.0)).clamp(-1.3, 1.3)).collect()
    };
    let e = edges(&d);
    if e.len() < 40 {
        return None;
    }
    let (b, clear) = baud(&e, b * 1.3)?;
    // Noise gives about 1 for the first value. A random clock gives half of the time near a tone.
    // Many edges also show a clock that echoes make unclear.
    let clock_power = clear * clear * e.len() as f32;
    let sure = clear > 0.5 && near > 0.6 || clear > 0.33 && near > 0.5 && clock_power > 150.0;
    if clock_power < 30.0 || !sure || shift < 0.4 * b {
        return None;
    }
    let first = clock(&d, b);
    let bits: Vec<u8> = sample(&d, first, b).iter().map(|v| u8::from(*v > 0.0)).collect();
    // A steady change of the two tones is not data.
    if bits.windows(3).filter(|w| w[0] == w[1] || w[1] == w[2]).count() < bits.len() / 10 {
        return None;
    }
    let again = period(&bits).map_or(String::new(), |(n, _)| format!(", repeats each {n} bits ({:.1} ms)", n as f64 / b * 1000.0));
    let found = Found {
        map: None,
        mode: "fsk",
        proved: false,
        quality: clear,
        why: format!("the bit clock agrees with {:.0} % of the edges", clear * 100.0),
        offset_hz: centre + mid,
        baud: b,
        detail: format!("FSK, {b:.1} Bd, shift {shift:.0} Hz{again}"),
        view: View::Eye,
        points: eye(&d, first, b),
        items: bits
            .chunks(40)
            .enumerate()
            .map(|(k, c)| Item { t: (first / FS) + (40 * k + c.len() - 1) as f64 / b, out: Out::Bits(c.to_vec()) })
            .collect(),
    };
    Some((found, shift))
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::{Rng, chan, fsk};

    /// Characters of 11 bits, as on many FSK links.
    fn signal(b: f64, shift: f64, secs: f64, snr: f32) -> (Vec<u8>, Vec<C32>) {
        let mut r = Rng::new(5);
        let mut bits = vec![];
        while (bits.len() as f64) < secs * b {
            bits.push(0);
            bits.extend((0..8).map(|_| r.bit()));
            bits.extend([1, 1]);
        }
        let t: Vec<f64> = bits.iter().map(|b| if *b == 1 { shift / 2.0 } else { -shift / 2.0 }).collect();
        (bits, chan::pass(&fsk(&t, b), &chan::model("awgn").unwrap(), snr, 60.0, 7))
    }

    #[test]
    fn it_reads_common_speeds() {
        for (b, shift, width) in [
            (50.0, 200.0, 330.0),
            (100.0, 200.0, 420.0),
            (200.0, 200.0, 630.0),
            (75.0, 850.0, 1050.0),
            (600.0, 600.0, 1500.0),
            (300.0, 200.0, 600.0),
        ] {
            let (bits, y) = signal(b, shift, 10.0, 14.0);
            let f = read(&y, 60.0, width).unwrap_or_else(|| panic!("nothing at {b} Bd"));
            println!("{b} {shift}: {} | {} | {:.1}", f.detail, f.why, f.offset_hz);
            assert!((f.baud - b).abs() < b * 0.002 && (f.offset_hz - 60.0).abs() < 12.0);
            assert!(f.detail.contains("each 11 bits"));
            let got: Vec<u8> = f.items.iter().flat_map(|i| if let Out::Bits(b) = &i.out { b.clone() } else { vec![] }).collect();
            // The channel model has a delay, so find the common place first.
            let wrong = |a: &[u8], b: &[u8]| a.iter().zip(b).take(250).filter(|(a, b)| a != b).count();
            let errors = (0..200).map(|s| wrong(&got[s..], &bits).min(wrong(&got, &bits[s..]))).min().unwrap();
            assert!(errors < 4, "{errors} errors at {b} Bd");
        }
    }

    #[test]
    fn other_signals_give_nothing() {
        let mut r = Rng::new(3);
        let noise: Vec<C32> = (0..120_000).map(|_| r.gauss()).collect();
        for w in [200.0, 600.0, 2000.0] {
            assert!(read(&noise, 0.0, w).is_none(), "noise {w}");
        }
        for id in ["mil-188-110-serial", "stanag-4285", "psk31", "cw"] {
            let Some(m) = crate::mode(id) else { continue };
            let y = chan::pass(&(m.generate)(&mut r, 10.0), &chan::model("awgn").unwrap(), 15.0, 0.0, 3);
            assert!(read(&y, 0.0, m.width.min(2400.0)).is_none(), "{id}");
        }
    }
}
