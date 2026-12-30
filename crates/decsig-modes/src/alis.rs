// made by CasualArclamp
//! ALIS, the first automatic link set-up of Rohde & Schwarz: FSK blocks at 228.66 Bd with
//! 170 Hz shift. The speed and the shift are from the Signal Identification Wiki. The cycle of
//! 111 bits and the fixed bits are measured on its recording. The meaning of the other bits
//! is not public.

use crate::fsk::{Slide, eye, find_pair};
use crate::{Found, Item, Out, View};
use decsig_dsp::{C32, FS, Rng, fsk};

const BAUD: f64 = 228.66;
const SHIFT: f64 = 170.0;
/// Bits from the start of one block to the start of the next, and bits in a block.
const CYCLE: usize = 111;
const BLOCK: usize = 56;
/// The fixed bits: place and value.
const FIXED: [(usize, bool); 8] = [(1, true), (2, true), (3, true), (4, true), (5, true), (6, true), (7, false), (54, true)];

pub fn test(x: &[C32]) -> Option<Found> {
    let step = FS / BAUD;
    let cycle = CYCLE as f64 * step;
    if (x.len() as f64) < 5.0 * cycle {
        return None;
    }
    let (centre, _) = find_pair(x, SHIFT, BAUD, 1500.0)?;
    let w = step.round() as usize;
    let (hi, lo) = (Slide::new(x, centre + SHIFT / 2.0), Slide::new(x, centre - SHIFT / 2.0));
    let (mut d, mut level) = (vec![], vec![]);
    for n in 0..x.len() {
        let (a, b) = (hi.at(n, w), lo.at(n, w));
        d.push((a - b) / (a + b).max(1e-9));
        level.push(a + b);
    }
    let count = (x.len() as f64 / cycle) as usize;
    let value = |at: f64, sign: f32| -> Option<f32> {
        let v = |i: usize| d.get((at + i as f64 * step).round() as usize).copied();
        v(BLOCK)?;
        Some(FIXED.iter().map(|(i, one)| v(*i).unwrap_or(0.0) * sign * if *one { 1.0 } else { -1.0 }).sum::<f32>() / FIXED.len() as f32)
    };
    // A block counts when the level is there, and falls after it.
    let there = |at: f64| -> bool {
        let mean = |a: usize, b: usize| {
            let r = (at + a as f64 * step) as usize..((at + b as f64 * step) as usize).min(level.len());
            level.get(r.clone()).map_or(0.0, |v| v.iter().sum::<f32>() / r.len().max(1) as f32)
        };
        mean(0, BLOCK) > 1.3 * mean(BLOCK + 4, CYCLE - 4)
    };
    let score = |at: f64, sign: f32| -> f32 { (0..count).filter_map(|k| value(at + k as f64 * cycle, sign)).sum::<f32>() / count as f32 };
    let (at, sign) = (0..(cycle / 4.0) as usize)
        .flat_map(|i| [(i as f64 * 4.0, 1.0f32), (i as f64 * 4.0, -1.0)])
        .max_by(|a, b| score(a.0, a.1).total_cmp(&score(b.0, b.1)))?;
    // The blocks can move a little from cycle to cycle.
    let mut blocks = vec![];
    for k in 0..count + 1 {
        let place = at + k as f64 * cycle;
        let best = (-6..=6)
            .filter_map(|i| (place + f64::from(i) * 4.0 >= 0.0).then_some(place + f64::from(i) * 4.0))
            .filter_map(|p| Some((value(p, sign)?, p)))
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, p)) = best
            && there(p)
        {
            blocks.push(p);
        }
    }
    let bit = |p: f64, i: usize| d[((p + i as f64 * step).round() as usize).min(d.len() - 1)] * sign > 0.0;
    let right = blocks.iter().filter(|p| FIXED.iter().all(|(i, one)| bit(**p, *i) == *one)).count();
    // A steady tone, or slow keys, have most of the fixed bits. The other bits must change.
    let turns = |p: f64| (1..BLOCK).filter(|i| bit(p, *i) != bit(p, i - 1)).count();
    let mean = blocks.iter().map(|p| turns(*p)).sum::<usize>() as f32 / blocks.len().max(1) as f32;
    // The tone is clear in the centre of the bits.
    let clear =
        blocks.iter().flat_map(|p| (0..BLOCK).map(move |i| p + i as f64 * step)).map(|t| d[(t.round() as usize).min(d.len() - 1)].abs());
    let clear = clear.sum::<f32>() / (blocks.len() * BLOCK).max(1) as f32;
    if std::env::var("DECSIG_ALIS").is_ok() {
        eprintln!("alis centre {centre} blocks {right}/{} of {count} sign {sign} turns {mean:.1} clear {clear:.2}", blocks.len());
    }
    if right < 5 || right * 10 < blocks.len() * 7 || !(18.0..36.0).contains(&mean) || clear < 0.3 {
        return None;
    }
    let items = blocks
        .iter()
        .map(|p| Item { t: (p + BLOCK as f64 * step) / FS, out: Out::Bits((0..BLOCK).map(|i| u8::from(bit(*p, i))).collect()) })
        .collect();
    let shown: Vec<f32> = d.iter().zip(&level).map(|(d, l)| if *l > 0.0 { *d } else { 0.0 }).collect();
    let mut points = eye(&shown, at, BAUD);
    points.retain(|q| blocks.iter().any(|p| q.t * FS >= *p && q.t * FS < p + BLOCK as f64 * step));
    Some(Found {
        map: None,
        mode: "alis",
        proved: true,
        quality: right as f32 / blocks.len() as f32,
        why: format!("the fixed bits are correct in {right} of {} blocks, one block each 111 bits", blocks.len()),
        offset_hz: centre,
        baud: BAUD,
        detail: format!("{BAUD} Bd, {SHIFT} Hz shift, blocks of {BLOCK} bits{}", if sign < 0.0 { ", inverted" } else { "" }),
        view: View::Eye,
        points,
        items,
    })
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    let step = FS / BAUD;
    let mut x = vec![C32::ZERO; (secs * FS) as usize];
    for k in 0..(secs * BAUD / CYCLE as f64) as usize {
        let mut bits: Vec<bool> = (0..BLOCK).map(|_| r.below(2) == 1).collect();
        FIXED.iter().for_each(|(i, one)| bits[*i] = *one);
        let tones: Vec<f64> = bits.iter().map(|b| if *b { SHIFT / 2.0 } else { -SHIFT / 2.0 }).collect();
        let at = (k as f64 * CYCLE as f64 * step) as usize;
        for (o, v) in x[at..].iter_mut().zip(fsk(&tones, BAUD)) {
            *o = v;
        }
    }
    x
}
