// made by CasualArclamp
//! Reads the HomePlug headers of an RTL-SDR recording: FILE.u8 CENTRE_MHZ [RATE]
use decsig_dsp::C32;
use decsig_modes::homeplug::Reader;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = std::fs::read(&a[1]).unwrap();
    let (centre, rate) = (a[2].parse::<f64>().unwrap() * 1e6, a.get(3).map_or(2.4e6, |v| v.parse().unwrap()));
    let x: Vec<C32> = d.chunks_exact(2).map(|c| C32::new(f32::from(c[0]) - 127.4, f32::from(c[1]) - 127.4)).collect();
    let mut r = Reader::default();
    for (i, x) in x.chunks_exact((rate / 2.0) as usize).enumerate() {
        let clock = std::time::Instant::now();
        let s = r.read(x, rate, centre, i as f64 * 0.5).unwrap_or_default();
        let count = |k: &str| s.headers.iter().filter(|h| h.kind.name() == k).count();
        println!(
            "{:.1} s: {} starts, {} headers ({} data, {} ack, {} beacon), {:.0} ms, over {:.1} dB",
            s.t,
            s.starts,
            s.headers.len(),
            count("data"),
            count("ack"),
            count("beacon"),
            clock.elapsed().as_secs_f64() * 1e3,
            10.0 * (s.over.iter().sum::<f32>() / s.over.len().max(1) as f32).log10()
        );
        if i == 0 {
            s.headers.iter().take(4).for_each(|h| {
                println!("  {:.5} {:?} net {} {:?}>{:?} {:?} us {:?}", h.t, h.kind, h.network, h.from, h.to, h.long, h.clock)
            });
        }
    }
}
