// made by CasualArclamp
//! Error correction that more than one mode uses.

/// CRC-16 of HDLC (reflected 0x1021), start 0xFFFF, inverted at the end.
pub fn crc16(data: &[u8]) -> u16 {
    let mut c = 0xFFFFu16;
    for &b in data {
        c ^= u16::from(b);
        for _ in 0..8 {
            c = if c & 1 == 1 { (c >> 1) ^ 0x8408 } else { c >> 1 };
        }
    }
    !c
}

const POLY: [u8; 2] = [0x6D, 0x4F];

fn out(state: usize, bit: usize) -> [u8; 2] {
    // The newest bit is the least significant one of the register.
    let r = (state << 1 | bit) as u8;
    POLY.map(|p| (r & p).count_ones() as u8 & 1)
}

/// Rate 1/2, constraint length 7 (0x6D, 0x4F). The register starts at 0.
pub fn conv_encode(bits: &[u8]) -> Vec<u8> {
    let mut s = 0usize;
    bits.iter()
        .flat_map(|&b| {
            let o = out(s, b as usize);
            s = (s << 1 | b as usize) & 63;
            o
        })
        .collect()
}

/// Soft Viterbi decoder for [`conv_encode`]. A positive value is a likely 1.
/// Gives the bits and the share of the soft weight that agrees with them (0.5 to 1).
pub fn viterbi(soft: &[f32]) -> (Vec<u8>, f32) {
    let mut m = [-1e9f32; 64];
    m[0] = 0.0;
    decode(soft, m)
}

/// The same for bits from the middle of a message: the first state is not known.
pub fn viterbi_open(soft: &[f32]) -> (Vec<u8>, f32) {
    decode(soft, [0.0; 64])
}

/// The same for a block that ends in the state in which it starts.
pub fn viterbi_ring(soft: &[f32]) -> (Vec<u8>, f32) {
    let wrap = 192.min(soft.len());
    let long: Vec<f32> = soft[soft.len() - wrap..].iter().chain(soft).chain(&soft[..wrap]).copied().collect();
    let (b, agree) = viterbi_open(&long);
    (b[wrap / 2..][..soft.len() / 2].to_vec(), agree)
}

/// How strongly the bits follow the parity rule of the code: about 0 for other bits.
/// The value is in standard deviations of random bits.
pub fn parity(code: &[f32]) -> f32 {
    let n = code.len() / 2;
    if n < 40 {
        return 0.0;
    }
    let mut sum = 0.0;
    for k in 6..n {
        let mut good = true;
        // A code word times the other polynomial gives the same sum.
        for i in 0..7 {
            good ^= POLY[1] >> i & 1 == 1 && code[2 * (k - i)] > 0.0;
            good ^= POLY[0] >> i & 1 == 1 && code[2 * (k - i) + 1] > 0.0;
        }
        sum += if good { 1.0 } else { -1.0 };
    }
    sum / ((n - 6) as f32).sqrt()
}

fn decode(soft: &[f32], mut m: [f32; 64]) -> (Vec<u8>, f32) {
    let n = soft.len() / 2;
    let mut from = vec![[0u8; 64]; n];
    let outs: Vec<[[u8; 2]; 2]> = (0..64).map(|s| [out(s, 0), out(s, 1)]).collect();
    for (k, f) in from.iter_mut().enumerate() {
        let (a, b) = (soft[2 * k], soft[2 * k + 1]);
        let w = [[-a - b, -a + b], [a - b, a + b]];
        let mut next = [-1e30f32; 64];
        for s in 0..64 {
            for bit in 0..2 {
                let o = outs[s][bit];
                let v = m[s] + w[o[0] as usize][o[1] as usize];
                let t = (s << 1 | bit) & 63;
                if v > next[t] {
                    next[t] = v;
                    f[t] = (s >> 5) as u8;
                }
            }
        }
        m = next;
    }
    let mut s = (0..64).max_by(|&a, &b| m[a].total_cmp(&m[b])).unwrap();
    let total: f32 = soft[..2 * n].iter().map(|v| v.abs()).sum::<f32>().max(1e-9);
    let agree = 0.5 + 0.5 * m[s] / total;
    let mut bits = vec![0u8; n];
    for k in (0..n).rev() {
        bits[k] = (s & 1) as u8;
        s = (s >> 1) | (from[k][s] as usize) << 5;
    }
    (bits, agree)
}

const GOLAY: u32 = 0b1010_1110_0011;

/// The 12 check bits of the Golay (24, 12) code of MIL-STD-188-141.
pub fn golay_parity(d: u16) -> u16 {
    let mut r = u32::from(d) << 11;
    for i in (11..23).rev() {
        if r >> i & 1 == 1 {
            r ^= GOLAY << (i - 11);
        }
    }
    let w = u32::from(d) << 11 | r;
    (r << 1 | (w.count_ones() & 1)) as u16
}

/// The nearest code word: its data and the number of wrong bits.
pub fn golay_decode(w: u32) -> (u16, u32) {
    // For each difference of the parity: the smallest number of wrong bits, and the data
    // bits of each pattern with this number.
    static WRONG: std::sync::OnceLock<Vec<(u32, Vec<u16>)>> = std::sync::OnceLock::new();
    let wrong = WRONG.get_or_init(|| {
        let mut t = vec![(9, vec![]); 4096];
        for e in (0..1u32 << 24).filter(|e| e.count_ones() <= 4) {
            let (d, n) = ((e >> 12) as u16, e.count_ones());
            let t = &mut t[usize::from((e & 0xFFF) as u16 ^ golay_parity(d))];
            if n < t.0 {
                *t = (n, vec![]);
            }
            if n == t.0 {
                t.1.push(d);
            }
        }
        t
    });
    let d = (w >> 12 & 0xFFF) as u16;
    let (n, v) = &wrong[usize::from((w & 0xFFF) as u16 ^ golay_parity(d))];
    (v.iter().map(|e| d ^ e).min().unwrap_or(d), *n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::Rng;

    #[test]
    fn crc_check_value() {
        assert_eq!(crc16(b"123456789"), 0x906E);
    }

    #[test]
    fn golay_finds_the_nearest_word() {
        let words: Vec<u32> = (0..4096u32).map(|d| d << 12 | u32::from(golay_parity(d as u16))).collect();
        let mut r = Rng::new(6);
        for _ in 0..3000 {
            let w = r.next_u64() as u32 & 0xFF_FFFF;
            let (d, e) = words.iter().enumerate().map(|(d, c)| (d, (c ^ w).count_ones())).min_by_key(|v| v.1).unwrap();
            assert_eq!(golay_decode(w), (d as u16, e));
        }
    }

    #[test]
    fn viterbi_corrects_errors() {
        let mut r = Rng::new(5);
        let mut bits: Vec<u8> = (0..400).map(|_| r.bit()).collect();
        bits.extend([0; 6]);
        let mut soft: Vec<f32> = conv_encode(&bits).iter().map(|&b| f32::from(b) * 2.0 - 1.0).collect();
        for i in (0..soft.len()).step_by(17) {
            soft[i] = -soft[i];
        }
        assert_eq!(viterbi(&soft).0, bits);
    }

    #[test]
    fn golay_has_distance_8() {
        let min = (1..4096u32).map(|d| (d << 12 | u32::from(golay_parity(d as u16))).count_ones()).min();
        assert_eq!(min, Some(8));
        let w = 0xABC << 12 | u32::from(golay_parity(0xABC));
        assert_eq!(golay_decode(w ^ 0x80_4001), (0xABC, 3));
    }
}
