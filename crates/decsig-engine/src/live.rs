// made by CasualArclamp
//! A live channel: a source, a memory of the last seconds, and an analyser thread.
//!
//! All times are seconds since the start of the source.

use crate::card::{Card, Feed};
use crate::identify::{AUDIO_CENTRES, BROADCAST, CHANNEL, Report, State, identify, is_wide, try_mode};
use crate::measure::{band, measure};
use decdrm_kiwi::{KiwiAddress, KiwiConfig, KiwiState, KiwiStream};
use decsig_dsp::file::{Kind, read};
use decsig_dsp::{C32, channel, spec};
use decsig_modes::{Item, Out, Point, View};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Seconds that an analysis sees. FT8 needs one full message of 12.6 s.
const WINDOW: f64 = 18.0;
/// Seconds of signal in memory.
const MEMORY: f64 = 40.0;
/// The first look, and the time between looks.
const FIRST: f64 = 3.0;
const STEP: f64 = 1.0;
/// A window starts at a multiple of this, so that fax lines keep their place.
const GRID: f64 = 2.0;
pub const ROWS_PER_SECOND: f64 = 30.0;
pub const ROW_BINS: usize = 4096;

#[derive(Clone, Debug)]
pub enum Source {
    File {
        path: PathBuf,
        kind: Kind,
        again: bool,
    },
    Kiwi {
        address: String,
        khz: f64,
    },
    /// A sound card. No name = the usual one. `khz` is the frequency of 0 Hz, if known.
    Card {
        name: String,
        feed: Feed,
        khz: Option<f64>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tune {
    /// Against the centre of the source, Hz.
    pub centre: f64,
    pub width: f64,
    /// The analyser follows the strongest signal.
    pub auto: bool,
}

#[derive(Default)]
pub struct View1 {
    pub status: String,
    pub failed: bool,
    pub ended: bool,
    /// A file is at its end and waits for the last look before it starts again.
    pub wait: bool,
    /// The time of the last restart. A look does not go across it.
    pub cut: f64,
    /// The end of the last look.
    pub looked: f64,
    pub rate: f64,
    /// The frequency of the source centre, when it is known.
    pub khz: Option<f64>,
    pub iq: bool,
    /// Seconds received.
    pub now: f64,
    /// The centre that the last report used.
    pub centre: f64,
    pub width: f64,
    pub report: Option<Arc<Report>>,
    pub reports: u64,
    /// Seconds of work for the last look.
    pub cost: f64,
    pub view: Option<View>,
    /// New since the last `take`.
    pub rows: Vec<Vec<f32>>,
    pub points: Vec<Point>,
    pub items: Vec<Item>,
    /// The output starts again: a new mode or a new channel.
    pub fresh: bool,
}

struct Memory {
    x: Vec<C32>,
    /// Samples that came before `x[0]`.
    base: u64,
}

struct Shared {
    view: Mutex<View1>,
    memory: Mutex<Memory>,
    tune: Mutex<(Tune, u64)>,
    stop: AtomicBool,
}

pub struct Live {
    shared: Arc<Shared>,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

impl Live {
    /// `speed` 1 = real time.
    pub fn start(source: Source, speed: f64) -> Self {
        let shared = Arc::new(Shared {
            view: Mutex::new(View1 { status: "opening".into(), fresh: true, ..Default::default() }),
            memory: Mutex::new(Memory { x: vec![], base: 0 }),
            tune: Mutex::new((Tune { centre: 0.0, width: 8000.0, auto: true }, 0)),
            stop: AtomicBool::new(false),
        });
        let s = shared.clone();
        std::thread::spawn(move || {
            let r = match source {
                Source::File { path, kind, again } => run_file(&s, &path, kind, again, speed),
                Source::Kiwi { address, khz } => run_kiwi(&s, &address, khz),
                Source::Card { name, feed, khz } => run_card(&s, &name, feed, khz),
            };
            let mut v = s.view.lock().unwrap();
            v.ended = true;
            match r {
                Ok(()) => v.status = "end of the file".into(),
                Err(e) => {
                    v.failed = true;
                    v.status = e;
                }
            }
        });
        let s = shared.clone();
        std::thread::spawn(move || analyse(&s));
        Self { shared }
    }

    pub fn view(&self) -> MutexGuard<'_, View1> {
        self.shared.view.lock().unwrap()
    }

    pub fn tune(&self) -> Tune {
        self.shared.tune.lock().unwrap().0
    }

    pub fn set_tune(&self, t: Tune) {
        let mut g = self.shared.tune.lock().unwrap();
        g.0 = t;
        g.1 += 1;
    }

    /// Select the signal at a frequency: its edges come from the last 3 seconds.
    pub fn pick(&self, hz: f64) {
        let rate = self.view().rate;
        if rate <= 0.0 {
            return;
        }
        let x = {
            let m = self.shared.memory.lock().unwrap();
            m.x[m.x.len().saturating_sub((3.0 * rate) as usize)..].to_vec()
        };
        let (centre, width) = edges(&x, rate, hz).unwrap_or((hz, 500.0));
        self.set_tune(Tune { centre, width: (width * 1.2 + 100.0).max(200.0), auto: false });
    }
}

/// The signal at a frequency: (centre, width).
pub fn edges(x: &[C32], rate: f64, hz: f64) -> Option<(f64, f64)> {
    let n = ((rate / 10.0) as usize).max(64);
    if x.len() < 2 * n {
        return None;
    }
    let p = spec::psd(x, n);
    let bin = rate / n as f64;
    let at = (hz / bin + (n / 2) as f64).round() as i64;
    let s: Vec<f32> = (0..n)
        .map(|i| {
            let r = &p[i.saturating_sub(2)..(i + 3).min(n)];
            r.iter().sum::<f32>() / r.len() as f32
        })
        .collect();
    let near = |w: f64| ((at - (w / bin) as i64).max(0) as usize)..((at + (w / bin) as i64).clamp(0, n as i64) as usize);
    let peak = near(60.0).max_by(|&a, &b| s[a].total_cmp(&s[b]))?;
    let mut around = s.get(near(3000.0))?.to_vec();
    let k = around.len() / 5;
    let floor = *around.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1;
    let limit = (s[peak] * 0.03).max(floor * 2.5).min(s[peak] * 0.7);
    let gap = (120.0 / bin) as usize;
    let edge = |step: i64| {
        let (mut i, mut last) = (peak as i64, peak as i64);
        while (0..n as i64).contains(&i) && i.abs_diff(last) as usize <= gap {
            if s[i as usize] > limit {
                last = i;
            }
            i += step;
        }
        last as f64
    };
    let (a, b) = (edge(-1), edge(1));
    Some((((a + b) / 2.0 - (n / 2) as f64) * bin, (b - a + 1.0) * bin))
}

struct Painter {
    /// Samples before the next row.
    next: f64,
    hop: f64,
}

/// Put samples in the memory and make the waterfall rows.
fn receive(s: &Shared, p: &mut Painter, x: &[C32], rate: f64) {
    let mut rows = vec![];
    let total = {
        let mut m = s.memory.lock().unwrap();
        m.x.extend_from_slice(x);
        let end = m.base + m.x.len() as u64;
        while p.next <= end as f64 {
            let stop = (p.next as u64 - m.base) as usize;
            let from = stop.saturating_sub(ROW_BINS);
            let mut b = vec![C32::ZERO; ROW_BINS];
            let k = stop - from;
            for (i, (o, v)) in b.iter_mut().zip(&m.x[from..stop]).enumerate() {
                let w = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / k as f32).cos();
                *o = v * w;
            }
            spec::fft(&mut b);
            let row = (0..ROW_BINS).map(|i| b[(i + ROW_BINS / 2) % ROW_BINS].norm_sqr() / (ROW_BINS as f32 * 0.375)).collect();
            rows.push(row);
            p.next += p.hop;
        }
        let keep = (MEMORY * rate) as usize;
        if m.x.len() > keep + keep / 4 {
            let cut = m.x.len() - keep;
            m.x.drain(..cut);
            m.base += cut as u64;
        }
        end
    };
    let mut v = s.view.lock().unwrap();
    v.now = total as f64 / rate;
    v.rows.extend(rows);
    let n = v.rows.len();
    if n > 2000 {
        v.rows.drain(..n - 2000);
    }
}

fn run_file(s: &Shared, path: &std::path::Path, kind: Kind, again: bool, speed: f64) -> Result<(), String> {
    let r = read(path, kind)?;
    if r.x.is_empty() {
        return Err("the file has no samples".into());
    }
    {
        let mut v = s.view.lock().unwrap();
        (v.rate, v.iq, v.status) = (r.rate, r.iq, "playing".into());
    }
    let mut p = Painter { next: r.rate / ROWS_PER_SECOND, hop: r.rate / ROWS_PER_SECOND };
    let mut start = Instant::now();
    let (mut sent, mut at) = (0u64, 0);
    while !s.stop.load(Ordering::Relaxed) {
        let due = (start.elapsed().as_secs_f64() * speed * r.rate) as u64;
        // After a long stop of the computer, do not send all at one time.
        let mut n = (due.saturating_sub(sent) as usize).min((10.0 * r.rate) as usize);
        sent = due;
        while n > 0 {
            let k = n.min(r.x.len() - at);
            receive(s, &mut p, &r.x[at..at + k], r.rate);
            n -= k;
            at += k;
            if at == r.x.len() {
                if !again {
                    return Ok(());
                }
                at = 0;
                n = 0;
                let now = {
                    let mut v = s.view.lock().unwrap();
                    v.wait = true;
                    v.now
                };
                while s.view.lock().unwrap().looked < now && !s.stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(8));
                }
                let mut v = s.view.lock().unwrap();
                (v.wait, v.cut) = (false, now);
                (start, sent) = (Instant::now(), 0);
            }
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    Ok(())
}

fn run_card(s: &Shared, name: &str, feed: Feed, khz: Option<f64>) -> Result<(), String> {
    let mut card = Card::open(name, feed)?;
    let rate = card.rate;
    {
        let mut v = s.view.lock().unwrap();
        (v.rate, v.iq, v.khz) = (rate, feed.iq(), khz);
        v.status = format!("{}, {:.0} kHz rate", feed.name(), rate / 1000.0);
    }
    let mut p = Painter { next: rate / ROWS_PER_SECOND, hop: rate / ROWS_PER_SECOND };
    let mut last = Instant::now();
    while !s.stop.load(Ordering::Relaxed) {
        let x = card.take();
        if !x.is_empty() {
            last = Instant::now();
            receive(s, &mut p, &x, rate);
        } else if last.elapsed() > Duration::from_secs(5) {
            return Err(card.error().unwrap_or_else(|| "the sound card gives no samples".into()));
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    Ok(())
}

fn run_kiwi(s: &Shared, address: &str, khz: f64) -> Result<(), String> {
    let mut cfg = KiwiConfig::new(KiwiAddress::parse(address).map_err(|e| format!("{e:?}"))?, khz);
    cfg.ident = "DecSIG".into();
    (cfg.low_cut_hz, cfg.high_cut_hz) = (-5900, 5900);
    let k = KiwiStream::start(cfg);
    let mut p: Option<(Painter, f64)> = None;
    while !s.stop.load(Ordering::Relaxed) {
        let v = k.read_blocking(2048, Duration::from_millis(200)).map_err(|e| e.0)?;
        let st = k.status();
        if st.state == KiwiState::Failed {
            return Err(st.error.unwrap_or_else(|| "the KiwiSDR refused the connection or does not answer".into()));
        }
        s.view.lock().unwrap().status = st.state.to_string();
        let Some(rate) = k.sample_rate().filter(|_| !v.is_empty()) else { continue };
        let (p, rate) = p.get_or_insert_with(|| {
            let mut v = s.view.lock().unwrap();
            (v.rate, v.iq, v.khz) = (rate, true, Some(khz));
            (Painter { next: rate / ROWS_PER_SECOND, hop: rate / ROWS_PER_SECOND }, rate)
        });
        let x: Vec<C32> = v.chunks_exact(2).map(|c| C32::new(c[0], c[1])).collect();
        receive(s, p, &x, *rate);
    }
    if std::env::var("DECSIG_LOG").is_ok() {
        eprintln!("{}", k.take_log().join("\n"));
    }
    k.stop();
    Ok(())
}

/// What went to the window for the mode on show.
#[derive(Default)]
struct Sent {
    mode: Option<String>,
    points: f64,
    items: f64,
    lines: Vec<(f64, String)>,
}

fn analyse(s: &Shared) {
    let mut last = 0.0;
    let mut turn = 0u64;
    let mut sent = Sent::default();
    // The mode that is proved, and its centre in the source.
    let mut lock: Option<(String, f64)> = None;
    let mut wide = false;
    let mut age = 0;
    while !s.stop.load(Ordering::Relaxed) {
        let (tune, new) = *s.tune.lock().unwrap();
        let (now, rate, iq, ended, cut) = {
            let v = s.view.lock().unwrap();
            (v.now, v.rate, v.iq, v.ended || v.wait, v.cut)
        };
        let changed = new != turn;
        if rate <= 0.0 || now - cut < FIRST && !ended || (now - last < STEP && !changed && !(ended && now > last)) {
            if ended && (rate <= 0.0 || now < 1.0) {
                let mut v = s.view.lock().unwrap();
                v.looked = now;
                if v.ended {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(15));
            continue;
        }
        if changed {
            turn = new;
            lock = None;
            sent = Sent::default();
        }
        // After a slow look, the window also covers all that came since then.
        let from_last = if changed { now } else { last - GRID };
        last = now;
        let clock = Instant::now();
        let (x, t0) = {
            let m = s.memory.lock().unwrap();
            let (from, end) = (m.base as f64 / rate, (m.base + m.x.len() as u64) as f64 / rate);
            let t0 = from.max(cut).max((((end - WINDOW).min(from_last) / GRID).floor() * GRID).max(0.0));
            let a = ((t0 * rate).round() as u64 - m.base) as usize;
            (m.x[a.min(m.x.len())..].to_vec(), t0)
        };
        let centre = match (&lock, tune.auto) {
            (Some((_, c)), true) => *c,
            (_, false) => tune.centre,
            _ => {
                let n = ((rate / 10.0) as usize).max(64);
                let bin = rate / n as f64;
                band(&spec::psd(&x, n), bin).map_or(0.0, |(a, b, _)| ((a + b) as f64 / 2.0 - (n / 2) as f64) * bin)
            }
        };
        let width = if tune.auto { if wide { BROADCAST } else { CHANNEL } } else { tune.width.min(10_000.0) };
        let y = channel(&x, rate, centre, width);
        let hints: Vec<f64> = if iq { vec![0.0] } else { AUDIO_CENTRES.iter().map(|a| a - centre).chain([0.0]).collect() };
        // With a proved mode, only its own test runs; each sixth look tests all modes again.
        let quick = lock.as_ref().filter(|_| age % 6 != 5).and_then(|(id, _)| {
            let m = measure(&y);
            let f = try_mode(&y, id, m.centre_hz, m.width_hz).or_else(|| try_mode(&y, id, 0.0, m.width_hz)).filter(|f| f.proved)?;
            let old = s.view.lock().unwrap().report.clone()?;
            let mut r = (*old).clone();
            r.measured = m;
            r.candidates[0].score = r.candidates[0].score.max(0.9);
            r.candidates[0].why.clone_from(&f.why);
            r.found = Some(f);
            Some(r)
        });
        age += 1;
        let mut r = quick.unwrap_or_else(|| identify(&y, &hints));
        // DRM keeps the wide channel. Each other wide signal gets one look with it.
        let drm = r.found.as_ref().is_some_and(|f| f.mode == "drm");
        wide = tune.auto && (drm || !wide && is_wide(&r));
        s.view.lock().unwrap().looked = now;
        if s.tune.lock().unwrap().1 != turn {
            continue;
        }
        let mode = r.found.as_ref().map(|f| f.mode.to_string());
        let mut v = s.view.lock().unwrap();
        if changed || mode.is_some() && mode != sent.mode {
            sent = Sent { mode: mode.clone(), points: t0, items: t0, lines: vec![] };
            v.fresh = true;
            v.points.clear();
            v.items.clear();
        }
        lock = None;
        if let Some(f) = &mut r.found {
            if f.proved {
                lock = Some((f.mode.to_string(), centre));
            }
            v.view = Some(f.view);
            let mark = sent.points;
            for p in std::mem::take(&mut f.points) {
                let t = p.t + t0;
                if t > mark + 1e-4 {
                    sent.points = sent.points.max(t);
                    v.points.push(Point { t, v: p.v });
                }
            }
            // Two looks can put the same item at slightly different times.
            let slack = match f.items.first().map(|i| &i.out) {
                Some(Out::Row(_)) => 0.1,
                Some(Out::Bits(_)) => 0.03,
                _ => 0.02,
            };
            let mark = sent.items;
            for i in std::mem::take(&mut f.items) {
                let t = i.t + t0;
                let new = if let Out::Line(l) = &i.out {
                    let old = sent.lines.iter().any(|o| (o.0 - t).abs() < 1.5 && o.1 == *l);
                    if !old {
                        sent.lines.push((t, l.clone()));
                    }
                    !old
                } else {
                    t > mark + slack
                };
                if new {
                    sent.items = sent.items.max(t);
                    v.items.push(Item { t, out: i.out });
                }
            }
            sent.lines.retain(|l| l.0 > t0 - 5.0);
        } else {
            v.view = None;
        }
        v.centre = centre;
        v.width = width;
        v.cost = clock.elapsed().as_secs_f64();
        v.reports += 1;
        v.report = Some(Arc::new(r));
    }
}

/// Is the first name on show proved?
pub fn proved(r: &Report) -> bool {
    r.state == State::Proved
}

#[cfg(test)]
mod tests {
    use super::*;
    use decsig_dsp::{FS, Rng, chan, file::write_audio};

    /// A live run gives each character one time, in the right order.
    #[test]
    fn a_live_run_makes_clean_text() {
        let text = "THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG ";
        let x = decsig_modes::rtty::modulate(&text.repeat(6), 45.45, 170.0);
        let y = chan::pass(&x, &chan::model("awgn").unwrap(), 20.0, 0.0, Rng::new(3).next_u64());
        let path = std::env::temp_dir().join(format!("decsig-live-{}.wav", std::process::id()));
        write_audio(&path, &y, FS as u32, 1500.0).unwrap();
        let live = Live::start(Source::File { path: path.clone(), kind: Kind::Audio, again: false }, 3.0);
        let (mut got, clock, mut last) = (String::new(), Instant::now(), Instant::now());
        while clock.elapsed().as_secs() < 60 {
            std::thread::sleep(Duration::from_millis(100));
            let mut v = live.view();
            if v.fresh {
                got.clear();
                v.fresh = false;
            }
            for i in v.items.drain(..) {
                if let Out::Text(t) = i.out {
                    last = Instant::now();
                    got += &t;
                }
            }
            // A busy computer gives the last text late.
            if v.ended && got.len() > 200 && last.elapsed().as_secs() >= 4 {
                break;
            }
        }
        let _ = std::fs::remove_file(path);
        let good = got.matches(text.trim()).count();
        assert!(good >= 5, "{good} good lines in: {got}");
    }
}
