// made by CasualArclamp
//! Each mode through its own generator, clean and with noise and fading.

use decsig_dsp::{Rng, chan};
use decsig_modes::all;

/// These have no known frame, or no recording was available: "probable" at most.
const NO_PROOF: [&str; 5] = ["cis-40-5", "cis-81-81", "jorn", "sunflower", "jpn-ofdm-30"];

#[test]
fn each_mode_proves_its_own_signal() {
    let mut bad = vec![];
    for m in all() {
        let mut r = Rng::new(11);
        let x = (m.generate)(&mut r, 16.0);
        let y = chan::pass(&x, &chan::model("awgn").unwrap(), 15.0, 7.0, 4);
        match (m.test)(&y) {
            Some(f) if f.proved != NO_PROOF.contains(&m.id) && f.mode == m.id => {
                println!("{:12} {:5.2} {:6.1} Hz  {} | {}", m.id, f.quality, f.offset_hz, f.detail, f.why)
            }
            other => bad.push(format!("{}: {:?}", m.id, other.map(|f| (f.mode, f.proved, f.quality, f.why)))),
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn noise_has_no_name() {
    for seed in 0..3 {
        let mut r = Rng::new(seed);
        let x: Vec<_> = (0..192_000).map(|_| r.gauss()).collect();
        for m in all() {
            let f = (m.test)(&x);
            assert!(!f.as_ref().is_some_and(|f| f.proved), "{} on noise: {:?}", m.id, f.map(|f| f.why));
        }
    }
}

/// Teletype text through STANAG 4285: error correction, then the string search.
#[test]
fn stanag_4285_gives_the_text() {
    use decsig_modes::{Out, codes, mode};
    for seed in 1..5 {
        let mut r = Rng::new(seed);
        let m = mode("stanag-4285").unwrap();
        let x = (m.generate)(&mut r, 12.0);
        let y = chan::pass(&x, &chan::model("awgn").unwrap(), 8.0, 5.0, seed);
        let f = (m.test)(&y).unwrap();
        let data: Vec<u8> =
            f.items.iter().filter_map(|i| if let Out::Data(d) = &i.out { Some(d.clone()) } else { None }).flatten().collect();
        println!("{} data bits {}", f.detail, data.len());
        if f.detail.starts_with("8PSK") {
            assert!(data.is_empty());
        } else {
            let h = codes::strings(&data);
            assert!(h.iter().any(|h| h.text.contains("QUICK BROWN FOX JUMPS OVER THE LAZY DOG")), "{}: {h:?}", f.detail);
        }
    }
}
