// made by CasualArclamp
//! Panther-H, a radio that changes its frequency: the start of a contact. It is a row of
//! bursts on one frequency, 853.3 ms apart, with 2400 Bd. A burst has two parts of about
//! 102 symbols with a pause of 26 symbols. The first part and the start of the second
//! part are the same in each burst of a contact, but not in another contact. So the
//! layout and the repeat are the proof. The values are measured on recordings of the
//! Signal Identification Wiki.

use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, FS, Rng, mix, resample, shape};
use std::f64::consts::TAU;

const BAUD: f64 = 2400.0;
/// Symbols from burst to burst.
const PERIOD: usize = 2048;
const PART: usize = 102;
const PAUSE: usize = 26;
/// The symbols of the second part that repeat.
const AGAIN: usize = 30;

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    let n = (secs * BAUD) as usize;
    let mut one = |n: usize| -> Vec<C32> { (0..n).map(|_| C32::cis(std::f32::consts::FRAC_PI_4 * r.below(8) as f32)).collect() };
    let (first, second) = (one(PART), one(AGAIN));
    let mut s = vec![C32::ZERO; 300];
    while s.len() < n {
        s.extend(&first);
        s.extend(vec![C32::ZERO; PAUSE]);
        s.extend(&second);
        s.extend(one(PART - AGAIN));
        s.extend(vec![C32::ZERO; PERIOD - 2 * PART - PAUSE]);
    }
    s.truncate(n);
    shape(&s, BAUD, 0.25)
}

pub fn test(x: &[C32]) -> Option<Found> {
    // Four samples a symbol.
    const S: usize = 4;
    let y = resample(x, FS, S as f64 * BAUD, 1700.0, 400.0);
    let period = PERIOD * S;
    if y.len() < 3 * period {
        return None;
    }
    let mut sum = vec![0.0f64; y.len() + 1];
    y.iter().enumerate().for_each(|(i, v)| sum[i + 1] = sum[i] + f64::from(v.norm_sqr()));
    let power = |a: usize, n: usize| (sum[(a + n).min(y.len())] - sum[a.min(y.len())]) / n as f64;
    // The match of a part with the same part of the next burst. The distance can differ
    // by some samples because of the clocks.
    let same = |a: usize, n: usize, d: i64| -> (f32, C32) {
        let b = (a + period).wrapping_add_signed(d as isize);
        if b + n > y.len() {
            return (0.0, C32::ZERO);
        }
        let c: C32 = y[a..a + n].iter().zip(&y[b..b + n]).map(|(a, b)| b * a.conj()).sum();
        let e = (power(a, n) * power(b, n)).sqrt() * n as f64;
        (c.norm() / e.max(1e-12) as f32, c)
    };
    let (part, pause) = (PART * S, PAUSE * S);
    // The layout: two strong parts, a weak pause, and nothing after them.
    let shape = |a: usize| -> bool {
        let on = power(a + 16, part - 32).min(power(a + part + pause + 16, part - 32));
        let off = power(a + part + 24, pause - 48).max(power(a + 2 * part + pause + 60, 200 * S));
        let before = if a > 60 + 100 * S { power(a - 60 - 100 * S, 100 * S) } else { 0.0 };
        on > 2.5 * off.max(before) && on > 0.0
    };
    let mut hits: Vec<(usize, f32, f32, C32)> = vec![];
    let mut a = 0;
    while a + period + 2 * part + pause < y.len() {
        if !shape(a) {
            a += 8;
            continue;
        }
        // The best place and distance near here.
        let best = (a..a + 60)
            .step_by(4)
            .filter(|a| shape(*a))
            .flat_map(|a| (-6..=6).map(move |d| (a, d)))
            .map(|(a, d)| {
                let one = same(a + 16, part - 32, d);
                (one.0, a, d, one.1)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((v, p, d, c)) = best {
            let other = same(p + part + pause + (AGAIN + 8) * S, part - (AGAIN + 14) * S, d).0;
            let second = same(p + part + pause + 16, AGAIN * S - 32, d).0;
            if v > 0.6 && second > 0.55 && other < 0.75 * v {
                hits.push((p, v, other, c));
                a = p + period - 200;
                continue;
            }
        }
        a += 60;
    }
    let first = hits.first()?.0;
    let last = hits.last()?.0;
    // All on one time grid.
    let off = |p: usize| ((p - first) as f64 / period as f64 + 0.5).fract() - 0.5;
    if hits.iter().any(|h| off(h.0).abs() > 0.01) {
        return None;
    }
    let level = hits.iter().map(|h| h.1).sum::<f32>() / hits.len() as f32;
    if hits.len() < 2 || level < 0.7 {
        return None;
    }
    // The tuning, from the spectrum of the bursts: the middle of the power.
    let turn: C32 = hits
        .iter()
        .flat_map(|h| [h.0 + 16..h.0 + part - 16, h.0 + part + pause + 16..h.0 + 2 * part + pause - 16])
        .flat_map(|r| y[r].windows(2).map(|w| w[1] * w[0].conj()).collect::<Vec<_>>())
        .sum();
    let hz = f64::from(turn.arg()) / TAU * S as f64 * BAUD;
    let z = mix(&y, -hz, S as f64 * BAUD);
    let time = |i: usize| i as f64 / (S as f64 * BAUD);
    let (mut points, mut items) = (vec![], vec![]);
    for n in 0..=(last - first) / period + 1 {
        let a = first + n * period;
        if a + 2 * part + pause > z.len() {
            break;
        }
        let g = power(a, part).sqrt().max(1e-9) as f32;
        // The level through the burst shows its two parts.
        points.extend(
            (0..2 * part + pause).step_by(2).map(|i| Point { t: time(a + i), v: C32::new((z[a + i].norm() / g / 1.5).min(1.0), 0.0) }),
        );
        let text = format!("Burst {}, {:.1} ms after the last burst", n + 1, 1000.0 * PERIOD as f64 / BAUD);
        items.push(Item { t: time(a + 2 * part + pause), out: Out::Line(if n == 0 { "Burst 1".into() } else { text }) });
    }
    Some(Found {
        map: None,
        mode: "panther-h",
        proved: true,
        quality: level.min(1.0),
        why: format!("{} bursts with the same start, 853.3 ms apart, {:.0} % of a perfect repeat", hits.len() + 1, level * 100.0),
        offset_hz: hz,
        baud: BAUD,
        detail: "Start of a contact: PSK bursts of 96 ms on one frequency. The traffic after it changes its frequency".into(),
        view: View::Envelope,
        points,
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn only_the_repeat_with_this_layout_passes() {
        let x = generate(&mut Rng::new(1), 7.0);
        let y = chan::pass(&x, &chan::model("awgn").unwrap(), 10.0, 40.0, 5);
        let f = test(&y).unwrap();
        println!("{} | {:.1} Hz", f.why, f.offset_hz);
        assert!(f.proved && (f.offset_hz - 40.0).abs() < 60.0);
        // Bursts of the same layout with new symbols each time.
        let mut z = vec![];
        for s in 0..8 {
            z.extend(generate(&mut Rng::new(50 + s), PERIOD as f64 / BAUD));
        }
        assert!(!test(&z).is_some_and(|f| f.proved));
    }
}
