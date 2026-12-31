// made by CasualArclamp
//! Link-22 on HF, a tactical data link with time slots (TDMA). 2400 Bd, one tone.
//! A burst has a preamble of 203 symbols and then frames of 270 symbols (112.5 ms).
//! This is the waveform with four sections in a frame: each has 48 data symbols and
//! 19 or 20 known symbols. The known symbols come from measurements of 9 bursts on
//! 3826 kHz. The frame layout agrees with the analysis of the I-56578 blog.

use crate::rls::psk;
use crate::serial::{Bank, Set, Slot, alone, corrected, equalise, psk_set, snr, soft_bits};
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, Rng, shape};
use std::f64::consts::TAU;

const BAUD: f64 = 2400.0;
const FRAME: usize = 270;
const DATA: usize = 48;
/// Symbols of the preamble, and the frames of a burst.
const HEAD: usize = 203;
const FRAMES: usize = 15;
/// The place of each known block in the frame, and its symbols in steps of 90 degrees.
const KNOWN: [(usize, &[u8]); 4] =
    [(48, b"3030213201223110030"), (115, b"30222003302223233213"), (183, b"0302100010121203213"), (250, b"03130013313030133222")];
/// The last 100 symbols of the preamble.
const LAST: [u8; 100] = [
    3, 3, 0, 2, 0, 3, 3, 2, 0, 2, 3, 1, 2, 2, 1, 3, 2, 0, 2, 0, 1, 1, 0, 3, 2, 0, 2, 3, 3, 1, 0, 1, 3, 2, 3, 1, 1, 0, 0, 2, 3, 0, 0, 3, 2,
    1, 0, 0, 1, 3, 2, 3, 1, 2, 1, 3, 0, 0, 3, 0, 0, 0, 0, 1, 1, 3, 0, 2, 0, 0, 1, 2, 2, 2, 0, 2, 1, 0, 3, 3, 3, 0, 0, 1, 3, 3, 2, 2, 1, 0,
    3, 3, 3, 3, 0, 3, 1, 0, 0, 1,
];
/// Frames in one step of the search.
const PART: usize = 8;

fn known(b: &[u8]) -> Vec<C32> {
    b.iter().map(|v| psk((v - b'0').into(), 4)).collect()
}

fn last() -> Vec<C32> {
    LAST.iter().map(|v| psk((*v).into(), 4)).collect()
}

/// The frame of a burst with these data symbols.
fn frame(data: &mut impl Iterator<Item = C32>) -> Vec<C32> {
    KNOWN.iter().flat_map(|(_, b)| data.by_ref().take(DATA).chain(known(b)).collect::<Vec<_>>()).collect()
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    let n = (secs * BAUD) as usize;
    let mut s = vec![C32::ZERO; 100 + r.below(600)];
    let mut slot = 0;
    while s.len() < n {
        // The first part of the preamble is not known. A slot is 16 frames.
        let mut a = Rng::new(22);
        s.extend((0..HEAD - LAST.len()).map(|_| psk(a.below(4), 4)));
        s.extend(last());
        let mut data = std::iter::from_fn(|| Some(psk(r.below(4), 4)));
        (0..FRAMES).for_each(|_| s.extend(frame(&mut data)));
        slot += 1;
        let pause = FRAME - HEAD + if slot % 2 == 0 { 16 * FRAME } else { 0 };
        s.extend(vec![C32::ZERO; pause]);
    }
    s.truncate(n);
    shape(&s, BAUD, 0.25)
}

/// One burst: the place of its first frame in half symbols, and its frames.
#[derive(Clone, Copy, Debug)]
struct Burst {
    at: usize,
    frames: usize,
}

pub fn test(x: &[C32]) -> Option<Found> {
    let bank = Bank::new(x, BAUD, 20);
    let period = 2 * FRAME;
    if bank.y.len() < (PART + 1) * period {
        return None;
    }
    let seqs = bank.sequences(&KNOWN.map(|k| known(k.1)));
    let chance = KNOWN.iter().map(|k| 1.0 / k.1.len() as f32).sum::<f32>() / 4.0;
    // The mean power of the four known blocks of the frame at each place.
    let powers = |hz: f64| -> Vec<f32> {
        let c = bank.at(&seqs, hz);
        (0..bank.y.len().saturating_sub(period))
            .map(|p| KNOWN.iter().zip(&c).map(|(k, c)| c.get(p + 2 * k.0).map_or(0.0, |v| v.norm_sqr())).sum::<f32>() / 4.0)
            .collect()
    };
    let one = |hz: f64| {
        let m = powers(hz);
        let mut best = (0.0f32, 0usize);
        for p in 0..m.len().saturating_sub((PART - 1) * period) {
            let v = (0..PART).map(|f| m[p + f * period]).sum::<f32>() / PART as f32;
            if v > best.0 {
                best = (v, p);
            }
        }
        (hz, best)
    };
    let steps: Vec<f64> = (-6..=6).map(|k| f64::from(k) * 20.0).collect();
    let all: Vec<_> = std::thread::scope(|s| {
        let one = &one;
        let h: Vec<_> = steps.chunks(4).map(|c| s.spawn(move || c.iter().map(|h| one(*h)).collect::<Vec<_>>())).collect();
        h.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    let top = (0..all.len()).max_by(|a, b| all[*a].1.0.total_cmp(&all[*b].1.0))?;
    let (hz, (level, place)) = all[top];
    // The mean of exponential noise values, in standard deviations.
    let sigma = (level / chance - 1.0) * ((4 * PART) as f32).sqrt();
    if sigma < 8.0 {
        return None;
    }
    let m = powers(hz);
    let mean = |phase: usize| (0..PART).filter_map(|f| m.get(place - place % period + phase + f * period)).sum::<f32>() / PART as f32;
    if !alone(place % period, period, chance, mean) {
        return None;
    }
    // Tuning: the top of the steps, then the phase from block to block.
    let near = |i: usize| all.get(i).map_or(0.0, |a| mean_at(&powers(a.0), place, period));
    let (a, b, c) = (if top > 0 { near(top - 1) } else { 0.0 }, level, near(top + 1));
    let bend = a - 2.0 * b + c;
    let hz = hz + if bend < 0.0 { f64::from((0.5 * (a - c) / bend).clamp(-0.5, 0.5)) * 20.0 } else { 0.0 };
    let c = bank.at(&seqs, hz);
    let turn: C32 = (0..PART)
        .flat_map(|f| (0..3).map(move |i| (f, i)))
        .filter_map(|(f, i)| {
            let v = |i: usize| c[i].get(place + f * period + 2 * KNOWN[i].0).copied();
            Some(v(i + 1)? * v(i)?.conj())
        })
        .sum();
    let hz = hz + f64::from(turn.arg()) / TAU * BAUD / 67.33;
    // Then from frame to frame.
    let c = bank.at(&seqs, hz);
    let turn: C32 = (0..PART - 1)
        .flat_map(|f| (0..4).map(move |i| (f, i)))
        .filter_map(|(f, i)| {
            let v = |f: usize| c[i].get(place + f * period + 2 * KNOWN[i].0).copied();
            Some(v(f + 1)? * v(f)?.conj())
        })
        .sum();
    let hz = hz + f64::from(turn.arg()) / TAU * BAUD / FRAME as f64;

    // All bursts, the strongest first.
    let mut m = powers(hz);
    let head = bank.sequences(&[last()]);
    let start = bank.at(&head, hz).remove(0);
    let least = 0.3 * mean_at(&m, place, period).max(level) + 0.7 * chance;
    let least = least.max(2.5 * chance);
    let mut bursts: Vec<Burst> = vec![];
    while bursts.len() < 100 {
        let sum = |p: usize| (0..4).map(|f| m.get(p + f * period).copied().unwrap_or(0.0)).sum::<f32>() / 4.0;
        let Some((p, v)) = (0..m.len()).map(|p| (p, sum(p))).max_by(|a, b| a.1.total_cmp(&b.1)) else { break };
        if v < least {
            break;
        }
        // The preamble is before the first frame. In a clip that starts late there is none.
        let begin = (0..FRAMES)
            .filter_map(|f| p.checked_sub(f * period))
            .filter_map(|q| Some((q, start.get(q.checked_sub(2 * LAST.len())?)?.norm_sqr())))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|b| b.1 > 0.12);
        let good = |q: usize| m.get(q).is_some_and(|v| *v > 2.0 * chance);
        let (mut from, mut to) = (p, p + period);
        while begin.map_or(from >= period && good(from - period), |b| from > b.0) {
            from -= period;
        }
        while (to - from) / period < FRAMES && (good(to) || good(to + period)) && to + period <= bank.y.len() {
            to += period;
        }
        bursts.push(Burst { at: from, frames: (to - from) / period });
        let gone = from.saturating_sub(period)..to.min(m.len());
        m[gone].fill(0.0);
    }
    bursts.sort_by_key(|b| b.at);

    let z = corrected(x, BAUD, 0.0, hz);
    let blocks: Vec<Vec<C32>> = KNOWN.iter().map(|k| known(k.1)).collect();
    let read = |b: &Burst, set: Set| {
        // The preamble helps the equaliser when it is there.
        let lead = b.at.checked_sub(2 * LAST.len()).filter(|p| start.get(*p).is_some_and(|v| v.norm_sqr() > 0.12));
        let mut slots: Vec<Slot> = if lead.is_some() { last().into_iter().map(Slot::Sure).collect() } else { vec![] };
        for _ in 0..b.frames {
            for k in &blocks {
                slots.extend([Slot::Data(0); DATA]);
                slots.extend(k.iter().map(|v| Slot::Sure(*v)));
            }
        }
        let n = if lead.is_some() { LAST.len() } else { 0 };
        let out = equalise(&z, (b.at - 2 * n) as i64, &slots, set, 3 * FRAME);
        out[n..].to_vec()
    };
    let open: Vec<_> = bursts.iter().flat_map(|b| read(b, Set::Psk(0))).collect();
    let set = psk_set(&open);
    let (mut points, mut items, mut every) = (vec![], vec![], vec![]);
    for b in &bursts {
        let out = read(b, set);
        let time = |k: usize| (b.at + 2 * k) as f64 / (2.0 * BAUD);
        for (i, f) in out.chunks(FRAME).enumerate() {
            let data: Vec<_> = f.iter().filter(|v| v.data).collect();
            points.extend(data.iter().enumerate().map(|(k, v)| Point { t: time(i * FRAME + k * FRAME / data.len()), v: v.v }));
            let bits = data.iter().flat_map(|v| soft_bits(set, v)).map(|v| u8::from(v > 0.0)).collect();
            items.push(Item { t: time((i + 1) * FRAME), out: Out::Bits(bits) });
        }
        every.extend(out);
    }
    let frames: usize = bursts.iter().map(|b| b.frames).sum();
    let longest = bursts.iter().map(|b| b.frames).max()?;
    Some(Found {
        map: None,
        mode: "link-22",
        proved: sigma > 14.0 && level > 0.1,
        quality: level.sqrt().min(1.0),
        why: format!("{} known blocks in {frames} frames of 112.5 ms, {sigma:.0} sigma over the noise", 4 * frames),
        offset_hz: hz,
        baud: BAUD,
        detail: format!("{}, bursts of {longest} frames, symbol SNR {:.0} dB", set.name(), snr(&every)),
        view: View::Constellation,
        points,
        items,
    })
}

fn mean_at(m: &[f32], place: usize, period: usize) -> f32 {
    (0..PART).filter_map(|f| m.get(place + f * period)).sum::<f32>() / PART as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn the_frame_has_270_symbols() {
        assert_eq!(frame(&mut std::iter::repeat(C32::ONE)).len(), FRAME);
        assert_eq!(KNOWN[3].0 + KNOWN[3].1.len(), FRAME);
    }

    #[test]
    fn each_burst_gives_its_bits() {
        for (key, snr, wrong) in [("awgn", 14.0, 0.001), ("awgn", 8.0, 0.03)] {
            let x = generate(&mut Rng::new(5), 7.5);
            let read = |x: &[C32]| {
                let f = test(x).expect("no result");
                assert!(f.proved, "{}", f.why);
                let bits: Vec<Vec<u8>> =
                    f.items.iter().filter_map(|i| if let Out::Bits(b) = &i.out { Some(b.clone()) } else { None }).collect();
                (f, bits)
            };
            let (_, clean) = read(&x);
            let (f, bits) = read(&chan::pass(&x, &chan::model(key).unwrap(), snr, 37.0, 5));
            println!("{key} {snr}: {} | {} | {:.2} Hz", f.detail, f.why, f.offset_hz);
            assert!((f.offset_hz - 37.0).abs() < 0.5 && f.detail.contains("15 frames"), "{} {}", f.offset_hz, f.detail);
            assert_eq!((clean.len(), bits.len()), (45, 45));
            let (a, b) = (clean.concat(), bits.concat());
            let bad = a.iter().zip(&b).filter(|(a, b)| a != b).count() as f64 / a.len() as f64;
            assert!(bad < wrong, "{bad}");
        }
    }
}
