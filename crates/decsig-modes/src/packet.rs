// made by CasualArclamp
//! The packets of an HF e-mail link over the MIL-STD-188-110 serial modem. The layout is
//! from real signals, not from a document:
//!
//! - All bytes go out low bit first. A packet starts with 5C 5C 5C 93 and has 68 bytes.
//! - Byte 4 is the type. Byte 5 is the sender, and byte 21 is the receiver.
//! - A packet of type 3A has data frames after it. Each has 65 bytes: 11, the number of
//!   frames that follow, the place in the message (3 bytes), 56 bytes of the message, and
//!   a check of 4 bytes with an unknown rule.
//! - The message has the addresses, and then the mail as gzip data.

const SYNC: [u8; 4] = [0x5C, 0x5C, 0x5C, 0x93];
const HEAD: usize = 68;
const FRAME: usize = 65;
const PART: usize = 56;

fn bytes(bits: &[u8]) -> Vec<u8> {
    bits.chunks_exact(8).map(|c| c.iter().enumerate().map(|(i, b)| b << i).sum()).collect()
}

/// The places of the packets. A few wrong bits are permitted, because bytes 7 to 20 are
/// always zero and help to find the place.
fn starts(bits: &[u8]) -> Vec<usize> {
    let sync: Vec<u8> = SYNC.iter().flat_map(|b| (0..8).map(move |i| b >> i & 1)).collect();
    let mut out: Vec<usize> = vec![];
    let ones = |b: &[u8]| b.iter().filter(|b| **b == 1).count();
    let wrong = |w: &[u8]| w.iter().zip(&sync).filter(|(a, b)| a != b).count() + ones(&w[56..168]);
    // The first bytes of a transmission can be lost. A mail packet also shows its zeros,
    // its type and its first data frame.
    let mail = |i: usize, w: &[u8]| {
        let byte = |b: &[u8]| b.iter().take(8).enumerate().map(|(i, b)| b << i).sum::<u8>();
        ones(&w[56..168]) <= 2
            && byte(&w[32..]) == 0x3A
            && ones(&w[..32]) >= 10
            && bits.get(i + 8 * HEAD..).is_some_and(|f| byte(f) == 0x11)
    };
    for (i, w) in bits.windows(168).enumerate() {
        if out.last().is_some_and(|o| i < o + 8 * HEAD - 16) {
            continue;
        }
        if mail(i, w) {
            out.push(i);
        } else if wrong(w) <= 12 && w.iter().zip(&sync).filter(|(a, b)| a != b).count() <= 5 {
            out.push((i..(i + 9).min(bits.len() - 167)).min_by_key(|&k| wrong(&bits[k..k + 168])).unwrap_or(i));
        }
    }
    out
}

/// The place of the gzip head. The link sends no file name and no time, so the first 9
/// bytes are known, and some wrong bits are permitted.
fn zip_start(m: &[u8]) -> Option<usize> {
    let wrong = |w: &[u8]| w.iter().zip([0x1F, 0x8B, 0x08, 0, 0, 0, 0, 0, 0]).map(|(a, b)| (a ^ b).count_ones()).sum::<u32>();
    (0..m.len().saturating_sub(12)).map(|i| (wrong(&m[i..i + 9]), i)).min().filter(|v| v.0 <= 8).map(|v| v.1)
}

/// Gives the text up to the first error, and true when all of it is correct.
fn unzip(data: &[u8]) -> Option<(String, bool)> {
    // The head has 10 bytes.
    if data.len() < 12 {
        return None;
    }
    let mut z = flate2::Decompress::new(false);
    let mut out: Vec<u8> = Vec::with_capacity(4096);
    let mut good = false;
    // Byte by byte, so that an error does not remove the text before it.
    for b in &data[10..] {
        out.reserve(1024);
        match z.decompress_vec(std::slice::from_ref(b), &mut out, flate2::FlushDecompress::None) {
            Ok(flate2::Status::StreamEnd) => {
                let tail = data.get(10 + z.total_in() as usize..)?;
                let mut crc = flate2::Crc::new();
                crc.update(&out);
                good = tail.get(..4).is_some_and(|t| t == crc.sum().to_le_bytes());
                break;
            }
            Ok(_) if out.len() < 1 << 20 => {}
            _ => break,
        }
    }
    let text: String = out.iter().map(|b| char::from(*b)).filter(|c| !c.is_control() || *c == '\n' || *c == '\t').collect();
    (!text.is_empty()).then_some((text, good))
}

fn letter(b: u8) -> String {
    if b.is_ascii_graphic() { char::from(b).to_string() } else { "all or unknown".into() }
}

/// Read the packets: a note about them, and their text.
pub fn read(bits: &[u8]) -> Option<(String, String)> {
    let all = starts(bits);
    let (mut text, mut mails) = (String::new(), 0);
    for (i, at) in all.iter().enumerate() {
        let end = all.get(i + 1).copied().unwrap_or(bits.len());
        let b = bytes(&bits[*at..end]);
        if b.len() < HEAD - 4 {
            continue;
        }
        let link = if b[5] == 0xFE { String::new() } else { format!(", {} to {}", letter(b[5]), letter(b[21])) };
        text += &format!("[Packet type {:02X}{link}]\n", b[4]);
        if b[4] != 0x3A || b.len() <= HEAD {
            continue;
        }
        let message: Vec<u8> = b[HEAD..].chunks(FRAME).flat_map(|f| f.iter().skip(5).take(PART).copied()).collect();
        if let Some(z) = zip_start(&message) {
            // Text needs some length: an error in the first bytes stops all of it.
            let Some((t, good)) = unzip(&message[z..]).filter(|v| v.1 || v.0.len() > 40) else {
                text += "[gzip text with errors near its start: not readable]\n";
                continue;
            };
            mails += 1;
            text += t.trim_end();
            text += if good { "\n[The check of the text is correct]\n" } else { "\n[The text has errors, or it is not complete]\n" };
        }
    }
    let n = text.matches("[Packet type").count();
    (n > 0).then(|| (format!("{n} HF mail packets, {mails} with gzip text"), text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn send(text: &str) -> Vec<u8> {
        let mut z = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
        z.write_all(text.as_bytes()).unwrap();
        let mut m = b"A@A.example B@B.example".to_vec();
        m.extend(z.finish().unwrap());
        let mut b = SYNC.to_vec();
        b.resize(HEAD, 0);
        (b[4], b[5], b[21]) = (0x3A, b'A', b'B');
        let n = m.len().div_ceil(PART);
        for (i, p) in m.chunks(PART).enumerate() {
            b.extend([0x11, (n - i) as u8]);
            b.extend(&((i * PART) as u32).to_le_bytes()[..3]);
            b.extend(p);
            b.resize(HEAD + FRAME * (i + 1), 0);
        }
        b.iter().flat_map(|b| (0..8).map(move |i| b >> i & 1)).collect()
    }

    #[test]
    fn a_mail_gives_its_text() {
        let text = "Subject: test\n\nTHE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 0123456789\n";
        let mut bits = vec![1, 0, 0, 1, 1];
        bits.extend(send(text));
        let (note, got) = read(&bits).unwrap();
        println!("{note}\n{got}");
        assert!(got.contains(text.trim()) && got.contains("A to B") && got.contains("is correct"));
        // One wrong bit: the check shows it.
        let n = bits.len();
        bits[n * 2 / 3] ^= 1;
        let (_, got) = read(&bits).unwrap();
        assert!(got.contains("A to B") && !got.contains("is correct"), "{got}");
    }

    /// Zeros next to random bits look like the empty part of a packet.
    #[test]
    fn zeros_are_not_a_packet() {
        let mut r = decsig_dsp::Rng::new(9);
        let bits: Vec<u8> = (0..60_000).map(|i| if i % 400 < 150 { 0 } else { r.bit() }).collect();
        assert_eq!(read(&bits), None);
    }

    #[test]
    fn other_bits_have_no_packet() {
        let mut r = decsig_dsp::Rng::new(4);
        let noise: Vec<u8> = (0..20_000).map(|_| r.bit()).collect();
        assert!(read(&noise).is_none() && read(&[0; 5000]).is_none() && read(&[]).is_none());
    }
}
