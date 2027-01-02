// made by CasualArclamp
//! decsig: name and decode the signals of a recording.

/// The tests use many large blocks of memory for a short time. The allocator of the system
/// is slow with them.
#[global_allocator]
static MEMORY: mimalloc::MiMalloc = mimalloc::MiMalloc;

use decsig_dsp::chan::{model, models, pass};
use decsig_dsp::file::{Kind, Recording, read, write_audio};
use decsig_dsp::{C32, FS, Rng, channel, spec};
use decsig_engine::identify::{
    AUDIO_CENTRES, BROADCAST, Scope, identify, identify_mppt, identify_plc, identify_vdsl, identify_wide, is_wide, name,
};
use decsig_engine::live::{Live, Source, radio};
use decsig_engine::{Report, State, measure};
use decsig_modes::codes::{self, Code};
use decsig_modes::fleet::{Fleet, place};
use decsig_modes::{Found, Out, all, mode};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str = "decsig: name and decode HF signals

  decsig identify FILE [--centre HZ] [--width HZ] [--start S] [--seconds S]
                       [--iq | --audio] [--json] [--mode ID] [--code CODE]
  decsig watch FILE [--speed X] [--code CODE]   run a file as a live signal, and print each change
  decsig radio                     the receivers, and which ones are connected
  decsig radio NAME --khz KHZ [--seconds S] [--rate SPS] [--span HZ] [--address HOST:PORT]
                       [--file FIRMWARE] [--converter MHZ]   decode a channel of a receiver
  decsig bits FILE [--code CODE]   read a text file of 0 and 1
  decsig score FILE...             one line for each file
  decsig make MODE FILE.wav [--seconds S] [--snr DB] [--channel KEY] [--seed N]
  decsig curve [MODE...] [--channel KEY] [--snr A,B,C] [--seconds S] [--runs N]
  decsig modes                     the modes and the channels

CODE is auto (find the correct format), strings (list readable text), ascii7, ascii, ita1, ita2, mtk2,
ccir476, hex or binary.

FILE is WAV, FLAC, MP3 or Ogg. The SNR is in 3 kHz.";

struct Args(Vec<String>);

impl Args {
    fn flag(&mut self, f: &str) -> bool {
        let n = self.0.len();
        self.0.retain(|a| a != f);
        n != self.0.len()
    }
    fn value(&mut self, f: &str) -> Result<Option<String>, String> {
        let Some(i) = self.0.iter().position(|a| a == f) else { return Ok(None) };
        self.0.remove(i);
        if i < self.0.len() { Ok(Some(self.0.remove(i))) } else { Err(format!("{f} needs a value")) }
    }
    fn number(&mut self, f: &str) -> Result<Option<f64>, String> {
        self.value(f)?.map(|v| v.parse().map_err(|_| format!("{f}: {v} is not a number"))).transpose()
    }
}

/// The strongest channel of a recording at 12 kHz: (signal, centre).
fn select(r: &Recording, centre: Option<f64>, width: Option<f64>) -> (Vec<C32>, f64) {
    let n = 4800.min(r.x.len()).max(64);
    let hz = r.rate / n as f64;
    let c = centre.unwrap_or_else(|| {
        let p = spec::psd(&r.x, n);
        measure::band(&p, hz).map_or(0.0, |(a, b, _)| ((a + b) as f64 / 2.0 - (n / 2) as f64) * hz)
    });
    (channel(&r.x, r.rate, c, width.unwrap_or(8000.0)), c)
}

fn run(r: &Recording, centre: Option<f64>, width: Option<f64>) -> (Report, f64) {
    let found = run_radio(r, centre, width);
    if found.0.state == State::Proved || !r.iq {
        return found;
    }
    let part = &r.x[r.x.len().saturating_sub((r.rate * 1.5) as usize)..];
    let c = centre.unwrap_or(1500.0);
    if let Some(v) = identify_vdsl(part, r.rate, c, width.unwrap_or(40_000.0), None) {
        return (v, c);
    }
    let c = centre.unwrap_or(found.1 + found.0.measured.centre_hz);
    let n = (r.rate / 250.0) as usize;
    if n >= 300 {
        let scope = Scope { power: spec::psd(&r.x, n), from: -r.rate / 2.0, bin: r.rate / n as f64 };
        let reach = if centre.is_some() { 750.0 } else { 3000.0 };
        let better = |v: &Report| v.state == State::Proved || found.0.state == State::Unknown;
        if let Some(v) = identify_mppt(&r.x, r.rate, c, &scope, c, reach).filter(better) {
            return (v, c);
        }
    }
    let last = &r.x[r.x.len().saturating_sub((r.rate * 8.0) as usize)..];
    identify_plc(last, r.rate, c, if centre.is_some() { 0.0 } else { 4000.0 })
        .filter(|v| v.state == State::Proved || found.0.state == State::Unknown)
        .map_or(found, |v| (v, c))
}

/// All modes that come through the air.
fn run_radio(r: &Recording, centre: Option<f64>, width: Option<f64>) -> (Report, f64) {
    if r.rate > 20_000.0 {
        let part = &r.x[r.x.len().saturating_sub((r.rate * 1.5) as usize)..];
        let n = ((r.rate / 50.0) as usize).max(64);
        let hz = r.rate / n as f64;
        let auto = measure::band(&spec::psd(part, n), hz)
            .map_or((0.0, 0.0), |(a, b, _)| (((a + b) as f64 / 2.0 - (n / 2) as f64) * hz, (b - a + 1) as f64 * hz));
        let (c, w) = (centre.unwrap_or(auto.0), width.unwrap_or(auto.1));
        if w > 11_000.0
            && let Some(rep) = identify_wide(part, r.rate, c, w)
        {
            return (rep, c);
        }
    }
    let (x, c) = select(r, centre, width);
    let hints: Vec<f64> = if r.iq { vec![] } else { AUDIO_CENTRES.iter().map(|a| a - c).collect() };
    let first = identify(&x, &hints);
    if width.is_none() && is_wide(&first) {
        // A broadcast signal needs its full channel.
        let (x, c) = select(r, centre, Some(BROADCAST));
        let again = identify(&x, &hints);
        if again.found.as_ref().is_some_and(|f| f.mode == "drm") {
            return (again, c);
        }
    }
    (first, c)
}

/// Run a file as a live signal and print each change of the name, with its time.
/// `seconds` is for a source without an end.
fn watch(source: Source, speed: f64, code: &str, seconds: f64) {
    let live = Live::start(source, speed);
    let (mut last, mut seen, mut data) = (String::new(), 0, vec![]);
    let mut fleet = Fleet::default();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(20));
        let mut v = live.view();
        v.fresh = false;
        let items = std::mem::take(&mut v.items);
        for i in items {
            match i.out {
                Out::Data(b) => data.extend(b),
                Out::Line(l) => println!("{:7.1} s  {l}", i.t),
                Out::Plane(p) => fleet.add(i.t, &p),
                _ => {}
            }
        }
        (v.rows, v.points) = (vec![], vec![]);
        if v.reports != seen {
            seen = v.reports;
            let name = v.report.as_ref().map_or("-".into(), |r| {
                let d = r.found.as_ref().map_or("", |f| f.detail.as_str());
                let d = d.split(", symbol").next().unwrap_or(d);
                r.top().map_or("Unknown".into(), |t| format!("{} ({}) {d}", t.entry.name, t.state.word()))
            });
            if name != last {
                println!("{:7.1} s  {name}   [look {:.2} s]", v.now, v.cost);
                last = name;
            }
        }
        if v.failed {
            eprintln!("{}", v.status);
        }
        if v.failed || (v.ended && v.looked >= v.now) || v.now > seconds {
            if let Some(b) = &v.band {
                eprintln!("{}: {:.3} to {:.3} MHz, {} band rows, {} blocks lost", b.name, b.from / 1e6, b.to / 1e6, b.rows.len(), b.lost);
            }
            break;
        }
    }
    if !fleet.0.is_empty() {
        println!("Aircraft: ICAO | flight | registration | station | position | last | message");
    }
    for r in &fleet.0 {
        let p = &r.plane;
        let icao = p.icao.map_or("-".into(), |i| format!("{i:06X}"));
        let at = p.at.map_or("-".into(), |a| place(a.0, a.1));
        println!("{icao}|{}|{}|{}|{at}|{:.0} s|{}", p.flight, p.reg, p.station, r.t, p.what);
    }
    if fleet.0.is_empty()
        && let Ok(t) = decode(&data, code)
    {
        println!("{t}");
    }
}

fn cut(r: &mut Recording, start: f64, seconds: f64) {
    let a = ((start * r.rate) as usize).min(r.x.len());
    let b = (a + (seconds * r.rate) as usize).min(r.x.len());
    r.x = r.x[a..b].to_vec();
}

fn text(f: &Found) -> String {
    let mut s = String::new();
    let mut rows = 0;
    let corrected = f.items.iter().any(|i| matches!(i.out, Out::Data(_) | Out::Text(_) | Out::Line(_)));
    for i in &f.items {
        match &i.out {
            Out::Text(t) => s += t,
            Out::Line(l) => s += &format!("{:7.1} s  {l}\n", i.t),
            Out::Bits(_) if corrected => {}
            Out::Bits(b) | Out::Data(b) => s += &format!("{:7.1} s  {}\n", i.t, b.iter().map(|b| char::from(b'0' + b)).collect::<String>()),
            Out::Row(_) => rows += 1,
            Out::Plane(_) => {}
        }
    }
    if rows > 0 {
        s += &format!("{rows} picture lines");
    }
    s
}

/// The bits of a mode, after the error correction when there is one.
fn bits(f: &Found) -> Vec<u8> {
    let data: Vec<u8> = f.items.iter().filter_map(|i| if let Out::Data(b) = &i.out { Some(b.clone()) } else { None }).flatten().collect();
    if data.is_empty() {
        f.items.iter().filter_map(|i| if let Out::Bits(b) = &i.out { Some(b.clone()) } else { None }).flatten().collect()
    } else {
        data
    }
}

fn decode(b: &[u8], code: &str) -> Result<String, String> {
    if code == "auto" {
        if let Some((note, text)) = decsig_modes::packet::read(b) {
            return Ok(format!("Auto: {note}\n{text}"));
        }
        return Ok(match codes::auto(b) {
            Some(a) => format!("Auto: {}, from bit {}\n{}\n", a.format.label(), a.at, a.text),
            None => format!("Auto: no format gives readable text in {} bits\n", b.len()),
        });
    }
    if code == "strings" {
        let h = codes::strings(b);
        let mut s = format!("Strings: {} in {} bits\n", h.len(), b.len());
        for h in h {
            s += &format!("bit {} ({}):\n{}\n", h.at, h.format.label(), h.text.trim());
        }
        return Ok(s);
    }
    let (_, code) = NAMES.iter().find(|n| n.0 == code).ok_or_else(|| format!("no code {code}"))?;
    let (f, at) = codes::fit(b, *code);
    Ok(format!("{}, from bit {at}\n{}\n", f.label(), codes::read(b, f, at)))
}

const NAMES: [(&str, Code); 8] = [
    ("ascii7", Code::Ascii7),
    ("ascii", Code::Ascii8),
    ("ita1", Code::Ita1),
    ("ita2", Code::Ita2),
    ("mtk2", Code::Mtk2),
    ("ccir476", Code::Ccir476),
    ("hex", Code::Hex),
    ("binary", Code::Binary),
];

fn json(r: &Report, centre: f64) -> serde_json::Value {
    let c: Vec<_> = r
        .candidates
        .iter()
        .take(5)
        .map(|c| serde_json::json!({"id": c.entry.id, "name": c.entry.name, "state": c.state.word(), "score": c.score, "why": c.why}))
        .collect();
    serde_json::json!({
        "state": r.state.word(),
        "mode": r.top().map(|t| t.entry.id.clone()),
        "centre_hz": centre + r.found.as_ref().map_or(r.measured.centre_hz, |f| f.offset_hz),
        "width_hz": r.measured.width_hz,
        "snr_db": r.measured.snr_db,
        "baud_line_hz": r.measured.best_line().map(|l| l.0),
        "frame_ms": r.measured.best_peak().map(|p| p.0),
        "detail": r.found.as_ref().map(|f| f.detail.clone()),
        "candidates": c,
        "output": r.found.as_ref().map(text),
    })
}

fn main() -> ExitCode {
    match command(Args(std::env::args().skip(1).collect())) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("decsig: {e}");
            ExitCode::FAILURE
        }
    }
}

fn command(mut a: Args) -> Result<(), String> {
    if a.0.is_empty() || a.flag("--help") {
        println!("{HELP}");
        return Ok(());
    }
    let what = a.0.remove(0);
    let kind = if a.flag("--iq") {
        Kind::Iq
    } else if a.flag("--audio") {
        Kind::Audio
    } else {
        Kind::Auto
    };
    match what.as_str() {
        "identify" => {
            let (centre, width) = (a.number("--centre")?, a.number("--width")?);
            let (start, seconds) = (a.number("--start")?.unwrap_or(0.0), a.number("--seconds")?.unwrap_or(60.0));
            let code = a.value("--code")?;
            let (as_json, only) = (a.flag("--json"), a.value("--mode")?);
            let file = a.0.first().ok_or("name a file")?;
            let mut r = read(Path::new(file), kind)?;
            cut(&mut r, start, seconds);
            if let Some(id) = only {
                let (x, c) = select(&r, centre, width);
                let m = measure::measure(&x);
                let f = decsig_engine::identify::try_mode(&x, &id, m.centre_hz, m.width_hz).ok_or("the test found nothing")?;
                println!("{} at {:.1} Hz: {} | {}\n{}", name(f.mode), c + f.offset_hz, f.detail, f.why, text(&f));
                return Ok(());
            }
            let (rep, c) = run(&r, centre, width);
            if as_json {
                println!("{:#}", json(&rep, c));
                return Ok(());
            }
            let m = &rep.measured;
            println!("Signal at {:.0} Hz, {:.0} Hz wide, SNR {:.0} dB in 3 kHz", c + m.centre_hz, m.width_hz, m.snr_db);
            println!(
                "Baud line {}, frame {}",
                m.best_line().map_or("none".into(), |l| format!("{:.2} Hz", l.0)),
                m.best_peak().map_or("none".into(), |p| format!("{:.2} ms", p.0))
            );
            match rep.top() {
                Some(t) => println!("{}: {} ({:.0} %)", t.entry.name, t.state.word(), t.score * 100.0),
                None => println!("Unknown"),
            }
            for c in rep.candidates.iter().take(5) {
                println!("  {:>3.0} %  {:28} {}", c.score * 100.0, c.entry.name, c.why);
            }
            if let Some(f) = &rep.found {
                match &code {
                    Some(c) => println!("{}\n{}", f.detail, decode(&bits(f), c)?),
                    None => println!("{}\n{}", f.detail, text(f)),
                }
            }
        }
        "watch" => {
            let speed = a.number("--speed")?.unwrap_or(1.0);
            let code = a.value("--code")?;
            let file = a.0.first().ok_or("name a file")?;
            let s = Source::File { path: PathBuf::from(file), kind, again: false };
            watch(s, speed, code.as_deref().unwrap_or("auto"), f64::INFINITY);
        }
        "radio" => {
            let khz = a.number("--khz")?.unwrap_or(10_000.0);
            let (rate, span) = (a.number("--rate")?.unwrap_or(0.0), a.number("--span")?.unwrap_or(48e3));
            let converter = a.number("--converter")?.unwrap_or(0.0) * 1e6;
            let (seconds, code) = (a.number("--seconds")?.unwrap_or(60.0), a.value("--code")?);
            let (address, file) = (a.value("--address")?.unwrap_or_default(), a.value("--file")?.map(PathBuf::from));
            let Some(name) = a.0.first() else {
                let found = radio::connected();
                for m in radio::Model::ALL {
                    println!("{:10} {}{}", m.key(), m.name(), if found.contains(&m) { "  (connected)" } else { "" });
                }
                return Ok(());
            };
            let model = radio::Model::parse(name).ok_or_else(|| format!("no receiver {name}"))?;
            let options = radio::Options { model, hz: khz * 1000.0, rate, address, file, converter };
            watch(Source::Radio { options, span }, 1.0, code.as_deref().unwrap_or("auto"), seconds);
        }
        "bits" => {
            let code = a.value("--code")?.unwrap_or("auto".into());
            let file = a.0.first().ok_or("name a file")?;
            let t = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
            let b: Vec<u8> = t.bytes().filter(|c| matches!(c, b'0' | b'1')).map(|c| c - b'0').collect();
            print!("{}", decode(&b, &code)?);
        }
        "score" => {
            for f in &a.0 {
                let short: String =
                    Path::new(f).file_name().map(|n| n.to_string_lossy().chars().skip(9).take(44).collect()).unwrap_or_default();
                let mut r = match read(Path::new(f), kind) {
                    Ok(r) => r,
                    Err(e) => {
                        println!("{short:44} {e}");
                        continue;
                    }
                };
                cut(&mut r, 0.0, 30.0);
                let len = r.x.len() as f64 / r.rate;
                let (rep, _) = run(&r, None, None);
                let t = rep.top().map_or("-".into(), |t| format!("{} ({})", t.entry.id, t.state.word()));
                println!("{short:44} {len:5.1} s {:6.0} Hz  {t:28} {}", rep.measured.width_hz, rep.found.map_or(String::new(), |f| f.why));
            }
        }
        "make" => {
            let (secs, snr, seed) = (a.number("--seconds")?.unwrap_or(20.0), a.number("--snr")?, a.number("--seed")?.unwrap_or(1.0) as u64);
            let ch = a.value("--channel")?.unwrap_or("awgn".into());
            let [id, file] = &a.0[..] else { return Err("give a mode and a file".into()) };
            let m = mode(id).ok_or_else(|| format!("no mode {id}"))?;
            let x = (m.generate)(&mut Rng::new(seed), secs);
            let x = match snr {
                Some(s) => pass(&x, &model(&ch).ok_or("no such channel")?, s as f32, 0.0, seed),
                None => x,
            };
            write_audio(&PathBuf::from(file), &x, FS as u32, 1500.0).map_err(|e| e.to_string())?;
        }
        "curve" => {
            let key = a.value("--channel")?.unwrap_or("awgn".into());
            let ch = model(&key).ok_or("no such channel")?;
            let snrs: Vec<f32> =
                a.value("--snr")?.unwrap_or("-10,-5,0,5,10".into()).split(',').filter_map(|v| v.trim().parse().ok()).collect();
            let (secs, runs) = (a.number("--seconds")?.unwrap_or(10.0), a.number("--runs")?.unwrap_or(20.0) as u64);
            print!("{:12}", format!("{key} {secs:.0} s"));
            snrs.iter().for_each(|s| print!("{s:>15} dB"));
            println!("\n{:12}{}", "", "  right wrong unkn".repeat(snrs.len()));
            for m in all().iter().filter(|m| a.0.is_empty() || a.0.iter().any(|v| v == m.id)) {
                print!("{:12}", m.id);
                // A slow mode gets the time that its messages need.
                let secs = secs.max(m.seconds + 2.0);
                for &snr in &snrs {
                    let jobs: Vec<u64> = (0..runs).collect();
                    let r: Vec<Option<String>> = std::thread::scope(|s| {
                        let ch = &ch;
                        let hs: Vec<_> = jobs
                            .chunks(jobs.len().div_ceil(6))
                            .map(|c| {
                                s.spawn(move || {
                                    c.iter()
                                        .map(|&seed| {
                                            let mut r = Rng::new(seed * 7 + 1);
                                            let x = (m.generate)(&mut r, secs);
                                            let rep = identify(&pass(&x, ch, snr, r.unit() * 60.0 - 30.0, seed + 100), &[0.0]);
                                            (rep.state == State::Proved).then(|| rep.candidates[0].entry.id.clone())
                                        })
                                        .collect::<Vec<_>>()
                                })
                            })
                            .collect();
                        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
                    });
                    let right = r.iter().flatten().filter(|v| *v == m.id).count();
                    let named = r.iter().flatten().count();
                    let wrong: Vec<&String> = r.iter().flatten().filter(|v| *v != m.id).collect();
                    print!("  {:>5} {:>5} {:>4}", right, named - right, r.len() - named);
                    if !wrong.is_empty() {
                        eprint!("[{} as {}]", m.id, wrong[0]);
                    }
                }
                println!();
            }
        }
        "--version" => println!("decsig {}", env!("CARGO_PKG_VERSION")),
        "modes" => {
            all().iter().for_each(|m| println!("{:12} {}", m.id, name(m.id)));
            println!();
            models().iter().for_each(|m| println!("{:12} {}", m.key, m.name));
        }
        w => return Err(format!("no command {w}\n\n{HELP}")),
    }
    Ok(())
}
