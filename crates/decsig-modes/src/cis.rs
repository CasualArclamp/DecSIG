// made by CasualArclamp
//! Two Russian single-tone modems. CIS-1200 (T-230-1A "Makhovik"): differential BPSK at
//! 1200 Bd, with a 511-bit sequence when it is idle and a 15-bit sequence before the
//! traffic. CIS-3000: 8PSK bursts at 3000 Bd. The traffic of both is encrypted, so the
//! output is bits only. The values are from public analyses and from recordings of the
//! Signal Identification Wiki.

use crate::burst::{cut, hunt, symbols};
use crate::sequences::CIS3000;
use crate::serial::{Bank, Set, Slot, equalise, snr, soft_bits, symbol};
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, Rng, shape};

const BAUD: f64 = 1200.0;

/// One period of the idle sequence, x^9 + x^5 + 1.
fn idle() -> Vec<u8> {
    let mut m = vec![1u8; 9];
    while m.len() < 511 {
        m.push(m[m.len() - 5] ^ m[m.len() - 9]);
    }
    m
}

/// The 15-bit sequence, `n` bits. Some signals send it in the opposite direction.
fn short(n: usize, back: bool) -> Vec<u8> {
    const S: [u8; 15] = [1, 1, 1, 1, 0, 1, 0, 1, 1, 0, 0, 1, 0, 0, 0];
    (0..n).map(|i| S[if back { 14 - i % 15 } else { i % 15 }]).collect()
}

/// Bits to phases without the differential code. The code only shifts these sequences.
fn phases(b: &[u8]) -> Vec<C32> {
    b.iter().map(|b| if *b == 1 { -C32::ONE } else { C32::ONE }).collect()
}

pub fn generate_1200(r: &mut Rng, secs: f64) -> Vec<C32> {
    let n = (secs * BAUD) as usize;
    let mut bits = vec![];
    while bits.len() < n + 511 {
        for _ in 0..1 + r.below(3) {
            bits.extend(idle());
        }
        bits.extend(short(150, false));
        bits.extend((0..600 + r.below(3000)).map(|_| r.bit()));
    }
    let mut v = C32::ONE;
    let s: Vec<C32> = bits
        .iter()
        .map(|b| {
            v *= if *b == 1 { -1.0 } else { 1.0 };
            v
        })
        .collect();
    let skip = r.below(511);
    shape(&s[skip..skip + n], BAUD, 0.25)
}

pub fn test_1200(x: &[C32]) -> Option<Found> {
    let bank = Bank::new(x, BAUD, 64);
    if bank.y.len() < 2400 {
        return None;
    }
    let known = [phases(&idle()), phases(&short(128, false)), phases(&short(128, true))];
    let hits = hunt(&bank, &[&known[0], &known[1], &known[2]]);
    let best = hits.iter().max_by(|a, b| a.level.total_cmp(&b.level))?.clone();
    // The two directions of the short sequence are weak alone: they must be very clear.
    let long = hits.iter().filter(|h| h.kind == 0).count();
    let clear = hits.iter().filter(|h| h.kind > 0 && h.level > 0.6).count();
    let (mut points, mut items, mut all, mut done) = (vec![], vec![], vec![], 0usize);
    let mut last = C32::ZERO;
    for (i, h) in hits.iter().enumerate() {
        // A new start each 1 s or later follows a clock error.
        if h.at < done {
            continue;
        }
        let next = hits[i + 1..].iter().map(|n| n.at).find(|a| *a > h.at + 2400).unwrap_or(bank.y.len());
        let count = (next - h.at) / 2;
        let Some(z) = cut(&bank, h, count) else { continue };
        let k = &known[h.kind];
        let slots: Vec<Slot> = (0..count).map(|i| k.get(i).map_or(Slot::Data(0), |s| Slot::Known(*s))).collect();
        let out = equalise(&z, 32, &slots, Set::Psk(1), k.len());
        done = next;
        let time = |k: usize| (h.at + 2 * k) as f64 / (2.0 * BAUD);
        points.extend(out.iter().map(|s| Point { t: time(s.k), v: s.v }));
        // The known part has its sequence in `k`, the rest has the sign itself.
        let sign: Vec<C32> = out.iter().map(|s| if s.data { s.v } else { s.v * k[s.k] }).collect();
        for (g, c) in sign.chunks(40).enumerate() {
            let bits = c
                .iter()
                .map(|v| {
                    let b = u8::from((v * last.conj()).re < 0.0);
                    last = *v;
                    b
                })
                .collect();
            items.push(Item { t: time(40 * g + c.len() - 1), out: Out::Bits(bits) });
        }
        all.extend(out);
    }
    Some(Found {
        map: None,
        mode: "cis-1200",
        proved: long > 0 || clear > 0,
        quality: best.level.clamp(0.0, 1.0).sqrt(),
        why: format!("{long} idle sequences of 511 bits, {} sequences of 15 bits", hits.len() - long),
        offset_hz: best.hz,
        baud: BAUD,
        detail: format!("Differential BPSK, symbol SNR {:.0} dB", snr(&all)),
        view: View::Constellation,
        points,
        items,
    })
}

const FAST: f64 = 3000.0;
/// The start has 3.5 periods of 256 symbols. The data has 1790 symbols on the recording.
const HEAD: usize = 896;
const DATA: usize = 1790;

pub fn generate_3000(r: &mut Rng, secs: f64) -> Vec<C32> {
    let n = (secs * FAST) as usize;
    let known = symbols(CIS3000);
    let mut s = vec![C32::ZERO; r.below(600)];
    while s.len() < n {
        s.extend((0..HEAD).map(|i| known[i % 256]));
        s.extend((0..DATA).map(|_| symbol(Set::Psk(3), 0, &[r.bit(), r.bit(), r.bit()])));
        s.extend(vec![C32::ZERO; 1300 + r.below(600)]);
    }
    s.truncate(n);
    shape(&s, FAST, 0.2)
}

pub fn test_3000(x: &[C32]) -> Option<Found> {
    let bank = Bank::new(x, FAST, 64);
    if bank.y.len() < 3000 {
        return None;
    }
    let known = symbols(CIS3000);
    let hits = hunt(&bank, &[&known]);
    let best = hits.iter().max_by(|a, b| a.level.total_cmp(&b.level))?.clone();
    let (mut points, mut items, mut all, mut bursts, mut done) = (vec![], vec![], vec![], 0, 0usize);
    for h in &hits {
        if h.at < done {
            continue;
        }
        done = h.at + 2 * (HEAD + DATA) - 200;
        bursts += 1;
        // The burst can go past the end of the input.
        let count = (HEAD + DATA).min((bank.y.len() - h.at) / 2);
        let Some(z) = cut(&bank, h, count) else { continue };
        let slots: Vec<Slot> = (0..count).map(|k| if k < HEAD { Slot::Known(known[k % 256]) } else { Slot::Data(0) }).collect();
        let out = equalise(&z, 32, &slots, Set::Psk(3), HEAD.min(count));
        let time = |k: usize| (h.at + 2 * k) as f64 / (2.0 * FAST);
        points.extend(out.iter().map(|s| Point { t: time(s.k), v: if s.data { s.v } else { s.v * known[s.k % 256] } }));
        for c in out.get(HEAD..).unwrap_or(&[]).chunks(40) {
            let bits = c.iter().flat_map(|s| soft_bits(Set::Psk(3), s)).map(|v| u8::from(v > 0.0)).collect();
            items.push(Item { t: time(c[c.len() - 1].k), out: Out::Bits(bits) });
        }
        all.extend(out);
    }
    Some(Found {
        map: None,
        mode: "cis-3000",
        proved: true,
        quality: best.level.clamp(0.0, 1.0).sqrt(),
        why: format!("{bursts} bursts with the known start, {:.0} % of a perfect match", best.level * 100.0),
        offset_hz: best.hz,
        baud: FAST,
        detail: format!("8PSK, symbol SNR {:.0} dB", snr(&all)),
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
    fn both_modems_pass() {
        for seed in 1..4 {
            let y = chan::pass(&generate_1200(&mut Rng::new(seed), 8.0), &chan::model("awgn").unwrap(), 10.0, 40.0, 3);
            let f = test_1200(&y).expect("CIS-1200");
            println!("{} | {} | {:.1} Hz", f.why, f.detail, f.offset_hz);
            assert!(f.proved && (f.offset_hz - 40.0).abs() < 2.0);
            assert!(test_3000(&y).is_none());
            let y = chan::pass(&generate_3000(&mut Rng::new(seed), 6.0), &chan::model("awgn").unwrap(), 15.0, 33.0, 3);
            let f = test_3000(&y).expect("CIS-3000");
            println!("{} | {} | {:.1} Hz", f.why, f.detail, f.offset_hz);
            assert!(f.proved && (f.offset_hz - 33.0).abs() < 2.0);
            assert!(test_1200(&y).is_none());
        }
    }

    /// The differential bits of the idle sequence obey its rule.
    #[test]
    fn the_idle_bits_are_right() {
        let y = generate_1200(&mut Rng::new(2), 2.0);
        let f = test_1200(&y).unwrap();
        let bits: Vec<u8> = f.items.iter().flat_map(|i| if let Out::Bits(b) = &i.out { b.clone() } else { vec![] }).collect();
        let ok = (20..400).filter(|i| bits[*i] == bits[i - 5] ^ bits[i - 9]).count();
        assert!(ok > 370, "{ok}");
    }
}
