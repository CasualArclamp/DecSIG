// made by CasualArclamp
//! Link-11. CLEW has 15 data tones and a pilot; SLEW is one 8PSK carrier.
//!
//! CLEW: the tones, the turns and the parity rules come from the patent US 5220584 and
//! from public analyses, and agree with recordings of the Signal Identification Wiki.
//! SLEW: the start sequence comes from a public analysis (i56578-swl). The recordings
//! show that the known symbols after it are the scrambler of MIL-STD-188-110.

use crate::burst::{cut, hunt};
use crate::m110a::{START, scramble};
use crate::rls::psk;
use crate::serial::{Bank, Set, Slot, equalise, psk_set, snr, soft_bits, symbol};
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, C64, FS, Rng, shape};
use std::f64::consts::TAU;

// --- SLEW ---

const BAUD: f64 = 2400.0;
/// A field of 45 symbols, then 19 known symbols.
const FIELD: usize = 45;
const FRAME: usize = 64;

/// Six groups of 32 symbols: a chip sequence on the start sequence of MIL-STD-188-110.
fn preamble() -> Vec<C32> {
    [5usize, 7, 6, 1, 4, 0]
        .iter()
        .flat_map(|w| (0..32).map(move |i| psk((START[i] + if (w & i).count_ones() % 2 == 1 { 4 } else { 0 }).into(), 8)))
        .collect()
}

pub fn generate_slew(r: &mut Rng, secs: f64) -> Vec<C32> {
    let n = (secs * BAUD) as usize;
    let scr = scramble();
    let mut s = vec![C32::ZERO; r.below(400)];
    while s.len() < n {
        s.extend(preamble());
        let fields = 1 + r.below(16);
        for k in 0..fields * FRAME {
            let c = scr[k % scr.len()];
            s.push(if k % FRAME < FIELD { symbol(Set::Psk(2), c, &[r.bit(), r.bit()]) } else { psk(c.into(), 8) });
        }
        s.extend(vec![C32::ZERO; 60 + r.below(400)]);
    }
    s.truncate(n);
    shape(&s, BAUD, 0.25)
}

pub fn test_slew(x: &[C32]) -> Option<Found> {
    let bank = Bank::new(x, BAUD, 64);
    if bank.y.len() < 1200 {
        return None;
    }
    let known = preamble();
    let hits = hunt(&bank, &[&known]);
    let best = hits.iter().max_by(|a, b| a.level.total_cmp(&b.level))?.clone();
    let scr = scramble();
    let (mut points, mut items, mut fields, mut noise) = (vec![], vec![], 0, vec![]);
    for (i, h) in hits.iter().enumerate() {
        // The fields continue while their known symbols agree.
        let next = hits.get(i + 1).map_or(bank.y.len(), |n| n.at);
        let most = ((next - h.at) / 2).saturating_sub(known.len()) / FRAME;
        let count = known.len() + most.min(200) * FRAME;
        let Some(z) = cut(&bank, h, count) else { continue };
        let slots: Vec<Slot> = (0..count)
            .map(|k| match k.checked_sub(known.len()) {
                None => Slot::Known(known[k]),
                Some(j) if j % FRAME < FIELD => Slot::Data(scr[j % scr.len()]),
                Some(j) => Slot::Known(psk(scr[j % scr.len()].into(), 8)),
            })
            .collect();
        let out = equalise(&z, 32, &slots, Set::Psk(2), known.len());
        let good = out[known.len()..]
            .chunks_exact(FRAME)
            .take_while(|f| f[FIELD..].iter().map(|s| (s.v - C32::ONE).norm_sqr()).sum::<f32>() < 0.9 * (FRAME - FIELD) as f32)
            .count();
        fields += good;
        let out = &out[..known.len() + good * FRAME];
        noise.extend_from_slice(out);
        let time = |k: usize| (h.at + 2 * k) as f64 / (2.0 * BAUD);
        points.extend(out.iter().map(|s| Point { t: time(s.k), v: s.v }));
        for f in out[known.len()..].chunks_exact(FRAME) {
            let bits = f[..FIELD].iter().flat_map(|s| soft_bits(Set::Psk(2), s)).map(|v| u8::from(v > 0.0)).collect();
            items.push(Item { t: time(f[FRAME - 1].k), out: Out::Bits(bits) });
        }
    }
    let set = if fields > 0 { psk_set(&noise) } else { Set::Psk(2) };
    Some(Found {
        map: None,
        mode: "link-11-slew",
        proved: best.level > if fields > 0 { 0.35 } else { 0.7 },
        quality: best.level.clamp(0.0, 1.0).sqrt(),
        why: format!("{} start sequences, {:.0} % of a perfect match, {fields} fields", hits.len(), best.level * 100.0),
        offset_hz: best.hz,
        baud: BAUD,
        detail: format!("{} fields of 45 symbols, symbol SNR {:.0} dB", set.name(), snr(&noise)),
        view: View::Constellation,
        points,
        items,
    })
}

// --- CLEW ---

const TONES: [f64; 16] =
    [605.0, 935.0, 1045.0, 1155.0, 1265.0, 1375.0, 1485.0, 1595.0, 1705.0, 1815.0, 1925.0, 2035.0, 2145.0, 2255.0, 2365.0, 2915.0];
const MIDDLE: f64 = 1760.0;
/// Samples of one turn of the 110 Hz tone spacing.
const LEN: usize = 109;
/// Samples of a frame: 75 Bd and 45.45 Bd.
const STEP: [usize; 2] = [160, 264];
/// The data bits of each parity bit, 24 to 29. Bit 24 covers all bits.
const RULES: [u32; 6] = [0x3FFF_FFFF, 0x02AA_AD5B, 0x0433_366D, 0x08C3_C78E, 0x10FC_07F0, 0x20FF_F800];

/// All rules need an odd number of ones.
fn checked(word: u32) -> bool {
    RULES.iter().all(|r| (word & r).count_ones() % 2 == 1)
}

fn protect(data: u32) -> u32 {
    let mut w = data & 0xFF_FFFF;
    for (i, r) in RULES.iter().enumerate().skip(1) {
        if (w & r).count_ones().is_multiple_of(2) {
            w |= 1 << (24 + i);
        }
    }
    if w.count_ones().is_multiple_of(2) { w | 1 << 24 } else { w }
}

pub fn generate_clew(r: &mut Rng, secs: f64) -> Vec<C32> {
    let step = STEP[usize::from(r.below(3) == 0)];
    let mut x: Vec<C32> = vec![C32::ZERO; r.below(3000)];
    let n = (secs * FS) as usize;
    while x.len() < n {
        let words = 60 + r.below(120);
        let mut ph: Vec<C32> = (0..16).map(|_| psk(r.below(8), 8)).collect();
        for f in 0..words + 6 {
            let w = protect((r.next_u64() >> 20) as u32);
            // Five frames of two tones, a frame for the phase, then the words.
            for i in 1..16 {
                let turn = match f {
                    0..6 => 4,
                    _ => match (w >> (2 * i - 2) & 1, w >> (2 * i - 1) & 1) {
                        (1, 0) => 1,
                        (0, 0) => 3,
                        (0, 1) => 5,
                        _ => 7,
                    },
                };
                ph[i] *= psk(turn, 8);
            }
            let at = x.len();
            for j in 0..step {
                let t = (at + j) as f64;
                x.push(
                    (0..16)
                        .map(|i| {
                            let level = match (f, i) {
                                (0..5, 0) => 4.0,
                                (0..5, 15) | (_, 0) => 2.0,
                                (0..5, _) => 0.0,
                                _ => 1.0,
                            };
                            ph[i] * decsig_dsp::cis(TAU * ((TONES[i] - MIDDLE) * t / FS).fract()) * level
                        })
                        .sum(),
                );
            }
        }
        x.extend(vec![C32::ZERO; 600 + r.below(5000)]);
    }
    x.truncate(n);
    x
}

/// The tone filters at one tuning.
fn filters(hz: f64) -> Vec<Vec<C32>> {
    TONES[1..].iter().map(|f| (0..LEN).map(|j| decsig_dsp::cis(-TAU * (f - MIDDLE + hz) * j as f64 / FS)).collect()).collect()
}

/// The turns of the 15 data tones from frame to frame, with a length of 1.
fn turns(x: &[C32], w: &[Vec<C32>], hz: f64, from: usize, step: usize, count: usize) -> Vec<Vec<C32>> {
    w.iter()
        .zip(&TONES[1..])
        .map(|(w, f)| {
            let own = decsig_dsp::cis(-TAU * ((f - MIDDLE + hz) * step as f64 / FS).fract());
            let v: Vec<C32> =
                (0..=count).map(|k| x.get(from + k * step..from + k * step + LEN).map_or(C32::ZERO, |s| decsig_dsp::dot_c(s, w))).collect();
            v.windows(2)
                .map(|p| {
                    let d = p[1] * p[0].conj() * own;
                    d / d.norm().max(1e-12)
                })
                .collect()
        })
        .collect()
}

/// How well the turns fit 45, 135, 225 and 315 degrees with one tuning error. Noise
/// gives about 0 with a deviation of 1.
fn fit(d: &[Vec<C32>]) -> f32 {
    let n = d[0].len() as f32;
    (d.iter().map(|t| t.iter().map(|v| v.powi(4)).sum::<C32>().norm_sqr() / n).sum::<f32>() - 15.0) / 15f32.sqrt()
}

pub fn test_clew(x: &[C32]) -> Option<Found> {
    const WINDOW: usize = 30;
    // The strongest part of about 5 s gives the tuning and the speed.
    let part = ((5.0 * FS) as usize).min(x.len());
    if part < 12_000 {
        return None;
    }
    let from = (0..=x.len() - part).step_by(3000).max_by(|a, b| {
        let p = |i: usize| decsig_dsp::power(&x[i..i + part]);
        p(*a).total_cmp(&p(*b))
    })?;
    let y = &x[from..from + part];
    let look = |hz: f64| {
        // Running sums: each filter value is then one difference.
        let sums: Vec<Vec<C64>> = TONES[1..]
            .iter()
            .map(|f| {
                let mut sum = Vec::with_capacity(part + 1);
                let (mut s, mut p) = (C64::ZERO, C64::ONE);
                let step = C64::cis(TAU * (MIDDLE - f - hz) / FS);
                sum.push(s);
                sum.extend(y.iter().map(|v| {
                    s += C64::new(v.re.into(), v.im.into()) * p;
                    p *= step;
                    s
                }));
                sum
            })
            .collect();
        let mut best = (0.0f32, hz, 0usize);
        for (speed, step) in STEP.into_iter().enumerate() {
            let starts = part.saturating_sub(WINDOW * step).div_ceil(WINDOW * step / 2);
            for s in 0..6 {
                let mut total = vec![0f32; starts];
                for sum in &sums {
                    let value = |k: usize| {
                        let a = s * step / 6 + k * step;
                        sum.get(a + LEN).map_or(C32::ZERO, |b| C32::new((b.re - sum[a].re) as f32, (b.im - sum[a].im) as f32))
                    };
                    let mut last = value(0);
                    let turns: Vec<C32> = (1..=WINDOW / 2 * (starts + 1))
                        .map(|k| {
                            let v = value(k);
                            let d = v * last.conj();
                            last = v;
                            let q = d * d;
                            q * q / q.norm_sqr().max(1e-30)
                        })
                        .collect();
                    for (m, t) in total.iter_mut().enumerate() {
                        *t += turns[m * WINDOW / 2..][..WINDOW].iter().sum::<C32>().norm_sqr() / WINDOW as f32;
                    }
                }
                for t in total {
                    let v = (t - 15.0) / 15f32.sqrt();
                    if v > best.0 {
                        best = (v, hz, speed);
                    }
                }
            }
        }
        best
    };
    let steps: Vec<f64> = (-9..=9).map(|k| f64::from(k) * 25.0).collect();
    let (sigma, hz, speed) = steps.iter().map(|h| look(*h)).max_by(|a, b| a.0.total_cmp(&b.0))?;
    if sigma < 12.0 {
        return None;
    }
    let step = STEP[speed];
    let baud = FS / step as f64;
    // The common turn gives the fine tuning, but a quarter turn is not known.
    let place = |w: &[Vec<C32>], hz: f64, at: usize, places: std::ops::RangeInclusive<usize>| {
        places.map(|s| at + s * step / 16).map(|a| (fit(&turns(x, w, hz, a, step, WINDOW)), a)).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap()
    };
    let windows: Vec<usize> = (0..x.len().saturating_sub((WINDOW + 1) * step)).step_by(WINDOW * step).collect();
    let w = filters(hz);
    let good: Vec<usize> = windows.iter().map(|a| place(&w, hz, *a, 0..=15)).filter(|p| p.0 > 8.0).map(|p| p.1).collect();
    let common: C32 = good.iter().flat_map(|a| turns(x, &w, hz, *a, step, WINDOW)).flatten().map(|v| -v.powi(4)).sum();
    let fine = f64::from(common.arg()) / 4.0 / TAU * baud;
    let read = |hz: f64| -> Vec<(usize, Vec<C32>, u32)> {
        let w = filters(hz);
        let mut out: Vec<(usize, Vec<C32>, u32)> = vec![];
        for a in &good {
            // A small change of the tuning moves the best place by a small step only.
            let (from, near) = (*a - *a % step, (*a % step * 16 + step / 2) / step);
            let (_, a) = place(&w, hz, from, near.saturating_sub(2)..=(near + 2).min(15));
            let d = turns(x, &w, hz, a, step, WINDOW);
            for k in 0..WINDOW {
                let at = a + (k + 1) * step;
                if out.last().is_some_and(|l| at < l.0 + step / 2) {
                    continue;
                }
                let v: Vec<C32> = d.iter().map(|t| t[k]).collect();
                // 45 degrees = 10, 135 = 00, 225 = 01, 315 = 11: the lower bit first.
                let word = v
                    .iter()
                    .enumerate()
                    .fold(0u32, |b, (i, v)| b | u32::from(v.re > 0.0) << (2 * i) | u32::from(v.im < 0.0) << (2 * i + 1));
                out.push((at, v, word));
            }
        }
        out
    };
    let right = |v: &[(usize, Vec<C32>, u32)]| v.iter().filter(|w| checked(w.2)).count();
    // Most tones also fit when all are wrong by one place.
    let (out, hz) = [0.0, -110.0, 110.0]
        .iter()
        .flat_map(|s| (-2..=2).map(move |q| s + f64::from(q) * baud / 4.0))
        .map(|q| hz + fine + q)
        .map(|hz| (read(hz), hz))
        .max_by_key(|v| (right(&v.0), std::cmp::Reverse((v.1 - hz).abs() as i64)))?;
    let (all, ok) = (out.len(), right(&out));
    let chance = all as f32 / 64.0;
    let over = (ok as f32 - chance) / chance.sqrt().max(1.0);
    // Steady tones give the same word all the time.
    let mut kinds: Vec<u32> = out.iter().map(|w| w.2).filter(|w| checked(*w)).collect();
    kinds.sort_unstable();
    kinds.dedup();
    let new = (kinds.len() as f32 - chance) / chance.sqrt().max(1.0);
    // One narrow signal leaks into all filters. Then each tone follows its neighbour.
    let n = all.max(1) as f32;
    let follow = (0..14)
        .map(|i| {
            let mut c = [0u32; 4];
            for (_, v, _) in &out {
                let d = v[i + 1] * v[i].conj();
                c[(d.arg() / std::f32::consts::FRAC_PI_2).round().rem_euclid(4.0) as usize % 4] += 1;
            }
            c.into_iter().max().unwrap_or(0) as f32 / n
        })
        .sum::<f32>()
        / 14.0;
    if follow > 0.6 || new < 3.0 {
        return None;
    }
    let rate = if speed == 0 { 2250 } else { 1364 };
    let mut points = vec![];
    let mut items = vec![];
    for (at, v, word) in &out {
        let t = *at as f64 / FS;
        points.extend(v.iter().map(|v| Point { t, v: *v }));
        let bits = |n: usize| (0..n).map(|i| (word >> i & 1) as u8).collect();
        items.push(Item { t, out: if checked(*word) { Out::Data(bits(24)) } else { Out::Bits(bits(30)) } });
    }
    Some(Found {
        map: None,
        mode: "link-11-clew",
        proved: over > 9.0 && new > 9.0 && kinds.len() >= 8 && follow < 0.5,
        quality: (ok as f32 / all.max(1) as f32).sqrt(),
        why: format!("{ok} of {all} words obey the six parity rules, chance gives {chance:.0}"),
        offset_hz: hz,
        baud,
        detail: format!("15 tones and a pilot, DQPSK, {baud:.1} Bd, {rate} bit/s"),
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
    fn the_parity_rules() {
        assert!(checked(protect(0x12_3456)));
        assert_eq!(protect(0x12_3456) & 0xFF_FFFF, 0x12_3456);
        assert!((0..30).all(|b| !checked(protect(0xAB_CDEF) ^ 1 << b)));
    }

    #[test]
    fn both_waveforms_pass() {
        for seed in 1..4 {
            let y = chan::pass(&generate_slew(&mut Rng::new(seed), 6.0), &chan::model("awgn").unwrap(), 10.0, 40.0, 3);
            let f = test_slew(&y).expect("SLEW");
            println!("{} | {} | {:.1} Hz", f.why, f.detail, f.offset_hz);
            assert!(f.proved && f.detail.contains("QPSK") && (f.offset_hz - 40.0).abs() < 2.0);
            assert!(test_clew(&y).is_none_or(|f| !f.proved));
            let y = chan::pass(&generate_clew(&mut Rng::new(seed), 8.0), &chan::model("awgn").unwrap(), 15.0, 33.0, 3);
            let f = test_clew(&y).expect("CLEW");
            println!("{} | {} | {:.1} Hz", f.why, f.detail, f.offset_hz);
            assert!(f.proved && (f.offset_hz - 33.0).abs() < 2.0);
            assert!(test_slew(&y).is_none());
        }
    }
}
