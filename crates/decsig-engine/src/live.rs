// made by CasualArclamp
//! A live channel: a source, a memory of the last seconds, and an analyser thread.
//!
//! All times are seconds since the start of the source.

use crate::card::{Card, Feed};
use crate::identify::{
    AUDIO_CENTRES, BROADCAST, CHANNEL, Candidate, Report, Scope, State, identify_in, identify_mppt, identify_plc, identify_vdsl,
    identify_wide, is_wide, try_mode,
};
use crate::measure::{band, band_near, measure};
use crate::monitor::Band;
use crate::network::Network;
use decdrm_kiwi::{KiwiAddress, KiwiConfig, KiwiState, KiwiStream};
use decsig_dsp::file::{Kind, read};
use decsig_dsp::wide::Wide;
use decsig_dsp::{C32, channel, spec};
use decsig_modes::homeplug::Slice;
use decsig_modes::{Item, Out, Point, View};
pub use decsig_radio as radio;
use std::collections::VecDeque;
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
/// Seconds that an analysis sees when a message can only be read from its start.
const LONG: f64 = 34.0;
/// A proved signal that is silent for this time can have a follower.
const QUIET: f64 = 1.2;
/// The shortest signal after a silent one that gets a look, and the length of a look at
/// the newest part when nothing is proved.
const NEXT: f64 = 1.2;
const NEWEST: f64 = 4.0;
/// The part round the dial of a radio that Auto prefers, Hz. An upper sideband signal is above
/// the dial. HFDL has its channels 3 kHz apart, so the next one must stay out.
const NEAR: (f64, f64) = (-2500.0, 3000.0);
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
    /// A receiver for a wide band. `span` is the width of the channel for the decoder, Hz.
    Radio {
        options: radio::Options,
        span: f64,
    },
}

/// The widths to select from.
pub const SPANS: [f64; 3] = [48e3, 96e3, 192e3];
const BAND_ROWS: f64 = 12.0;

/// All of the band that a receiver gives.
#[derive(Default)]
pub struct BandView {
    pub name: String,
    /// The edges of the band, Hz.
    pub from: f64,
    pub to: f64,
    /// The receiver always gives the same band: it has no centre to move.
    pub fixed: bool,
    /// New since the last `take`: the power of equal parts of the band.
    pub rows: Vec<Vec<f32>>,
    pub controls: Vec<radio::Control>,
    pub lost: u64,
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
    pub band: Option<BandView>,
    /// New since the last `take`.
    pub rows: Vec<Vec<f32>>,
    pub points: Vec<Point>,
    pub items: Vec<Item>,
    /// The headers of a power-line network, from the full band of a radio.
    pub network: Vec<Slice>,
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
    /// Auto prefers the signal at the dial.
    near: bool,
    tune: Mutex<(Tune, u64)>,
    /// A new frequency for the receiver, kHz.
    dial: Mutex<Option<f64>>,
    /// A new band centre for the receiver, Hz.
    middle: Mutex<Option<f64>>,
    /// The power rows of the last seconds of a radio band, and the frequency of its start.
    scope: Mutex<(VecDeque<Vec<f32>>, f64, f64)>,
    /// New values for the controls of the receiver.
    orders: Mutex<Vec<(String, f64)>>,
    network: Network,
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
            near: matches!(source, Source::Radio { .. }),
            tune: Mutex::new((Tune { centre: 0.0, width: 8000.0, auto: true }, 0)),
            dial: Mutex::new(None),
            middle: Mutex::new(None),
            scope: Mutex::default(),
            orders: Mutex::new(vec![]),
            network: Network::default(),
            stop: AtomicBool::new(false),
        });
        let s = shared.clone();
        std::thread::spawn(move || {
            let r = match source {
                Source::File { path, kind, again } => run_file(&s, &path, kind, again, speed),
                Source::Kiwi { address, khz } => run_kiwi(&s, &address, khz),
                Source::Card { name, feed, khz } => run_card(&s, &name, feed, khz),
                Source::Radio { options, span } => std::thread::scope(|t| run_radio(&s, &options, span, t)),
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

    /// Tune the receiver to a new frequency on the open connection. A KiwiSDR and a radio can do this.
    pub fn set_dial(&self, khz: f64) {
        *self.shared.dial.lock().unwrap() = Some(khz);
    }

    /// Move the band of a radio. The channel keeps its frequency while it is inside the band.
    pub fn set_middle(&self, hz: f64) {
        *self.shared.middle.lock().unwrap() = Some(hz);
    }

    /// Change a control of the radio.
    pub fn set_control(&self, key: &str, value: f64) {
        self.shared.orders.lock().unwrap().push((key.into(), value));
    }

    /// A second reader of the source, for the Monitor.
    pub fn tap(&self) -> Tap {
        Tap { shared: self.shared.clone(), at: 0 }
    }

    pub fn set_tune(&self, t: Tune) {
        let mut g = self.shared.tune.lock().unwrap();
        g.0 = t;
        g.1 += 1;
        drop(g);
        // The old name is not for the new channel.
        self.shared.view.lock().unwrap().report = None;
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
        self.set_tune(Tune { centre, width: (width * 1.1 + 60.0).max(150.0), auto: false });
    }
}

/// The edges of the signal in a report. The measured edges count when they agree with the
/// mode. In other cases, for example with a second signal in the channel, the mode counts.
pub fn found_band(r: &Report, centre: f64) -> Band {
    let measured = Band { centre: centre + r.measured.centre_hz, width: r.measured.width_hz };
    let named = r.top().filter(|t| t.state != State::Unknown).and_then(|t| Some((r.found.as_ref()?, t)));
    let Some((f, t)) = named else { return measured };
    let (c, w) = (centre + f.offset_hz, t.entry.width_hz);
    // Fading hides a part of a sweep, so its rate and slope give the width.
    if let Some(b) = f.map.as_ref().and_then(|m| m.beat).filter(|_| f.mode != "kontayner") {
        return Band { centre: c, width: (b.sweep.khz() * 1000.0).min(w.max(10_000.0)) };
    }
    let agree = (0.6 * w..1.35 * w).contains(&measured.width) && (measured.centre - c).abs() < 0.25 * w;
    if agree { measured } else { Band { centre: c, width: w } }
}

/// Reads the new samples and the band of the decoder.
pub struct Tap {
    shared: Arc<Shared>,
    at: u64,
}

impl Tap {
    /// New samples, their rate, I/Q or audio, and the band. Nothing when there is no news.
    pub fn take(&mut self) -> Option<(Vec<C32>, f64, bool, Band)> {
        let tune = self.shared.tune.lock().unwrap().0;
        let (rate, iq, band) = {
            let v = self.shared.view.lock().unwrap();
            let band = match (&v.report, tune.auto) {
                (_, false) => Band { centre: tune.centre, width: tune.width },
                (Some(r), _) => {
                    let b = found_band(r, v.centre);
                    Band { centre: b.centre, width: b.width * 1.15 + 60.0 }
                }
                // Nothing has a name yet: all of a voice channel.
                (None, _) => Band { centre: if v.iq { 0.0 } else { 1600.0 }, width: 3000.0 },
            };
            (v.rate, v.iq, band)
        };
        if rate <= 0.0 {
            return None;
        }
        let m = self.shared.memory.lock().unwrap();
        let end = m.base + m.x.len() as u64;
        // The first call, or a long pause: start near the newest sample.
        if self.at < m.base || end - self.at.min(end) > (2.0 * rate) as u64 {
            self.at = end;
        }
        let x = m.x[(self.at - m.base) as usize..].to_vec();
        self.at = end;
        (!x.is_empty()).then_some((x, rate, iq, band))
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

/// The receiver has a new frequency. The old samples are from a different one: no look goes across
/// the change.
fn moved(s: &Shared, khz: f64) {
    {
        let mut v = s.view.lock().unwrap();
        v.cut = v.now;
        v.khz = v.khz.map(|_| khz);
        v.report = None;
        v.rows.clear();
    }
    s.tune.lock().unwrap().1 += 1;
}

/// The band centre for a channel at `hz`: the channel is not in the middle, because many receivers
/// have an error there.
fn place(hz: f64, rate: f64, span: f64, range: (f64, f64)) -> f64 {
    let most = (0.4 * rate - span / 2.0).max(0.0);
    (hz - (0.15 * rate).max(0.75 * span).min(most)).clamp(range.0, range.1.max(range.0))
}

/// The channel after a move of the band centre: the same place, or the nearest one inside the band.
fn keep_in(hz: f64, centre: f64, rate: f64, half: f64) -> f64 {
    let most = (0.45 * rate - half).max(0.0);
    hz.clamp(centre - most, centre + most)
}

/// Ends the reader of the headers when the radio stops, also after an error.
struct End<'a>(&'a AtomicBool);

impl Drop for End<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn run_radio<'a>(s: &'a Shared, o: &radio::Options, span: f64, threads: &'a std::thread::Scope<'a, '_>) -> Result<(), String> {
    // Two sources cannot use one receiver: a new source waits until the old one closed it.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if s.stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    let mut r = radio::open(o)?;
    let (rate, real) = (r.rate(), r.real());
    let mut w = Wide::new(rate, real, span, BAND_ROWS);
    let (out, half) = (w.out_rate(), w.out_rate() / 2.0);
    let limit = |hz: f64| if real { hz.clamp(0.0, rate / 2.0) } else { hz.max(0.0) };
    let mut hz = limit(o.hz);
    if !real {
        r.tune(place(hz, rate, out, r.range()))?;
    }
    let edges = |c: f64| if real { (0.0, rate / 2.0) } else { (c - rate / 2.0, c + rate / 2.0) };
    {
        let mut v = s.view.lock().unwrap();
        (v.rate, v.iq, v.khz, v.status) = (out, true, Some(hz / 1000.0), "receiving".into());
        let (from, to) = edges(r.centre());
        v.band = Some(BandView { name: r.name(), from, to, fixed: real, controls: r.controls(), ..Default::default() });
    }
    let mut p = Painter { next: out / ROWS_PER_SECOND, hop: out / ROWS_PER_SECOND };
    let (mut x, mut y, mut mean) = (vec![], vec![], C32::ZERO);
    let _end = End(&s.stop);
    threads.spawn(move || {
        let dial = || s.view.lock().unwrap().khz.unwrap_or(0.0) * 1000.0;
        s.network.run(rate, real, &s.stop, dial, |part| {
            let mut v = s.view.lock().unwrap();
            v.network.push(part);
            let old = v.network.len().saturating_sub(4);
            v.network.drain(..old);
        });
    });
    while !s.stop.load(Ordering::Relaxed) {
        let dial = s.dial.lock().unwrap().take();
        if let Some(new) = dial.map(|k| limit(k * 1000.0)).filter(|f| *f != hz) {
            hz = new;
            if !real && (hz - r.centre()).abs() + half > 0.45 * rate {
                r.tune(place(hz, rate, out, r.range()))?;
                w.reset();
                s.network.clear();
            }
            moved(s, hz / 1000.0);
        }
        let middle = s.middle.lock().unwrap().take();
        if let Some(c) = middle.filter(|_| !real) {
            let (low, high) = r.range();
            r.tune(c.clamp(low, high.max(low)))?;
            w.reset();
            s.network.clear();
            let new = keep_in(hz, r.centre(), rate, half);
            if new != hz {
                hz = limit((new / 1000.0).round() * 1000.0);
            }
            moved(s, hz / 1000.0);
        }
        let orders = std::mem::take(&mut *s.orders.lock().unwrap());
        let news = !orders.is_empty();
        for (k, value) in orders {
            let status = r.set(&k, value).map_or_else(|e| e, |()| "receiving".into());
            s.view.lock().unwrap().status = status;
        }
        let centre = r.centre();
        w.set_centre(hz - centre);
        x.clear();
        r.read(&mut x)?;
        if !real {
            // The DC error of the receiver. It changes slowly.
            let m = x.iter().sum::<C32>() / x.len().max(1) as f32;
            mean += (m - mean) * 0.05;
            x.iter_mut().for_each(|v| *v -= mean);
        }
        let now = s.view.lock().unwrap().now;
        s.network.push(&x, rate, real, centre, now);
        y.clear();
        w.push(&x, &mut y);
        if !y.is_empty() {
            receive(s, &mut p, &y, out);
        }
        let mut v = s.view.lock().unwrap();
        let b = v.band.get_or_insert_default();
        if (b.from, b.to) != edges(centre) {
            (b.from, b.to) = edges(centre);
            b.rows.clear();
        }
        if news || b.lost != r.lost() {
            (b.controls, b.name, b.lost) = (r.controls(), r.name(), r.lost());
        }
        {
            let mut g = s.scope.lock().unwrap();
            if g.1 != b.from {
                g.0.clear();
            }
            (g.1, g.2) = (b.from, b.to);
            g.0.extend(w.rows.iter().cloned());
            let old = g.0.len().saturating_sub((NOISE * BAND_ROWS) as usize);
            g.0.drain(..old);
        }
        b.rows.append(&mut w.rows);
        let n = b.rows.len();
        if n > 500 {
            b.rows.drain(..n - 500);
        }
    }
    Ok(())
}

fn run_kiwi(s: &Shared, address: &str, mut khz: f64) -> Result<(), String> {
    let mut cfg = KiwiConfig::new(KiwiAddress::parse(address).map_err(|e| format!("{e:?}"))?, khz);
    cfg.ident = "DecSIG".into();
    (cfg.low_cut_hz, cfg.high_cut_hz) = (-5900, 5900);
    let k = KiwiStream::start(cfg);
    let mut p: Option<(Painter, f64)> = None;
    while !s.stop.load(Ordering::Relaxed) {
        let dial = s.dial.lock().unwrap().take();
        if let Some(new) = dial.filter(|f| *f != khz) {
            khz = new;
            k.tune(khz);
            moved(s, khz);
        }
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
    data: f64,
    lines: Vec<(f64, String)>,
}

/// A proved signal.
struct Lock {
    mode: String,
    /// The centre of the channel in the source, and of the signal in the channel.
    centre: f64,
    offset: f64,
    /// The end of its last symbol, seconds.
    end: f64,
    /// The start of the part that proved it.
    since: f64,
    /// A part of it is at the dial.
    near: bool,
}

/// Seconds without output that are usual for a mode. Its signal is not at its end.
fn pause(mode: &str) -> f64 {
    match mode {
        "ft8" => 16.0,
        // The time slots of other stations are between the bursts.
        "link-22" => 9.0,
        // The bursts come each 4 to 6 s.
        "chn-ofdm-30" => 8.0,
        // White parts of a chart have no lines that repeat.
        "wefax" => 12.0,
        // A ground station sends its squitter each 32 s.
        "hfdl" => 35.0,
        "cw" | "dsc" | "packet-300" | "packet-1200" => 5.0,
        "ale-2g" | "ale-3g" | "ale-4g" => 2.5,
        _ => 2.0,
    }
}

/// The part of an ALE call that a line shows: a word, or the name of a field.
fn field(l: &str) -> &str {
    if l.starts_with('[') { "[" } else { l.split(':').next().unwrap_or(l) }
}

/// One look at a part of the source.
struct Look {
    report: Report,
    centre: f64,
    width: f64,
}

/// The seconds that the wide reader uses.
const WIDE: f64 = 1.5;
/// A proved wide signal keeps its name during a fade of this time, s.
const FADE: f64 = 4.0;
/// The same for switching noise: its level changes with the load.
const FADE_NOISE: f64 = 12.0;

/// The wide reader, for the end of `x`.
fn look_wide(x: &[C32], rate: f64, centre: f64, width: f64) -> Option<Look> {
    if width <= 11_000.0 {
        return None;
    }
    let part = &x[x.len().saturating_sub((rate * WIDE) as usize)..];
    let mut report = identify_wide(part, rate, centre, width)?;
    let late = (x.len() - part.len()) as f64 / rate;
    if let Some(f) = &mut report.found {
        f.points.iter_mut().for_each(|p| p.t += late);
        f.items.iter_mut().for_each(|i| i.t += late);
    }
    Some(Look { report, centre, width })
}

/// The box of a signal that fills the full source, Hz.
const FULL: f64 = 40_000.0;

fn look_vdsl(x: &[C32], rate: f64, centre: f64, width: f64, khz: Option<f64>) -> Option<Look> {
    let part = &x[x.len().saturating_sub((rate * WIDE) as usize)..];
    let mut report = identify_vdsl(part, rate, centre, width, khz)?;
    let late = (x.len() - part.len()) as f64 / rate;
    if let Some(f) = &mut report.found {
        f.points.iter_mut().for_each(|p| p.t += late);
        f.items.iter_mut().for_each(|i| i.t += late);
    }
    Some(Look { report, centre, width })
}

/// The time for a look at switching noise, seconds.
const NOISE: f64 = 8.0;

/// The mean power of the full band of a radio, or of an I/Q source that is wide enough.
fn scope(s: &Shared, x: &[C32], rate: f64) -> Option<Scope> {
    let g = s.scope.lock().unwrap();
    if let Some(first) = g.0.front() {
        let mut power = vec![0f32; first.len()];
        if g.0.len() < (3.0 * BAND_ROWS) as usize {
            return None;
        }
        g.0.iter().for_each(|r| power.iter_mut().zip(r).for_each(|(p, v)| *p += v));
        return Some(Scope { bin: (g.2 - g.1) / power.len() as f64, from: g.1, power });
    }
    drop(g);
    let n = (rate / 250.0) as usize;
    (n >= 300 && x.len() as f64 > 3.0 * rate).then(|| Scope { power: spec::psd(x, n), from: -rate / 2.0, bin: rate / n as f64 })
}

/// The last samples for a look at noise, after the last change of the frequency.
fn recent(s: &Shared, rate: f64, cut: f64) -> Option<Vec<C32>> {
    let m = s.memory.lock().unwrap();
    let from = (((cut * rate) as u64).saturating_sub(m.base) as usize).max(m.x.len().saturating_sub((NOISE * rate) as usize));
    Some(m.x.get(from..)?.to_vec())
}

/// Power-line noise in the full source.
fn look_plc(s: &Shared, rate: f64, centre: f64, reach: f64, cut: f64) -> Option<Look> {
    let report = identify_plc(&recent(s, rate, cut)?, rate, centre, reach)?;
    Some(Look { report, centre, width: CHANNEL })
}

/// Switching noise at a place in the source. It needs a longer time than the other looks.
fn look_mppt(s: &Shared, rate: f64, centre: f64, reach: f64, cut: f64, khz: Option<f64>) -> Option<Look> {
    let x = recent(s, rate, cut)?;
    let scope = scope(s, &x, rate)?;
    let at = if s.near { khz? * 1000.0 + centre } else { centre };
    let report = identify_mppt(&x, rate, centre, &scope, at, reach)?;
    Some(Look { report, centre, width: CHANNEL })
}

impl Look {
    /// The centre of the signal in the source, Hz.
    fn signal(&self) -> f64 {
        self.centre + self.report.found.as_ref().map_or(0.0, |f| f.offset_hz)
    }
}

/// Auto for a radio: a signal at the dial is more important than a stronger one far from it.
fn look_near(x: &[C32], rate: f64, wide: bool) -> Option<Look> {
    look_dial(x, rate, wide).filter(|l| l.1).map(|l| l.0)
}

/// Auto for a radio with nothing at the dial. Interference is often the strongest signal in
/// the band, so a signal far from the dial needs a proof. After a proof at the dial (`home`),
/// Auto stays there: many signals are bursts with long pauses.
fn look_radio(x: &[C32], rate: f64, iq: bool, tune: Tune, wide: bool, home: bool) -> Look {
    let dial = match look_dial(x, rate, wide) {
        Some((l, true)) => return l,
        Some((l, false)) if home => return l,
        d => d.map(|l| l.0),
    };
    let far = look(x, rate, iq, tune, wide, None);
    let covers = far.width > 11_000.0 && far.centre.abs() < far.width / 2.0;
    if far.report.state == State::Proved || covers { far } else { dial.unwrap_or(far) }
}

/// The look at the dial, and whether a signal is there.
fn look_dial(x: &[C32], rate: f64, wide: bool) -> Option<(Look, bool)> {
    let n = ((rate / 10.0) as usize).max(64);
    let bin = rate / n as f64;
    let at = |hz: f64| (hz / bin + (n / 2) as f64).clamp(0.0, (n - 1) as f64) as usize;
    let found = band_near(&spec::psd(x, n), bin, (at(NEAR.0), at(NEAR.1)));
    if found.is_some_and(|(a, b, _)| (b - a) as f64 * bin > 11_000.0) {
        return None;
    }
    let ends = found.map(|(a, b, _)| ((a as f64 - (n / 2) as f64) * bin, (b as f64 - (n / 2) as f64) * bin));
    let found = found.map(|(a, b, _)| ((a + b) as f64 / 2.0 - (n / 2) as f64) * bin).filter(|c| is_near(*c));
    let look = |centre: f64, width: f64| Look { report: identify_in(&channel(x, rate, centre, width), &[0.0], None), centre, width };
    let proved = |l: &Look| l.report.state == State::Proved;
    let mut l = look(found.unwrap_or((NEAR.0 + NEAR.1) / 2.0), if wide { BROADCAST } else { CHANNEL });
    // The next channel is in the filter too, or in the same band. Leave it out.
    let joined = ends.is_some_and(|(a, b)| a < NEAR.0 - 1000.0 || b > NEAR.1 + 1000.0);
    if !proved(&l) && joined || proved(&l) && !is_near(l.signal()) {
        let (a, b) = ends.map(|(a, b)| (a.max(NEAR.0), b.min(NEAR.1))).filter(|(a, b)| b - a > 500.0).unwrap_or(NEAR);
        l = look((a + b) / 2.0, b - a);
    }
    // With no visible signal at the dial, only a proof counts.
    let there = is_near(l.signal()) && (found.is_some() || proved(&l));
    Some((l, there))
}

fn is_near(hz: f64) -> bool {
    (NEAR.0..=NEAR.1).contains(&hz)
}

fn look(x: &[C32], rate: f64, iq: bool, tune: Tune, wide: bool, keep: Option<f64>) -> Look {
    // A signal that is wider than a channel, for example a trading link.
    if rate > 20_000.0 {
        let part = &x[x.len().saturating_sub((rate * WIDE) as usize)..];
        let n = ((rate / 50.0) as usize).max(64);
        let bin = rate / n as f64;
        let (c, w) = if tune.auto {
            band(&spec::psd(part, n), bin)
                .map_or((0.0, 0.0), |(a, b, _)| (((a + b) as f64 / 2.0 - (n / 2) as f64) * bin, (b - a + 1) as f64 * bin))
        } else {
            (tune.centre, tune.width)
        };
        if let Some(l) = look_wide(x, rate, c, w) {
            return l;
        }
    }
    let centre = match (keep, tune.auto) {
        (Some(c), true) => c,
        (_, false) => tune.centre,
        _ => {
            let n = ((rate / 10.0) as usize).max(64);
            let bin = rate / n as f64;
            band(&spec::psd(x, n), bin).map_or(0.0, |(a, b, _)| ((a + b) as f64 / 2.0 - (n / 2) as f64) * bin)
        }
    };
    let width = if tune.auto { if wide { BROADCAST } else { CHANNEL } } else { tune.width.min(10_000.0) };
    let y = channel(x, rate, centre, width);
    let hints: Vec<f64> = if iq { vec![0.0] } else { AUDIO_CENTRES.iter().map(|a| a - centre).chain([0.0]).collect() };
    let room = (!tune.auto).then_some(width);
    Look { report: identify_in(&y, &hints, room), centre, width }
}

/// The middle of a sweep `width` Hz wide that has a part at `centre`.
fn sweep_middle(x: &[C32], rate: f64, centre: f64, width: f64) -> Option<f64> {
    const BIN: f64 = 100.0;
    let n = (rate / BIN) as usize;
    let w = (width / BIN).round() as usize;
    if w < 10 || w * 5 > n * 4 || x.len() < 4 * n {
        return None;
    }
    let p = spec::psd(x, n);
    let mut sorted = p.clone();
    let floor = *sorted.select_nth_unstable_by(n / 5, |a, b| a.total_cmp(b)).1;
    // 1 where the signal is. A fade in a part of the sweep or a strong neighbour counts little.
    let there: Vec<f32> = p.iter().map(|v| ((v / floor.max(1e-20)).log10() / 0.5).clamp(0.0, 1.0)).collect();
    let mut sum = vec![0f32; n + 1];
    there.iter().enumerate().for_each(|(i, v)| sum[i + 1] = sum[i] + v);
    let at = (centre / BIN + (n / 2) as f64).round() as usize;
    // The first bin of each place that has the centre in it.
    let places: Vec<usize> = (at.saturating_sub(w)..=at.min(n - w)).collect();
    let inside = |a: usize| sum[a + w] - sum[a];
    // The noise starts at the two sides.
    let side = w / 6;
    let score = |a: usize| inside(a) - (sum[a] - sum[a.saturating_sub(side)]) - (sum[(a + w + side).min(n)] - sum[a + w]);
    let best = places.iter().map(|a| score(*a)).fold(f32::MIN, f32::max);
    if places.iter().all(|a| inside(*a) < 0.5 * w as f32) {
        return None;
    }
    // A width that is not exact gives equal places next to each other.
    let good: Vec<usize> = places.into_iter().filter(|a| score(*a) > best - 0.5).collect();
    let middle = good.iter().sum::<usize>() as f64 / good.len() as f64 + (w - 1) as f64 / 2.0;
    Some((middle - (n / 2) as f64) * BIN)
}

/// The end of the last symbol or output, seconds from the start of the window.
fn last_sign(r: &Report) -> f64 {
    let Some(f) = &r.found else { return 0.0 };
    // The points of some modes continue in the noise, so the output counts first.
    let end = f.items.iter().map(|i| i.t).fold(0.0, f64::max);
    if end > 0.0 { end } else { f.points.iter().map(|p| p.t).fold(0.0, f64::max) }
}

/// Is this report a new signal after a mode? The two serial modes share their scrambler,
/// so a change between them needs a start or a block that shows the bit rate.
fn follows(r: &Report, old: &str) -> bool {
    let serial = |m: &str| matches!(m, "mil-188-110" | "stanag-4415");
    r.state == State::Proved
        && r.found.as_ref().is_some_and(|f| f.mode != old && (!(serial(f.mode) && serial(old)) || f.detail.contains("interleaver")))
}

fn analyse(s: &Shared) {
    let mut last = 0.0;
    let mut turn = 0u64;
    // A signal at the dial had a proof since the last change of the frequency.
    let home = std::cell::Cell::new(false);
    let look = |x: &[C32], rate: f64, iq: bool, tune: Tune, wide: bool, keep: Option<f64>| {
        let l = if s.near && tune.auto && keep.is_none() {
            look_radio(x, rate, iq, tune, wide, home.get())
        } else {
            look(x, rate, iq, tune, wide, keep)
        };
        if l.report.state == State::Proved || !iq {
            return l;
        }
        // Without a box, the tone at an upper sideband signal has the views.
        let (centre, width) = if tune.auto { (1500.0, FULL) } else { (tune.centre, tune.width) };
        let (khz, cut) = {
            let v = s.view.lock().unwrap();
            (v.khz, v.cut)
        };
        if let Some(v) = look_vdsl(x, rate, centre, width, khz) {
            return v;
        }
        // Interference is never more important than a signal with a proof.
        if let Some(k) = khz.filter(|_| s.near) {
            let (c, now) = (if tune.auto { l.centre + l.report.measured.centre_hz } else { tune.centre }, s.view.lock().unwrap().now);
            let x = || x[x.len().saturating_sub((rate * WIDE) as usize)..].to_vec();
            if let Some(report) = s.network.report(now, k * 1000.0 + c, x, rate, c) {
                return Look { report, centre: c, width: CHANNEL };
            }
        }
        let (centre, reach) = if tune.auto { (l.centre + l.report.measured.centre_hz, 3000.0) } else { (tune.centre, 750.0) };
        // Without a proof, a noise is not more important than a probable signal.
        let better = |v: &Look| v.report.state == State::Proved || l.report.state == State::Unknown;
        look_mppt(s, rate, centre, reach, cut, khz)
            .filter(better)
            .or_else(|| look_plc(s, rate, centre, if tune.auto { 4000.0 } else { 0.0 }, cut).filter(better))
            .unwrap_or(l)
    };
    let mut sent = Sent::default();
    let mut radar = decsig_modes::radar::Tracker::default();
    // The middle of its sweeps in the source, Hz.
    let mut middle: Option<f64> = None;
    // Looks that give a different middle.
    let mut moved = 0;
    let mut lock: Option<Lock> = None;
    // The signals before this time are at their end.
    let mut begin = 0.0f64;
    let mut wide = false;
    let mut age = 0;
    // Looks with no name and no output, or with the proved name of a noise.
    let mut nothing = 0;
    // The band of a proved wide signal, and the time of its last proof. An echo can cut
    // the spectrum, and then one part of it is the strongest band.
    let mut held: Option<(f64, f64, f64)> = None;
    while !s.stop.load(Ordering::Relaxed) {
        let (tune, new) = *s.tune.lock().unwrap();
        let (now, rate, iq, ended, cut) = {
            let v = s.view.lock().unwrap();
            (v.now, v.rate, v.iq, v.ended || v.wait, v.cut)
        };
        let changed = new != turn;
        let from = cut.max(if changed { 0.0 } else { begin });
        let first = if from > cut { NEXT } else { FIRST };
        if rate <= 0.0 || now - from < first && !ended || (now - last < STEP && !changed && !(ended && now > last)) {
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
            held = None;
            home.set(false);
            begin = 0.0;
            radar = Default::default();
            middle = None;
            sent = Sent::default();
        }
        // After a slow look, the window also covers all that came since then.
        let from_last = if changed { now } else { last - GRID };
        last = now;
        let clock = Instant::now();
        // The samples from a time to now, and the true time of the first one.
        let part = |from: f64| -> (Vec<C32>, f64) {
            let m = s.memory.lock().unwrap();
            let t0 = from.max(m.base as f64 / rate);
            let a = ((t0 * rate).round() as u64).saturating_sub(m.base) as usize;
            let b = ((now * rate) as u64).saturating_sub(m.base) as usize;
            let b = b.min(m.x.len());
            (m.x[a.min(b)..b].to_vec(), t0)
        };
        let serial = lock.as_ref().is_some_and(|l| matches!(l.mode.as_str(), "mil-188-110" | "stanag-4415"));
        let window = if serial { LONG } else { WINDOW };
        let from = (((now - window).min(from_last) / GRID).floor() * GRID).max(begin).max(cut).max(0.0);
        let newest = (now - NEWEST).max(from);
        let mut result: Option<(Look, f64)> = None;
        // Nothing new goes to the window: the next look takes the full time.
        let mut name_only = false;
        held = held.filter(|h| tune.auto && h.2 >= cut);
        if let Some((c, w, _)) = held {
            let (x, t0) = part((now - WIDE).max(from));
            result = look_wide(&x, rate, c, w).filter(|l| l.report.state == State::Proved).map(|l| (l, t0));
        }
        if result.is_some() {
            // The wide signal is still there.
        } else if let Some(l) = &lock {
            // With a proved mode, only its own test runs. It reads the old part again, so
            // that the error correction has all of a message.
            let old = s.view.lock().unwrap().report.clone();
            let width = if tune.auto { if wide { BROADCAST } else { CHANNEL } } else { tune.width.min(10_000.0) };
            let read = |from: f64| {
                let (x, t0) = part(from);
                let y = channel(&x, rate, l.centre, width);
                let m = measure(&y);
                let again = |c: f64| try_mode(&y, &l.mode, c, m.width_hz).filter(|f| f.proved);
                let f = again(l.offset).or_else(|| again(m.centre_hz))?;
                let mut r = (**old.as_ref()?).clone();
                r.measured = m;
                r.candidates[0].score = r.candidates[0].score.max(0.9);
                r.candidates[0].why.clone_from(&f.why);
                r.found = Some(f);
                Some((r, t0))
            };
            // Old noise can hide the signal in the full window. Then use only the part
            // that proved it.
            let (quick, t0) = match read(from) {
                Some((r, t)) => (Some(r), t),
                None if l.since > from + 0.5 => {
                    begin = l.since;
                    read(l.since).map_or((None, from), |(r, t)| (Some(r), t))
                }
                None => (None, from),
            };
            let end = quick.as_ref().map_or(l.end, |r| (t0 + last_sign(r)).max(l.end));
            let silent = now - end;
            if let Some(report) = quick {
                result = Some((Look { report, centre: l.centre, width }, t0));
            }
            // A follower: only the part after the old signal counts.
            if silent > QUIET + 0.2 {
                let (x, t1) = part(end + 0.1);
                let next = look(&x, rate, iq, tune, false, None);
                if follows(&next.report, &l.mode) {
                    begin = end + 0.1;
                    result = Some((next, t1));
                } else if silent > pause(&l.mode) + 0.5 {
                    // The signal is at its end. Show its last output one time first.
                    // The same mode again needs no new start of the output.
                    let same = next.report.found.as_ref().is_some_and(|f| f.mode == l.mode || f.proved && !follows(&next.report, &l.mode));
                    if !same && (result.is_none() || silent > pause(&l.mode) + 1.5) {
                        begin = end + 0.1;
                        result = Some((next, t1));
                    } else if result.is_none() && next.report.found.as_ref().is_some_and(|f| f.mode == l.mode) {
                        result = Some((next, t1));
                    }
                }
            } else if age % 6 == 5 && result.is_some() {
                // A different mode can fit the same signal better.
                let (x, _) = part(newest.max(now - 8.0));
                let other = look(&x, rate, iq, tune, wide, Some(l.centre));
                let better = follows(&other.report, &l.mode)
                    && other.report.found.as_ref().is_some_and(|f| f.quality > 0.9)
                    && other.report.candidates.iter().all(|c| c.entry.id != l.mode || c.state != State::Proved);
                if better {
                    name_only = true;
                    result = Some((other, now));
                }
            }
            // A proved signal at the dial takes the box from one that is far from it.
            if s.near && tune.auto && !l.near && !name_only {
                let (x, t0) = part(newest);
                if let Some(l) = look_near(&x, rate, false).filter(|l| l.report.state == State::Proved) {
                    name_only = true;
                    result = Some((l, t0));
                }
            }
        } else if newest > from + 1.0 {
            // The new part first: old noise must not hide a new signal.
            let (x, t0) = part(newest);
            let l = look(&x, rate, iq, tune, false, None);
            // The wide reader has no lock, so its name can be on show already.
            let known = l.report.found.as_ref().is_some_and(|f| sent.mode.as_deref() == Some(f.mode));
            if l.report.state == State::Proved && !known {
                name_only = true;
                result = Some((l, t0));
            }
        }
        // Nothing has a name: the new part gets a look each second, the full time less often.
        if result.is_none() && lock.is_none() && !changed && !ended && !wide && nothing > 1 && nothing % 3 != 0 {
            nothing += 1;
            s.view.lock().unwrap().looked = now;
            continue;
        }
        // One weak look does not remove a proved name.
        if result.is_none() && lock.as_ref().is_some_and(|l| now - l.end < pause(&l.mode)) {
            s.view.lock().unwrap().looked = now;
            continue;
        }
        let (Look { report: mut r, mut centre, mut width }, mut t0) = result.unwrap_or_else(|| {
            let (x, t0) = part(from);
            (look(&x, rate, iq, tune, wide, lock.as_ref().map(|l| l.centre)), t0)
        });
        let noise = r.found.as_ref().is_some_and(|f| matches!(f.mode, "solar-mppt" | "power-line"));
        if (width > 11_000.0 || noise) && r.state == State::Proved {
            held = Some((centre, width, now));
        } else if r.state != State::Proved && held.is_some_and(|h| now - h.2 < if h.1 > 11_000.0 { FADE } else { FADE_NOISE }) {
            s.view.lock().unwrap().looked = now;
            continue;
        } else {
            held = None;
        }
        age += 1;
        let idle = r.found.is_none() && r.state == State::Unknown || noise && r.state == State::Proved;
        nothing = if idle && !name_only { nothing + 1 } else { 0 };
        // DRM keeps the wide channel. Each other wide signal gets one look with it.
        let drm = r.found.as_ref().is_some_and(|f| f.mode == "drm");
        wide = tune.auto && (drm || !wide && is_wide(&r));
        s.view.lock().unwrap().looked = now;
        if s.tune.lock().unwrap().1 != turn {
            continue;
        }
        if let Some(f) = &mut r.found
            && let Some(b) = f.map.as_ref().and_then(|m| m.beat)
        {
            // A radar repeats in each part of its band, so the test does not find its middle.
            if tune.auto && iq {
                let hz = if f.mode == "kontayner" { 14e3 } else { b.sweep.khz() * 1000.0 };
                let c = sweep_middle(&part(t0).0, rate, centre, hz);
                // A small change is not worth a jump of the box, and a fade can hide one side.
                let far = middle.zip(c).is_some_and(|(old, c)| (old - c).abs() >= 500.0);
                moved = if far { moved + 1 } else { 0 };
                let c = match (middle, c) {
                    (Some(old), Some(_)) if moved < 4 => Some(old),
                    (old, None) => old.filter(|o| (o - centre).abs() < hz / 2.0),
                    (_, c) => c,
                };
                middle = c;
                if let Some(c) = c.filter(|c| (c - centre).abs() > 1.0) {
                    let (x, t) = part(t0);
                    let y = channel(&x, rate, c, CHANNEL);
                    let again = decsig_modes::radar::read(&y)
                        .filter(|g| g.map.as_ref().and_then(|m| m.beat).is_some_and(|g| (g.period / b.period - 1.0).abs() < 2e-3));
                    if let Some(g) = again {
                        (*f, centre, width, t0) = (g, c, CHANNEL, t);
                        r.measured = measure(&y);
                    }
                }
            }
            radar.follow(f, t0, centre);
            r.state = if f.proved { State::Proved } else { State::Probable };
            // More looks give a better width, and that can change the name.
            if let Some(entry) = crate::library::entry(f.mode)
                && r.candidates.first().is_some_and(|c| c.entry.id != entry.id || c.state != r.state)
            {
                r.candidates.remove(0);
                r.candidates.retain(|c| c.entry.id != entry.id);
                let score = if f.proved { 0.9 + 0.1 * f.quality } else { 0.4 + 0.4 * f.quality };
                r.candidates.insert(0, Candidate { entry, score, state: r.state, why: f.why.clone() });
            }
        }
        let mode = r.found.as_ref().map(|f| f.mode.to_string());
        let mut v = s.view.lock().unwrap();
        if changed || mode.is_some() && mode != sent.mode {
            let t = if name_only { from } else { t0 };
            sent = Sent { mode: mode.clone(), points: t, items: t, data: t, lines: vec![] };
            v.fresh = true;
            v.points.clear();
            v.items.clear();
        }
        let end = t0 + last_sign(&r);
        lock = None;
        if let Some(f) = &mut r.found {
            // The wide reader has no test for a channel.
            if f.proved && !matches!(f.mode, "hft-ull" | "vdsl2" | "solar-mppt" | "power-line") {
                let offset = f.offset_hz;
                let half = f.map.as_ref().and_then(|m| m.beat).map_or(0.0, |b| b.sweep.khz() * 500.0);
                let near = centre + offset + half > NEAR.0 && centre + offset - half < NEAR.1;
                home.set(home.get() || is_near(centre + offset));
                lock = Some(Lock { mode: f.mode.to_string(), centre, offset, end: if name_only { now } else { end }, since: t0, near });
            }
            v.view = Some(f.view);
            let (points, mut items) = (std::mem::take(&mut f.points), std::mem::take(&mut f.items));
            // A window can start at any time, but the lines of a picture keep their place.
            let line = items.first().map_or(0.0, |i| i.t);
            for i in &mut items {
                if let Out::Row(row) = &mut i.out {
                    decsig_modes::fax::in_place(row, t0 + i.t, line);
                }
            }
            // Two looks can put the same item at slightly different times.
            let slack = match items.first().map(|i| &i.out) {
                Some(Out::Row(_)) => 0.1,
                Some(Out::Bits(_)) => 0.03,
                _ => 0.02,
            };
            if !name_only {
                let mark = sent.points;
                for p in points {
                    let t = p.t + t0;
                    if t > mark + 1e-4 {
                        sent.points = sent.points.max(t);
                        v.points.push(Point { t, v: p.v });
                    }
                }
                // The corrected data comes later than the bits, so it has its own mark.
                let (mark, mark_data) = (sent.items, sent.data);
                let ale = sent.mode.as_deref() == Some("ale-2g");
                for i in items {
                    let t = i.t + t0;
                    let new = match &i.out {
                        Out::Line(l) => {
                            // A channel ("A: ") has one line at a time. A later look can lose its
                            // start or its shift to figures.
                            let cut = l.get(1..3) == Some(": ");
                            let same = |o: &(f64, String)| o.1 == *l || cut && o.1.get(..2) == l.get(..2);
                            // A later look can read a weak ALE word in a different way.
                            let again = |o: &(f64, String)| ale && (o.0 - t).abs() < 0.1 && field(&o.1) == field(l);
                            // The tones of a line stay the same for a long time.
                            let tones = l.starts_with("Tones: ");
                            let old =
                                sent.lines.iter().any(|o| (tones || (o.0 - t).abs() < if cut { 0.5 } else { 1.5 }) && same(o) || again(o));
                            if !old {
                                sent.lines.push((t, l.clone()));
                            }
                            !old
                        }
                        Out::Plane(p) => {
                            let key = format!("{p:?}");
                            let old = sent.lines.iter().any(|o| (o.0 - t).abs() < 1.5 && o.1 == key);
                            if !old {
                                sent.lines.push((t, key));
                            }
                            !old
                        }
                        Out::Data(_) => t > mark_data + 0.1,
                        _ => t > mark + slack,
                    };
                    if new {
                        if matches!(i.out, Out::Data(_)) {
                            sent.data = sent.data.max(t);
                        } else {
                            sent.items = sent.items.max(t);
                        }
                        v.items.push(Item { t, out: i.out });
                    }
                }
                sent.lines.retain(|l| l.0 > t0 - 5.0 || l.1.starts_with("Tones: "));
            }
        } else {
            v.view = None;
        }
        v.centre = centre;
        v.width = width;
        v.cost = clock.elapsed().as_secs_f64();
        v.reports += 1;
        v.report = Some(Arc::new(r));
        if name_only {
            // The full look follows at once.
            last = now - STEP;
        }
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

    /// A box on one side of a radar moves to the middle of its sweep.
    #[test]
    fn the_middle_of_a_sweep() {
        let rate = 48_000.0;
        let mut r = Rng::new(2);
        let x: Vec<C32> = (0..96_000)
            .map(|i| {
                let t = (i as f64 / 1200.0).fract() * 0.025;
                // 10 kHz in 25 ms, 2150 Hz under the dial, and a carrier next to it.
                let p = std::f64::consts::TAU * (-2150.0 * i as f64 / rate) + std::f64::consts::PI * 4e5 * (t - 0.0125).powi(2);
                let q = std::f64::consts::TAU * 6000.0 * i as f64 / rate;
                C32::from_polar(1.0, p as f32) + C32::from_polar(1.0, q as f32) + r.gauss() * 0.5
            })
            .collect();
        for width in [9300.0, 10_000.0, 10_600.0] {
            let c = sweep_middle(&x, rate, 300.0, width).unwrap();
            assert!((c + 2150.0).abs() < 350.0, "{width}: {c}");
        }
        assert!(sweep_middle(&x, rate, 15_000.0, 10_000.0).is_none());
    }

    /// A live run gives each character one time, in the right order.
    #[test]
    fn a_live_run_makes_clean_text() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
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

    /// The lines of a fax keep their place, also when a window starts at any time.
    #[test]
    fn the_lines_of_a_fax_stay_in_place() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        // Noise first, then the phasing signal: each half second starts with a white pulse.
        let mut r = Rng::new(7);
        let mut p = 0f64;
        let y: Vec<C32> = (0..(36.0 * FS) as usize)
            .map(|i| {
                let t = i as f64 / FS;
                let white = (t / 0.5).fract() < 0.05;
                p = (p + std::f64::consts::TAU * if white { 400.0 } else { -400.0 } / FS) % std::f64::consts::TAU;
                let level = if t < 7.3 { 0.0 } else { 1.0 };
                C32::new(p.cos() as f32, p.sin() as f32) * level + r.gauss() * 0.1
            })
            .collect();
        let path = std::env::temp_dir().join(format!("decsig-fax-{}.wav", std::process::id()));
        write_audio(&path, &y, FS as u32, 1900.0).unwrap();
        let live = Live::start(Source::File { path: path.clone(), kind: Kind::Audio, again: false }, 2.0);
        let (mut places, clock) = (vec![], Instant::now());
        while clock.elapsed().as_secs() < 60 {
            std::thread::sleep(Duration::from_millis(50));
            let mut v = live.view();
            for i in v.items.drain(..) {
                if let Out::Row(r) = i.out {
                    // The middle of the white points, on a circle.
                    let n = r.len() as f32;
                    let sum: C32 = r
                        .iter()
                        .enumerate()
                        .filter(|(_, v)| **v > 200)
                        .map(|(k, _)| C32::from_polar(1.0, k as f32 / n * std::f32::consts::TAU))
                        .sum();
                    places.push((i.t, (sum.arg() / std::f32::consts::TAU).rem_euclid(1.0)));
                }
            }
            if v.ended && v.looked >= v.now {
                break;
            }
        }
        let _ = std::fs::remove_file(path);
        // The noise before the signal has no place.
        places.retain(|p| p.0 > 8.0);
        assert!(places.len() > 40, "{}", places.len());
        assert!(places.iter().all(|p| (p.1 - 0.025).abs() < 0.02), "{places:.2?}");
    }

    /// The live tests must keep up with the clock, so they run one at a time.
    static ONE: Mutex<()> = Mutex::new(());

    /// The receiver gets a new frequency on the same connection.
    #[test]
    fn a_receiver_gets_a_new_frequency() {
        use decdrm_kiwi::mock::{MockConfig, MockKiwi};
        let kiwi = MockKiwi::start(MockConfig { paced: true, ..Default::default() }).unwrap();
        let live = Live::start(Source::Kiwi { address: kiwi.address(), khz: 8453.0 }, 1.0);
        let wait = |ok: &dyn Fn() -> bool| {
            let clock = Instant::now();
            while !ok() && clock.elapsed().as_secs() < 15 {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(ok(), "{}", live.view().status);
        };
        let sent = |f: &str| kiwi.commands().iter().any(|c| c.starts_with("SET mod=iq") && c.ends_with(f));
        wait(&|| live.view().now > 1.0);
        assert!(sent("freq=8453.000"));
        live.set_dial(4724.5);
        wait(&|| live.view().khz == Some(4724.5) && sent("freq=4724.500"));
        let cut = live.view().cut;
        assert!(cut > 0.9);
        // The samples of the new frequency come after the change.
        wait(&|| live.view().now > cut + 0.5);
        assert_eq!(kiwi.connections(), 1);
    }

    /// An echo makes a notch in a wide signal. Then one half of it does not take the box.
    #[test]
    fn an_echo_does_not_cut_a_wide_signal() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let mut r = Rng::new(3);
        // 6000 Bd at 12 kHz is 48000 Bd at 96 kHz.
        const RATE: f64 = 96_000.0;
        let chips: Vec<C32> =
            (0..450_000).map(|k| C32::from_polar(1.0, std::f32::consts::FRAC_PI_2 * (2 * r.below(2) + k % 2) as f32)).collect();
        let mut x = decsig_dsp::lowpass(&decsig_dsp::shape(&chips, 6000.0, 0.5), 2500.0, 600.0);
        let start = 5 * RATE as usize;
        for i in (start..x.len()).rev() {
            x[i] = x[i] - x[i - 4] * 0.9;
        }
        let x = chan::pass(&x, &chan::model("awgn").unwrap(), 20.0, 0.0, 5);
        // Without its past, the analyser takes one half.
        let auto = Tune { auto: true, centre: 0.0, width: 0.0 };
        assert!(look(&x[start..], RATE, true, auto, false, None).report.state != State::Proved);
        let path = std::env::temp_dir().join(format!("decsig-wide-{}.wav", std::process::id()));
        decsig_dsp::file::write_iq(&path, &x, RATE as u32).unwrap();
        let live = Live::start(Source::File { path: path.clone(), kind: Kind::Iq, again: false }, 1.0);
        let (clock, mut late) = (Instant::now(), 0);
        while clock.elapsed().as_secs() < 40 {
            std::thread::sleep(Duration::from_millis(50));
            let v = live.view();
            if v.ended {
                break;
            }
            if v.now > 7.0 {
                let top = v.report.as_ref().and_then(|r| r.top()).map(|t| t.entry.id.clone());
                assert_eq!(top.as_deref(), Some("hft-ull"), "at {:.1} s", v.now);
                assert!(v.width > 11_000.0, "{} Hz", v.width);
                late += 1;
            }
        }
        let _ = std::fs::remove_file(path);
        assert!(late > 5);
    }

    /// A burst at the dial wins over a stronger carrier that is far from it.
    #[test]
    fn a_move_of_the_band_keeps_the_channel() {
        // The channel is inside the new band.
        assert_eq!(keep_in(9.0e6, 9.5e6, 2.048e6, 24e3), 9.0e6);
        // The band leaves it: the channel goes with the edge.
        assert!((keep_in(9.0e6, 12.0e6, 2.048e6, 24e3) - (12.0e6 - 897_600.0)).abs() < 1.0);
        assert!((keep_in(9.0e6, 5.0e6, 2.048e6, 24e3) - (5.0e6 + 897_600.0)).abs() < 1.0);
    }

    #[test]
    fn the_test_band_moves_on_request() {
        // One second of a quiet mono recording, 48 kHz.
        let mut wav = b"RIFF\x24\x77\x01\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\xbb\0\0\0\x77\x01\0\x02\0\x10\0data\0\x77\x01\0".to_vec();
        (0..48_000u32).for_each(|i| wav.extend(((i * 7919 % 200) as i16 - 100).to_le_bytes()));
        let path = std::env::temp_dir().join(format!("decsig_test_{}.wav", std::process::id()));
        std::fs::write(&path, wav).unwrap();
        let file = Some(path.clone());
        let options = radio::Options { model: radio::Model::Test, hz: 9e6, rate: 2.048e6, address: String::new(), file, converter: 0.0 };
        let l = Live::start(Source::Radio { options, span: 48e3 }, 1.0);
        let wait = |want: &dyn Fn(&View1) -> bool| {
            (0..400).any(|_| {
                std::thread::sleep(Duration::from_millis(10));
                want(&l.view())
            })
        };
        assert!(wait(&|v| v.band.as_ref().is_some_and(|b| !b.rows.is_empty())), "{}", l.view().status);
        l.set_middle(9.3e6);
        assert!(wait(&|v| v.band.as_ref().is_some_and(|b| ((b.from + b.to) / 2.0 - 9.3e6).abs() < 1.0) && v.khz == Some(9000.0)));
        l.set_middle(12e6);
        assert!(wait(&|v| v.khz.is_some_and(|k| k > 11_000.0)));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_radio_prefers_the_signal_at_the_dial() {
        const RATE: f64 = 48_000.0;
        let mut r = Rng::new(5);
        let y = (decsig_modes::mode("stanag-4285").unwrap().generate)(&mut r, 4.0);
        // 12 kHz to 48 kHz, 1.4 kHz above the dial. The filter counts in 12 kHz.
        let up: Vec<C32> = y.iter().flat_map(|v| [*v * 4.0, C32::ZERO, C32::ZERO, C32::ZERO]).collect();
        let up = decsig_dsp::lowpass(&up, 5000.0 / 4.0, 1000.0 / 4.0);
        let turn = |hz: f64, k: usize| C32::from_polar(1.0, (std::f64::consts::TAU * (hz * k as f64 / RATE).fract()) as f32);
        let mut make = |signal: f32| -> Vec<C32> {
            up.iter().enumerate().map(|(k, v)| *v * turn(1400.0, k) * signal + turn(-9000.0, k) * 2.0 + r.gauss() * 0.3).collect()
        };
        let (with, without) = (make(1.0), make(0.0));
        let l = look_near(&with, RATE, false).unwrap();
        assert_eq!((l.report.state, l.report.top().unwrap().entry.id.as_str()), (State::Proved, "stanag-4285"));
        // The carrier alone is not at the dial, thus the usual search takes it.
        assert!(look_near(&without, RATE, false).is_none());
        // A stronger signal of the same type in the next channel does not take the box.
        let next: Vec<C32> = with.iter().enumerate().map(|(k, v)| *v + up[(k + 9000) % up.len()] * turn(4400.0, k) * 2.0).collect();
        let l = look_near(&next, RATE, false).unwrap();
        assert_eq!(l.report.state, State::Proved);
        assert!((l.signal() - 1400.0).abs() < 60.0, "{} Hz, {:?}", l.signal(), l.report.top().map(|t| &t.entry.id));
        let auto = Tune { auto: true, centre: 0.0, width: 0.0 };
        assert!((look(&without, RATE, true, auto, false, None).centre + 9000.0).abs() < 60.0);
        // Interference far from the dial has no proof, so the box stays at the dial.
        let l = look_radio(&without, RATE, true, auto, false, false);
        assert!(l.report.state != State::Proved && l.centre.abs() < 3000.0, "{} Hz", l.centre);
        // A proof far from the dial takes the box, but not after a proof at the dial.
        let far: Vec<C32> = up.iter().enumerate().map(|(k, v)| *v * turn(-9000.0, k) + r.gauss() * 0.3).collect();
        let l = look_radio(&far, RATE, true, auto, false, false);
        assert!(l.report.state == State::Proved && (l.signal() + 9000.0).abs() < 60.0, "{} Hz", l.signal());
        assert!(look_radio(&far, RATE, true, auto, false, true).centre.abs() < 3000.0);
    }

    /// A second signal gets its name soon after it starts.
    #[test]
    fn a_new_mode_replaces_the_old_one() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let mut r = Rng::new(9);
        let make = |id: &str, secs: f64, r: &mut Rng| (decsig_modes::mode(id).unwrap().generate)(r, secs);
        let mut x = make("ale-2g", 8.0, &mut r);
        x.resize(x.len() + FS as usize, C32::ZERO);
        let change = x.len() as f64 / FS;
        x.extend(make("stanag-4285", 9.0, &mut r));
        let y = chan::pass(&x, &chan::model("awgn").unwrap(), 12.0, 0.0, 4);
        let path = std::env::temp_dir().join(format!("decsig-change-{}.wav", std::process::id()));
        write_audio(&path, &y, FS as u32, 1800.0).unwrap();
        let live = Live::start(Source::File { path: path.clone(), kind: Kind::Audio, again: false }, 1.0);
        let clock = Instant::now();
        let (mut old, mut at) = (false, None);
        while clock.elapsed().as_secs() < 40 && at.is_none() {
            std::thread::sleep(Duration::from_millis(50));
            let v = live.view();
            let Some(t) = v.report.as_ref().and_then(|r| r.top()).filter(|t| t.state == State::Proved) else { continue };
            old |= t.entry.id == "ale-2g";
            if t.entry.id == "stanag-4285" {
                at = Some(v.now);
            }
        }
        let _ = std::fs::remove_file(path);
        println!("change at {change:.1} s, name at {at:?}");
        // The usual time is about 2 s. A CI machine is slow and has other work.
        let most = if std::env::var_os("CI").is_some() { 8.0 } else { 4.0 };
        assert!(old && at.is_some_and(|t| t - change < most), "change at {change:.1} s, name at {at:?}");
    }
}
