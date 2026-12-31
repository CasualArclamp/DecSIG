// made by CasualArclamp
//! One-tone PSK modems that send a known block in each frame, with no other rule: the
//! Japanese Slot Machine (XSL) and the 3 kHz waveforms of STANAG 5069.
//! The known symbols come from measurements of recordings of the Signal
//! Identification Wiki.

use crate::rls::psk;
use crate::serial::{Bank, Set, Slot, Symbol, alone, corrected, equalise, follow, psk_set, snr, soft_bits};
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, Rng, mix, shape};

struct Kind {
    id: &'static str,
    baud: f64,
    frame: usize,
    /// The known block, in steps of 45 degrees. It is at the start of the frame here.
    known: &'static [u8],
    /// The block can also start this many symbols later in itself.
    turns: &'static [usize],
    /// Phases of the data, as bits, for the generator.
    bits: usize,
}

const XSL: Kind = Kind { id: "xsl", baud: 1500.0, frame: 140, known: b"4044040400044404444400400440", turns: &[0], bits: 2 };
const S5069: Kind =
    Kind { id: "stanag-5069", baud: 2400.0, frame: 288, known: b"00000642040402460000064204040246", turns: &[0, 4, 8, 12], bits: 3 };

impl Kind {
    fn block(&self, turn: usize) -> Vec<C32> {
        let n = self.known.len();
        (0..n).map(|i| psk((self.known[(i + turn) % n] - b'0').into(), 8)).collect()
    }
}

fn make(k: &Kind, r: &mut Rng, secs: f64) -> Vec<C32> {
    let n = (secs * k.baud) as usize;
    let mut s = vec![];
    while s.len() < n {
        s.extend(k.block(0));
        s.extend((k.known.len()..k.frame).map(|_| psk(r.below(1 << k.bits) << (3 - k.bits), 8)));
    }
    s.truncate(n);
    shape(&s, k.baud, 0.25)
}

fn find(x: &[C32], k: &Kind) -> Option<Found> {
    const PART: usize = 20;
    let len = k.known.len();
    let bank = Bank::new(x, k.baud, len);
    let period = 2 * k.frame;
    if bank.y.len() < (PART + 1) * period {
        return None;
    }
    let chance = 1.0 / len as f32;
    let seqs = bank.sequences(&k.turns.iter().map(|t| k.block(*t)).collect::<Vec<_>>());
    let one = |hz: f64| {
        let c = &bank.at(&seqs[..1], hz)[0];
        let mut best = (0.0f32, 0usize, 0usize);
        for phase in 0..period {
            let h: Vec<f32> = c[phase.min(c.len())..].iter().step_by(period).map(|v| v.norm_sqr()).collect();
            let part = PART.min(h.len());
            for i in (0..=h.len() - part).step_by(PART / 2) {
                let m = h[i..i + part].iter().sum::<f32>() / part as f32;
                if m > best.0 {
                    best = (m, phase, i);
                }
            }
        }
        (hz, best)
    };
    let steps: Vec<f64> = (-7..=7).map(|k| f64::from(k) * 18.0).collect();
    let all: Vec<_> = std::thread::scope(|s| {
        let one = &one;
        let h: Vec<_> = steps.chunks(4).map(|c| s.spawn(move || c.iter().map(|h| one(*h)).collect::<Vec<_>>())).collect();
        h.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    let (hz, (level, phase, first)) = all.into_iter().max_by(|a, b| a.1.0.total_cmp(&b.1.0))?;
    let sigma = (level / chance - 1.0) * (PART as f32).sqrt();
    if sigma < 10.0 {
        return None;
    }
    let c = bank.at(&seqs[..1], hz).remove(0);
    let mean = |phase: usize| {
        let h = (first..first + PART).filter_map(|j| c.get(phase + j * period));
        h.clone().map(|v| v.norm_sqr()).sum::<f32>() / h.count().max(1) as f32
    };
    if !alone(phase, period, chance, mean) {
        return None;
    }
    // Follow the clock. The best turn of the block counts.
    let place = |f: i64, s: i64| usize::try_from(phase as i64 + f * period as i64 + s).ok();
    let hit = |f: i64, s: i64| c.get(place(f, s)?).map(|v| v.norm_sqr());
    let (start, slip, from, to) = follow((first as i64, (first + PART) as i64), phase as f64, k.frame as f64, chance, hit);
    let shift = |f: i64| (start - phase as f64 + slip * (f * period as i64) as f64).round() as i64;

    // Tuning: from the first half of each block to its second half, then from block to block.
    let known = k.block(0);
    let y = mix(&bank.y, -hz, 2.0 * k.baud);
    let half = len / 2;
    let sum = |at: usize, i: std::ops::Range<usize>| -> C32 { i.filter_map(|i| Some(y.get(at + 2 * i)? * known[i].conj())).sum() };
    let turn: C32 = (from..to).filter_map(|f| place(f, shift(f))).map(|p| sum(p, half..len) * sum(p, 0..half).conj()).sum();
    let hz = hz + f64::from(turn.arg()) / std::f64::consts::TAU * k.baud / half as f64;
    let blocks = bank.at(&seqs, hz);
    // The turn of the block in each frame, and its value.
    let best = |b: &[Vec<C32>], f: i64| -> Option<(usize, C32)> {
        let p = place(f, shift(f))?;
        (0..b.len()).filter_map(|t| Some((t, *b[t].get(p)?))).max_by(|a, b| a.1.norm_sqr().total_cmp(&b.1.norm_sqr()))
    };
    let hz = hz
        + f64::from((from..to - 1).filter_map(|f| Some(best(&blocks, f + 1)?.1 * best(&blocks, f)?.1.conj())).sum::<C32>().arg())
            / std::f64::consts::TAU
            / (k.frame as f64 / k.baud);
    let blocks = bank.at(&seqs, hz);
    let count = to - from;
    let level = (from..to).filter_map(|f| best(&blocks, f)).map(|v| v.1.norm_sqr()).sum::<f32>() / count.max(1) as f32;

    // A faster waveform of the same family fits a little: its level is low.
    let least = if k.id == "stanag-5069" { 0.35 } else { 0.15 };
    if sigma < 16.0 || level < least {
        return None;
    }
    let z = corrected(x, k.baud, slip, hz);
    let zero = (start / (1.0 + slip)).round() as i64;
    let begin = |f: i64| zero + f * period as i64;
    let from = (from..to).find(|f| begin(*f) >= 0)?;
    let to = (from..to).rev().find(|f| begin(*f) + period as i64 <= z.len() as i64)? + 1;
    let slots: Vec<Slot> = (from..to)
        .flat_map(|f| {
            let t = best(&blocks, f).map_or(0, |b| b.0);
            let mut s: Vec<Slot> = k.block(k.turns[t]).into_iter().map(Slot::Sure).collect();
            s.resize(k.frame, Slot::Data(0));
            s
        })
        .collect();
    let learn = 8 * k.frame;
    let open = equalise(&z, begin(from), &slots, Set::Psk(0), learn);
    // PSK has one level. QAM has more, and its bits are not read here.
    let good: Vec<&Symbol> = open.iter().filter(|v| v.data).collect();
    let power = good.iter().map(|v| v.v.norm_sqr()).sum::<f32>() / good.len().max(1) as f32;
    let spread = good.iter().map(|v| v.v.norm_sqr().powi(2)).sum::<f32>() / good.len().max(1) as f32 / (power * power).max(1e-9);
    let db = snr(&open);
    let noise = 10f32.powf(-db / 10.0) / power.max(1e-3);
    // XSL has QPSK data at all times. A guess from a weak signal can be wrong.
    let xsl = k.id == "xsl";
    let qam = !xsl && db > 12.0 && spread > 1.2 + 2.5 * noise;
    let set = if xsl {
        Set::Psk(2)
    } else if qam {
        Set::Psk(0)
    } else {
        psk_set(&open)
    };
    let out = if qam { open } else { equalise(&z, begin(from), &slots, set, learn) };
    let time = |i: usize| (begin(from) as f64 + 2.0 * i as f64) * (1.0 + slip) / (2.0 * k.baud);
    let points = out.iter().filter(|v| v.data).map(|v| Point { t: time(v.k), v: v.v }).collect();
    let items = if qam {
        vec![]
    } else {
        out.chunks(k.frame)
            .enumerate()
            .map(|(i, f)| {
                let bits = f.iter().filter(|v| v.data).flat_map(|v| soft_bits(set, v)).map(|v| u8::from(v > 0.0)).collect();
                Item { t: time((i + 1) * k.frame), out: Out::Bits(bits) }
            })
            .collect()
    };
    let name = if qam { "QAM" } else { set.name() };
    Some(Found {
        map: None,
        mode: k.id,
        proved: true,
        quality: level.sqrt().min(1.0),
        why: format!("{count} known blocks of {len} symbols, {sigma:.0} sigma over the noise"),
        offset_hz: hz,
        baud: k.baud,
        detail: format!("{name}, frame of {} symbols, symbol SNR {:.0} dB", k.frame, snr(&out)),
        view: View::Constellation,
        points,
        items,
    })
}

pub fn xsl(r: &mut Rng, secs: f64) -> Vec<C32> {
    make(&XSL, r, secs)
}
pub fn test_xsl(x: &[C32]) -> Option<Found> {
    find(x, &XSL)
}
pub fn s5069(r: &mut Rng, secs: f64) -> Vec<C32> {
    make(&S5069, r, secs)
}
pub fn test_5069(x: &[C32]) -> Option<Found> {
    find(x, &S5069)
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn the_bits_are_right_and_the_names_stay_apart() {
        for k in [&XSL, &S5069] {
            let x = make(k, &mut Rng::new(3), 8.0);
            let y = chan::pass(&x, &chan::model("awgn").unwrap(), 16.0, 31.0, 5);
            for other in [&XSL, &S5069] {
                let f = find(&y, other);
                assert_eq!(f.is_some_and(|f| f.proved), k.id == other.id, "{} as {}", k.id, other.id);
            }
            let bits = |x: &[C32]| -> Vec<Vec<u8>> {
                let f = find(x, k).unwrap();
                println!("{} | {} | {:.2} Hz", f.why, f.detail, f.offset_hz);
                f.items.iter().filter_map(|i| if let Out::Bits(b) = &i.out { Some(b.clone()) } else { None }).collect()
            };
            let (a, b) = (bits(&x), bits(&y));
            // One input can lose a frame at its edge.
            let count = |a: &[Vec<u8>], b: &[Vec<u8>]| {
                a.iter().zip(b).map(|(a, b)| a.iter().zip(b).filter(|(a, b)| a != b).count()).sum::<usize>() as f64
                    / b.concat().len() as f64
            };
            let wrong = (0..16).map(|s| count(&a[s..], &b).min(count(&a, &b[s..]))).fold(1.0, f64::min);
            assert!(wrong < 0.01, "{} {wrong}", k.id);
        }
    }
}
