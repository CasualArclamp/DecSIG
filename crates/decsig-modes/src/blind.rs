// made by CasualArclamp
//! A phase-shift signal with no known mode. The powers of the signal show the carrier and
//! the order, the envelope shows the baud. An equaliser then gives
//! the symbols. Offset QPSK (and MSK) becomes BPSK at a quarter of the baud from its carrier.

use crate::rls::{Rls, psk, slice};
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, cis, median, mix, resample, spec};
use std::f64::consts::TAU;

/// The most symbols of one look.
const MOST: usize = 24_000;

/// The strongest lines of a spectrum: (Hz, level over the median), strongest first.
fn lines(x: &[C32], rate: f64, n: usize, apart: f64) -> Vec<(f64, f32)> {
    let len = spec::fast_len(x.len());
    let mut s: Vec<C32> = x.iter().enumerate().map(|(i, v)| v * (0.5 - 0.5 * (TAU * i as f64 / x.len() as f64).cos()) as f32).collect();
    s.resize(len, C32::ZERO);
    spec::fft(&mut s);
    let mut p: Vec<f32> = s.iter().map(|v| v.norm_sqr()).collect();
    let hz = rate / len as f64;
    let gap = (apart / hz).ceil() as usize;
    let floor = median(&mut p.clone()).max(1e-20);
    let mut out = vec![];
    for _ in 0..n {
        let k = (0..len).max_by(|a, b| p[*a].total_cmp(&p[*b])).unwrap_or(0);
        let (l, m, h) = (p[(k + len - 1) % len].sqrt(), p[k].sqrt(), p[(k + 1) % len].sqrt());
        // The top of a Hann line.
        let d = f64::from((h - l) / (2.0 * m - l - h).max(1e-20) / 2.0).clamp(-0.5, 0.5);
        let f = if k > len / 2 { k as f64 - len as f64 } else { k as f64 };
        out.push(((f + d) * hz, p[k] / floor));
        (0..=2 * gap).for_each(|i| p[(k + len + i - gap) % len] = 0.0);
    }
    out
}

/// Symbols of one phase estimate.
const BLOCK: usize = 64;

#[derive(Clone, Copy, Debug)]
struct Guess {
    order: usize,
    carrier: f64,
    baud: f64,
    offset: bool,
}

struct Read {
    /// Equalised symbols, and the time of each one.
    symbols: Vec<C32>,
    from: f64,
    /// Signal over error, dB.
    mer: f32,
}

fn demod(x: &[C32], rate: f64, g: Guess) -> Option<Read> {
    let two = 2.0 * g.baud;
    // Four values for each symbol to find the clock.
    let y = resample(&mix(x, -g.carrier, rate), rate, 2.0 * two, g.baud * 0.75, g.baud * 0.35);
    let n = y.len() / 4;
    if n < 300 {
        return None;
    }
    let clock: C32 = y.iter().enumerate().map(|(i, v)| cis(-TAU * (i % 4) as f64 / 4.0) * v.norm_sqr()).sum();
    let early = (-f64::from(clock.arg()) / TAU * 4.0).rem_euclid(4.0);
    let z: Vec<C32> = (0..2 * n - 4)
        .map(|k| {
            let at = early + 2.0 * k as f64;
            let (i, f) = (at as usize, at.fract() as f32);
            let v = |d: usize| y[(i + d).saturating_sub(1).min(y.len() - 1)];
            // A curve through four values.
            let (a, b, c, d) = (v(0), v(1), v(2), v(3));
            b + (c - a + (a * 2.0 - b * 5.0 + c * 4.0 - d + (b * 3.0 - c * 3.0 + d - a) * f) * f) * (0.5 * f)
        })
        .collect();
    let m = g.order as i32;
    // The phase of the first block, from the power of the signal.
    let level = (z.iter().step_by(2).map(|v| v.norm()).sum::<f32>() / (z.len() / 2) as f32).max(1e-12);
    let z: Vec<C32> = z.iter().map(|v| v / level).collect();
    // The phase of each block. Noise before and after the signal must not teach the equaliser.
    let blocks: Vec<C32> = z
        .iter()
        .step_by(2)
        .collect::<Vec<_>>()
        .chunks(BLOCK)
        .map(|b| b.iter().map(|v| (*v / v.norm().max(1e-9)).powi(m)).sum::<C32>() / b.len() as f32)
        .collect();
    let most = blocks.iter().take(blocks.len().max(2) - 1).map(|b| b.norm()).fold(0.0, f32::max);
    let good = |b: &C32| b.norm() > 0.6 * most;
    let begin = blocks.iter().position(good)?;
    let end = blocks.iter().rposition(good)? + 1;
    let mut phase = f64::from(blocks[begin].arg()) / f64::from(m);
    let z = &z[2 * BLOCK * begin..(2 * BLOCK * end).min(z.len())];
    let mut turn = 0.0;
    // No old decisions go back in: with a wrong order they would make their own pattern.
    let mut eq = Rls::new(8, 0, 0.997);
    let count = z.len() / 2;
    if count < 100 * g.order {
        return None;
    }
    let mut symbols = Vec::with_capacity(count);
    let (mut error, mut used) = (0.0f64, 0usize);
    for k in 0..count {
        // The carrier turns the input of the equaliser back.
        let back = cis(-phase);
        let y = eq.output(z, 2 * k as i64, |_| C32::ZERO);
        // The plain symbols teach the equaliser first.
        let v = if k < 50 * g.order { z[2 * k] } else { y } * back;
        let want = psk(slice(v, g.order), g.order);
        let e = v - want;
        if k > count / 5 {
            error += f64::from(e.norm_sqr());
            used += 1;
            symbols.push(v);
        }
        let slip = f64::from((v * want.conj()).arg());
        // The equaliser works before the phase turn.
        let ahead = cis(phase);
        eq.learn(y, want * ahead);
        turn += 0.0004 * slip;
        phase += turn + 0.03 * slip;
    }
    let mer = (-10.0 * (error / used.max(1) as f64).max(1e-6).log10()) as f32;
    Some(Read { symbols, from: (BLOCK * begin + count - used) as f64 / g.baud, mer })
}

/// The period of a bit pattern, when it has one.
fn frame(bits: &[u8]) -> Option<usize> {
    let v: Vec<C32> = bits.iter().map(|b| C32::new(f32::from(*b) * 2.0 - 1.0, 0.0)).collect();
    let mean = v.iter().map(|v| v.re).sum::<f32>() / v.len() as f32;
    let v: Vec<C32> = v.iter().map(|v| v - mean).collect();
    let a = spec::acf(&v, (bits.len() / 4).min(8000));
    let part = a.get(16..)?;
    let most = part.iter().copied().fold(0.0, f32::max);
    if most < 6.0 / (bits.len() as f32).sqrt() || most < 0.05 {
        return None;
    }
    part.iter().position(|v| *v > 0.8 * most).map(|k| k + 16)
}

/// Read a phase-shift signal at any sample rate. The centre and the width are estimates.
pub fn read(x: &[C32], rate: f64, centre: f64, width: f64) -> Option<Found> {
    if width < 30.0 || width > 0.6 * rate {
        return None;
    }
    // The newest part is sufficient.
    let start = x.len().saturating_sub((MOST as f64 / width * rate) as usize);
    let new = (width * 3.2).min(rate);
    let y = resample(&mix(&x[start..], -centre, rate), rate, new, width * 0.62, width * 0.25);
    if (y.len() as f64) < 400.0 * new / width {
        return None;
    }
    // A constant level: fading must not hide the lines.
    let span = (new / width * 60.0) as usize;
    let mut sum = 0f32;
    let mut total = vec![0f32; y.len() + 1];
    for (i, v) in y.iter().enumerate() {
        sum += v.norm_sqr();
        total[i + 1] = sum;
    }
    let y: Vec<C32> = (0..y.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(span), (i + span).min(y.len()));
            y[i] / ((total[b] - total[a]) / (b - a) as f32).max(1e-20).sqrt()
        })
        .collect();
    let power: Vec<C32> = y.iter().map(|v| C32::new(v.norm_sqr() - 1.0, 0.0)).collect();
    let bauds: Vec<f64> = lines(&power, new, 24, width * 0.01)
        .into_iter()
        .filter(|l| l.1 > 25.0 && l.0 > 0.45 * width && l.0 < 1.15 * width)
        .map(|l| l.0)
        .take(2)
        .collect();
    let mut best: Option<(Guess, Read)> = None;
    let limit = |m: usize| match m {
        2 => 7.5,
        4 => 9.5,
        _ => 15.0,
    };
    for order in [2usize, 4, 8] {
        let p: Vec<C32> = y.iter().map(|v| v.powi(order as i32)).collect();
        let l = lines(&p, new, if order == 2 { 6 } else { 3 }, width * 0.02);
        let fold = new / order as f64;
        // The power turns the frequency `order` times: the nearest carrier to the centre counts.
        let near = |f: f64| (f / order as f64 + fold / 2.0).rem_euclid(fold) - fold / 2.0;
        let mut guesses = vec![];
        // Offset QPSK has two lines of about the same level. BPSK has one strong line.
        // A recording with few bits adds mirror lines, so all pairs count.
        if order == 2 {
            for (i, a) in l.iter().enumerate() {
                for b in l[..i].iter().filter(|b| a.1 > 40.0 && a.1 > 0.1 * b.1) {
                    let (a, b) = (near(b.0), near(a.0));
                    let baud = 2.0 * (a - b).abs();
                    if baud > 0.5 * width && baud < 2.2 * width && ((a + b) / 2.0).abs() < 0.12 * width {
                        guesses.push(Guess { order: 2, carrier: a, baud, offset: true });
                    }
                }
            }
        }
        if l[0].1 > 30.0 {
            guesses.extend(bauds.iter().map(|b| Guess { order, carrier: near(l[0].0), baud: *b, offset: false }));
        }
        for g in guesses.into_iter().filter(|g| g.carrier.abs() < 0.5 * width || g.offset) {
            let Some(r) = demod(&y, new, g) else { continue };
            if std::env::var("DECSIG_BLIND").is_ok() {
                eprintln!("{g:?} MER {:.1}", r.mer);
            }
            // A steady carrier gives one symbol again and again.
            let same = r.symbols.windows(2).filter(|w| slice(w[0], g.order) == slice(w[1], g.order)).count();
            if same as f32 > 0.95 * r.symbols.len() as f32 {
                continue;
            }
            // Long runs in the changes are the tones of an FSK signal.
            if g.offset {
                let s: Vec<f32> = r.symbols.iter().map(|v| v.re.signum()).collect();
                let run = s.windows(3).map(|w| w[0] * w[2]).sum::<f32>() / s.len() as f32;
                if run.abs() > 0.5 {
                    continue;
                }
            }
            // The exact rates of the trading links: the lines alone are almost a proof.
            let trading = g.offset && [12e3, 24e3, 48e3].iter().any(|b| (g.baud / b - 1.0).abs() < 1e-4);
            // Two clear lines are proof of the offset, so more noise is permitted.
            if r.mer
                > if trading {
                    3.5
                } else if g.offset {
                    5.0
                } else {
                    limit(order)
                }
                && best.as_ref().is_none_or(|b| r.mer > b.1.mer)
            {
                best = Some((g, r));
            }
        }
        if best.is_some() {
            break;
        }
    }
    let (g, r) = best?;
    let each = g.order.ilog2() as usize;
    let bits: Vec<u8> = r
        .symbols
        .iter()
        .flat_map(|v| {
            let k = slice(*v, g.order);
            let k = k ^ k >> 1;
            (0..each).rev().map(move |b| (k >> b & 1) as u8)
        })
        .collect();
    let period = frame(&bits);
    let row = period.unwrap_or(128);
    let begin = start as f64 / rate + r.from;
    let points: Vec<Point> = if g.offset {
        // Two half symbols make one QPSK point.
        let t = |k: usize| begin + k as f64 / g.baud;
        r.symbols.chunks_exact(2).enumerate().map(|(k, v)| Point { t: t(2 * k), v: C32::new(v[0].re, v[1].re) }).collect()
    } else {
        let turn = if g.order == 4 { cis(TAU / 8.0) } else { C32::ONE };
        r.symbols.iter().enumerate().map(|(k, v)| Point { t: begin + k as f64 / g.baud, v: v * turn }).collect()
    };
    let word = match (g.offset, g.order) {
        (true, _) => "OQPSK or MSK",
        (_, 2) => "BPSK",
        (_, 4) => "QPSK",
        _ => "8PSK",
    };
    let shift = if g.offset { -g.baud / 4.0 * g.carrier.signum() } else { 0.0 };
    let known = period.map_or(String::new(), |p| format!(", {p} bits repeat"));
    Some(Found {
        mode: "psk",
        proved: false,
        quality: (r.mer / 25.0).min(1.0),
        why: format!("Blind reader: symbol SNR {:.0} dB{known}", r.mer),
        offset_hz: centre + g.carrier + shift,
        baud: g.baud,
        detail: format!("{word}, {:.1} Bd", g.baud),
        view: View::Constellation,
        points,
        items: bits
            .chunks_exact(row)
            .enumerate()
            .map(|(k, b)| Item { t: begin + ((k + 1) * row / each) as f64 / g.baud, out: Out::Bits(b.to_vec()) })
            .collect(),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::{FS, Rng, chan, shape};

    #[test]
    fn it_reads_each_order() {
        for (order, baud, snr) in [(2, 700.0, 10.0), (4, 1100.0, 14.0), (8, 1650.0, 22.0)] {
            let mut r = Rng::new(order as u64);
            let s: Vec<C32> = (0..9000).map(|_| psk(r.below(order), order)).collect();
            let y = chan::pass(&shape(&s, baud, 0.3), &chan::model("awgn").unwrap(), snr, 31.0, 5);
            let f = read(&y, FS, 20.0, baud * 1.2).unwrap_or_else(|| panic!("order {order}"));
            println!("{} {:.1} {}", f.detail, f.offset_hz, f.why);
            assert!((f.baud - baud).abs() < 0.1 && f.points.len() > 5000);
            assert!(f.detail.starts_with(["", "", "BPSK", "", "QPSK", "", "", "", "8PSK"][order]));
        }
    }

    #[test]
    fn it_reads_offset_qpsk() {
        let mut r = Rng::new(3);
        let s: Vec<C32> = (0..9000).map(|k| psk(2 * r.below(2) + k % 2, 4)).collect();
        let y = chan::pass(&shape(&s, 2000.0, 0.5), &chan::model("awgn").unwrap(), 14.0, -40.0, 5);
        let f = read(&y, FS, 0.0, 1500.0).unwrap();
        println!("{} {:.1} {}", f.detail, f.offset_hz, f.why);
        assert!(f.detail.starts_with("OQPSK") && (f.baud - 2000.0).abs() < 0.2 && (f.offset_hz + 40.0).abs() < 2.0);
    }

    #[test]
    fn noise_and_fsk_are_not_psk() {
        for seed in 0..4 {
            let mut r = Rng::new(seed);
            let x: Vec<C32> = (0..96_000).map(|_| r.gauss()).collect();
            assert!(read(&x, FS, 0.0, 2000.0).is_none());
            let tones: Vec<f64> = (0..800).map(|_| if r.bit() == 1 { 425.0 } else { -425.0 }).collect();
            assert!(read(&decsig_dsp::fsk(&tones, 100.0), FS, 0.0, 1000.0).is_none());
        }
    }
}
