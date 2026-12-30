// made by CasualArclamp
//! Each mode through its own generator, clean and with noise and fading.

use decsig_dsp::{chan, Rng};
use decsig_modes::all;

#[test]
fn each_mode_proves_its_own_signal() {
    let mut bad = vec![];
    for m in all() {
        let mut r = Rng::new(11);
        let x = (m.generate)(&mut r, 16.0);
        let y = chan::pass(&x, &chan::model("awgn").unwrap(), 15.0, 7.0, 4);
        match (m.test)(&y) {
            Some(f) if f.proved && f.mode == m.id => println!("{:12} {:5.2} {:6.1} Hz  {} | {}", m.id, f.quality, f.offset_hz, f.detail, f.why),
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
