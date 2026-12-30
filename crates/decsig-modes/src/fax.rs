// made by CasualArclamp
//! Weather fax: a picture by frequency modulation, 1500 Hz black to 2300 Hz white.

use crate::{Found, Item, Out, View};
use decsig_dsp::{C32, FS, Rng, cis, lowpass, spec};
use std::f64::consts::TAU;

/// Points in one line of the picture.
pub const WIDTH: usize = 900;

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    // A drawn chart: a frame, slow curves and text marks, 120 lines a minute.
    let n = (secs * FS) as usize;
    let a: Vec<f64> = (0..6).map(|_| r.unit()).collect();
    let mut p = 0f64;
    let x: Vec<C32> = (0..n)
        .map(|i| {
            let t = i as f64 / FS;
            let (line, u) = ((t / 0.5).floor(), (t / 0.5).fract());
            let curve = |k: usize| 0.2 + 0.6 * (a[k] + 0.12 * (line * 0.05 * (1.0 + a[k + 1])).sin()).fract();
            let black = !(0.04..0.96).contains(&u)
                || (0..4).any(|k| (u - curve(k)).abs() < 0.004)
                || (0.1..0.3).contains(&u) && (u * 90.0 + a[4]).fract() < 0.4 && (line * 0.12 + a[5]).fract() < 0.5;
            p = (p + TAU * if black { -400.0 } else { 400.0 } / FS) % TAU;
            cis(p)
        })
        .collect();
    lowpass(&x, 1000.0, 400.0)
}

pub fn test(x: &[C32]) -> Option<Found> {
    if x.len() < (4.0 * FS) as usize {
        return None;
    }
    // Frequency for each sample, as a mean over 3 samples.
    let y = lowpass(x, 900.0, 300.0);
    let d: Vec<f32> =
        (0..y.len()).map(|n| if n < 3 { 0.0 } else { (y[n] * y[n - 3].conj()).arg() / std::f32::consts::TAU * FS as f32 / 3.0 }).collect();
    let mut s: Vec<f32> = d.iter().step_by(7).copied().collect();
    s.sort_by(f32::total_cmp);
    let (lo, hi) = (s[s.len() / 20], s[s.len() * 19 / 20]);
    let (mid, span) = ((lo + hi) / 2.0, hi - lo);
    if !(250.0..1100.0).contains(&span) {
        return None;
    }
    let v: Vec<C32> = d.chunks_exact(5).map(|c| C32::new((c.iter().sum::<f32>() / 5.0 - mid).clamp(-500.0, 500.0), 0.0)).collect();
    let mean = v.iter().sum::<C32>() / v.len() as f32;
    let v: Vec<C32> = v.iter().map(|a| a - mean).collect();
    let rate = FS / 5.0;
    let a = spec::acf(&v, (2.2 * rate) as usize);
    let peak = |t: f64| {
        let c = (t * rate).round() as usize;
        (c - 3..=c + 3).map(|i| a.get(i).copied().unwrap_or(0.0)).fold(0.0, f32::max)
    };
    // Each line repeats most of the line before it, for 1, 2 and 3 lines.
    let mut best = (0.02f32, 120.0);
    for lpm in [240.0, 120.0, 90.0, 60.0] {
        let t = 60.0 / lpm;
        let near = peak(t).min(peak(2.0 * t)).min(if 3.0 * t < 2.1 { peak(3.0 * t) } else { 1.0 });
        let off = [0.13, 0.31, 0.43, 0.57, 0.71].iter().map(|u| peak(t * u)).fold(0.0, f32::max);
        let q = near - off * 0.7;
        // A multiple of the true line time also repeats, so the short one wins.
        if q > best.0 * 1.5 {
            best = (q, lpm);
        }
    }
    let (q, lpm) = best;
    // A radar repeats many times in one line. A picture does not.
    let t = 60.0 / lpm * rate;
    let inside = a[(0.12 * t) as usize..(0.88 * t) as usize].iter().copied().fold(0.0, f32::max);
    if inside > 0.9 * peak(60.0 / lpm) {
        return None;
    }
    // A frequency-modulated signal has a constant level. Phase modulation does not.
    let e: Vec<f32> = y.iter().step_by(7).map(|v| v.norm()).collect();
    let mut near: Vec<f32> = e
        .chunks_exact(170)
        .map(|c| {
            let m = c.iter().sum::<f32>() / 170.0;
            (c.iter().map(|v| (v - m).powi(2)).sum::<f32>() / 170.0).sqrt() / m.max(1e-9)
        })
        .collect();
    let ripple = decsig_dsp::median(&mut near);
    if q < if ripple < 0.2 { 0.09 } else { 0.12 } || ripple > 0.28 && q < 0.35 {
        return None;
    }
    let line = 60.0 / lpm * FS;
    let items = (0..(d.len() as f64 / line) as usize)
        .map(|k| {
            let row = (0..WIDTH)
                .map(|i| {
                    let (a, b) = (
                        ((k as f64 + i as f64 / WIDTH as f64) * line) as usize,
                        ((k as f64 + (i + 1) as f64 / WIDTH as f64) * line) as usize,
                    );
                    let m = d[a..b.max(a + 1)].iter().sum::<f32>() / (b - a).max(1) as f32;
                    ((m - mid) / 800.0 * 255.0 + 127.0).clamp(0.0, 255.0) as u8
                })
                .collect();
            Item { t: (k + 1) as f64 * line / FS, out: Out::Row(row) }
        })
        .collect();
    Some(Found {
        map: None,
        mode: "wefax",
        proved: q > 0.25,
        quality: (q * 1.5).min(1.0),
        why: format!("The picture lines repeat at {lpm} lines a minute"),
        offset_hz: f64::from(mid),
        baud: 0.0,
        detail: format!("FM, {span:.0} Hz, {lpm} lines a minute"),
        view: View::Picture,
        points: vec![],
        items,
    })
}
