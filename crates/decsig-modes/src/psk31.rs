// made by CasualArclamp
//! PSK31, PSK63 and PSK125: differential BPSK with varicode (G3PLX).

use crate::tables::VARICODE;
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, C64, FS, Rng, mix, spec};
use std::f64::consts::PI;

pub fn modulate(text: &str, baud: f64) -> Vec<C32> {
    let mut bits = vec![0u8; 40];
    for c in text.bytes().filter(|c| *c < 128) {
        bits.extend(VARICODE[c as usize].bytes().map(|b| b - b'0'));
        bits.extend([0, 0]);
    }
    let mut a = vec![1f64];
    for b in &bits {
        // A 0 is a phase reversal.
        a.push(a[a.len() - 1] * if *b == 0 { -1.0 } else { 1.0 });
    }
    let sps = FS / baud;
    (0..((a.len() - 1) as f64 * sps) as usize)
        .map(|n| {
            let k = (n as f64 / sps) as usize;
            let u = n as f64 / sps - k as f64;
            let w = 0.5 + 0.5 * (PI * u).cos();
            C32::new((a[k] * w + a[k + 1] * (1.0 - w)) as f32, 0.0)
        })
        .collect()
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    let mut text = String::new();
    while text.len() as f64 * 7.0 / 31.25 < secs {
        text += ["cq cq cq de dl1abc dl1abc pse k\n", "name is anna, qth near munich. ", "rig 50 watts and dipole, wx sunny. "][r.below(3)];
    }
    let mut x = modulate(&text, 31.25);
    x.truncate((secs * FS) as usize);
    x
}

/// The centre from the squared signal: BPSK gives lines at twice the centre, and
/// one baud to each side.
fn centre(x: &[C32], baud: f64) -> Option<(f64, f32)> {
    let n = spec::fast_len(x.len());
    let mut s: Vec<C32> = x.iter().map(|v| v * v).collect();
    s.resize(n, C32::ZERO);
    spec::fft(&mut s);
    let hz = FS / n as f64;
    let mag: Vec<f32> = s.iter().map(|v| v.norm()).collect();
    let flat = spec::flatten(&mag, 300);
    let at = |f: f64| {
        let c = (f / hz).round() as i64;
        (c - 1..=c + 1).map(|i| flat[i.rem_euclid(n as i64) as usize]).fold(0.0, f32::max)
    };
    let range = (1200.0 / hz) as i64;
    let (k, v) = (-range..=range)
        .map(|k| {
            let f = k as f64 * hz;
            let c = flat[k.rem_euclid(n as i64) as usize];
            (k, (at(f - baud).min(at(f + baud)) * 2.0 + c).min(c * 8.0 + 20.0))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    (v > 18.0).then_some((k as f64 * hz / 2.0, v))
}

struct Run {
    quality: f32,
    points: Vec<Point>,
    items: Vec<Item>,
    bad: usize,
    good: usize,
    /// Power half a symbol late, against the power on the symbol.
    between: f32,
}

fn receive(x: &[C32], f: f64, baud: f64) -> Run {
    let sps = FS / baud;
    let y = mix(x, -f, FS);
    // A cosine window over two symbols is the matched filter of this pulse shape.
    let half = sps as usize;
    let w: Vec<f32> = (0..=2 * half).map(|i| (0.5 - 0.5 * (PI * i as f64 / half as f64).cos()) as f32).collect();
    let hop = (sps / 16.0).round().max(1.0) as usize;
    let g = 2.0 / half as f32;
    let f: Vec<C32> = (0..y.len() / hop)
        .map(|i| {
            let c = i * hop;
            let lo = half.saturating_sub(c);
            let hi = (2 * half + 1).min(y.len() + half - c);
            w[lo..hi].iter().zip(&y[c + lo - half..c + hi - half]).map(|(a, b)| b * a).sum::<C32>() * g
        })
        .collect();
    let per = sps / hop as f64;
    let energy =
        |p: f64| -> f32 { (0..).map(|k| (p + k as f64 * per) as usize).take_while(|&i| i < f.len()).map(|i| f[i].norm_sqr()).sum() };
    let p0 = (0..16).map(|i| i as f64 * per / 16.0).max_by(|a, b| energy(*a).total_cmp(&energy(*b))).unwrap();
    let s: Vec<C32> = (0..).map(|k| (p0 + k as f64 * per) as usize).take_while(|&i| i < f.len()).map(|i| f[i]).collect();
    let (mut points, mut items) = (vec![], vec![]);
    let (mut word, mut bad, mut good) = (String::new(), 0, 0);
    let mut drift = C64::new(1.0, 0.0);
    let (mut phase, mut level, mut fit, mut weight) = (0f64, 0f32, 0f32, 0f32);
    for k in 0..s.len() {
        let t = (p0 + k as f64 * per) * hop as f64 / FS;
        level = if k == 0 { s[k].norm() } else { level * 0.95 + s[k].norm() * 0.05 };
        // Slow carrier loop for the picture.
        let v = s[k] * decsig_dsp::cis(-phase);
        let e = f64::from(v.im * v.re.signum() / level.max(1e-9)).clamp(-1.0, 1.0);
        phase += 0.15 * e + drift.arg() * 0.5;
        points.push(Point { t, v: v / level.max(1e-9) });
        if k == 0 {
            continue;
        }
        let d = s[k] * s[k - 1].conj();
        let sq = C64::new(d.re.into(), d.im.into());
        drift = drift * 0.97 + sq * sq * (0.03 / sq.norm().max(1e-12));
        let r = d * decsig_dsp::cis(-drift.arg() / 2.0);
        fit += r.re.abs();
        weight += r.norm();
        word.push(if r.re < 0.0 { '0' } else { '1' });
        if word.ends_with("00") {
            let c = word.trim_end_matches('0').trim_start_matches('0');
            if !c.is_empty() {
                if let Some(i) = VARICODE.iter().position(|v| *v == c) {
                    good += 1;
                    if i >= 32 || i == 10 {
                        items.push(Item { t, out: Out::Text((i as u8 as char).to_string()) });
                    }
                } else {
                    bad += 1;
                }
            }
            word.clear();
        }
    }
    Run { between: energy(p0 + per / 2.0) / energy(p0).max(1e-12), quality: fit / weight.max(1e-9), points, items, bad, good }
}

pub fn test(x: &[C32]) -> Option<Found> {
    let mut best: Option<Found> = None;
    let p = spec::psd(x, 2400);
    for baud in [31.25, 62.5, 125.0] {
        let Some((f, _)) = centre(x, baud) else { continue };
        // The squared spectrum cannot separate f from f ± baud / 2.
        for f in [f, f - baud / 2.0, f + baud / 2.0] {
            let r = receive(x, f, baud);
            let share = r.good as f32 / (r.good + r.bad).max(1) as f32;
            // The signal is alone: there is almost no power next to it.
            let near = |a: f64, b: f64| {
                let v: Vec<f32> =
                    p.iter().enumerate().filter(|(i, _)| (a..b).contains(&((*i as f64 - 1200.0) * 5.0 - f))).map(|v| *v.1).collect();
                v.iter().sum::<f32>() / v.len().max(1) as f32
            };
            let inside = near(-0.6 * baud, 0.6 * baud);
            let beside = near(-2.6 * baud, -1.4 * baud).max(near(1.4 * baud, 2.6 * baud));
            // Real text has many different characters.
            let mut seen = std::collections::BTreeMap::new();
            r.items.iter().for_each(|i| {
                if let Out::Text(t) = &i.out {
                    *seen.entry(t.to_lowercase()).or_insert(0) += 1;
                }
            });
            let most = seen.values().copied().max().unwrap_or(0);
            if inside < 6.0 * beside || r.between > 0.9 || seen.len() < 5 || most * 2 > r.items.len() {
                continue;
            }
            // Random bits give mostly the shortest codes. In real text they are about 65 %.
            let all: usize = seen.values().sum();
            let short: usize = [" ", "e", "t", "o", "a", "i", "n", "s", "\n"].iter().filter_map(|c| seen.get(*c)).sum();
            let ok = r.quality > 0.80 && r.good >= 6 && share > 0.88;
            // Random phases have a mean of 2/π = 0.64.
            let q = ((r.quality - 0.64) / 0.36).max(0.0);
            if ok && best.as_ref().is_none_or(|b| q > b.quality) {
                best = Some(Found {
                    map: None,
                    mode: "psk31",
                    proved: r.quality > 0.85 && r.good >= 12 && share > 0.94 && short * 100 < all * 78,
                    quality: q,
                    why: format!("{} of {} varicode characters are valid", r.good, r.good + r.bad),
                    offset_hz: f,
                    baud,
                    detail: format!("BPSK, {baud} Bd (PSK{:.0})", baud.floor()),
                    view: View::Constellation,
                    points: r.points,
                    items: r.items,
                });
            }
        }
    }
    best
}
