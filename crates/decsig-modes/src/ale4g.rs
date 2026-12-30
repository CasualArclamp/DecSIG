// made by CasualArclamp
//! Fourth-generation ALE (WALE): MIL-STD-188-141D, Appendix G. 8PSK at 2400 Bd on
//! 1800 Hz. A call starts with capture probes, so that stations that scan can find it.
//! Deep WALE has Walsh words for weak channels. Fast WALE has BPSK with probes.
//!
//! The tables of the standard were compared with the open hermes-radio-daemon project
//! (Rhizomatica, GPL-3.0-or-later).

use crate::ale3g::{Rake, crc, decode, encode, soft, spread};
use crate::burst::{Hit, cut, hunt, symbols};
use crate::rls::psk;
use crate::serial::{Bank, Set, Slot, equalise, soft_bits};
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, Rng, shape};

const BAUD: f64 = 2400.0;
/// One capture probe.
const PROBE: &str = "114655524767733055742725272666046107121632025527310477772656670201256177404745441422246734551030";
/// The scrambler of the preamble.
const TURN: [u8; 32] = [7, 1, 1, 3, 7, 3, 1, 5, 5, 1, 1, 6, 7, 1, 5, 4, 1, 7, 1, 6, 3, 6, 1, 0, 4, 1, 0, 7, 5, 5, 2, 6];
/// The fixed di-bits of the preambles. The Fast preamble has the last five.
const DEEP: [usize; 14] = [0, 1, 2, 1, 0, 0, 2, 3, 1, 3, 3, 1, 2, 0];
/// The start of the Deep data scrambler.
const START: &str = "000100110110010111110100100000001011001100101110111000110001000010000010000011010111101010001111110011010111110111100011000110101110011100011000100100011010011";
/// The probe of Fast WALE. It comes two times.
const K: &str = "0000024604040642";
const CODE: [u32; 2] = [0x11D, 0x1AF];
/// Coded bits of a message.
const CODED: usize = 192;

/// 32 chips of the preamble. The last four di-bits have different words.
fn dibit(d: usize, last: bool) -> impl Iterator<Item = C32> {
    let w = if last { d + 4 } else { d };
    (0..32).map(move |i| psk((TURN[i] + if (w & i).count_ones() % 2 == 1 { 4 } else { 0 }).into(), 8))
}

fn preamble(fast: bool, more: bool) -> Vec<C32> {
    let fixed = if fast { &DEEP[9..] } else { &DEEP[..] };
    let mut s: Vec<C32> = fixed.iter().flat_map(|d| dibit(*d, false)).collect();
    [usize::from(fast), usize::from(more), 0, 0].iter().for_each(|d| s.extend(dibit(*d, true)));
    s
}

/// The Deep data scrambler: `n` values.
fn deep_turns(n: usize) -> Vec<u8> {
    let mut b: std::collections::VecDeque<u8> = START.bytes().map(|b| b - b'0').collect();
    (0..n)
        .map(|_| {
            for _ in 0..16 {
                let v = b[158] ^ b[31];
                b.pop_back();
                b.push_front(v);
            }
            b[2] << 2 | b[1] << 1 | b[0]
        })
        .collect()
}

/// The Fast data scrambler. It starts again at each block of 96 symbols.
fn fast_turns() -> Vec<u8> {
    let mut s = 1u16;
    (0..96)
        .map(|_| {
            let v = (s & 7) as u8;
            for _ in 0..3 {
                s = s >> 1 | ((s ^ s >> 4) & 1) << 8;
            }
            v
        })
        .collect()
}

/// A message of 96 bits as coded bits on the air. The code starts at bit 8 of the ring.
fn protect(bits: &[u8]) -> Vec<u8> {
    let mut ring = bits.to_vec();
    ring.rotate_left(8);
    let c = encode(&ring, &CODE, 9, true);
    let mut out = vec![0; CODED];
    c.iter().enumerate().for_each(|(n, b)| out[n * 25 % CODED] = *b);
    out
}

/// The message, and the share of the air bits that agree with the code.
fn unprotect(air: &[f32]) -> (Vec<u8>, f32) {
    let c: Vec<f32> = (0..CODED).map(|n| air[n * 25 % CODED]).collect();
    let mut bits = decode(&c, &CODE, 9, true);
    bits.rotate_right(8);
    let same = protect(&bits).iter().zip(air).filter(|(b, v)| (**b == 1) == (**v > 0.0)).count();
    (bits, same as f32 / CODED as f32)
}

fn check(bits: &[u8]) -> Vec<u8> {
    // The start value of all ones is the same as the opposite of the first 16 bits.
    let b: Vec<u8> = bits[..80].iter().enumerate().map(|(i, b)| if i < 16 { b ^ 1 } else { *b }).collect();
    let c = !crc(&b, 0x9949, 16);
    (0..16).rev().map(|i| (c >> i & 1) as u8).collect()
}

fn octets(bits: &[u8]) -> Vec<u8> {
    bits.chunks_exact(8).map(|c| c.iter().rev().fold(0, |a, b| a << 1 | b)).collect()
}

/// One message in words, when its check is correct.
fn message(bits: &[u8]) -> Option<String> {
    if bits[80..] != check(bits)[..] {
        return None;
    }
    let o = octets(bits);
    let n = |i: usize| u16::from_be_bytes([o[i], o[i + 1]]);
    let (kind, code) = (o[0] >> 2 & 7, o[1] >> 2);
    let traffic = match code {
        0 => "no traffic".into(),
        1 => "voice".to_string(),
        62 => "quality exchange".into(),
        c => format!("traffic type {c}"),
    };
    Some(match (o[0] >> 5, kind) {
        (0, _) => {
            // Seven bits with odd parity.
            let t = &o[2..10 - usize::from(if o[0] & 1 == 1 { kind } else { 0 })];
            let t: String = t
                .iter()
                .map(|c| if c.count_ones() % 2 == 1 && (32..127).contains(&(c & 127)) { char::from(c & 127) } else { '~' })
                .collect();
            format!("Text: {t}")
        }
        (1, _) => format!("Binary message, {} more parts", o[1]),
        (2, 0) => format!("Call: station {} to station {}, {traffic}", n(2), n(4)),
        (2, 1) => format!("Confirm: station {} to station {}, SNR {} dB", n(2), n(4), i32::from(code) - 10),
        (2, 2) => {
            const WHY: [&str; 5] = ["no more traffic", "no response", "not equipped", "link again", "higher priority"];
            format!("End: station {} to station {}, {}", n(2), n(4), WHY.get(usize::from(code)).unwrap_or(&"other reason"))
        }
        (2, 4) => format!("One-way call: station {} to station {}, {traffic}", n(2), n(4)),
        (2, 7) => format!("Sounding: station {}, status {code}", n(2)),
        (3, 0) => format!("Message header: station {} to station {}", n(2), n(4)),
        (p, k) => format!("Message type {p}.{k}"),
    })
}

/// Noise gives about 0.83.
const SURE: f32 = 0.92;

/// True when a correct message says that no more messages follow.
fn is_last(bits: &[u8]) -> bool {
    let o = octets(bits);
    message(bits).is_some() && if o[0] >> 5 < 2 { o[0] & 1 == 1 } else { o[0] & 1 == 0 }
}

struct Burst {
    slots: Vec<Slot>,
    /// Each message: its bits, the share that agrees with the code, and its last symbol.
    out: Vec<(Vec<u8>, f32, usize)>,
}

/// The value of an exceptional di-bit.
fn choice(v: &[f32]) -> usize {
    (0..4).max_by(|a, b| v[a + 4].total_cmp(&v[b + 4])).unwrap()
}

fn read(bank: &Bank, h: &Hit, fast: bool, known: &[C32]) -> Option<Burst> {
    let fixed = if fast { 5 } else { 14 };
    let head = (fixed + 4) * 32;
    let first = if fast { head + 32 + 256 } else { head + 48 * 64 };
    let z = cut(bank, h, first)?;
    let mut rake = Rake::new(&z, &known[..fixed * 32]);
    let more = choice(&rake.words(&z, (fixed + 1) * 32, |i| TURN[i % 32], 32, 16)) == 1;
    let step = if fast { 256 } else { 48 * 64 };
    // The messages that can fit. Only the M bit of the preamble permits more than one.
    let room = (((bank.y.len() - h.at) / 2).saturating_sub(first) / step).min(if more { 40 } else { 0 });
    let mut slots: Vec<Slot> = preamble(fast, more).into_iter().map(Slot::Sure).collect();
    let mut out = vec![];
    if fast {
        let k: Vec<Slot> = symbols(K).into_iter().cycle().take(32).map(Slot::Sure).collect();
        let turns = fast_turns();
        slots.extend(&k);
        for _ in 0..2 * (room + 1) {
            slots.extend(turns.iter().map(|t| Slot::Data(*t)));
            slots.extend(&k);
        }
        let z = cut(bank, h, slots.len())?;
        let s = equalise(&z, 32, &slots, Set::Psk(1), head + 32);
        for m in 0..=room {
            let at = head + 32 + 256 * m;
            let air: Vec<f32> = s[at..at + 256].iter().filter(|v| v.data).map(|v| soft_bits(Set::Psk(1), v)[0]).collect();
            let (bits, good) = unprotect(&air);
            if m > 0 && good < SURE {
                break;
            }
            let end = is_last(&bits);
            out.push((bits, good, at + 256));
            if end {
                break;
            }
        }
    } else {
        let turns = deep_turns(48 * 64 * (room + 1));
        let z = cut(bank, h, head + turns.len())?;
        for m in 0..=room {
            let at = head + 48 * 64 * m;
            let air: Vec<f32> = (0..48)
                .flat_map(|g| {
                    let from = 48 * 64 * m + 64 * g;
                    soft(&rake.words(&z, head + from, |i| turns[from + i], 64, 16))
                })
                .collect();
            let (bits, good) = unprotect(&air);
            if m > 0 && good < SURE {
                break;
            }
            let end = is_last(&bits);
            out.push((bits, good, at + 48 * 64));
            if end {
                break;
            }
        }
        slots.extend(turns.iter().map(|t| Slot::Data(*t)));
    }
    slots.truncate(out.last()?.2);
    Some(Burst { slots, out })
}

pub fn test(x: &[C32]) -> Option<Found> {
    let bank = Bank::new(x, BAUD, 64);
    if bank.y.len() < 2000 {
        return None;
    }
    let probes = symbols(PROBE).repeat(4);
    let (deep, fast) = (preamble(false, false), preamble(true, false));
    let mut hits = hunt(&bank, &[&probes, &deep, &fast[..192]]);
    let top = hits.iter().map(|h| h.level).fold(0.0, f32::max);
    // The Fast preamble is almost the same as the end of the Deep preamble: the weaker
    // hit of such a pair is wrong.
    let pairs = hits.clone();
    hits.retain(|h| {
        pairs.iter().all(|p| {
            let same = h.kind == 1 && p.kind == 2 && p.at.abs_diff(h.at + 576) < 40
                || h.kind == 2 && p.kind == 1 && h.at.abs_diff(p.at + 576) < 40;
            !same || h.level > p.level
        })
    });
    // The first and the last hits on the probes contain only a part of them.
    hits.retain(|h| h.kind != 0 || h.level > 0.4 * top);
    let best = hits.iter().max_by(|a, b| a.level.total_cmp(&b.level))?.clone();
    let time = |h: &Hit, k: usize| (h.at + 2 * k) as f64 / (2.0 * BAUD);
    let (mut points, mut items, mut names) = (vec![], vec![], vec![]);
    let (mut good, mut calls, mut blocks) = (0, 0, 0);
    let (mut run, mut busy) = (0i32, 0);
    for (i, h) in hits.iter().enumerate() {
        if h.at < busy {
            continue;
        }
        if h.kind == 0 {
            run += 1;
            let next = hits.get(i + 1).filter(|n| n.kind == 0 && n.at < h.at + 220);
            let n = if next.is_some() { 96 } else { 384 };
            if let Some(z) = cut(&bank, h, n) {
                let slots: Vec<Slot> = probes[..n].iter().map(|s| Slot::Sure(*s)).collect();
                points.extend(equalise(&z, 32, &slots, Set::Psk(1), n).iter().map(|s| Point { t: time(h, s.k), v: s.v * probes[s.k] }));
            }
            if next.is_none() {
                // Two hits at each side have only a part of the four probes.
                blocks += (run - 1).max(1);
                // The probes can continue after the end of the input.
                if h.at + 900 < bank.y.len() {
                    items.push(Item { t: time(h, n), out: Out::Line("[Capture probe]".into()) });
                }
                names.push("capture probe");
                run = 0;
            }
            continue;
        }
        let quick = h.kind == 2;
        let name = if quick { "Fast WALE" } else { "Deep WALE" };
        calls += 1;
        names.push(name);
        let Some(b) = read(&bank, h, quick, if quick { &fast } else { &deep }) else { continue };
        busy = h.at + 2 * b.slots.len() - 100;
        if let Some(z) = cut(&bank, h, b.slots.len()) {
            let learn = if quick { 320 } else { 576 };
            points.extend(equalise(&z, 32, &b.slots, Set::Psk(1), learn).iter().map(|s| Point { t: time(h, s.k), v: s.v }));
        }
        items.push(Item { t: time(h, 576), out: Out::Line(format!("[{name}]")) });
        for (bits, same, end) in b.out {
            let t = time(h, end);
            match message(&bits) {
                Some(m) => {
                    good += 1;
                    items.push(Item { t, out: Out::Line(m) });
                }
                None => {
                    let why = if same > SURE { "the content is protected or not standard" } else { "too many errors" };
                    let hex: String = octets(&bits).iter().map(|o| format!("{o:02X} ")).collect();
                    items.push(Item { t, out: Out::Line(format!("[No correct check: {why}] {}", hex.trim_end())) });
                }
            }
            items.push(Item { t, out: Out::Data(bits) });
        }
    }
    names.sort_unstable();
    names.dedup();
    Some(Found {
        map: None,
        mode: "ale-4g",
        proved: true,
        quality: best.level.clamp(0.0, 1.0).sqrt(),
        why: format!(
            "{calls} known call starts, {blocks} capture probes, {good} with a correct check, {:.0} % of a perfect match",
            best.level * 100.0
        ),
        offset_hz: best.hz,
        baud: BAUD,
        detail: format!("8PSK bursts, {}", names.join(", ")),
        view: View::Constellation,
        points,
        items,
    })
}

/// A transmission. The messages have 80 bits each, and the check goes to their end.
fn burst(fast: bool, probes: usize, messages: &[Vec<u8>]) -> Vec<C32> {
    let mut s = symbols(PROBE).repeat(probes);
    s.extend(preamble(fast, messages.len() > 1));
    let k: Vec<C32> = symbols(K).repeat(2);
    let turns = deep_turns(48 * 64 * messages.len());
    if fast {
        s.extend(&k);
    }
    for (i, m) in messages.iter().enumerate() {
        let mut b = m.clone();
        b.extend(check(m));
        let air = protect(&b);
        if fast {
            for c in air.chunks(96) {
                s.extend(c.iter().zip(fast_turns()).map(|(b, t)| psk((t + 4 * b).into(), 8)));
                s.extend(&k);
            }
        } else {
            s.extend(spread(&air, 4, &turns[48 * 64 * i..]));
        }
    }
    s
}

/// The 80 bits of the ten octets.
fn bits(o: &[u8]) -> Vec<u8> {
    o.iter().flat_map(|o| (0..8).map(move |i| o >> i & 1)).collect()
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    let n = (secs * BAUD) as usize;
    let mut s = vec![C32::ZERO; 200 + r.below(400)];
    while s.len() < n {
        let station = |r: &mut Rng| [r.below(4) as u8, r.below(256) as u8];
        let (a, b) = (station(r), station(r));
        let snr = 20 + r.below(20) as u8;
        let call = bits(&[0x40, 1 << 2, a[0], a[1], b[0], b[1], 1, 0x80, 0, 0]);
        let answer = bits(&[0x44, snr << 2, b[0], b[1], a[0], a[1], 1, 0x80, 1, 0x80]);
        let fast = r.bit() == 1;
        s.extend(burst(fast, 10, &[call]));
        s.extend(vec![C32::ZERO; 600 + r.below(600)]);
        s.extend(burst(fast, 0, &[answer]));
        s.extend(vec![C32::ZERO; 600 + r.below(600)]);
    }
    s.truncate(n);
    shape(&s, BAUD, 0.35)
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn a_call_gives_its_messages() {
        let odd = |c: u8| if c.count_ones() % 2 == 1 { c } else { c | 128 };
        for fast in [false, true] {
            let call = bits(&[0x41, 1 << 2, 1, 44, 0, 7, 1, 0x80, 0, 0]);
            let mut text = vec![0x03, 0];
            text.extend(b"TEST 123".map(odd));
            let mut s = vec![C32::ZERO; 300];
            s.extend(burst(fast, 9, &[call, bits(&text)]));
            s.extend(vec![C32::ZERO; 4000]);
            let y = chan::pass(&shape(&s, BAUD, 0.35), &chan::model("awgn").unwrap(), 8.0, -23.0, 3);
            let f = test(&y).unwrap();
            println!("{} | {} | {:.1} Hz", f.why, f.detail, f.offset_hz);
            let lines: Vec<&str> = f.items.iter().filter_map(|i| if let Out::Line(l) = &i.out { Some(l.as_str()) } else { None }).collect();
            println!("{lines:?}");
            assert!((f.offset_hz + 23.0).abs() < 2.0);
            assert!(lines.contains(&"[Capture probe]"));
            assert!(lines.contains(&"Call: station 300 to station 7, voice"));
            assert!(lines.contains(&"Text: TEST 123"));
            assert!(f.why.contains("1 known call starts, 9 capture probes, 2 with"), "{}", f.why);
        }
    }
}
