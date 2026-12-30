// made by CasualArclamp
//! Digital selective calling (ITU-R M.493): 10-bit symbols, 7 bits of data and a
//! count of the 0 bits, each sent two times.

use crate::fsk::{clock, eye, find_pair, level, sample};
use crate::{Found, Item, Out, View};
use decsig_dsp::{C32, FS, Rng, fsk};

const BAUD: f64 = 100.0;
const SHIFT: f64 = 170.0;

fn symbol(v: u8) -> u16 {
    let zeros = 7 - (v & 0x7F).count_ones() as u16;
    // Data: least significant bit first. The count: most significant bit first.
    u16::from(v) | (zeros >> 2 & 1) << 7 | (zeros >> 1 & 1) << 8 | (zeros & 1) << 9
}

fn value(s: &[f32], sign: f32) -> Option<u8> {
    let w: u16 = s.iter().enumerate().map(|(i, v)| u16::from(v * sign > 0.0) << i).sum();
    let v = (w & 0x7F) as u8;
    (symbol(v) == w).then_some(v)
}

fn mmsi(s: &[u8]) -> String {
    let d: String = s.iter().map(|v| format!("{v:02}")).collect();
    d.strip_suffix('0').unwrap_or(&d).to_string()
}

/// The slots of one call: phasing, then the message with its repeats.
fn slots(msg: &[u8]) -> Vec<u8> {
    let mut out = vec![125u8; 2 * msg.len() + 20];
    out.truncate(12 + 2 * msg.len() + 4);
    for i in 0..8 {
        out[1 + 2 * i] = 111 - i as u8;
    }
    for (k, &v) in msg.iter().enumerate() {
        out[12 + 2 * k] = v;
        if let Some(s) = out.get_mut(17 + 2 * k) {
            *s = v;
        }
    }
    out
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    let mut tones = vec![];
    while (tones.len() as f64) < secs * BAUD {
        let id = |r: &mut Rng| -> [u8; 5] {
            [r.below(77) as u8, r.below(100) as u8, r.below(100) as u8, r.below(100) as u8, r.below(10) as u8 * 10]
        };
        let mut m = vec![120u8, 120];
        m.extend(id(r));
        m.push(108);
        m.extend(id(r));
        m.extend([118, 126, 126, 126, 126, 126, 126, 126, 117]);
        let ecc = m[1..].iter().fold(0, |a, b| a ^ b);
        m.extend([ecc, 117, 117]);
        tones.extend((0..200).map(|i| i % 2 == 0));
        tones.extend(slots(&m).iter().flat_map(|&v| {
            let w = symbol(v);
            (0..10).map(move |i| w >> i & 1 == 1)
        }));
        tones.extend([true; 30]);
    }
    // The lower tone is a 1 (Y), the upper tone is a 0 (B).
    let t: Vec<f64> = tones.iter().map(|&b| if b { -SHIFT / 2.0 } else { SHIFT / 2.0 }).collect();
    let mut x = fsk(&t, BAUD);
    x.truncate((secs * FS) as usize);
    x
}

fn describe(m: &[u8]) -> String {
    let format = match m[0] {
        112 => "Distress alert",
        116 => "All ships call",
        120 => "Individual call",
        123 => "Automatic call",
        114 => "Group call",
        102 => "Area call",
        v => return format!("Format {v}: {m:?}"),
    };
    let category = |v: u8| match v {
        100 => "routine",
        108 => "safety",
        110 => "urgency",
        112 => "distress",
        _ => "unknown category",
    };
    let command = |v: u8| match v {
        100 => "telephony",
        104 => "unable to comply",
        109 => "J3E telephony",
        110 => "distress acknowledgement",
        112 => "distress relay",
        113 | 115 => "telex",
        118 => "test",
        121 => "position",
        _ => "",
    };
    match m[0] {
        112 if m.len() >= 7 => {
            let nature = [
                "fire",
                "flooding",
                "collision",
                "grounding",
                "listing",
                "sinking",
                "adrift",
                "undesignated",
                "abandoning ship",
                "piracy",
                "man overboard",
            ];
            let n = m.get(6).and_then(|v| nature.get(usize::from(v.wrapping_sub(100)))).copied().unwrap_or("unknown");
            format!("{format} from {}, nature: {n}", mmsi(&m[1..6]))
        }
        116 if m.len() >= 8 => format!("{format} from {}, {}, {}", mmsi(&m[2..7]), category(m[1]), command(m[7])),
        _ if m.len() >= 13 => format!("{format} to {} from {}, {}, {}", mmsi(&m[1..6]), mmsi(&m[7..12]), category(m[6]), command(m[12])),
        _ => format!("{format}, not complete"),
    }
}

pub fn test(x: &[C32]) -> Option<Found> {
    let (f, _) = find_pair(x, SHIFT, BAUD, 1200.0)?;
    let d = level(x, f, SHIFT, BAUD);
    let first = clock(&d, BAUD);
    let s = sample(&d, first, BAUD);
    let mut items = vec![];
    let (mut checked, mut good, mut calls, mut sign_used) = (0usize, 0usize, 0usize, 1.0f32);
    let mut at = 0;
    // Look for the count-down on the repeat path: 111, 110 … 104, two slots apart.
    while at + 400 < s.len() {
        let hit = [-1.0f32, 1.0].into_iter().find_map(|sign| {
            let v = |k: usize| s.get(at + 10 * k..at + 10 * k + 10).and_then(|c| value(c, sign));
            let a = v(0)?;
            if !(104..=111).contains(&a) {
                return None;
            }
            let n = (1..=usize::from(a - 104)).filter(|&i| v(2 * i) == Some(a - i as u8)).count();
            let dx = (1..12 - 2 * usize::from(111 - a).min(5)).step_by(2).filter(|&i| v(i) == Some(125)).count();
            (n + dx >= 3).then_some((sign, a))
        });
        let Some((sign, a)) = hit else {
            at += 1;
            continue;
        };
        let start = at as i64 - 10 * (1 + 2 * i64::from(111 - a)) + 120;
        let v = |slot: i64| {
            let p = usize::try_from(start + 10 * slot).ok()?;
            s.get(p..p + 10).and_then(|c| value(c, sign))
        };
        let (mut m, mut bad) = (vec![], 0);
        for k in 0..60 {
            let (p, q) = (v(2 * k), v(2 * k + 5));
            checked += 2;
            good += usize::from(p.is_some()) + usize::from(q.is_some());
            match p.or(q) {
                Some(c) => m.push(c),
                None => {
                    bad += 1;
                    m.push(126);
                }
            }
            if k > 6 && matches!(m[m.len() - 1], 117 | 122 | 127) {
                break;
            }
            if bad > 6 {
                break;
            }
        }
        let ecc = v(2 * m.len() as i64).or(v(2 * m.len() as i64 + 5));
        let sum = m[1..].iter().fold(0, |a, b| a ^ b);
        let ok = bad == 0 && ecc == Some(sum);
        // An address has two digits in each symbol. Other symbols show a wrong start.
        let digits = m[1] == 116 || m[1..].iter().skip(1).take(5).all(|c| *c < 100 || *c == 126);
        if ok || (bad <= 3 && m.len() > 8 && digits) {
            calls += usize::from(ok);
            sign_used = sign;
            let end = (first + (at as f64 + 10.0 * 2.0 * m.len() as f64) * FS / BAUD) / FS;
            items.push(Item { t: end, out: Out::Line(format!("{}{}", describe(&m[1..]), if ok { "" } else { " (check failed)" })) });
        }
        at = (start + 20 * m.len() as i64).max(at as i64 + 10) as usize;
    }
    if checked == 0 {
        return None;
    }
    let quality = good as f32 / checked as f32;
    Some(Found {
        map: None,
        mode: "dsc",
        proved: calls > 0 || (quality > 0.8 && checked >= 30),
        quality,
        why: format!("{good} of {checked} symbols pass the check bits, {calls} full calls"),
        offset_hz: f,
        baud: BAUD,
        detail: format!("100 Bd, 170 Hz shift{}", if sign_used > 0.0 { ", inverted" } else { "" }),
        view: View::Eye,
        points: eye(&d, first, BAUD),
        items,
    })
}
