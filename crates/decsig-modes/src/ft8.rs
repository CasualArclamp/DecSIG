// made by CasualArclamp
//! FT8: 79 symbols of 8 tones, 6.25 Bd, LDPC (174, 91) and a CRC of 14 bits.
//! Protocol: Franke, Somerville, Taylor, "The FT4 and FT8 Communication Protocols", QEX 2020.
//! The message packing follows ft8_lib (MIT, K. Goba).

use crate::fsk::tone_level;
use crate::tables::{FT8_CHECKS, FT8_GEN};
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, FS, Rng, cis, median, spec};
use std::f64::consts::TAU;

const COSTAS: [usize; 7] = [3, 1, 4, 0, 6, 5, 2];
const GRAY: [usize; 8] = [0, 1, 3, 2, 5, 6, 4, 7];
const BAUD: f64 = 6.25;
const SPS: usize = 1920;

fn crc14(msg: u128) -> u16 {
    // 77 bits, then zeros to 82 bits.
    let mut r = 0u32;
    for i in (0..82).rev() {
        let bit = if i >= 5 { (msg >> (i - 5) & 1) as u32 } else { 0 };
        let top = r >> 13 & 1 ^ bit;
        r = r << 1 & 0x3FFF;
        if top == 1 {
            r ^= 0x2757;
        }
    }
    r as u16
}

fn encode(msg: u128) -> Vec<u8> {
    let a = msg << 14 | u128::from(crc14(msg));
    let mut out: Vec<u8> = (0..91).rev().map(|i| (a >> i & 1) as u8).collect();
    // A generator row holds 91 bits at the top of 12 bytes.
    out.extend(FT8_GEN.iter().map(|g| ((g >> 5 & a).count_ones() & 1) as u8));
    out
}

pub fn tones(msg: u128) -> Vec<usize> {
    let c = encode(msg);
    let d: Vec<usize> = c.chunks_exact(3).map(|b| GRAY[usize::from(b[0] << 2 | b[1] << 1 | b[2])]).collect();
    [&COSTAS[..], &d[..29], &COSTAS, &d[29..], &COSTAS].concat()
}

const TOKENS: u32 = 2_063_592;
const HASHES: u32 = 4_194_304;
const GRIDS: u32 = 32_400;
const A1: &[u8] = b" 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";

fn pack_call(c: &str) -> u32 {
    if c == "CQ" {
        return 2;
    }
    // The digit is the third character: one space in front of a short prefix.
    let b = c.as_bytes();
    let s = if b.get(2).is_some_and(u8::is_ascii_digit) { c.to_string() } else { format!(" {c}") };
    let s = format!("{s:<6}");
    let at = |set: &[u8], i: usize| set.iter().position(|v| *v == s.as_bytes()[i]).unwrap_or(0) as u32;
    let l = b" ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut n = at(A1, 0);
    n = n * 36 + at(&A1[1..], 1);
    n = n * 10 + at(&A1[1..11], 2);
    for i in 3..6 {
        n = n * 27 + at(l, i);
    }
    n + TOKENS + HASHES
}

pub fn pack(to: &str, de: &str, grid: &str) -> u128 {
    let g = grid.as_bytes();
    let g = ((u32::from(g[0] - b'A') * 18 + u32::from(g[1] - b'A')) * 10 + u32::from(g[2] - b'0')) * 10 + u32::from(g[3] - b'0');
    u128::from(pack_call(to)) << 49 | u128::from(pack_call(de)) << 20 | u128::from(g) << 3 | 1
}

fn call(n: u32, suffix: bool, i3: u32) -> Option<String> {
    let l = |v: u32| if v == 0 { ' ' } else { (b'A' + v as u8 - 1) as char };
    Some(match n {
        0 => "DE".into(),
        1 => "QRZ".into(),
        2 => "CQ".into(),
        3..=1002 => format!("CQ {:03}", n - 3),
        1003..=532_443 => {
            let mut v = n - 1003;
            let mut s = vec![];
            for _ in 0..4 {
                s.push(l(v % 27));
                v /= 27;
            }
            format!("CQ {}", s.iter().rev().collect::<String>().trim())
        }
        _ if n < TOKENS => return None,
        _ if n < TOKENS + HASHES => "<...>".into(),
        _ => {
            let mut v = n - TOKENS - HASHES;
            let mut s = [' '; 6];
            for i in (3..6).rev() {
                s[i] = l(v % 27);
                v /= 27;
            }
            s[2] = (b'0' + (v % 10) as u8) as char;
            v /= 10;
            s[1] = A1[1 + (v % 36) as usize] as char;
            v /= 36;
            s[0] = *A1.get(v as usize)? as char;
            let c = s.iter().collect::<String>().trim().to_string();
            if suffix { c + if i3 == 2 { "/P" } else { "/R" } } else { c }
        }
    })
}

pub fn unpack(msg: u128) -> Option<String> {
    let i3 = (msg & 7) as u32;
    match i3 {
        1 | 2 => {
            let a = call((msg >> 49) as u32 & 0xFFF_FFFF, msg >> 48 & 1 == 1, i3)?;
            let b = call((msg >> 20) as u32 & 0xFFF_FFFF, msg >> 19 & 1 == 1, i3)?;
            let r = if msg >> 18 & 1 == 1 { "R" } else { "" };
            let g = (msg >> 3) as u32 & 0x7FFF;
            let e = match g {
                0..GRIDS => {
                    let c = |v: u32| (b'A' + v as u8) as char;
                    format!("{}{}{}{}{}", if r.is_empty() { "" } else { "R " }, c(g / 1800), c(g / 100 % 18), g / 10 % 10, g % 10)
                }
                _ => match g - GRIDS {
                    0 | 1 => String::new(),
                    2 => "RRR".into(),
                    3 => "RR73".into(),
                    4 => "73".into(),
                    v => format!("{r}{:+03}", v as i32 - 35),
                },
            };
            Some(format!("{a} {b} {e}").trim().to_string())
        }
        4 => {
            let mut n = (msg >> 7 & ((1 << 58) - 1)) as u64;
            let mut s = vec![];
            for _ in 0..11 {
                s.push(b" 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ/"[(n % 38) as usize]);
                n /= 38;
            }
            s.reverse();
            let c = String::from_utf8(s).ok()?.trim().to_string();
            let end = ["", " RRR", " RR73", " 73"][(msg >> 4 & 3) as usize];
            Some(if msg >> 3 & 1 == 1 {
                format!("CQ {c}")
            } else if msg >> 6 & 1 == 1 {
                format!("{c} <...>{end}")
            } else {
                format!("<...> {c}{end}")
            })
        }
        0 if msg >> 3 & 7 == 0 => {
            let mut n = msg >> 6;
            let mut s = vec![];
            for _ in 0..13 {
                s.push(b" 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ+-./?"[(n % 42) as usize]);
                n /= 42;
            }
            s.reverse();
            Some(String::from_utf8(s).ok()?.trim().to_string())
        }
        _ => Some(format!("Message type {i3}")),
    }
}

pub fn modulate(tones: &[usize], base: f64) -> Vec<C32> {
    // Gaussian frequency pulses, BT = 2.
    let n = tones.len() * SPS;
    let k = std::f64::consts::PI * (2.0 / 2f64.ln()).sqrt() * 2.0;
    let erf = |v: f64| {
        let t = 1.0 / (1.0 + 0.3275911 * v.abs());
        let y = 1.0 - t * (0.254829592 + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429)))) * (-v * v).exp();
        y * v.signum()
    };
    let pulse = |t: f64| 0.5 * (erf(k * (t + 0.5)) - erf(k * (t - 0.5)));
    let mut a = 0f64;
    (0..n)
        .map(|i| {
            let s = i as f64 / SPS as f64 - 0.5;
            let c = s.round() as i64;
            let f: f64 = (c - 1..=c + 1)
                .map(|j| tones[j.clamp(0, tones.len() as i64 - 1) as usize] as f64 * pulse(s - j as f64))
                .sum();
            a = (a + TAU * (base + f * BAUD) / FS) % TAU;
            cis(a)
        })
        .collect()
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    let n = (secs * FS) as usize;
    let mut x = vec![C32::ZERO; n];
    let mut at = 0;
    while at < n {
        let c = ["K1ABC", "DL1XYZ", "G4TST", "VK4AA"][r.below(4)];
        let g = ["FN42", "JO31", "IO91", "QG62"][r.below(4)];
        let s = modulate(&tones(pack("CQ", c, g)), -3.5 * BAUD);
        x[at..].iter_mut().zip(&s).for_each(|(a, b)| *a = *b);
        at += (15.0 * FS) as usize;
    }
    x
}

/// Sum-product decoder. Positive = 1.
fn ldpc(llr: &[f32; 174]) -> Option<u128> {
    let mut e = vec![[0f32; 7]; 83];
    for _ in 0..30 {
        let mut post = *llr;
        for (r, m) in FT8_CHECKS.iter().zip(&e) {
            for (b, v) in r.iter().zip(m).filter(|v| *v.0 > 0) {
                post[usize::from(*b) - 1] += v;
            }
        }
        let bit = |b: u8| post[usize::from(b) - 1] > 0.0;
        if FT8_CHECKS.iter().all(|r| r.iter().filter(|b| **b > 0 && bit(**b)).count() % 2 == 0) {
            let w = post[..91].iter().fold(0u128, |a, v| a << 1 | u128::from(*v > 0.0));
            let msg = w >> 14;
            return (msg != 0 && crc14(msg) == (w & 0x3FFF) as u16).then_some(msg);
        }
        for (r, m) in FT8_CHECKS.iter().zip(e.iter_mut()) {
            let t: Vec<f32> = r
                .iter()
                .zip(m.iter())
                .map(|(b, v)| if *b > 0 { (-(post[usize::from(*b) - 1] - v) / 2.0).tanh() } else { 1.0 })
                .collect();
            for i in 0..7 {
                if r[i] > 0 {
                    let p: f32 = t.iter().enumerate().filter(|v| v.0 != i).map(|v| v.1).product();
                    m[i] = -2.0 * p.clamp(-0.99999, 0.99999).atanh();
                }
            }
        }
    }
    None
}

const TIME: usize = 4;
const FREQ: usize = 2;

pub struct Message {
    pub start: f64,
    /// The lowest tone, Hz.
    pub hz: f64,
    pub sync: f32,
    pub text: String,
}

/// All messages of a signal, and the best sync value.
pub fn decode(x: &[C32]) -> (Vec<Message>, f32) {
    let n = SPS * FREQ;
    let hop = SPS / TIME;
    let steps = x.len() / hop;
    if steps < 79 * TIME {
        return (vec![], 0.0);
    }
    // Magnitude for each quarter symbol and each half tone.
    let mut g = vec![0f32; steps * n];
    let mut b = vec![C32::ZERO; n];
    for s in 0..steps {
        b.fill(C32::ZERO);
        let seg = &x[s * hop..(s * hop + SPS).min(x.len())];
        b[..seg.len()].copy_from_slice(seg);
        spec::fft(&mut b);
        for (i, v) in b.iter().enumerate() {
            g[s * n + (i + n / 2) % n] = v.norm();
        }
    }
    let floor = median(&mut g.clone()).max(1e-9);
    // A message can start before the recording: up to 12 symbols can be missing.
    let early = 12 * TIME as i64;
    let last = steps as i64 - 72 * TIME as i64;
    let tone = |s: i64, f: usize, k: usize| if (0..steps as i64).contains(&s) { g[s as usize * n + f + k * FREQ] } else { 0.0 };
    let mut c: Vec<(f32, i64, usize)> = vec![];
    for s0 in -early..last {
        for f in 0..n - 8 * FREQ {
            let (mut on, mut all) = (0f32, 0f32);
            for block in [0i64, 36, 72] {
                for (i, &t) in COSTAS.iter().enumerate() {
                    let s = s0 + (block + i as i64) * TIME as i64;
                    if s < 0 || s >= steps as i64 {
                        continue;
                    }
                    on += tone(s, f, t);
                    all += (0..7).map(|k| tone(s, f, k)).sum::<f32>();
                }
            }
            // The share of the energy in the sync tones; noise gives 1/7.
            let v = on / (all + 21.0 * floor).max(1e-9);
            if v > 0.20 {
                c.push((v, s0, f));
            }
        }
    }
    c.sort_by(|a, b| b.0.total_cmp(&a.0));
    let best = c.first().map_or(0.0, |v| v.0);
    let mut out: Vec<Message> = vec![];
    for &(v, s0, f) in c.iter().take(400) {
        let mut llr = [0f32; 174];
        for k in 0..58 {
            let s = s0 + (if k < 29 { 7 + k } else { 14 + k }) as i64 * TIME as i64;
            let m: Vec<f32> = (0..8).map(|i| tone(s, f, GRAY[i])).collect();
            for bit in 0..3 {
                let top = |want: usize| (0..8).filter(|i| i >> (2 - bit) & 1 == want).map(|i| m[i]).fold(0.0, f32::max);
                llr[3 * k + bit] = top(1) - top(0);
            }
        }
        let var = llr.iter().map(|v| v * v).sum::<f32>() / 174.0;
        let scale = (24.0 / var.max(1e-12)).sqrt();
        llr.iter_mut().for_each(|v| *v *= scale);
        let start = s0 as f64 * hop as f64 / FS;
        let hz = (f as f64 - (n / 2) as f64) * BAUD / FREQ as f64;
        if out.iter().any(|m| (m.hz - hz).abs() < 5.0 && (m.start - start).abs() < 0.5) {
            continue;
        }
        if let Some(text) = ldpc(&llr).and_then(unpack) {
            out.push(Message { start, hz, sync: v, text });
        }
    }
    (out, best)
}

pub fn test(x: &[C32]) -> Option<Found> {
    let (m, best) = decode(x);
    if m.is_empty() && best < 0.45 {
        return None;
    }
    let mid = m.iter().max_by(|a, b| a.sync.total_cmp(&b.sync)).map_or(0.0, |v| v.hz + 3.5 * BAUD);
    let start = m.first().map_or(0.0, |v| v.start);
    let d = tone_level(&decsig_dsp::lowpass(&decsig_dsp::mix(x, -mid, FS), 35.0, 60.0), 0.0, 7.0 * BAUD, BAUD);
    Some(Found {
        mode: "ft8",
        proved: !m.is_empty(),
        quality: if m.is_empty() { best } else { 1.0 },
        why: if m.is_empty() { "The Costas sync tones agree".into() } else { format!("{} messages with a correct CRC", m.len()) },
        offset_hz: mid,
        baud: BAUD,
        detail: "8 tones, 6.25 Hz apart, 6.25 Bd".into(),
        view: View::Eye,
        points: (0..d.len())
            .step_by(SPS / 12)
            .map(|n| Point { t: n as f64 / FS, v: C32::new(d[n], ((n as f64 / FS - start) * BAUD).rem_euclid(2.0) as f32) })
            .collect(),
        items: m.iter().map(|v| Item { t: v.start + 12.64, out: Out::Line(v.text.clone()) }).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip() {
        for (a, b, g) in [("CQ", "K1ABC", "FN42"), ("DL1XYZ", "G4TST", "IO91")] {
            assert_eq!(unpack(pack(a, b, g)).unwrap(), format!("{a} {b} {g}"));
        }
    }

    #[test]
    fn code_words_pass_the_checks() {
        let c = encode(pack("CQ", "K1ABC", "FN42"));
        assert!(FT8_CHECKS.iter().all(|r| r.iter().filter(|b| **b > 0 && c[usize::from(**b) - 1] == 1).count() % 2 == 0));
    }
}
