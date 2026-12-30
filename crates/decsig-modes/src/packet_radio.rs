// made by CasualArclamp
//! Packet radio (AX.25): frames between flags, NRZI, with a CRC. A correct CRC and
//! correct callsigns prove the name.

use crate::fsk::{clock, eye, find_pair, level};
use crate::{Found, Item, Out, View};
use decsig_dsp::{C32, FS, Rng, fsk};

fn crc(b: &[u8]) -> u16 {
    b.iter().fold(0xFFFF, |r, x| (0..8).fold(r ^ u16::from(*x), |r, _| if r & 1 == 1 { r >> 1 ^ 0x8408 } else { r >> 1 }))
}

/// A frame with a correct CRC: its end (samples), and its bytes without the CRC.
struct Frame {
    end: f64,
    bytes: Vec<u8>,
}

/// Bits with their times, from a clock that follows the changes of the tone.
fn bits(d: &[f32], baud: f64) -> Vec<(f64, bool)> {
    let step = baud / FS;
    let (mut phase, mut last, mut held) = (0.0f64, false, false);
    let mut out = vec![];
    for (n, v) in d.iter().enumerate() {
        let now = *v > 0.0;
        phase += step;
        if phase >= 0.5 {
            phase -= 1.0;
            // NRZI: no change is a 1.
            out.push((n as f64, now == held));
            held = now;
        }
        if now != last {
            // A change belongs in the middle between two bits.
            phase *= 0.7;
            last = now;
        }
    }
    out
}

/// Take the frames out of the bits.
fn frames(b: &[(f64, bool)]) -> Vec<Frame> {
    let mut out = vec![];
    let (mut cur, mut ones, mut open): (Vec<bool>, _, _) = (vec![], 0, false);
    for (t, b) in b {
        if *b {
            ones += 1;
            cur.push(true);
            if ones > 6 {
                open = false;
            }
            continue;
        }
        match ones {
            // Five ones: this 0 is a fill bit.
            5 => {}
            6 => {
                let n = cur.len().saturating_sub(7);
                if open && n % 8 == 0 && (17 * 8..400 * 8).contains(&n) {
                    let mut v: Vec<u8> = cur[..n].chunks(8).map(|c| c.iter().enumerate().map(|(i, b)| u8::from(*b) << i).sum()).collect();
                    if crc(&v) == 0xF0B8 {
                        v.truncate(v.len() - 2);
                        out.push(Frame { end: *t, bytes: v });
                    }
                }
                (cur, open) = (vec![], true);
            }
            _ => cur.push(false),
        }
        ones = 0;
        if cur.len() > 4000 {
            (cur, open) = (vec![], false);
        }
    }
    out
}

/// "FROM>TO,VIA: text". `None` = the addresses are not possible.
fn read(b: &[u8]) -> Option<String> {
    let mut calls = vec![];
    let mut rest = b;
    loop {
        let (a, r) = rest.split_at_checked(7)?;
        let name: String = a[..6].iter().map(|c| char::from(c >> 1)).collect();
        let name = name.trim_end();
        if name.is_empty() || a[..6].iter().any(|c| c & 1 == 1) || !name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) {
            return None;
        }
        let sub = a[6] >> 1 & 15;
        calls.push(if sub == 0 { name.to_string() } else { format!("{name}-{sub}") });
        rest = r;
        if a[6] & 1 == 1 {
            break;
        }
        if calls.len() > 9 {
            return None;
        }
    }
    let (control, rest) = rest.split_first()?;
    let from = calls.get(1)?.clone();
    calls.remove(1);
    let sort = match control & 0xEF {
        c if c & 1 == 0 => "",
        0x03 => "",
        0x2F => "connect",
        0x43 => "disconnect",
        0x63 => "agreed",
        0x0F => "not connected",
        c if c & 0x0F == 1 => "ready",
        c if c & 0x0F == 5 => "not ready",
        c if c & 0x0F == 9 => "repeat, please",
        _ => "control",
    };
    // The byte after the control byte names the protocol.
    let text: String = if sort.is_empty() {
        rest.get(1..)?.iter().map(|c| if (32..127).contains(c) { char::from(*c) } else { ' ' }).collect()
    } else {
        format!("[{sort}]")
    };
    Some(format!("{from}>{}: {}", calls.join(","), text.trim_end()))
}

fn test(x: &[C32], id: &'static str, baud: f64, shifts: &[f64]) -> Option<Found> {
    let one = |shift: f64| {
        let (centre, _) = find_pair(x, shift, baud, 1200.0)?;
        let d = level(x, centre, shift, baud);
        let mut all: Vec<(Frame, String)> = vec![];
        // A receiver can make one tone weaker, so the decision has three levels.
        for limit in [0.0, -0.25, 0.25] {
            let v: Vec<f32> = d.iter().map(|d| d - limit).collect();
            for f in frames(&bits(&v, baud)) {
                if all.iter().any(|a| (a.0.end - f.end).abs() < 0.1 * FS) {
                    continue;
                }
                if let Some(t) = read(&f.bytes) {
                    all.push((f, t));
                }
            }
        }
        all.sort_by(|a, b| a.0.end.total_cmp(&b.0.end));
        (!all.is_empty()).then_some((all, centre, shift, d))
    };
    let (all, centre, shift, d) = shifts.iter().filter_map(|s| one(*s)).max_by(|a, b| {
        // Equal counts: the correct shift gives the clearest tones.
        let clear = |d: &[f32]| d.iter().map(|v| v.abs()).sum::<f32>();
        a.0.len().cmp(&b.0.len()).then(clear(&a.3).total_cmp(&clear(&b.3)))
    })?;
    Some(Found {
        map: None,
        mode: id,
        proved: true,
        quality: 1.0,
        why: format!("{} frames with a correct CRC and callsigns", all.len()),
        offset_hz: centre,
        baud,
        detail: format!("AX.25 frames, FSK, {baud:.0} Bd, shift {shift:.0} Hz"),
        view: View::Eye,
        points: eye(&d, clock(&d, baud), baud),
        items: all.into_iter().map(|(f, t)| Item { t: f.end / FS, out: Out::Line(t) }).collect(),
    })
}

pub fn test_300(x: &[C32]) -> Option<Found> {
    test(x, "packet-300", 300.0, &[200.0])
}
pub fn test_1200(x: &[C32]) -> Option<Found> {
    test(x, "packet-1200", 1200.0, &[1000.0, 1200.0, 600.0])
}

fn call(c: &str, last: bool) -> impl Iterator<Item = u8> + '_ {
    c.bytes().chain(std::iter::repeat(b' ')).take(6).map(|b| b << 1).chain([0x60 | u8::from(last)])
}

fn make(r: &mut Rng, secs: f64, baud: f64, shift: f64) -> Vec<C32> {
    let total = (secs * FS) as usize;
    let mut x = vec![C32::ZERO; total];
    let mut at = r.below((0.2 * FS) as usize);
    let mut count = 1;
    while at < total {
        let mut b: Vec<u8> = call("CQ", false).chain(call("N0CALL", true)).chain([0x03, 0xF0]).collect();
        b.extend(format!("TEST {count} THE QUICK BROWN FOX").bytes());
        count += 1;
        let c = !crc(&b);
        b.extend(c.to_le_bytes());
        let flag = [0u8, 1, 1, 1, 1, 1, 1, 0];
        let mut s: Vec<u8> = flag.repeat(12);
        let mut ones = 0;
        for bit in b.iter().flat_map(|b| (0..8).map(move |i| b >> i & 1)) {
            s.push(bit);
            ones = if bit == 1 { ones + 1 } else { 0 };
            if ones == 5 {
                s.push(0);
                ones = 0;
            }
        }
        s.extend(flag.repeat(3));
        let mut high = false;
        let tones: Vec<f64> = s
            .iter()
            .map(|b| {
                high ^= *b == 0;
                if high { shift / 2.0 } else { -shift / 2.0 }
            })
            .collect();
        let y = fsk(&tones, baud);
        x[at..].iter_mut().zip(&y).for_each(|(o, v)| *o = *v);
        at += y.len() + (0.3 * FS) as usize + r.below((0.4 * FS) as usize);
    }
    x
}

pub fn generate_300(r: &mut Rng, secs: f64) -> Vec<C32> {
    make(r, secs, 300.0, 200.0)
}
pub fn generate_1200(r: &mut Rng, secs: f64) -> Vec<C32> {
    make(r, secs, 1200.0, 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::chan;

    #[test]
    fn packets_give_their_text() {
        for (make, test) in
            [(generate_300 as fn(&mut Rng, f64) -> Vec<C32>, test_300 as fn(&[C32]) -> Option<Found>), (generate_1200, test_1200)]
        {
            let y = chan::pass(&make(&mut Rng::new(2), 12.0), &chan::model("awgn").unwrap(), 14.0, 30.0, 5);
            let f = test(&y).unwrap();
            println!("{} | {} | {:.1}", f.detail, f.why, f.offset_hz);
            assert!(f.items.iter().any(|i| i.out == Out::Line("N0CALL>CQ: TEST 2 THE QUICK BROWN FOX".into())), "{:?}", f.items);
        }
    }

    #[test]
    fn a_wrong_bit_removes_the_frame() {
        let b: Vec<u8> = call("CQ", false).chain(call("N0CALL", true)).chain([0x03, 0xF0, b'A']).collect();
        assert_eq!(read(&b).unwrap(), "N0CALL>CQ: A");
        let mut all = b.clone();
        all.extend((!crc(&b)).to_le_bytes());
        assert_eq!(crc(&all), 0xF0B8);
        all[3] ^= 4;
        assert_ne!(crc(&all), 0xF0B8);
    }
}
