// made by CasualArclamp
//! High Frequency Data Link (ARINC 635, ICAO Annex 10): 1800 Bd PSK in frames.
//! The sequences and the frame layout follow dumphfdl (GPL-3.0-or-later, T. Lemiech).

use crate::fec::{conv_encode, crc16, viterbi};
use crate::fleet::{self, Plane, STATIONS};
use crate::rls::{Rls, psk, refine, search, slice, soft};
use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, FS, Rng, mix, resample, shape};

const BAUD: f64 = 1800.0;
const A: [u8; 16] = [0x5B, 0xBC, 0x74, 0x57, 0x03, 0xD9, 0x89, 0x39, 0xF2, 0x08, 0xD5, 0x36, 0x94, 0x2C, 0x32, 0xFE];
/// The sequence M1, one bit in each character.
const M1: &[u8; 127] =
    b"0111011011110100010110010111110001000000110011011000111001110101110000100110000010101011010010010100111100100011010100001111111";
const SHIFTS: [usize; 8] = [72, 82, 113, 123, 61, 103, 93, 9];
const T: u16 = 0x9AF;
const PREAMBLE: usize = 127 * 3 + 15 + 135;

/// (bits a symbol, data segments, repeats of each code bit, interleaver column step)
const KINDS: [(usize, usize, usize, usize); 8] =
    [(1, 72, 2, 17), (1, 72, 1, 17), (2, 72, 1, 17), (3, 72, 1, 17), (1, 168, 2, 23), (1, 168, 1, 23), (2, 168, 1, 23), (3, 168, 1, 23)];

fn sign(b: bool) -> C32 {
    C32::new(if b { -1.0 } else { 1.0 }, 0.0)
}

fn a_seq() -> Vec<C32> {
    (0..127).map(|i| sign(A[i / 8] >> (7 - i % 8) & 1 == 1)).collect()
}

fn m_seq(kind: usize, n: usize) -> Vec<C32> {
    (0..n).map(|j| sign(M1[(SHIFTS[kind] + j) % 127] == b'1')).collect()
}

fn t_seq() -> Vec<C32> {
    (0..15).rev().map(|i| sign(T >> i & 1 == 1)).collect()
}

fn preamble(kind: usize) -> Vec<C32> {
    let mut v = [a_seq(), a_seq(), m_seq(kind, 142)].concat();
    (0..9).for_each(|_| v.extend(t_seq()));
    v
}

/// 120 bits that turn data symbols by half a circle.
fn scrambler() -> Vec<bool> {
    let mut s = 0x4D4Bu32;
    (0..120)
        .map(|_| {
            let b = (s & 0x4001).count_ones() & 1;
            s = (s << 1 | b) & 0x7FFF;
            b == 1
        })
        .collect()
}

/// The place (row, column) of each bit on the air, and the order of the decoder.
fn interleaver(kind: usize) -> (Vec<usize>, Vec<usize>) {
    let (bits, seg, _, step) = KINDS[kind];
    let n = seg * 30 * bits;
    let cols = n / 40;
    let (mut r, mut c) = (0, 0i64);
    let push = (0..n)
        .map(|_| {
            let at = r * cols + c as usize;
            r += 1;
            if r == 40 {
                r = 0;
                c += 1;
            }
            c -= step as i64;
            if c < 0 {
                c += cols as i64;
            }
            // The column can pass the end by one when the row starts again.
            c %= cols as i64;
            at
        })
        .collect();
    let (mut r, mut c) = (0, 0);
    let pop = (0..n)
        .map(|_| {
            let at = r * cols + c;
            r = (r + 9) % 40;
            if r == 0 {
                c += 1;
            }
            at
        })
        .collect();
    (push, pop)
}

fn frame(kind: usize, pdu: &[u8]) -> Vec<C32> {
    let (bits, seg, rep, _) = KINDS[kind];
    let n = seg * 30 * bits;
    let mut data: Vec<u8> = pdu.iter().flat_map(|b| (0..8).map(move |i| b >> i & 1)).collect();
    data.resize(n / rep / 2, 0);
    let code: Vec<u8> = conv_encode(&data).into_iter().flat_map(|b| std::iter::repeat_n(b, rep)).collect();
    let (push, pop) = interleaver(kind);
    let mut table = vec![0u8; n];
    pop.iter().zip(&code).for_each(|(p, b)| table[*p] = *b);
    let air: Vec<u8> = push.iter().map(|p| table[*p]).collect();
    let scr = scrambler();
    let mut out = vec![C32::ONE; 448];
    out.extend(preamble(kind));
    let m = 1 << bits;
    for (k, b) in air.chunks_exact(bits).enumerate() {
        let g = b.iter().fold(0usize, |a, b| a << 1 | usize::from(*b));
        let p = (0..m).find(|p| p ^ p >> 1 == g).unwrap();
        out.push(psk(p, m) * sign(scr[k % 120]));
        if k % 30 == 29 {
            out.extend(t_seq());
        }
    }
    out
}

/// A ground-station squitter with a correct check sum.
fn squitter(r: &mut Rng) -> Vec<u8> {
    let mut p = vec![0u8; 64];
    p.iter_mut().for_each(|b| *b = r.below(256) as u8);
    p[0] &= 0xFE;
    p[1] = [1, 2, 3, 5, 7, 13, 17][r.below(7)];
    let c = crc16(&p);
    p.extend(c.to_le_bytes());
    p
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    let n = (secs * BAUD) as usize;
    let mut s = vec![];
    while s.len() < n {
        let kind = r.below(4);
        let p = squitter(r);
        s.extend(frame(kind, &p));
        s.extend(std::iter::repeat_n(C32::ZERO, 200));
    }
    s.truncate(n);
    shape(&s, BAUD, 0.31)
}

fn station(id: u8) -> String {
    let name = STATIONS.iter().find(|s| s.0 == id);
    name.map_or_else(|| format!("ground station {id}"), |s| format!("{} ({id})", s.1))
}

fn acars(d: &[u8]) -> Option<String> {
    let at = d.iter().position(|b| b & 0x7F == 1)?;
    let t: Vec<u8> = d[at + 1..].iter().map(|b| b & 0x7F).collect();
    let t = t.get(1..)?;
    let reg: String = t.get(..7)?.iter().map(|b| *b as char).filter(|c| c.is_ascii_graphic() && *c != '.').collect();
    let label: String = t.get(8..10)?.iter().map(|b| if b.is_ascii_graphic() { *b as char } else { '_' }).collect();
    let body: String = t
        .iter()
        .skip_while(|b| **b != 2)
        .skip(1)
        .take_while(|b| **b != 3 && **b != 0x17)
        .map(|b| if (32..127).contains(b) { *b as char } else { ' ' })
        .collect();
    Some(format!("ACARS {reg} label {label}: {}", body.trim()))
}

/// The text of a data unit when its check sum is correct.
fn describe(b: &[u8]) -> Option<Vec<Out>> {
    let ok = |n: usize| b.len() >= n + 2 && crc16(&b[..n]).to_le_bytes() == b[n..n + 2];
    if b[0] & 1 == 0 {
        return ok(64).then(|| vec![Out::Line(format!("Squitter from {}", station(b[1] & 0x7F)))]);
    }
    let down = b[0] & 2 != 0;
    // The number of the aircraft and the size, for each data unit.
    let mut sizes: Vec<(u8, u8)> = vec![];
    let hdr = if down {
        let n = usize::from(b[0] >> 2 & 0xF);
        sizes.extend(b.get(6..6 + n)?.iter().map(|s| (b[2], *s)));
        6 + n
    } else {
        let mut h = 2;
        for _ in 0..(b[0] >> 4 & 7) + 1 {
            let n = usize::from(b.get(h + 1)? >> 4);
            sizes.extend(b.get(h + 2..h + 2 + n)?.iter().map(|s| (b[h], *s)));
            h += 2 + n;
        }
        h
    };
    if !ok(hdr) {
        return None;
    }
    let head =
        if down { format!("Aircraft {} to {}", b[2], station(b[1] & 0x7F)) } else { format!("{} to aircraft", station(b[1] & 0x7F)) };
    let mut planes = vec![];
    let mut at = hdr + 2;
    let mut out = vec![];
    for (link, s) in sizes {
        // A size octet holds the length less 1. The unit ends with its own check sum.
        let end = at + usize::from(s) + 1;
        let Some(d) = b.get(at..end) else { break };
        at = end;
        if d.len() < 4 || crc16(&d[..d.len() - 2]).to_le_bytes() != d[d.len() - 2..] {
            continue;
        }
        let d = &d[..d.len() - 2];
        // 255 = the aircraft has no number yet.
        let mut plane = Plane { station: b[1] & 0x7F, link: Some(link).filter(|l| *l != 255), ..Default::default() };
        fleet::read(d, down, &mut plane);
        let more = fleet::text(&plane);
        let more = if more.is_empty() { more } else { format!(", {more}") };
        let line = match d[0] {
            0x0D | 0x1D => match acars(&d[1..]) {
                Some(a) if d.get(2) == Some(&0xFF) => a,
                _ if plane.at.is_some() || !plane.flight.is_empty() => format!("report{more}"),
                _ => format!("data, {} bytes", d.len() - 1),
            },
            0x2F => format!("log-on denied{more}"),
            0x3F => format!("log-off request{more}"),
            0x4F => format!("log-on resume{more}"),
            0x5F => format!("log-on resume confirm{more}"),
            0x8F | 0xBF => format!("log-on request{more}"),
            0x9F => format!("log-on confirm{more}"),
            t => format!("unit type {t:02X}"),
        };
        // The fields have their own columns.
        plane.what = line.strip_suffix(more.as_str()).unwrap_or(&line).into();
        out.push(format!("{head}, {line}"));
        planes.push(Out::Plane(Box::new(plane)));
    }
    if out.is_empty() {
        out.push(head);
    }
    Some(out.into_iter().map(Out::Line).chain(planes).collect())
}

struct Frame {
    kind: usize,
    points: Vec<Point>,
    lines: Option<Vec<Out>>,
    snr: f32,
}

fn receive(x: &[C32], start: usize, hz: f64, t0: f64) -> Frame {
    let hz = refine(&x[..(start + 762).min(x.len())], &a_seq(), BAUD, start, 254, hz);
    let y = mix(x, -hz, 2.0 * BAUD);
    let g = decsig_dsp::power(&y[start..(start + 762).min(y.len())]).sqrt().max(1e-9).recip();
    let y: Vec<C32> = y.iter().map(|v| v * g).collect();
    // The kind: the shift of M1 that fits best with a filter from the two A sequences.
    let mut q = Rls::new(8, 0, 0.999);
    let known: Vec<C32> = [a_seq(), a_seq()].concat();
    for _ in 0..2 {
        for (k, want) in known.iter().enumerate() {
            let v = q.output(&y, (start + 2 * k) as i64, |_| C32::ZERO);
            q.learn(v, *want);
        }
    }
    let m: Vec<C32> = (0..127).map(|k| q.output(&y, (start + 2 * (254 + k)) as i64, |_| C32::ZERO)).collect();
    let fit = |kind: usize| m_seq(kind, 127).iter().zip(&m).map(|(a, b)| b * a.conj()).sum::<C32>().norm();
    let kind = (0..8).max_by(|&a, &b| fit(a).total_cmp(&fit(b))).unwrap();
    let (bits, seg, rep, _) = KINDS[kind];
    let set = 1 << bits;
    let pre = preamble(kind);
    let (t, scr) = (t_seq(), scrambler());
    let mut q = Rls::new(8, 3, 0.985);
    let total = PREAMBLE + seg * 45;
    let mut dec = vec![C32::ZERO; total];
    let (mut points, mut air) = (vec![], vec![]);
    let (mut err, mut count) = (0f32, 0f32);
    for pass in 0..2 {
        // Pass 0 trains on the preamble only.
        for k in 0..if pass == 0 { PREAMBLE } else { total } {
            let at = start + 2 * k;
            if at + 1 >= y.len() {
                break;
            }
            let v = q.output(&y, at as i64, |i| if k >= i { dec[k - i] } else { C32::ZERO });
            let want = if k < PREAMBLE {
                pre[k]
            } else {
                let (s, i) = ((k - PREAMBLE) / 45, (k - PREAMBLE) % 45);
                if i >= 30 {
                    t[i - 30]
                } else {
                    let turn = sign(scr[(s * 30 + i) % 120]);
                    let z = v * turn;
                    points.push(Point { t: t0 + at as f64 / (2.0 * BAUD), v: z });
                    air.extend(soft(z, bits));
                    psk(slice(z, set), set) * turn
                }
            };
            if pass == 1 {
                err += (v - want).norm_sqr();
                count += 1.0;
            }
            dec[k] = want;
            q.learn(v, want);
        }
    }
    let (push, pop) = interleaver(kind);
    let lines = (air.len() == push.len()).then(|| {
        let mut table = vec![0f32; air.len()];
        push.iter().zip(&air).for_each(|(p, v)| table[*p] = *v);
        let code: Vec<f32> = pop.chunks_exact(rep).map(|p| p.iter().map(|p| table[*p]).sum()).collect();
        let (bits, _) = viterbi(&code);
        let bytes: Vec<u8> = bits.chunks_exact(8).map(|c| c.iter().enumerate().map(|(i, b)| b << i).sum()).collect();
        describe(&bytes)
    });
    Frame { kind, points, lines: lines.flatten(), snr: -10.0 * (err / count.max(1.0)).max(1e-6).log10() }
}

pub fn test(x: &[C32]) -> Option<Found> {
    let y = resample(x, FS, 2.0 * BAUD, 1200.0, 300.0);
    let s = search(&y, &a_seq(), BAUD, 120.0, 4.0);
    // The sequence A comes two times: 254 half symbols apart.
    let mut hits: Vec<(f32, usize, f64)> = vec![];
    for f in &s {
        for i in 0..f.hit.len().saturating_sub(254) {
            let v = f.hit[i].min(f.hit[i + 254]);
            if v > 0.13 {
                hits.push((v, i, f.hz));
            }
        }
    }
    hits.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut starts: Vec<(f32, usize, f64)> = vec![];
    for h in hits {
        if starts.iter().all(|s| s.1.abs_diff(h.1) > 3000) {
            starts.push(h);
        }
    }
    starts.sort_by_key(|s| s.1);
    let top = starts.iter().map(|s| s.0).fold(0.0, f32::max);
    let frames: Vec<(f64, Frame)> = starts.iter().map(|s| (s.1 as f64 / (2.0 * BAUD), receive(&y, s.1, s.2, 0.0))).collect();
    let good = frames.iter().filter(|f| f.1.lines.is_some()).count();
    let first = starts.first()?;
    let rate = |k: usize| [300, 600, 1200, 1800][k % 4];
    let kinds: Vec<String> = frames.iter().map(|f| rate(f.1.kind).to_string()).collect();
    let snr = frames.iter().map(|f| f.1.snr).fold(-99.0, f32::max);
    Some(Found {
        map: None,
        mode: "hfdl",
        proved: good > 0 || top > 0.22,
        quality: (top * 2.0).min(1.0).max(if good > 0 { 0.9 } else { 0.0 }),
        why: format!("{} preambles found, {good} frames with a correct check sum", frames.len()),
        offset_hz: first.2,
        baud: BAUD,
        detail: format!("{} bit/s, symbol SNR {snr:.0} dB", kinds.join(", ")),
        view: View::Constellation,
        points: frames.iter().flat_map(|f| f.1.points.iter().copied()).collect(),
        items: frames
            .iter()
            .flat_map(|(t, f)| {
                let t = t + (PREAMBLE + KINDS[f.kind].1 * 45) as f64 / BAUD;
                f.lines.iter().flatten().map(move |l| Item { t, out: l.clone() })
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interleaver_uses_each_place_once() {
        for k in 0..8 {
            let (mut a, mut b) = interleaver(k);
            a.sort_unstable();
            b.sort_unstable();
            assert!(a.iter().enumerate().all(|(i, v)| i == *v), "push {k}");
            assert!(b.iter().enumerate().all(|(i, v)| i == *v), "pop {k}");
        }
    }
}
