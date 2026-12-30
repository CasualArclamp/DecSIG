// made by CasualArclamp
//! Why does a mode fail? cargo run --example why -- MODE SNR CHANNEL
use decsig_dsp::{Rng, chan};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let m = decsig_modes::mode(&a[1]).unwrap();
    for seed in 0..6u64 {
        let mut r = Rng::new(seed * 7 + 1);
        let x = (m.generate)(&mut r, m.seconds.max(8.0) + 2.0);
        let y = chan::pass(&x, &chan::model(&a[3]).unwrap(), a[2].parse().unwrap(), r.unit() * 60.0 - 30.0, seed + 100);
        let e = decsig_engine::measure::measure(&y);
        let f = decsig_engine::identify::try_mode(&y, m.id, e.centre_hz, e.width_hz);
        let t = decsig_engine::identify(&y, &[0.0]);
        println!(
            "{:5.0} {:5.0} | {:?} | top {:?}",
            e.centre_hz,
            e.width_hz,
            f.map(|f| (f.proved, f.quality, f.detail, f.why)),
            t.top().map(|t| (&t.entry.id, t.state, &t.why))
        );
    }
}
