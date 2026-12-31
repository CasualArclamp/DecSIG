// made by CasualArclamp
//! Third-generation ALE: the burst waveforms BW0 to BW4 of MIL-STD-188-141B, Appendix C.
//! 8PSK at 2400 Bd on 1800 Hz. BW0 carries the link messages, BW1 the control of the
//! traffic, BW2 and BW3 the data packets, and BW4 a short answer.

use crate::burst::{Hit, cut, digits, hunt, symbols};
use crate::rls::psk;
use crate::sequences::{BW0_PN, BW0_PRE, BW1_PRE, BW3_PN, BW3_PRE, BW4_PN, TLC};
use crate::serial::{Bank, Set, Slot, equalise};
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, Rng, shape};

const BAUD: f64 = 2400.0;

/// The code polynomials, with the newest bit as the lowest bit.
const HALF: [u32; 2] = [0x6D, 0x4F];
const THIRD: [u32; 3] = [0x127, 0x19B, 0x1ED];

/// The sign of chip `i` in the 16-chip sequence for four coded bits.
fn chip(word: usize, i: usize) -> bool {
    (word & i).count_ones() % 2 == 1
}

/// Convolutional code. A ring starts with its own last bits in the register.
pub(crate) fn encode(bits: &[u8], polys: &[u32], len: usize, ring: bool) -> Vec<u8> {
    let mut r = 0u32;
    if ring {
        bits[bits.len() + 1 - len..].iter().for_each(|b| r = r << 1 | u32::from(*b));
    }
    bits.iter()
        .flat_map(|b| {
            r = (r << 1 | u32::from(*b)) & ((1 << len) - 1);
            polys.iter().map(move |p| (r & p).count_ones() as u8 & 1)
        })
        .collect()
}

/// Soft Viterbi decoder. A positive value is a likely 1. Without a ring the register
/// starts at 0.
pub(crate) fn decode(soft: &[f32], polys: &[u32], len: usize, ring: bool) -> Vec<u8> {
    let n = soft.len() / polys.len();
    let states = 1usize << (len - 1);
    let turns = if ring { 3 } else { 1 };
    let mut m = vec![if ring { 0.0f32 } else { -1e9 }; states];
    m[0] = 0.0;
    let mut from: Vec<Vec<bool>> = Vec::with_capacity(n * turns);
    for t in 0..n * turns {
        let s = &soft[t % n * polys.len()..][..polys.len()];
        let mut next = vec![f32::MIN; states];
        let mut high = vec![false; states];
        for (new, (next, high)) in next.iter_mut().zip(&mut high).enumerate() {
            for top in [false, true] {
                let old = new >> 1 | if top { states >> 1 } else { 0 };
                let r = (old << 1 | (new & 1)) as u32;
                let v = m[old] + polys.iter().zip(s).map(|(p, s)| if (r & p).count_ones() % 2 == 1 { *s } else { -*s }).sum::<f32>();
                if v > *next {
                    (*next, *high) = (v, top);
                }
            }
        }
        m = next;
        from.push(high);
    }
    let mut s = (0..states).max_by(|a, b| m[*a].total_cmp(&m[*b])).unwrap();
    let mut bits = vec![0; n * turns];
    for t in (0..n * turns).rev() {
        bits[t] = (s & 1) as u8;
        s = s >> 1 | if from[t][s] { states >> 1 } else { 0 };
    }
    let skip = if ring { n } else { 0 };
    bits[skip..skip + n].to_vec()
}

/// The place in the coded bits of each transmitted bit (C.5.1.2). `stuff` and `fetch`
/// are the row step, the column step, and the two extra steps at the end of a turn.
fn order(rows: usize, cols: usize, stuff: [i64; 4], fetch: [i64; 4]) -> Vec<usize> {
    let walk = |p: [i64; 4]| -> Vec<usize> {
        let (r, c) = (rows as i64, cols as i64);
        let (mut row, mut col) = (0i64, 0i64);
        (1..=r * c)
            .map(|n| {
                let at = (row * c + col) as usize;
                col = (col + p[1] + if n % r == 0 { p[3] } else { 0 }).rem_euclid(c);
                row = (row + p[0] + if n % c == 0 { p[2] } else { 0 }).rem_euclid(r);
                at
            })
            .collect()
    };
    let mut place = vec![0; rows * cols];
    walk(stuff).iter().enumerate().for_each(|(i, at)| place[*at] = i);
    walk(fetch).iter().map(|at| place[*at]).collect()
}

/// The CRC of C.4.12: the start value is 0, and the highest bit goes first.
pub(crate) fn crc(bits: &[u8], poly: u32, len: usize) -> u32 {
    let mask = if len == 32 { u32::MAX } else { (1 << len) - 1 };
    bits.iter().fold(0u32, |c, b| {
        let top = c >> (len - 1) & 1 ^ u32::from(*b);
        (c << 1 & mask) ^ if top == 1 { poly } else { 0 }
    })
}
const CRC32: u32 = 0x04C1_1DB7;

fn number(bits: &[u8]) -> u32 {
    bits.iter().fold(0, |a, b| a << 1 | u32::from(*b))
}

/// Table C-XXII.
const KIND: [&str; 8] = [
    "ARQ packet data",
    "modem circuit",
    "voice circuit",
    "high-quality circuit",
    "unicast ARQ packet",
    "unicast circuit",
    "multicast circuit",
    "control",
];
/// Table C-XXXII.
const DOUBT: [&str; 8] = ["none", "1 ms", "2 ms", "5 ms", "10 ms", "20 ms", "50 ms", "not known"];

/// The traffic control message of a BW1 burst (tables C-XXXVI, C-XLVII and C-XLVIII),
/// when its check is correct.
fn traffic(b: &[u8]) -> Option<String> {
    let n = |a: usize, len: usize| number(&b[a..a + len]);
    match n(0, 3) {
        0 if b[3] == 0 => {
            // All zeros also have a correct check.
            if crc(&b[..28], 0x897B, 16) != n(32, 16) || n(28, 4) != 0 || !b.contains(&1) {
                return None;
            }
            let bad: Vec<String> = (0..24).filter(|i| b[4 + i] == 0).map(|i| (i + 1).to_string()).collect();
            Some(match bad.len() {
                0 => "Packet answer: all 24 packets correct".into(),
                24 => "Packet answer: no packet correct".into(),
                k => format!("Packet answer: {} packets correct, missing {}", 24 - k, bad.join(" ")),
            })
        }
        0 => (b[4..].iter().enumerate().all(|(i, b)| u64::from(*b) == 0xA5A_5A5A_5A5A >> (43 - i) & 1))
            .then(|| "End of the message: all packets arrived".into()),
        1 => {
            if crc(&b[..36], 0xBCF, 12) != n(36, 12) {
                return None;
            }
            let station = |a: usize| format!("station {} group {}", n(a, 6), n(a + 6, 5));
            let to = match (n(5, 11), n(11, 5)) {
                (0x7FF, _) => "all stations".into(),
                (_, 31) => format!("stations of multicast {}", n(5, 6)),
                _ => station(5),
            };
            let v = n(30, 6);
            const TRAFFIC: [&str; 17] = [
                "HDL, 24 packets",
                "HDL, 12 packets",
                "HDL, 6 packets",
                "HDL, 3 packets",
                "LDL, 512 bytes",
                "LDL, 256 bytes",
                "LDL, 128 bytes",
                "LDL, 64 bytes",
                "ANDVT voice",
                "digital voice",
                "analogue voice",
                "MIL-STD-188-110 serial",
                "9600 bit/s modem",
                "6400 bit/s modem",
                "4800 bit/s modem",
                "3200 bit/s modem",
                "STANAG 4285",
            ];
            let kind = match v {
                0..=16 => TRAFFIC[v as usize].into(),
                61 => "packets".into(),
                62 => "a circuit".into(),
                63 => "no traffic".into(),
                _ => format!("traffic type {v}"),
            };
            let what = match n(27, 3) {
                0 => format!("Traffic request: {kind}"),
                1 => format!("Traffic accepted: {kind}"),
                2 => {
                    const WHY: [&str; 7] =
                        ["stop", "link again", "leaves", "end the link", "all received", "not all received", "wait for a new call"];
                    format!("Traffic end: {}", WHY.get(v as usize).map_or(format!("reason {v}"), |s| s.to_string()))
                }
                t => format!("Traffic message {t}, {v}"),
            };
            // Packet traffic has a priority.
            let rank = if n(27, 3) < 2 && v < 8 {
                format!(", priority {}", ["highest", "high", "routine", "low"][n(3, 2) as usize])
            } else {
                "".into()
            };
            Some(format!("{what}, from {} to {to}{rank}", station(16)))
        }
        _ => None,
    }
}

/// The place of an LDL packet in its message (table C-LVI), and its bytes when they are text.
fn packet(b: &[u8], bytes: usize) -> Vec<String> {
    let q = number(&b[8 * bytes..8 * bytes + 17]);
    let (last, first, v) = (q >> 16 & 1 == 1, q >> 15 & 1 == 1, (q & 0x7FFF) as usize);
    let used = if last { v } else { bytes };
    if used > bytes {
        return vec![];
    }
    let place = match (first, last) {
        (true, true) => format!("the only one, {used} bytes"),
        (false, true) => format!("the last one, {used} bytes"),
        (true, false) => format!("the first one of {}", v + 1),
        _ => format!("{v} more follow"),
    };
    let text: Vec<u8> = b[..8 * used].chunks(8).map(|c| number(c) as u8).collect();
    let mut out = vec![format!("Packet: {place}")];
    if used > 3 && text.iter().all(|c| (0x20..0x7F).contains(c) || b"\r\n\t".contains(c)) {
        let s: String = text.iter().map(|c| if *c < 0x20 { ' ' } else { *c as char }).collect();
        out.push(format!("Text: {}", s.trim()));
    }
    out
}

/// A link message in words, when its CRC is correct.
fn message(b: &[u8]) -> Option<String> {
    let n = |a: usize, len: usize| number(&b[a..a + len]);
    if n(0, 2) == 2 {
        if crc(&b[..22], 0xB, 4) != n(22, 4) {
            return None;
        }
        let from = format!("station {} group {}", n(11, 6), n(17, 5));
        return Some(if n(2, 6) == 63 {
            const STATE: [&str; 8] = ["nominal", "time server", "2", "3", "4", "5", "starts radio silence", "leaves the network"];
            format!("Notification: {from}, status {}", STATE[n(8, 3) as usize])
        } else {
            format!("Call: {from} to station {}, {}", n(2, 6), KIND[n(8, 3) as usize])
        });
    }
    if crc(&b[..18], 0x9B, 8) != n(18, 8) {
        return None;
    }
    Some(match (n(0, 2), n(2, 3)) {
        (0, _) => {
            let (link, v) = (n(2, 6), n(11, 7));
            let reason = || match v {
                0 => "no answer".into(),
                1 => "rejected".into(),
                2 => "no traffic channel".into(),
                3 => "low quality".into(),
                _ => format!("reason {v}"),
            };
            let what = match n(8, 3) {
                0 => format!("continue, {}", reason()),
                1 => format!("start the traffic on channel {v}"),
                2 => format!("start voice on channel {v}"),
                3 => format!("release channel {v}"),
                4 if v == 127 => "time check".into(),
                4 => format!("time check in slot {}, uncertainty {}", v & 7, DOUBT[(v >> 3 & 7) as usize]),
                6 => format!("data {v}"),
                7 => format!("stop, {}", reason()),
                c => format!("command {c}, argument {v}"),
            };
            format!("Handshake: link {link}, {what}")
        }
        (1, 4) => {
            let v = n(9, 9);
            let ms = if v > 420 { 40 * (v - 400) } else { 2 * v };
            let when = if b[8] == 1 { "early" } else { "late" };
            format!("Time offset: {ms} ms {when}, uncertainty {}", DOUBT[n(5, 3) as usize])
        }
        (1, 5) => format!("Time broadcast: group {}, dwell {}, slot {}", n(5, 5), n(10, 4), n(14, 3)),
        (1, 6) => format!("Broadcast: {} on channel {}, countdown {}", KIND[n(8, 3) as usize], n(11, 7), n(5, 3)),
        (1, 7) => format!("Scanning call: to group {} station {}", n(7, 5), n(12, 6)),
        _ => format!("Message {:018b}", n(0, 18)),
    })
}

/// The transmitted symbols for coded bits: four bits give 16 chips, which are sent `rep` times.
pub(crate) fn spread(code: &[u8], rep: usize, pn: &[u8]) -> Vec<C32> {
    code.chunks_exact(4)
        .flat_map(|c| {
            let w = number(c) as usize;
            (0..16 * rep).map(move |i| chip(w, i % 16))
        })
        .enumerate()
        .map(|(i, t)| psk((pn[i % pn.len()] + if t { 4 } else { 0 }).into(), 8))
        .collect()
}

/// The 16 sums of a group of chips, without a wrong phase and with the echoes. The
/// known start of the burst gives the first echo values.
pub(crate) struct Rake {
    echo: Vec<(i64, C32)>,
}

impl Rake {
    pub(crate) fn new(z: &[C32], known: &[C32]) -> Self {
        let mut echo: Vec<(i64, C32)> = (-4i64..=10)
            .map(|d| {
                (d, known.iter().enumerate().map(|(k, s)| Self::get(z, 2 * k as i64 + d) * s.conj()).sum::<C32>() / known.len() as f32)
            })
            .collect();
        let top = echo.iter().map(|e| e.1.norm()).fold(0.0, f32::max);
        echo.retain(|e| e.1.norm() > 0.3 * top);
        Self { echo }
    }

    fn get(z: &[C32], at: i64) -> C32 {
        // The hit is 32 half symbols after the start of the cut.
        z.get((at + 32) as usize).copied().unwrap_or(C32::ZERO)
    }

    /// The value of each word for the chips from symbol `at`.
    pub(crate) fn words(&mut self, z: &[C32], at: usize, pn: impl Fn(usize) -> u8, len: usize, words: usize) -> Vec<f32> {
        let sums: Vec<Vec<C32>> = self
            .echo
            .iter()
            .map(|(d, _)| {
                let mut s = [C32::ZERO; 16];
                for i in 0..len {
                    s[i % 16] += Self::get(z, 2 * (at + i) as i64 + d) * psk(pn(i).into(), 8).conj();
                }
                (0..words).map(|w| (0..16).map(|i| if chip(w, i) { -s[i] } else { s[i] }).sum::<C32>() / len as f32).collect()
            })
            .collect();
        let v: Vec<f32> = (0..words).map(|w| self.echo.iter().zip(&sums).map(|(e, s)| (e.1.conj() * s[w]).re).sum()).collect();
        let best = (0..words).max_by(|a, b| v[*a].total_cmp(&v[*b])).unwrap();
        // Follow the phase and the fade.
        let g = if len >= 64 { 0.3 } else { 0.12 };
        self.echo.iter_mut().zip(&sums).for_each(|(e, s)| e.1 += (s[best] - e.1) * g);
        v
    }
}

/// Soft bits from the values of the 16 words.
pub(crate) fn soft(v: &[f32]) -> [f32; 4] {
    [3, 2, 1, 0].map(|b| {
        let top = |one: bool| (0..16).filter(|w| (w >> b & 1 == 1) == one).map(|w| v[w]).fold(f32::MIN, f32::max);
        top(true) - top(false)
    })
}

/// Payload lengths of BW3 in bytes, with the shape of the interleaver.
const BW3: [(usize, usize, usize); 4] = [(64, 24, 24), (128, 32, 34), (256, 44, 48), (512, 64, 65)];

struct Burst {
    name: &'static str,
    /// Symbols from the hit to the end.
    length: usize,
    /// Symbols of the known start.
    head: usize,
    /// The spreading sequence, for the picture.
    pn: Vec<u8>,
    out: Vec<Out>,
    /// A CRC or all of a known sequence agreed.
    checked: bool,
}

fn read(bank: &Bank, h: &Hit, known: &[&[C32]]) -> Option<Burst> {
    let head = known[h.kind].len();
    let pn0 = digits(BW0_PN);
    let coded = |z: &[C32], groups: usize| -> Vec<f32> {
        let mut rake = Rake::new(z, known[h.kind]);
        (0..groups).flat_map(|g| soft(&rake.words(z, head + 64 * g, |i| pn0[(64 * g + i) % 256], 64, 16))).collect()
    };
    let back = |x: &[f32], order: &[usize]| {
        let mut y = vec![0.0; x.len()];
        order.iter().zip(x).for_each(|(i, v)| y[*i] = *v);
        y
    };
    let part = |name, length| Burst { name, length, head, pn: pn0.clone(), out: vec![], checked: false };
    match h.kind {
        0 => {
            let mut b = part("BW0", head + 832);
            let z = cut(bank, h, b.length)?;
            let bits = decode(&back(&coded(&z, 13), &order(4, 13, [0, 1, 1, 0], [1, 0, 0, 1])), &HALF, 7, true);
            let text = message(&bits);
            b.checked = text.is_some();
            b.out.push(match text {
                Some(t) => Out::Line(t),
                None => Out::Data(bits),
            });
            Some(b)
        }
        1 => {
            let mut b = part("BW1", head + 2304);
            let z = cut(bank, h, b.length)?;
            let bits = decode(&back(&coded(&z, 36), &order(16, 9, [0, 1, 1, 0], [1, 0, 0, 1])), &THIRD, 9, true);
            let text = traffic(&bits);
            b.checked = text.is_some();
            b.out.push(text.map_or(Out::Data(bits), Out::Line));
            Some(b)
        }
        2 => {
            let pn = digits(BW3_PN);
            let most = (bank.y.len() - h.at) / 2;
            // The longest burst has the values of all the short ones.
            let count = BW3.iter().rev().map(|b| 32 * b.0 + 256).find(|n| head + n <= most)?;
            let z = cut(bank, h, head + count)?;
            let mut rake = Rake::new(&z, known[h.kind]);
            let all: Vec<f32> =
                (0..count / 16).flat_map(|g| soft(&rake.words(&z, head + 16 * g, |i| pn[(16 * g + i) % 32], 16, 16))).collect();
            let mut b = part("BW3", head + count);
            b.pn = pn;
            for (n, rows, cols) in BW3.iter().filter(|b| rows_bits(b) <= all.len()) {
                let x = back(&all[..rows * cols], &order(*rows, *cols, [7, 0, 0, 1], [1, -7, 0, -7]));
                // A burst has one of the two coded bits: which one is not known.
                for poly in HALF {
                    let bits = decode(&x, &[poly], 7, false);
                    let used = 8 * n + 25;
                    if bits.contains(&1) && crc(&bits[..used], CRC32, 32) == number(&bits[used..used + 32]) {
                        b.length = head + 32 * n + 256;
                        b.checked = true;
                        b.out = packet(&bits, *n).into_iter().map(Out::Line).collect();
                        b.out.push(Out::Data(bits[..used].to_vec()));
                        return Some(b);
                    }
                }
            }
            // Without a CRC the length comes from the power.
            let power = |from: usize| decsig_dsp::power(&z[32 + 2 * from..32 + 2 * (from + 200)]);
            let start = power(head);
            let n = BW3
                .iter()
                .map(|b| 32 * b.0 + 256)
                .take_while(|n| *n == 2304 || *n <= count && power(head + n - 256) > 0.3 * start)
                .last()?;
            b.length = head + n.min(count);
            Some(b)
        }
        _ => {
            let pn = digits(BW4_PN);
            let z = cut(bank, h, head + 1280)?;
            let mut rake = Rake::new(&z, known[h.kind]);
            let mut sum = [0.0f32; 4];
            for g in 0..20 {
                rake.words(&z, head + 64 * g, |i| pn[64 * g + i], 64, 4).iter().zip(&mut sum).for_each(|(v, s)| *s += v / 20.0);
            }
            let own: f32 = rake.echo.iter().map(|e| e.1.norm_sqr()).sum();
            let w = (0..4).max_by(|a, b| sum[*a].total_cmp(&sum[*b])).unwrap();
            // BW2 has the same start, and then other symbols.
            let good = sum[w] > 0.5 * own;
            let mut b = part(if good { "BW4" } else { "BW2" }, if good { head + 1280 } else { head });
            b.pn = pn;
            b.checked = good;
            if good {
                b.out.push(Out::Line(
                    match w {
                        0 => "Answer: packet not correct",
                        1 => "Answer: 01, packet not correct",
                        2 => "Answer: packet correct",
                        _ => "Answer: all received, or end of the message",
                    }
                    .into(),
                ));
            }
            Some(b)
        }
    }
}

fn rows_bits(b: &(usize, usize, usize)) -> usize {
    b.1 * b.2
}

pub fn test(x: &[C32]) -> Option<Found> {
    let bank = Bank::new(x, BAUD, 64);
    if bank.y.len() < 3000 {
        return None;
    }
    let known: Vec<Vec<C32>> = [BW0_PRE, BW1_PRE, BW3_PRE, TLC].iter().map(|s| symbols(s)).collect();
    let known: Vec<&[C32]> = known.iter().map(Vec::as_slice).collect();
    let mut hits = hunt(&bank, &known);
    // BW0 and BW1 also start with the guard sequence.
    let heads: Vec<usize> = hits.iter().filter(|h| h.kind < 2).map(|h| h.at).collect();
    hits.retain(|h| h.kind != 3 || heads.iter().all(|a| a.abs_diff(h.at + 512) > 20));
    let best = hits.iter().max_by(|a, b| a.level.total_cmp(&b.level))?.clone();
    let (mut points, mut items, mut names) = (vec![], vec![], vec![]);
    let (mut good, mut busy) = (0, 0);
    for h in &hits {
        // A part of a burst can look like the start of a different one.
        if h.at < busy {
            continue;
        }
        let Some(b) = read(&bank, h, &known) else { continue };
        busy = h.at + 2 * b.length - 100;
        good += usize::from(b.checked);
        names.push(b.name);
        let time = |k: usize| (h.at + 2 * k) as f64 / (2.0 * BAUD);
        if let Some(z) = cut(&bank, h, b.length) {
            let slots: Vec<Slot> = (0..b.length)
                .map(|k| if k < b.head { Slot::Known(known[h.kind][k]) } else { Slot::Data(b.pn[(k - b.head) % b.pn.len()]) })
                .collect();
            let out = equalise(&z, 32, &slots, Set::Psk(1), b.head);
            points.extend(out.iter().map(|s| Point { t: time(s.k), v: s.v }));
        }
        let end = time(b.length);
        items.push(Item { t: end - 0.01, out: Out::Line(format!("[{}]", b.name)) });
        items.extend(b.out.into_iter().map(|out| Item { t: end, out }));
    }
    let count = names.len();
    if count == 0 {
        return None;
    }
    names.sort_unstable();
    names.dedup();
    Some(Found {
        map: None,
        mode: "ale-3g",
        proved: true,
        quality: best.level.clamp(0.0, 1.0).sqrt(),
        why: format!("{count} known burst starts, {good} with a correct check, {:.0} % of a perfect match", best.level * 100.0),
        offset_hz: best.hz,
        baud: BAUD,
        detail: format!("8PSK bursts, {}", names.join(" ")),
        view: View::Constellation,
        points,
        items,
    })
}

/// The symbols of a burst with a random payload.
fn burst(kind: usize, r: &mut Rng) -> Vec<C32> {
    let pn = digits(BW0_PN);
    let mix = |code: &[u8], order: Vec<usize>| -> Vec<u8> { order.iter().map(|i| code[*i]).collect() };
    let mut random = |n: usize| -> Vec<u8> { (0..n).map(|_| r.bit()).collect() };
    let mut s = if kind == 2 { vec![] } else { symbols(TLC) };
    match kind {
        0 => {
            let mut b = vec![1, 0, 0];
            b.extend(random(19));
            let c = crc(&b, 0xB, 4);
            b.extend((0..4).rev().map(|i| (c >> i & 1) as u8));
            s.extend(symbols(BW0_PRE));
            s.extend(spread(&mix(&encode(&b, &HALF, 7, true), order(4, 13, [0, 1, 1, 0], [1, 0, 0, 1])), 4, &pn));
        }
        1 => {
            s.extend(symbols(BW1_PRE));
            let mut b = vec![0, 0, 1];
            b.extend(random(24));
            // A request, or an answer to it.
            b.extend([0, 0]);
            b.extend(random(1));
            b.extend([0, 0]);
            b.extend(random(4));
            let c = crc(&b, 0xBCF, 12);
            b.extend((0..12).rev().map(|i| (c >> i & 1) as u8));
            s.extend(spread(&mix(&encode(&b, &THIRD, 9, true), order(16, 9, [0, 1, 1, 0], [1, 0, 0, 1])), 4, &pn));
        }
        2 => {
            let (n, rows, cols) = BW3[0];
            let text = format!("PACKET {:04} FROM THE TEST GENERATOR", number(&random(13)));
            let mut b: Vec<u8> = (0..n)
                .flat_map(|i| (0..8).rev().map(move |k| (i, k)))
                .map(|(i, k)| text.as_bytes().get(i).map_or(0, |c| c >> k & 1))
                .collect();
            let q = 3 << 15 | text.len();
            b.extend((0..17).rev().map(|i| (q >> i & 1) as u8));
            b.extend([0; 8]);
            let c = crc(&b, CRC32, 32);
            b.extend((0..32).rev().map(|i| (c >> i & 1) as u8));
            b.extend([0; 7]);
            s.extend(symbols(BW3_PRE));
            s.extend(spread(&mix(&encode(&b, &HALF[..1], 7, false), order(rows, cols, [7, 0, 0, 1], [1, -7, 0, -7])), 1, &digits(BW3_PN)));
        }
        _ => {
            let b = random(2);
            let code: Vec<u8> = [0, 0, b[0], b[1]].repeat(20);
            s.extend(spread(&code, 4, &digits(BW4_PN)));
        }
    }
    s
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    let n = (secs * BAUD) as usize;
    let mut s = vec![C32::ZERO; 200 + r.below(400)];
    while s.len() < n {
        let kind = r.below(4);
        s.extend(burst(kind, r));
        s.extend(vec![C32::ZERO; 300 + r.below(600)]);
    }
    // A cut burst at the end has no use.
    s.truncate(n);
    shape(&s, BAUD, 0.25)
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn each_burst_gives_its_payload() {
        for kind in 0..4 {
            let mut s = vec![C32::ZERO; 300];
            s.extend(burst(kind, &mut Rng::new(kind as u64 + 5)));
            s.extend(vec![C32::ZERO; 300]);
            let y = chan::pass(&shape(&s, BAUD, 0.25), &chan::model("awgn").unwrap(), 6.0, 31.0, 3);
            let f = test(&y).unwrap_or_else(|| panic!("no burst {kind}"));
            println!("{} | {} | {:.1} Hz | {:?}", f.why, f.detail, f.offset_hz, f.items);
            assert!(f.detail.contains(["BW0", "BW1", "BW3", "BW4"][kind]), "{kind}");
            assert!((f.offset_hz - 31.0).abs() < 2.0);
            assert!(f.why.contains("1 with a correct check"), "{kind}: {}", f.why);
            let want = ["Call: ", "Traffic ", "Packet: the only one, ", "Answer: "][kind];
            assert!(matches!(&f.items[1].out, Out::Line(l) if l.starts_with(want)), "{:?}", f.items);
            if kind == 2 {
                assert!(matches!(&f.items[2].out, Out::Line(l) if l.starts_with("Text: PACKET ")), "{:?}", f.items);
            }
        }
    }

    #[test]
    fn the_crc_rules() {
        // LinkID example values are not on the air here; this checks the shape of a call.
        let mut b = vec![1, 0, 0, 0, 0, 1, 0, 1, 0, 1, 0, 0, 0, 0, 0, 1, 1, 0, 0, 1, 1, 1];
        let c = crc(&b, 0xB, 4);
        b.extend((0..4).rev().map(|i| (c >> i & 1) as u8));
        assert_eq!(message(&b).unwrap(), "Call: station 3 group 7 to station 5, voice circuit");
        b[4] ^= 1;
        assert!(message(&b).is_none());
    }

    fn bits(v: u64, len: usize) -> Vec<u8> {
        (0..len).rev().map(|i| (v >> i & 1) as u8).collect()
    }

    #[test]
    fn traffic_messages() {
        // Priority "routine", from station 3 group 7 to station 5 group 1, 6 HDL packets.
        let mut b = [bits(1, 3), bits(2, 2), bits(5 << 5 | 1, 11), bits(3 << 5 | 7, 11), bits(0, 3), bits(2, 6)].concat();
        b.extend(bits(crc(&b, 0xBCF, 12).into(), 12));
        assert_eq!(traffic(&b).unwrap(), "Traffic request: HDL, 6 packets, from station 3 group 7 to station 5 group 1, priority routine");
        b[9] ^= 1;
        assert!(traffic(&b).is_none());
        // Packets 2 and 24 are not correct.
        let mut a = [bits(0, 4), bits(0xBF_FFFE, 24)].concat();
        let c = crc(&a, 0x897B, 16);
        a.extend(bits(c.into(), 20));
        assert_eq!(traffic(&a).unwrap(), "Packet answer: 22 packets correct, missing 2 24");
        let e = [bits(1, 4), bits(0xA5A_5A5A_5A5A, 44)].concat();
        assert_eq!(traffic(&e).unwrap(), "End of the message: all packets arrived");
        // All zeros is not a message.
        assert!(traffic(&[0; 48]).is_none());
    }

    #[test]
    fn handshakes() {
        let mut b = [bits(0, 2), bits(61, 6), bits(1, 3), bits(12, 7)].concat();
        b.extend(bits(crc(&b, 0x9B, 8).into(), 8));
        assert_eq!(message(&b).unwrap(), "Handshake: link 61, start the traffic on channel 12");
    }
}
