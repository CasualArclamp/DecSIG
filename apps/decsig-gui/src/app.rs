// made by CasualArclamp
//! The window: all measurement views are open. A radio adds the band strip and its panel.

use crate::look::{APP, AXIS, BAD, BAR, DIM, GOOD, HEAD, LINE, SELECT, TEXT, WARN, WELL, font};
use crate::select::{self, Drag, Part};
use crate::views::{Dots, Graph, Mark, Picture, Waterfall, snap};
use decsig_dsp::file::Kind;
use decsig_engine::card::{self, Feed};
use decsig_engine::kiwis::{self, Receiver};
use decsig_engine::live::{self, Live, Source, Tune};
use decsig_engine::measure::{ACF_MS, BAUD_MAX};
use decsig_engine::monitor::{self, Band, Monitor};
use decsig_engine::{Report, State};
use decsig_modes::codes::{self, Code};
use decsig_modes::{Item, Out, Point, View};
use eframe::egui::{self, Align2, Color32, ColorImage, Pos2, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, SyncSender};

/// Seconds between the reception of a symbol and its dot. The analyser needs this time.
const LAG: f64 = 2.6;

/// Bits that the codes and the string search read.
const MOST_BITS: usize = 60_000;

/// What the decoder panel shows.
#[derive(Clone, Copy, PartialEq)]
pub enum Show {
    /// The output of the mode itself.
    Decoder,
    /// All bits with the format that the search finds.
    Auto,
    Strings,
    Code(Code),
}

impl Show {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Show::Auto),
            "strings" => Some(Show::Strings),
            s => Some(Show::Code(match s {
                "ascii7" => Code::Ascii7,
                "ascii" | "ascii8" => Code::Ascii8,
                "ita1" => Code::Ita1,
                "ita2" => Code::Ita2,
                "mtk2" => Code::Mtk2,
                "ccir476" => Code::Ccir476,
                "hex" => Code::Hex,
                "binary" => Code::Binary,
                _ => return None,
            })),
        }
    }
}

use crate::aircraft::Aircraft;
use crate::fax_file::FaxFile;
use crate::freq_display;
use crate::history::History;
use crate::look::PANEL;
use crate::looks::Looks;
use crate::network::Network;
use crate::radio_panel::{Move, Radio};
use decsig_modes::fax::Page;

const DIAL_HEIGHT: f32 = 26.0;

/// The window with the receivers that let apps connect.
#[derive(Default)]
struct Kiwis {
    shown: bool,
    list: Vec<Receiver>,
    find: String,
    note: String,
    job: Option<Job>,
}

type Job = mpsc::Receiver<Result<Vec<Receiver>, String>>;

impl Kiwis {
    fn load(&mut self) {
        let (tell, job) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tell.send(kiwis::download());
        });
        self.job = Some(job);
        self.note = "Getting the list".into();
    }

    /// Gives the address of the receiver that the user selects.
    fn show(&mut self, ctx: &egui::Context, khz: Option<f64>) -> Option<String> {
        if let Some(r) = self.job.as_ref().and_then(|j| j.try_recv().ok()) {
            self.job = None;
            match r {
                Ok(l) => {
                    self.note = format!("{} receivers permit apps", l.len());
                    self.list = l;
                }
                Err(e) => self.note = e,
            }
        }
        let mut pick = None;
        let mut shown = self.shown;
        let frame = egui::Frame::new().fill(PANEL).stroke(egui::Stroke::new(1.0, LINE)).inner_margin(8.0);
        egui::Window::new("KiwiSDR receivers").open(&mut shown).frame(frame).default_pos([200.0, 40.0]).default_size([640.0, 420.0]).show(
            ctx,
            |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.find).hint_text("Find a place or a name").desired_width(220.0));
                    if ui.add_enabled(self.job.is_none(), egui::Button::new("Update")).clicked() {
                        self.load();
                    }
                    ui.label(RichText::new(&self.note).color(DIM));
                });
                let find = self.find.trim().to_lowercase();
                let rows: Vec<&Receiver> = self
                    .list
                    .iter()
                    .filter(|r| khz.is_none_or(|k| r.covers(k)))
                    .filter(|r| find.is_empty() || r.location.to_lowercase().contains(&find) || r.name.to_lowercase().contains(&find))
                    .collect();
                egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 18.0, rows.len(), |ui, range| {
                    for r in &rows[range] {
                        let snr = r.snr.map_or("     ".into(), |s| format!("{s:2} dB"));
                        let line = format!("{snr}  {}/{} free  {}  {}", r.free, r.channels, r.location.trim(), r.name.trim());
                        let color = if r.free > 0 { TEXT } else { DIM };
                        let l = egui::Button::new(RichText::new(line).color(color).size(12.0)).frame(false).truncate();
                        if ui.add_enabled(r.free > 0, l).on_hover_text(&r.address).clicked() {
                            pick = Some(r.address.clone());
                        }
                    }
                });
            },
        );
        self.shown = shown;
        pick
    }
}

type Question = (u64, Vec<u8>, Show);

/// Reads the bits on its own thread: a search takes longer than one frame.
struct Reader {
    ask: SyncSender<Question>,
    answer: mpsc::Receiver<(u64, String, String)>,
    /// The bits and the choice of the last question.
    asked: Option<(usize, usize, Show)>,
    turn: u64,
    note: String,
    text: String,
}

impl Reader {
    fn new() -> Self {
        let (ask, questions) = mpsc::sync_channel::<Question>(1);
        let (tell, answer) = mpsc::channel();
        std::thread::spawn(move || {
            // The format of the last answer, and the bits that it had.
            let mut old: Option<(codes::Format, usize)> = None;
            for (turn, bits, show) in questions {
                // Fewer bits: a new signal.
                if old.is_some_and(|o| 2 * bits.len() < o.1) {
                    old = None;
                }
                let (note, text) = match show {
                    Show::Code(c) => {
                        let (f, at) = codes::fit(&bits, c);
                        (f.label(), codes::read(&bits, f, at))
                    }
                    Show::Decoder | Show::Auto if let Some((note, text)) = decsig_modes::packet::read(&bits) => {
                        (format!("Auto: {note}"), text)
                    }
                    Show::Decoder | Show::Auto => match codes::auto_after(&bits, old.map(|o| o.0)) {
                        Some(a) => {
                            old = Some((a.format, bits.len()));
                            (format!("Auto: {}, from bit {}", a.format.label(), a.at), a.text)
                        }
                        None => ("Auto: no format gives readable text".into(), String::new()),
                    },
                    Show::Strings => {
                        let h = codes::strings(&bits);
                        let lines: Vec<String> =
                            h.iter().map(|h| format!("bit {}  {}\n{}\n", h.at, h.format.label(), h.text.trim())).collect();
                        (format!("Strings: {} in {} bits", h.len(), bits.len()), lines.join("\n"))
                    }
                };
                if tell.send((turn, note, text)).is_err() {
                    break;
                }
            }
        });
        Self { ask, answer, asked: None, turn: 0, note: String::new(), text: String::new() }
    }

    fn clear(&mut self) {
        self.turn += 1;
        self.asked = None;
        self.note.clear();
        self.text.clear();
    }

    /// `total` tells one state of the bits from the next.
    fn look(&mut self, bits: &VecDeque<u8>, show: Show) {
        while let Ok((turn, note, text)) = self.answer.try_recv() {
            if turn == self.turn {
                (self.note, self.text) = (note, text);
            }
        }
        let sum = bits.iter().rev().take(256).fold(0usize, |a, b| a.wrapping_mul(3).wrapping_add(usize::from(*b)));
        let now = Some((bits.len(), sum, show));
        if self.asked.is_some_and(|a| a.2 != show) {
            self.clear();
        }
        if self.asked != now && !bits.is_empty() && self.ask.try_send((self.turn, bits.iter().copied().collect(), show)).is_ok() {
            self.asked = now;
        }
    }
}

pub struct App {
    live: Option<Live>,
    name: String,
    khz: Option<f64>,
    rate: f64,
    iq: bool,
    status: String,
    failed: bool,
    report: Option<Arc<Report>>,
    centre: f64,
    cost: f64,
    view: Option<View>,
    waterfall: Waterfall,
    /// The part of the source on show, 0 to 1.
    span: (f64, f64),
    drag: Option<Drag>,
    /// The box round the signal.
    band: Option<Band>,
    /// Drags for a test without a mouse: from and to, points. One each second.
    pub test_drags: Vec<(egui::Pos2, egui::Pos2)>,
    /// Let the button go at the end of the last drag.
    pub test_drop: bool,
    /// The drags use the right button.
    pub test_right: bool,
    /// Save the picture of a fax here at the time of the screenshot.
    pub test_picture: Option<PathBuf>,
    /// The drags start at this time, s.
    pub test_from: f64,
    test_step: u32,
    /// Points that wait for their time, and points on show.
    wait: VecDeque<Point>,
    dots: VecDeque<Point>,
    keep: usize,
    clock: f64,
    text: String,
    history: History,
    show_history: bool,
    bits: VecDeque<u8>,
    /// Bits after the error correction.
    data: VecDeque<u8>,
    show: Show,
    reader: Reader,
    /// Bits in one frame of the mode, for the raster.
    frame: usize,
    /// The last looks at a radar, and the sweeps since the last one.
    looks: Looks,
    sweeps: Vec<Point>,
    reports: u64,
    /// Show only the moving echoes.
    pub moving: bool,
    wheel: f32,
    page: Page,
    fax_file: FaxFile,
    /// The page length, the lines below the view and the size of the drawn picture.
    fax_at: (usize, usize, [usize; 2]),
    /// Lines of the page below the view. 0 follows the newest line.
    fax_back: f64,
    p_dots: Picture,
    p_bits: Picture,
    p_fax: Picture,
    acf_cursor: Option<f64>,
    baud_cursor: Option<f64>,
    tone_cursor: Option<f64>,
    kiwi: String,
    kiwi_khz: String,
    /// The frequency display, Hz. With a time, the change is not at the receiver yet.
    dial: f64,
    dial_at: Option<f64>,
    /// The source has a frequency display: a KiwiSDR or a radio.
    dialled: bool,
    radio: Radio,
    aircraft: Aircraft,
    network: Network,
    kiwi_open: bool,
    about: bool,
    monitor: Option<Monitor>,
    volume: f32,
    /// The sound output of the Monitor. Empty = the usual one.
    output: String,
    outputs: Vec<String>,
    card_open: bool,
    cards: Vec<String>,
    card: String,
    feed: Feed,
    card_khz: String,
    kiwis: Kiwis,
    shot: Option<(PathBuf, f64)>,
    asked: bool,
    frames: VecDeque<f64>,
}

/// Frames before each test drag.
const TEST_WAIT: u32 = 240;

impl App {
    pub fn new(cc: &eframe::CreationContext, source: Option<Source>, shot: Option<(PathBuf, f64)>, show: Option<Show>) -> Self {
        crate::look::apply(&cc.egui_ctx);
        let mut a = Self {
            live: None,
            name: String::new(),
            khz: None,
            rate: 0.0,
            iq: false,
            status: "Open a file, a sound card, a KiwiSDR or a radio".into(),
            failed: false,
            report: None,
            centre: 0.0,
            cost: 0.0,
            view: None,
            waterfall: Waterfall::new(),
            span: (0.0, 1.0),
            drag: None,
            band: None,
            test_drags: vec![],
            test_drop: true,
            test_right: false,
            test_picture: None,
            test_from: 0.0,
            test_step: 0,
            wait: VecDeque::new(),
            dots: VecDeque::new(),
            keep: 2000,
            clock: 0.0,
            text: String::new(),
            bits: VecDeque::new(),
            data: VecDeque::new(),
            show: Show::Decoder,
            reader: Reader::new(),
            frame: 0,
            looks: Looks::default(),
            sweeps: vec![],
            reports: 0,
            moving: false,
            wheel: 0.0,
            page: Default::default(),
            fax_file: FaxFile::default(),
            fax_at: Default::default(),
            fax_back: 0.0,
            p_dots: Picture::default(),
            p_bits: Picture::default(),
            p_fax: Picture::default(),
            acf_cursor: None,
            baud_cursor: None,
            tone_cursor: None,
            kiwi: String::new(),
            kiwi_khz: "8453".into(),
            dial: 8_453_000.0,
            dial_at: None,
            dialled: false,
            radio: Radio::new(shot.is_none()),
            aircraft: Aircraft::default(),
            network: Network::default(),
            kiwi_open: false,
            about: false,
            monitor: None,
            volume: 0.6,
            output: String::new(),
            outputs: vec![],
            history: History::new(shot.is_none()),
            show_history: false,
            card_open: false,
            cards: vec![],
            card: String::new(),
            feed: Feed::default(),
            card_khz: String::new(),
            kiwis: Kiwis::default(),
            shot,
            asked: false,
            frames: VecDeque::new(),
        };
        a.show = show.unwrap_or(Show::Decoder);
        if let Some(s) = source {
            a.open(s);
        }
        a
    }

    fn open(&mut self, s: Source) {
        self.name = match &s {
            Source::File { path, .. } => path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            Source::Kiwi { address, .. } => format!("KiwiSDR {address}"),
            Source::Card { name, .. } if name.is_empty() => "Sound card".into(),
            Source::Card { name, .. } => name.clone(),
            Source::Radio { options, .. } => options.model.name().into(),
        };
        let is_radio = matches!(s, Source::Radio { .. });
        self.dialled = false;
        self.dial_at = None;
        if let Source::Kiwi { khz, .. } = &s {
            self.dialled = true;
            self.dial = khz * 1000.0;
        }
        if let Source::Radio { options, span } = &s {
            (self.dialled, self.dial) = (true, options.hz);
            self.radio.follow(options, *span);
            (self.radio.open, self.kiwi_open, self.card_open, self.kiwis.shown) = (true, false, false, false);
        }
        self.live = None;
        let listen = self.monitor.take().is_some();
        self.history.source(matches!(s, Source::File { .. }));
        self.live = Some(Live::start(s, 1.0));
        self.radio.start(self.live.as_ref().filter(|_| is_radio));
        if listen {
            self.listen();
        }
        self.waterfall.clear();
        self.aircraft = Aircraft::default();
        self.network = Network::default();
        self.looks.clear();
        self.sweeps.clear();
        (self.report, self.view, self.khz, self.rate, self.clock) = (None, None, None, 0.0, 0.0);
        self.clear();
    }

    /// Stop the source. The last views and the text stay.
    fn stop(&mut self) {
        self.live = None;
        self.monitor = None;
        self.history.finish();
        (self.status, self.failed) = ("stopped".into(), false);
    }

    /// The mode, the frequency and the source, for the history.
    fn about_signal(&self) -> String {
        let r = self.report.as_ref();
        let mode = r.and_then(|r| r.found.as_ref()).and_then(|f| decsig_engine::library::entry(f.mode)).map_or("Unknown", |e| &e.name);
        let c = self.shown_centre();
        let f = self.khz.map_or(format!("{c:.0} Hz"), |k| format!("{:.3} kHz", k + c / 1000.0));
        format!("{mode}  {f}  {}", self.name)
    }

    fn log(&mut self, text: &str, t: f64) {
        let about = self.about_signal();
        self.history.add(text, &about, t);
    }

    fn clear(&mut self) {
        self.history.finish();
        self.wait.clear();
        self.dots.clear();
        self.text.clear();
        self.bits.clear();
        self.data.clear();
        self.reader.clear();
        self.fax_file.keep(std::mem::take(&mut self.page));
        self.fax_at = Default::default();
        self.fax_back = 0.0;
        self.frame = 0;
    }

    /// Take what is new. Returns the new waterfall rows.
    fn take(&mut self, dt: f64) -> Vec<Vec<f32>> {
        let Some(l) = &self.live else { return vec![] };
        let mut v = l.view();
        let rows = std::mem::take(&mut v.rows);
        let points = std::mem::take(&mut v.points);
        let items = std::mem::take(&mut v.items);
        let fresh = std::mem::take(&mut v.fresh);
        let parts = std::mem::take(&mut v.network);
        if self.rate == 0.0 && v.rate > 0.0 {
            // Audio has no signal below 0 Hz, and seldom above 5 kHz.
            self.span = if v.iq { (0.0, 1.0) } else { (0.5, (0.5 + 5000.0 / v.rate).min(1.0)) };
        }
        if self.khz.is_some() && self.khz != v.khz {
            // The receiver has a new frequency: the old rows have a different scale.
            if let (true, None, Some(k)) = (self.radio.on, self.dial_at, v.khz) {
                self.dial = k * 1000.0;
            }
            self.waterfall.clear();
            self.view = None;
            self.band = None;
            self.aircraft.moved();
            self.network.moved();
            self.looks.clear();
        }
        (self.rate, self.iq, self.khz, self.centre, self.cost) = (v.rate, v.iq, v.khz, v.centre, v.cost);
        (self.failed, self.view) = (v.failed, v.view.or(self.view));
        self.status.clone_from(&v.status);
        let news = self.reports != v.reports;
        self.reports = v.reports;
        self.report.clone_from(&v.report);
        if let Some(b) = &mut v.band {
            self.radio.take(b);
        }
        let tune = l.tune();
        self.band = match &v.report {
            _ if !tune.auto => Some(Band { centre: tune.centre, width: tune.width }),
            Some(r) => Some(select::follow(self.band, live::found_band(r, v.centre), dt)),
            None => None,
        };
        let (now, ended) = (v.now, v.ended);
        drop(v);
        if fresh {
            self.clear();
        }
        if let Some(m) = self.report.as_ref().and_then(|r| r.found.as_ref()).and_then(|f| f.map.as_ref()) {
            self.sweeps.extend(&points);
            if news {
                self.looks.push(now, m, std::mem::take(&mut self.sweeps));
            }
        } else {
            self.sweeps.clear();
            if fresh {
                self.looks.clear();
            }
        }
        self.wait.extend(points);
        items.into_iter().for_each(|i| self.item(i));
        // The clock of the dots runs with the display, and follows the source slowly.
        let want = if ended { now } else { now - LAG };
        self.clock += dt;
        let e = want - self.clock;
        self.clock += if e.abs() > 1.0 { e } else { e * 0.02 };
        self.network.take(parts, self.clock);
        while self.wait.front().is_some_and(|p| p.t <= self.clock) {
            self.dots.extend(self.wait.pop_front());
        }
        let extra = self.dots.len().saturating_sub(self.keep);
        self.dots.drain(..extra);
        rows
    }

    fn item(&mut self, i: Item) {
        match i.out {
            Out::Text(t) => {
                self.log(&t, i.t);
                self.text += &t;
            }
            Out::Line(l) => {
                // The history has the fields of an ALE call, without its single words.
                const WORDS: [&str; 9] = ["DATA", "THRU", "TO", "TWAS", "FROM", "TIS", "CMD", "REP", "BW"];
                let word = l.strip_prefix('[').is_some_and(|w| WORDS.iter().any(|k| w.starts_with(k)));
                if !word {
                    self.log(&format!("{l}\n"), i.t);
                }
                self.text += &format!("{:6.1}  {l}\n", i.t);
            }
            Out::Bits(b) => {
                self.frame = b.len();
                self.bits.extend(b);
                let extra = self.bits.len().saturating_sub(self.frame.max(1) * 600);
                self.bits.drain(..extra / self.frame.max(1) * self.frame.max(1));
            }
            Out::Data(b) => {
                self.data.extend(b);
                let extra = self.data.len().saturating_sub(MOST_BITS);
                self.data.drain(..extra);
            }
            Out::Plane(p) => self.aircraft.fleet.add(i.t, &p),
            Out::Row(r) => {
                self.page.push(r);
                self.fax_file.line(self.khz.map(|k| k + self.shown_centre() / 1000.0));
                // The view stays in place when the user looks at older lines.
                if self.fax_back > 0.0 {
                    self.fax_back += 1.0;
                }
                // A full page keeps its length.
                self.fax_at = Default::default();
            }
        }
        if self.text.len() > 20_000 {
            let mut k = self.text.len() - 15_000;
            while !self.text.is_char_boundary(k) {
                k += 1;
            }
            self.text.drain(..k);
        }
    }

    fn list_cards(&mut self) {
        self.cards = card::devices();
        if !self.cards.contains(&self.card) {
            self.card = self.cards.first().cloned().unwrap_or_default();
        }
    }

    /// Open the list of KiwiSDR receivers.
    pub fn receivers(mut self) -> Self {
        (self.kiwi_open, self.kiwis.shown) = (true, true);
        self.kiwis.load();
        self
    }

    pub fn history(mut self) -> Self {
        self.show_history = true;
        self
    }

    /// Open the About window.
    pub fn about(mut self) -> Self {
        self.about = true;
        self
    }

    fn about_window(&mut self, ctx: &egui::Context) {
        let frame = egui::Frame::new().fill(PANEL).stroke(egui::Stroke::new(1.0, LINE)).inner_margin(12.0);
        egui::Window::new("About DecSIG")
            .open(&mut self.about)
            .frame(frame)
            .resizable(false)
            .collapsible(false)
            .default_pos([420.0, 160.0])
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("DecSIG").color(APP).size(18.0).strong());
                    ui.label(RichText::new(env!("CARGO_PKG_VERSION")).color(DIM));
                });
                ui.label("Identifies HF signals and decodes them.");
                ui.label(RichText::new("Made by CasualArclamp. Licence: GPL-3.0-or-later.").color(DIM));
                for (head, text, link) in [
                    ("GITHUB", "github.com/CasualArclamp", "https://github.com/CasualArclamp"),
                    ("DONATE", "paypal.me/Arclamp", "https://www.paypal.me/Arclamp"),
                    ("SIGNAL DATA", "Signal Identification Wiki", "https://www.sigidwiki.com"),
                ] {
                    ui.add_space(8.0);
                    ui.label(RichText::new(head).color(HEAD).strong());
                    ui.hyperlink_to(text, link).on_hover_text(link);
                }
            });
    }

    fn header(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if self.dialled && self.live.is_some() {
                // The digits are higher than the buttons: all of the row gets their height first.
                let x = std::mem::take(&mut ui.spacing_mut().item_spacing.x);
                ui.allocate_exact_size(vec2(0.0, DIAL_HEIGHT), Sense::hover());
                ui.spacing_mut().item_spacing.x = x;
            }
            ui.label(RichText::new("DecSIG").color(APP).size(15.0).strong());
            ui.label(RichText::new(env!("CARGO_PKG_VERSION")).color(DIM));
            ui.add_space(6.0);
            if ui.button("Open file").clicked()
                && let Some(p) = rfd::FileDialog::new().add_filter("Recordings", &["wav", "mp3", "ogg", "flac"]).pick_file()
            {
                self.open(Source::File { path: p, kind: Kind::Auto, again: true });
            }
            if ui.selectable_label(self.card_open, "Sound card").clicked() {
                self.card_open = !self.card_open;
                (self.kiwi_open, self.kiwis.shown) = (false, false);
                self.list_cards();
            }
            if self.card_open {
                egui::ComboBox::from_id_salt("card").width(220.0).truncate().selected_text(&self.card).show_ui(ui, |ui| {
                    for c in &self.cards {
                        ui.selectable_value(&mut self.card, c.clone(), c);
                    }
                });
                egui::ComboBox::from_id_salt("feed").width(130.0).selected_text(self.feed.name()).show_ui(ui, |ui| {
                    for f in Feed::ALL {
                        ui.selectable_value(&mut self.feed, f, f.name());
                    }
                });
                ui.add(egui::TextEdit::singleline(&mut self.card_khz).hint_text("tuned").desired_width(64.0))
                    .on_hover_text("The frequency of 0 Hz: the dial of a USB receiver, or the centre of the I/Q. It can be empty.");
                ui.label("kHz");
                if ui.add_enabled(!self.card.is_empty(), egui::Button::new("Start")).clicked() {
                    let khz = self.card_khz.trim().parse().ok();
                    self.open(Source::Card { name: self.card.clone(), feed: self.feed, khz });
                }
            }
            if ui.selectable_label(self.kiwi_open, "KiwiSDR").clicked() {
                self.card_open = false;
                self.kiwi_open = !self.kiwi_open;
                self.kiwis.shown = self.kiwi_open;
                if self.kiwi_open && self.kiwis.list.is_empty() {
                    self.kiwis.load();
                }
            }
            if self.kiwi_open {
                ui.add(egui::TextEdit::singleline(&mut self.kiwi).hint_text("host:port").desired_width(190.0));
                let e = ui.add(egui::TextEdit::singleline(&mut self.kiwi_khz).desired_width(64.0));
                let enter = e.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if let (true, true, Ok(khz)) = (enter, self.dialled && self.live.is_some(), self.kiwi_khz.trim().parse::<f64>()) {
                    self.dial_at = None;
                    self.tune_dial(khz);
                }
                ui.label("kHz");
                if let (true, Ok(khz)) = (ui.button("Connect").clicked() && !self.kiwi.trim().is_empty(), self.kiwi_khz.trim().parse()) {
                    self.open(Source::Kiwi { address: self.kiwi.trim().into(), khz });
                }
                if ui.selectable_label(self.kiwis.shown, "Receivers").clicked() {
                    self.kiwis.shown = !self.kiwis.shown;
                }
            }
            if ui.selectable_label(self.radio.open, "Radio").on_hover_text("An SDR receiver on this computer or on the network").clicked() {
                self.radio.open = !self.radio.open;
                (self.kiwi_open, self.kiwis.shown, self.card_open) = (false, false, false);
            }
            let hint = "Stop the source. The last views stay.";
            if self.live.is_some() && ui.button(RichText::new("Stop").color(BAD)).on_hover_text(hint).clicked() {
                self.stop();
            }
            if self.dialled {
                self.dial_bar(ui);
            }
            if let Some(l) = &self.live {
                let t = l.tune();
                let c = self.shown_centre();
                let f = self.khz.map_or(format!("{c:.0} Hz"), |k| format!("{:.3} kHz", k + c / 1000.0));
                ui.label(RichText::new(f).color(Color32::WHITE).size(15.0).strong()).on_hover_text("The centre of the selected signal");
                if ui.selectable_label(t.auto, "Auto").on_hover_text("Follow the strongest signal").clicked() {
                    let b = self.band.unwrap_or(Band { centre: c, width: 3400.0 });
                    l.set_tune(Tune { auto: !t.auto, centre: b.centre, width: b.width });
                }
            }
            self.monitor_bar(ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.selectable_label(self.about, "About").clicked() {
                    self.about = !self.about;
                }
                let c = if self.failed { BAD } else { DIM };
                let text = if self.name.is_empty() { self.status.clone() } else { format!("{}: {}", self.name, self.status) };
                ui.add(egui::Label::new(RichText::new(&text).color(c)).truncate()).on_hover_text(text);
            });
        });
    }

    /// The frequency of the receiver. The receiver gets it after a short pause, so that a turn of
    /// the wheel is one change.
    fn dial_bar(&mut self, ui: &mut Ui) {
        if self.live.is_none() {
            return;
        }
        // A receiver with a converter goes above the HF band.
        let (max, digits) = if self.dial > 32e6 { (9_999_999_999.0, 10) } else { (32e6, 8) };
        let now = ui.input(|i| i.time);
        if freq_display::show(ui, &mut self.dial, 10_000.0, max, digits, DIAL_HEIGHT) {
            self.dial_at = Some(now);
        }
        ui.label(RichText::new("Hz").color(DIM));
        if self.dial_at.is_some_and(|t| now - t > 0.25) {
            self.dial_at = None;
            self.tune_dial(self.dial / 1000.0);
        }
    }

    fn tune_dial(&mut self, khz: f64) {
        self.dial = khz * 1000.0;
        self.kiwi_khz = format!("{khz}");
        if let Some(l) = &self.live {
            l.set_dial(khz);
        }
    }

    /// Listen to the band of the decoder.
    fn monitor_bar(&mut self, ui: &mut Ui) {
        if self.live.is_none() {
            return;
        }
        let on = self.monitor.is_some();
        let hint = "Listen to the band-pass filter of the decoder. Right click: select the sound output";
        let b = ui.selectable_label(on, "Monitor").on_hover_text(hint);
        let mut again = false;
        if b.secondary_clicked() {
            self.outputs = monitor::outputs();
        }
        b.context_menu(|ui| {
            for name in std::iter::once(&String::new()).chain(&self.outputs) {
                let text = if name.is_empty() { "Usual output" } else { name };
                if ui.selectable_label(self.output == *name, text).clicked() {
                    self.output.clone_from(name);
                    again = true;
                    ui.close();
                }
            }
        });
        if b.clicked() && on {
            self.monitor = None;
        } else if b.clicked() || again {
            self.listen();
        }
        if let Some(m) = &self.monitor {
            ui.spacing_mut().slider_width = 70.0;
            if ui.add(egui::Slider::new(&mut self.volume, 0.0..=1.0).show_value(false)).on_hover_text("Volume").changed() {
                m.volume(self.volume * self.volume);
            }
            let (text, color) = match (m.error(), m.band()) {
                (Some(e), _) => (e, BAD),
                (None, Some(b)) => (format!("{:.0} Hz wide", b.width), DIM),
                (None, None) => ("no sound yet".into(), DIM),
            };
            ui.label(RichText::new(text).color(color));
        }
    }

    fn listen(&mut self) {
        self.monitor = self.live.as_ref().map(|l| Monitor::start(l.tap(), &self.output, self.volume * self.volume));
    }

    /// Start with the Monitor on, at a volume of 0 to 1.
    pub fn monitor(mut self, volume: f32) -> Self {
        self.volume = volume;
        self.listen();
        self
    }

    fn shown_centre(&self) -> f64 {
        match (&self.report, self.band) {
            (Some(r), _) => self.centre + r.found.as_ref().map_or(r.measured.centre_hz, |f| f.offset_hz),
            (None, Some(b)) => b.centre,
            _ => self.centre,
        }
    }

    fn waterfall(&mut self, ui: &mut Ui, rect: Rect, rows: Vec<Vec<f32>>) {
        let scale = 14.0;
        let pic = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - scale));
        self.waterfall.show(ui, pic, self.span, rows);
        if self.rate <= 0.0 {
            return;
        }
        let (a, b) = self.span;
        let hz = |x: f32| (a + (b - a) * f64::from((x - pic.left()) / pic.width()) - 0.5) * self.rate;
        let x_of = |f: f64| pic.left() + (((f / self.rate + 0.5) - a) / (b - a)) as f32 * pic.width();
        let p = ui.painter_at(rect);
        // The frequency scale.
        let span = (b - a) * self.rate;
        let step = [50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10_000.0, 20_000.0, 50_000.0]
            .into_iter()
            .find(|s| span / s < 14.0)
            .unwrap_or(100_000.0);
        let mut f = (hz(pic.left()) / step).ceil() * step;
        while f < hz(pic.right()) {
            let x = x_of(f);
            p.line_segment([pos2(x, pic.bottom()), pos2(x, pic.bottom() + 3.0)], Stroke::new(1.0, DIM));
            let t = self.khz.map_or(format!("{f:.0}"), |k| format!("{:.1}", k + f / 1000.0));
            p.text(pos2(x, rect.bottom()), Align2::CENTER_BOTTOM, t, font(9.0), DIM);
            f += step;
        }
        // The box round the signal: what the decoder and the Monitor use.
        let hit = ui.interact(pic, ui.id().with("waterfall"), Sense::click_and_drag());
        let room = if self.iq { -self.rate / 2.0..=self.rate / 2.0 } else { 0.0..=self.rate / 2.0 };
        let near = 6.0 * span / f64::from(pic.width());
        let part = |q: Pos2, b: Option<Band>| select::part(b, hz(q.x), near, q.y < pic.top() + 22.0);
        if hit.drag_started()
            && let Some(q) = ui.input(|i| i.pointer.press_origin())
        {
            self.drag = Some(Drag::new(part(q, self.band), hz(q.x), self.band));
        }
        let mut show = self.band;
        if let (Some(d), Some(q)) = (self.drag, hit.interact_pointer_pos()) {
            let b = d.to(hz(q.x), &room);
            show = Some(b);
            if hit.drag_stopped()
                && let Some(l) = &self.live
            {
                l.set_tune(Tune { centre: b.centre, width: b.width, auto: false });
                (self.band, self.report) = (Some(b), None);
            }
        }
        if !hit.dragged() {
            self.drag = None;
        }
        if let Some(b) = show {
            let on = self.drag.is_some();
            let col = match &self.report {
                _ if on => Color32::WHITE,
                Some(r) => state_colour(r.state),
                None => DIM,
            };
            let (x0, x1) = (x_of(b.centre - b.width / 2.0), x_of(b.centre + b.width / 2.0));
            let line = Stroke::new(1.0, col.gamma_multiply(0.8));
            for x in [x0, x1] {
                p.line_segment([pos2(x, pic.top()), pos2(x, pic.bottom())], line);
                // The handle.
                p.rect_filled(Rect::from_center_size(pos2(x, pic.center().y), vec2(5.0, 22.0)), 1.0, col);
            }
            p.line_segment([pos2(x0, pic.bottom() - 0.5), pos2(x1, pic.bottom() - 0.5)], line);
            p.rect_filled(Rect::from_x_y_ranges(x0..=x1, pic.top()..=pic.top() + 3.0), 0.0, col);
            if on {
                p.rect_filled(Rect::from_x_y_ranges(x0..=x1, pic.y_range()), 0.0, Color32::from_white_alpha(22));
            }
            let name = match &self.report {
                _ if on => format!("{:.0} Hz wide", b.width),
                Some(r) => r.top().map_or("unknown", |t| t.entry.name.as_str()).to_string(),
                None => "reading".into(),
            };
            let g = p.layout_no_wrap(name, font(11.0), col);
            let at = pos2(
                ((x0 + x1) / 2.0 - g.size().x / 2.0).clamp(pic.left() + 90.0, (pic.right() - g.size().x - 4.0).max(pic.left() + 90.0)),
                pic.top() + 5.0,
            );
            p.rect_filled(Rect::from_min_size(at, g.size()).expand2(vec2(4.0, 1.0)), 0.0, WELL);
            p.galley(at, g, col);
        }
        let name = self.khz.and_then(crate::bands::at).map_or(String::new(), |b| format!("  {}", b.names()[0]));
        title(&p, pic, &format!("WATERFALL{name}"));
        if let Some(q) = hit.hover_pos() {
            ui.ctx().set_cursor_icon(match self.drag.map_or_else(|| part(q, self.band), |d| d.part) {
                Part::Left | Part::Right => egui::CursorIcon::ResizeHorizontal,
                Part::Bar => egui::CursorIcon::Move,
                Part::New => egui::CursorIcon::Crosshair,
            });
            p.line_segment([pos2(q.x, pic.top()), pos2(q.x, pic.bottom())], Stroke::new(1.0, Color32::from_white_alpha(70)));
            let f = hz(q.x);
            let t = self.khz.map_or(format!("{f:.0} Hz"), |k| format!("{:.3} kHz", k + f / 1000.0));
            p.text(pic.right_top() + vec2(-5.0, 2.0), Align2::RIGHT_TOP, t, font(11.0), Color32::WHITE);
            let wheel = ui.input(|i| i.smooth_scroll_delta().y);
            if wheel != 0.0 {
                let at = f / self.rate + 0.5;
                let k = (-f64::from(wheel) / 200.0).exp();
                let w = ((b - a) * k).clamp(200.0 / self.rate, 1.0);
                let s = (at - (at - a) / (b - a) * w).clamp(0.0, 1.0 - w);
                self.span = (s, s + w);
            }
        }
        if let (true, Some(q), Some(l)) = (hit.clicked(), hit.interact_pointer_pos(), &self.live) {
            l.pick(hz(q.x));
        }
    }

    fn result(&self, ui: &mut Ui) {
        head(ui, "RESULT");
        let Some(r) = &self.report else {
            ui.label(RichText::new(if self.live.is_some() { "First look at 3 s" } else { "No signal" }).color(DIM));
            return;
        };
        let col = state_colour(r.state);
        ui.horizontal(|ui| {
            let n = r.top().map_or("Unknown", |t| t.entry.name.as_str());
            ui.add(egui::Label::new(RichText::new(n).color(col).size(16.0).strong()).truncate());
        });
        let score = r.top().map_or(0.0, |t| t.score);
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0), Sense::hover());
        ui.painter().rect_filled(bar, 0.0, Color32::from_gray(51));
        ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * score, 7.0)), 0.0, col);
        let m = &r.measured;
        let detail = r.found.as_ref().map_or_else(|| format!("{:.0} Hz wide", m.width_hz), |f| f.detail.clone());
        ui.label(RichText::new(format!("{} {:.0} %", r.state.word(), score * 100.0)).color(col));
        ui.add(egui::Label::new(RichText::new(detail).color(TEXT)).truncate());
        if let Some(t) = r.top() {
            ui.label(RichText::new(&t.why).color(DIM).size(11.0));
        }
        ui.add_space(2.0);
        let skip = usize::from(r.top().is_some());
        for c in r.candidates.iter().skip(skip).take(4) {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::hover());
                let p = ui.painter_at(rect);
                let g = p.layout_no_wrap(c.why.clone(), font(10.0), if c.state == State::Unknown { DIM } else { WARN });
                let x = (rect.right() - g.size().x).max(rect.left() + 130.0);
                let left = Rect::from_min_max(rect.min, pos2(x - 6.0, rect.max.y));
                ui.painter_at(left).text(rect.left_center(), Align2::LEFT_CENTER, &c.entry.name, font(11.0), TEXT);
                p.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, DIM);
            });
        }
        ui.add_space(2.0);
        ui.label(RichText::new(format!("Width {:.0} Hz   SNR {:.0} dB in 3 kHz", m.width_hz, m.snr_db)).color(DIM).size(11.0));
    }

    fn symbols(&mut self, ui: &mut Ui, rect: Rect) {
        let (r, size) = snap(ui.ctx(), rect);
        let [w, h] = size;
        let mut d = Dots::new(size);
        let k = ui.ctx().pixels_per_point();
        let title_text;
        match self.view {
            Some(View::Eye) => {
                title_text = "TONE EYE 60 Hz";
                let top = 20.0 * k;
                let room = h as f32 - top;
                for t in [-1.0f32, 0.0, 1.0] {
                    d.hline((top + room * (0.5 - t * 0.38)) as usize, AXIS);
                }
                let place = |im: f32, re: f32| (im / 2.0 * w as f32, top + room * (0.5 - re * 0.38));
                for (p, q) in self.dots.iter().zip(self.dots.iter().skip(1)) {
                    // A step back is the end of the picture: the line continues at the left edge.
                    let step = (q.v.im - p.v.im).rem_euclid(2.0);
                    if step > 0.3 || q.t - p.t > 0.1 {
                        continue;
                    }
                    d.line(place(p.v.im, p.v.re), place(p.v.im + step, q.v.re));
                    if q.v.im < p.v.im {
                        d.line(place(q.v.im - step, p.v.re), place(q.v.im, q.v.re));
                    }
                }
            }
            Some(View::Envelope) => {
                title_text = "KEY ENVELOPE 60 Hz";
                let top = 20.0 * k;
                let room = h as f32 - top - 4.0 * k;
                d.hline((top + room) as usize, AXIS);
                // The last 6 seconds, the newest at the right.
                for p in &self.dots {
                    let x = 1.0 - (self.clock - p.t) as f32 / 6.0;
                    d.dot(x * w as f32, top + room * (1.0 - p.v.re.min(1.1) / 1.1));
                }
            }
            Some(View::Picture) => {
                title_text = "NEWEST LINE: WHITE AT THE TOP";
                let top = 20.0 * k;
                let room = h as f32 - top;
                for t in [0.1f32, 0.9] {
                    d.hline((top + room * t) as usize, AXIS);
                }
                if let Some(row) = self.page.len().checked_sub(1).and_then(|i| self.page.row(i)) {
                    let place =
                        |i: usize, v: u8| ((i as f32 + 0.5) / row.len() as f32 * w as f32, top + room * (0.9 - 0.8 * f32::from(v) / 255.0));
                    for (i, v) in row.windows(2).enumerate() {
                        d.line(place(i, v[0]), place(i + 1, v[1]));
                    }
                }
            }
            Some(View::Sweep) => {
                title_text = "SWEEP 60 Hz";
                let top = 20.0 * k;
                let room = h as f32 - top;
                d.hline((top + room / 2.0) as usize, AXIS);
                // One period from left to right, 8 kHz from the bottom to the top.
                let old = self.looks.back().and(self.looks.get()).map(|l| &l.dots);
                for p in old.into_iter().flatten().chain(self.dots.iter().filter(|_| old.is_none())) {
                    d.dot(p.v.im * w as f32, top + room * (0.5 - p.v.re * 0.48));
                }
            }
            _ => {
                title_text = "SYMBOLS 60 Hz";
                let s = w.min(h) as f32 * 0.36;
                let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
                d.vline(cx as usize, AXIS);
                d.hline(cy as usize, AXIS);
                for p in &self.dots {
                    d.dot(cx + p.v.re * s, cy - p.v.im * s);
                }
            }
        }
        self.p_dots.show(ui, r, d.finish());
        let p = ui.painter_at(rect);
        title(&p, rect, title_text);
        if self.view.is_some_and(|v| v == View::Constellation) {
            p.text(rect.right_top() + vec2(-5.0, 2.0), Align2::RIGHT_TOP, format!("last {}", self.keep), font(10.0), DIM);
        }
        let hit = ui.interact(rect, ui.id().with("symbols"), Sense::hover());
        if hit.hovered() {
            let w = ui.input(|i| i.smooth_scroll_delta().y);
            if w != 0.0 {
                self.keep = ((self.keep as f32 * (w / 200.0).exp()).round() as usize).clamp(100, 6000);
            }
        }
        hit.on_hover_text("Turn the wheel to change the number of symbols (100 to 6000)");
    }

    /// The expected value of the first name, and of the next ones that have one.
    fn marks(&self, unit: &str, f: impl Fn(&decsig_engine::Entry) -> Option<f64>) -> Vec<Mark> {
        let Some(r) = &self.report else { return vec![] };
        let Some(t) = r.top() else { return vec![] };
        let found = r.found.as_ref().filter(|f| f.baud > 0.0 && unit == "Bd").map(|f| f.baud);
        found
            .or_else(|| f(t.entry))
            .map(|v| {
                let v2 = format!("{v:.2}");
                Mark {
                    at: v,
                    label: format!("{} {} {unit}", short(&t.entry.name), v2.trim_end_matches('0').trim_end_matches('.')),
                    strong: r.state == State::Proved,
                }
            })
            .into_iter()
            .collect()
    }

    fn acf(&mut self, ui: &mut Ui, rect: Rect) {
        let r = self.report.clone();
        let mut marks = self.marks("ms", |e| e.frame_ms);
        // The repeats of the frame get a line too, with no label.
        if let Some(m) = marks.first().map(|m| (m.at, m.strong)) {
            let mut k = 2.0;
            while m.0 * k <= ACF_MS {
                marks.push(Mark { at: m.0 * k, label: String::new(), strong: m.1 });
                k += 1.0;
            }
        }
        // Lags below 5 ms are the shape of the spectrum only.
        let v: Vec<f32> =
            r.as_ref().map(|r| r.measured.acf.iter().enumerate().map(|(i, v)| if i < 60 { 0.0 } else { *v }).collect()).unwrap_or_default();
        let top = v.iter().copied().fold(0.15, f32::max) * 1.08;
        let g = Graph {
            title: "AUTOCORRELATION",
            values: &v,
            scale: (0.0, ACF_MS),
            top,
            unit: "ms",
            marks,
            cursor: self.acf_cursor,
            digits: 2,
        };
        set(&mut self.acf_cursor, g.show(ui, rect));
    }

    fn baud(&mut self, ui: &mut Ui, rect: Rect) {
        let r = self.report.clone();
        let marks = self.marks("Bd", |e| e.baud.first().copied());
        // Slow modes need a finer scale.
        let end = match marks.first().map(|m| m.at) {
            Some(b) if b < 60.0 => 150.0,
            Some(b) if b < 250.0 => 600.0,
            _ => BAUD_MAX,
        };
        let v: &[f32] = r.as_ref().map_or(&[], |r| {
            let n = (end / r.measured.line_hz) as usize;
            &r.measured.lines[..n.min(r.measured.lines.len())]
        });
        let from = (v.len() as f64 * 8.0 / end) as usize;
        let v: Vec<f32> = v.iter().enumerate().map(|(i, v)| if i < from { 0.0 } else { *v }).collect();
        let top = v.iter().copied().fold(12.0, f32::max) * 1.08;
        let g = Graph { title: "BAUD LINES", values: &v, scale: (0.0, end), top, unit: "Hz", marks, cursor: self.baud_cursor, digits: 1 };
        set(&mut self.baud_cursor, g.show(ui, rect));
    }

    fn tones(&mut self, ui: &mut Ui, rect: Rect) {
        let r = self.report.clone();
        let v: &[f32] = r.as_ref().map_or(&[], |r| &r.measured.tones);
        let top = v.iter().copied().fold(0.01, f32::max) * 1.08;
        let g = Graph {
            title: "TONES",
            values: v,
            scale: (-1500.0, 1500.0),
            top,
            unit: "Hz",
            marks: vec![],
            cursor: self.tone_cursor,
            digits: 0,
        };
        set(&mut self.tone_cursor, g.show(ui, rect));
    }

    fn raster(&mut self, ui: &mut Ui, rect: Rect) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0.0, WELL);
        let inner = Rect::from_min_max(rect.min + vec2(4.0, 18.0), rect.max - vec2(4.0, 3.0));
        let (r, [w, h]) = snap(ui.ctx(), inner);
        let (mut name, mut note) = ("BIT RASTER", String::new());
        let radar = self.report.as_ref().and_then(|r| r.found.as_ref()).is_some_and(|f| f.map.is_some());
        // The last looks stay when the radar stops.
        if !self.looks.is_empty() && (radar || self.bits.is_empty() && self.page.is_empty() && self.text.is_empty()) {
            return self.paths(ui, rect);
        }
        if self.frame > 0 && !self.bits.is_empty() {
            // Whole pixels for each bit, so that no bit is lost.
            let q = (w / self.frame).clamp(1, 4);
            let lines = self.bits.len() / self.frame;
            let first = lines.saturating_sub(h / q);
            let mut img = ColorImage::filled([w, h], WELL);
            for y in 0..h.min((lines - first) * q) {
                for x in 0..w.min(self.frame * q) {
                    if self.bits[(first + y / q) * self.frame + x / q] == 1 {
                        img.pixels[y * w + x] = Color32::from_rgb(140, 185, 255);
                    }
                }
            }
            self.p_bits.show(ui, r, img);
            note = format!("{} bits a row, one frame", self.frame);
        } else if !self.page.is_empty() {
            self.scroll_picture(ui, r, [w, h]);
            let back = self.fax_back.round() as usize;
            let at = (self.page.len(), back, [w, h]);
            if self.fax_at != at {
                self.fax_at = at;
                let (grey, used) = self.page.image(w, h, back);
                let mut img = ColorImage::filled([w, h], WELL);
                img.pixels[..w * used].iter_mut().zip(&grey).for_each(|(p, v)| *p = Color32::from_gray(*v));
                self.p_fax.set(ui, img);
            }
            self.p_fax.draw(ui, r);
            self.picture_bar(ui, r, h);
            name = "PICTURE";
            note = if back > 0 {
                format!("{back} newer lines below, double-click for the newest")
            } else {
                format!("{} lines, {}", at.0, self.page.note())
            };
        } else {
            p.text(
                inner.center(),
                Align2::CENTER_CENTER,
                if self.text.is_empty() { "No bits yet" } else { "This mode gives text, not raw bits" },
                font(11.0),
                DIM,
            );
        }
        title(&p, rect, name);
        let colour = self.save_picture(ui, rect, &mut note);
        p.text(rect.right_top() + vec2(-5.0, 2.0), Align2::RIGHT_TOP, note, font(10.0), colour);
    }

    /// Move through a long fax with the wheel, a drag of the picture or the bar at the right.
    fn scroll_picture(&mut self, ui: &mut Ui, r: Rect, [w, h]: [usize; 2]) {
        let step = Page::step(w);
        let most = (self.page.len() as f64 - h as f64 * step).max(0.0);
        // Lines for each point of the screen.
        let scale = step * f64::from(ui.ctx().pixels_per_point());
        let a = ui.interact(r, ui.id().with("fax"), Sense::click_and_drag());
        let bar = Rect::from_min_max(pos2(r.right() - 12.0, r.top()), r.max);
        let b = ui.interact(bar, ui.id().with("fax bar"), Sense::click_and_drag());
        if most > 0.0 {
            if a.hovered() || b.hovered() {
                self.fax_back += f64::from(ui.input(|i| i.smooth_scroll_delta.y)) * scale;
            }
            self.fax_back += f64::from(a.drag_delta().y) * scale;
            if let Some(p) = b.interact_pointer_pos() {
                // The middle of the bar goes to the pointer.
                let len = self.page.len() as f64;
                let y = f64::from((p.y - r.top()) / r.height()) * len;
                self.fax_back = len - y - (len - most) / 2.0;
            }
        }
        if a.double_clicked() {
            self.fax_back = 0.0;
        }
        // Less than one line from the end follows the newest line.
        self.fax_back = self.fax_back.min(most);
        if self.fax_back < 1.0 {
            self.fax_back = 0.0;
        }
    }

    /// The part of the fax on show.
    fn picture_bar(&self, ui: &Ui, r: Rect, h: usize) {
        let len = self.page.len() as f64;
        let show = h as f64 * Page::step(self.fax_at.2[0]);
        if show >= len {
            return;
        }
        let y = |line: f64| r.top() + r.height() * (line / len) as f32;
        let end = len - self.fax_back;
        let p = ui.painter_at(r);
        p.rect_filled(Rect::from_min_max(pos2(r.right() - 8.0, r.top()), r.max), 0.0, PANEL);
        p.rect_filled(Rect::from_min_max(pos2(r.right() - 7.0, y(end - show)), pos2(r.right() - 1.0, y(end))), 0.0, HEAD);
    }

    /// The button that saves a fax. It stays when the signal is gone.
    fn save_picture(&mut self, ui: &mut Ui, rect: Rect, note: &mut String) -> Color32 {
        self.fax_file.look();
        let here = !self.page.is_empty() && self.bits.is_empty();
        if !here && !self.fax_file.has_last() {
            return DIM;
        }
        let (text, tip) = if here {
            ("Save PNG", "Save all lines of this picture as a PNG file")
        } else {
            ("Save last fax", "Save the last weather fax as a PNG file")
        };
        let at = rect.min + vec2(if here { 62.0 } else { 82.0 }, 1.0);
        let button = egui::Button::new(RichText::new(text).size(10.0)).small();
        let mut u = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(at, vec2(110.0, 15.0))));
        if u.add_enabled(!self.fax_file.busy(), button).on_hover_text(tip).clicked() {
            self.fax_file.save(&self.page);
        }
        match &self.fax_file.note {
            Some((t, bad)) => {
                note.clone_from(t);
                if *bad { BAD } else { GOOD }
            }
            None => DIM,
        }
    }

    /// The echoes of a radar: the delay from left to right, the Doppler shift from bottom to top.
    fn paths(&mut self, ui: &mut Ui, rect: Rect) {
        const BAR: f32 = 12.0;
        let inner = Rect::from_min_max(rect.min + vec2(4.0, 18.0), rect.max - vec2(4.0, BAR + 4.0));
        let (r, [w, h]) = snap(ui.ctx(), inner);
        let bar = Rect::from_min_max(pos2(r.left(), r.bottom() + 2.0), pos2(r.right(), r.bottom() + 2.0 + BAR));
        self.look_back(ui, r, bar);
        let Some(m) = self.looks.get() else { return };
        let (f, moving) = match &m.moving {
            Some(f) if self.moving => (f, true),
            _ => (&m.all, false),
        };
        let colours = crate::look::palette();
        let place = |i: usize, n: usize, of: usize| {
            let f = ((i as f32 + 0.5) * of as f32 / n as f32 - 0.5).clamp(0.0, of as f32 - 1.001);
            (f as usize, f.fract())
        };
        let mut img = ColorImage::filled([w, h], colours[0]);
        // The echoes stay in place when a different path is the strongest one.
        let span = m.delay.1 - m.delay.0;
        let right = (m.shift / span * w as f64).round() as i64;
        let up = (m.lift / (2.0 * f.doppler) * h as f64).round() as i64;
        let inside = |i: usize, by: i64, n: usize| usize::try_from(i as i64 - by).ok().filter(|i| *i < n);
        for y in 0..h {
            let Some((b, v)) = inside(y, -up, h).map(|y| place(y, h, f.high)) else { continue };
            for x in 0..w {
                let Some((a, u)) = inside(x, right, w).map(|x| place(x, w, m.wide)) else { continue };
                let at = |a: usize, b: usize| f32::from(f.level[b * m.wide + a]);
                let c = (at(a, b) * (1.0 - u) + at(a + 1, b) * u) * (1.0 - v) + (at(a, b + 1) * (1.0 - u) + at(a + 1, b + 1) * u) * v;
                img.pixels[y * w + x] = colours[c as usize];
            }
        }
        self.p_bits.show(ui, r, img);
        let p = ui.painter_at(rect);
        let text = |at: egui::Pos2, side: Align2, s: String, colour: Color32| {
            let g = p.layout_no_wrap(s, font(10.0), colour);
            let place = side.anchor_size(at, g.size());
            p.rect_filled(place.expand(1.0), 0.0, Color32::from_black_alpha(150));
            p.galley(place.min, g, colour);
        };
        text(r.left_top() + vec2(2.0, 2.0), Align2::LEFT_TOP, format!("+{:.0} Hz", f.doppler), TEXT);
        text(r.left_center() + vec2(2.0, 0.0), Align2::LEFT_CENTER, "0 Hz".into(), TEXT);
        text(r.left_bottom() + vec2(2.0, -2.0), Align2::LEFT_BOTTOM, format!("-{:.0} Hz", f.doppler), TEXT);
        // A mark at each full step of the delay.
        let across = |ms: f64| r.left() + ((ms - m.delay.0) / span) as f32 * r.width();
        let step = [0.5, 1.0, 2.0, 5.0].into_iter().find(|s| span / s <= 6.0).unwrap_or(10.0);
        for i in 0..=(m.delay.1 / step) as usize {
            let ms = i as f64 * step;
            let x = across(ms);
            if x < r.right() - 14.0 {
                text(pos2(x, r.bottom() - 2.0), Align2::CENTER_BOTTOM, format!("{ms}"), TEXT);
            }
        }
        for e in &m.echoes {
            let at = pos2(across(e.ms), r.center().y - (e.hz / f.doppler) as f32 * r.height() / 2.0);
            if r.contains(at) {
                p.circle_stroke(at, 7.0, Stroke::new(1.0, GOOD));
                text(at + vec2(10.0, 0.0), Align2::LEFT_CENTER, format!("{:.1} ms {:+.1} Hz", e.ms, e.hz), GOOD);
            }
        }
        title(&p, rect, "DELAY AND DOPPLER");
        let note = match self.looks.back() {
            Some(s) => format!("{s:.0} s ago, double-click for now"),
            None if moving => format!("delay in ms, over the noise, still echoes under {:.1} Hz removed", m.still),
            None => "delay in ms, 40 dB".into(),
        };
        p.text(rect.right_top() + vec2(-5.0, 2.0), Align2::RIGHT_TOP, note, font(10.0), DIM);
        // The place of the look in the last looks.
        let n = self.looks.len() as f32;
        let wide = (bar.width() / n).max(14.0);
        let x = bar.left() + (bar.width() - wide) * self.looks.index() as f32 / (n - 1.0).max(1.0);
        p.rect_filled(bar, 0.0, PANEL);
        p.rect_filled(Rect::from_min_max(pos2(x, bar.top() + 1.0), pos2(x + wide, bar.bottom() - 1.0)), 0.0, HEAD);
        let at = Rect::from_min_size(rect.min + vec2(126.0, 1.0), vec2(110.0, 15.0));
        let mut u = ui.new_child(egui::UiBuilder::new().max_rect(at));
        u.spacing_mut().button_padding.y = 0.0;
        let tip = "Remove the still echoes, and show what moves";
        if u.selectable_label(self.moving, RichText::new("Moving echoes").size(10.0)).on_hover_text(tip).clicked() {
            self.moving = !self.moving;
        }
    }

    /// Go back to an old look with the bar or the wheel.
    fn look_back(&mut self, ui: &mut Ui, r: Rect, bar: Rect) {
        let a = ui.interact(r, ui.id().with("radar"), Sense::click());
        let b = ui.interact(bar, ui.id().with("radar bar"), Sense::click_and_drag());
        let last = self.looks.len().saturating_sub(1);
        if let Some(p) = b.interact_pointer_pos() {
            let u = ((p.x - bar.left()) / bar.width()).clamp(0.0, 1.0);
            self.looks.show((u * last as f32).round() as usize);
        }
        if a.hovered() || b.hovered() {
            self.wheel += ui.input(|i| i.smooth_scroll_delta().y);
            let n = (self.wheel / 20.0).trunc();
            self.wheel -= n * 20.0;
            if n != 0.0 {
                let i = self.looks.index() as i64 - n as i64;
                self.looks.show(i.clamp(0, last as i64) as usize);
            }
        }
        if a.double_clicked() || b.double_clicked() {
            self.looks.show(last);
        }
    }

    /// The moving echoes of a radar in words.
    fn echo_text(&self) -> String {
        let Some(l) = self.looks.get() else { return "A radar sends no data. The delay and Doppler view shows its echoes.".into() };
        if l.moving.is_none() {
            return "A radar sends no data. The delay and Doppler view shows its echoes.".into();
        }
        let mut s = String::from("A radar sends no data. Its echoes show what moves.\n\n");
        if l.echoes.is_empty() {
            return s + "No moving echo is strong enough.";
        }
        let hz = self.khz.map_or(0.0, |k| k * 1000.0 + self.shown_centre());
        for e in &l.echoes {
            s += &format!("Moving echo: {:+.1} ms, {:+.1} Hz, {:.0} dB, {:.0} s\n", e.ms, e.hz, e.db, e.age);
            s += &format!("  path {:+.0} km", e.ms * 299.792);
            if hz > 1e6 {
                let speed = e.hz * 299_792_458.0 / hz;
                s += &format!(", {:.0} m/s {}", speed.abs(), if speed > 0.0 { "shorter" } else { "longer" });
            }
            s += "\n";
        }
        s + "\nAgainst the strongest path. An echo can be an aircraft, a meteor trail or the ionosphere."
    }

    fn card(&self, ui: &mut Ui) {
        head(ui, "MODE CARD");
        let Some(e) = self.report.as_ref().and_then(|r| r.top()).map(|t| t.entry) else {
            ui.label(RichText::new("No name yet").color(DIM));
            return;
        };
        ui.label(RichText::new(&e.description).color(TEXT).size(11.0));
        ui.label(RichText::new(format!("Users: {}", e.users)).color(DIM).size(11.0));
        if e.inactive {
            ui.label(RichText::new("Inactive, per the wiki").color(DIM).size(11.0));
        }
        ui.label(RichText::new(format!("{}, {:.0} Hz", e.modulation, e.width_hz)).color(DIM).size(11.0));
        let site = if e.wiki.contains("sigidwiki") { "Signal Identification Wiki" } else { "Wikipedia" };
        ui.hyperlink_to(RichText::new(site).size(11.0), &e.wiki);
    }

    fn decoder(&mut self, ui: &mut Ui) {
        let mut show = self.show;
        let mut copy = false;
        ui.horizontal(|ui| {
            head(ui, "DECODER");
            let name = |s: Show| match s {
                Show::Decoder => "Mode output",
                Show::Auto => "Auto",
                Show::Strings => "Find strings",
                Show::Code(c) => c.name(),
            };
            egui::ComboBox::from_id_salt("code").selected_text(name(show)).height(300.0).show_ui(ui, |ui| {
                for s in [Show::Decoder, Show::Auto, Show::Strings].into_iter().chain(codes::ALL.map(|c| Show::Code(c.0))) {
                    ui.selectable_value(&mut show, s, name(s));
                }
            });
            copy = ui.small_button("Copy").clicked();
            if ui.selectable_label(self.show_history, "History").on_hover_text("All decoded messages").clicked() {
                self.show_history = !self.show_history;
            }
        });
        self.show = show;
        let corrected = !self.data.is_empty();
        let bits = if corrected { &self.data } else { &self.bits };
        // With no text of its own, the mode output is the same as Auto.
        let raw = self.text.is_empty() && !bits.is_empty();
        let coded = raw && show == Show::Decoder && self.report.as_ref().and_then(|r| r.top()).is_some_and(|t| t.entry.coded);
        let read = (raw && !coded) || show != Show::Decoder;
        if read {
            self.reader.look(bits, show);
            if raw && matches!(show, Show::Decoder | Show::Auto) {
                let about = self.about_signal();
                self.history.set(&self.reader.text, &about);
            }
        }
        if self.show_history {
            return self.history_list(ui, copy);
        }
        let mut note = String::new();
        let radar = self.report.as_ref().and_then(|r| r.top()).is_some_and(|t| t.entry.group == "Radar and sounders");
        if radar && self.text.is_empty() {
            note = self.echo_text();
        } else if read && bits.is_empty() {
            note = if self.text.is_empty() { "No bits yet".into() } else { "This mode gives text, not raw bits".into() };
        } else if read {
            let from = if corrected { "after error correction" } else { "raw bits, before error correction" };
            note = format!("{}\n{}", self.reader.note, from);
            if matches!(show, Show::Decoder | Show::Auto) && self.reader.text.is_empty() && !self.reader.note.is_empty() {
                note += "\nProbably encrypted, idle or not corrected.";
            }
        } else if coded {
            note = "The data of this mode is coded or encrypted. The bit raster shows the raw bits.".into();
        } else if self.text.is_empty() {
            note = if self.page.is_empty() { "No output yet" } else { "The picture is in the view at the left" }.into();
        }
        let text = if read && !bits.is_empty() { &self.reader.text } else { &self.text };
        if copy {
            ui.ctx().copy_text(text.clone());
        }
        if !note.is_empty() {
            ui.label(RichText::new(note).color(DIM).size(11.0));
        }
        // The window draws only the end of a long text.
        let mut from = text.len().saturating_sub(12_000);
        while !text.is_char_boundary(from) {
            from += 1;
        }
        egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink(false).show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(&text[from..]).color(TEXT).size(11.0)).wrap());
        });
    }

    fn history_list(&mut self, ui: &mut Ui, copy: bool) {
        let h = &mut self.history;
        if copy {
            ui.ctx().copy_text(h.text());
        }
        ui.horizontal(|ui| {
            let n = h.list.len() + usize::from(h.now.is_some());
            ui.label(RichText::new(format!("{n} messages")).color(DIM).size(11.0));
            if let Some(f) = h.path().and_then(|f| f.parent())
                && ui.small_button("Open folder").on_hover_text(f.display().to_string()).clicked()
                && std::fs::create_dir_all(f).is_ok()
            {
                let program = if cfg!(windows) { "explorer" } else { "xdg-open" };
                let _ = std::process::Command::new(program).arg(f).spawn();
            }
            if ui.small_button("Clear list").on_hover_text("The file keeps its messages").clicked() {
                h.list.clear();
            }
        });
        if !h.note.is_empty() {
            ui.label(RichText::new(&h.note).color(BAD).size(11.0));
        }
        egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink(false).show(ui, |ui| {
            for m in h.list.iter().chain(&h.now) {
                ui.label(RichText::new(&m.head).color(GOOD).size(11.0));
                // The window draws only the end of a long message.
                let mut from = m.text.len().saturating_sub(4000);
                while !m.text.is_char_boundary(from) {
                    from += 1;
                }
                ui.add(egui::Label::new(RichText::new(m.text[from..].trim()).color(TEXT).size(11.0)).wrap());
                ui.add_space(5.0);
            }
        });
    }

    fn screenshot(&mut self, ctx: &egui::Context) {
        let Some((path, after)) = &self.shot else { return };
        if !self.asked && ctx.input(|i| i.time) > *after {
            self.asked = true;
            if let Some(Err(e)) = self.test_picture.as_ref().map(|p| crate::fax_file::write(&self.page, p)) {
                eprintln!("{e}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        let img = ctx.input(|i| {
            i.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None })
        });
        if let Some(i) = img {
            // A plain picture file, with the frame rate next to it.
            let [w, h] = i.size;
            let mut o = format!("P6\n{w} {h}\n255\n").into_bytes();
            i.pixels.iter().for_each(|p| o.extend([p.r(), p.g(), p.b()]));
            let _ = std::fs::write(path, o);
            let t = &self.frames;
            let fps = (t.len() as f64 - 1.0) / (t.back().unwrap_or(&1.0) - t.front().unwrap_or(&0.0)).max(1e-3);
            let _ = std::fs::write(
                path.with_extension("txt"),
                format!(
                    "{fps:.1} frames a second, {:.2} s a look, {} dots, {} wait\n{}{}\n{}",
                    self.cost,
                    self.dots.len(),
                    self.wait.len(),
                    self.text,
                    self.reader.note,
                    self.reader.text
                ),
            );
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn state_colour(s: State) -> Color32 {
    match s {
        State::Proved => GOOD,
        State::Probable => WARN,
        State::Unknown => BAD,
    }
}

fn short(n: &str) -> &str {
    n.split(" (").next().unwrap_or(n)
}

fn set(c: &mut Option<f64>, v: Option<f64>) {
    if let Some(v) = v {
        *c = (!v.is_nan()).then_some(v);
    }
}

fn head(ui: &mut Ui, t: &str) {
    ui.label(RichText::new(t).color(HEAD).size(11.0).strong());
}

pub fn title(p: &egui::Painter, r: Rect, t: &str) {
    let g = p.layout_no_wrap(t.into(), font(11.0), HEAD);
    let at = r.min + vec2(5.0, 2.0);
    p.rect_filled(Rect::from_min_size(at, g.size()).expand2(vec2(3.0, 0.0)), 0.0, WELL);
    p.galley(at, g, HEAD);
}

fn inside<T>(ui: &mut Ui, r: Rect, f: impl FnOnce(&mut Ui) -> T) -> T {
    let mut u = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(8.0, 5.0))).layout(egui::Layout::top_down(egui::Align::Min)));
    u.set_clip_rect(r.intersect(ui.clip_rect()));
    f(&mut u)
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        // Each drag has 40 steps, then a pause.
        let Some(&(a, b)) = self.test_drags.first() else { return };
        if raw.time.unwrap_or(0.0) < self.test_from {
            return;
        }
        self.test_step += 1;
        let n = self.test_step;
        let at = |k: u32| a + (b - a) * (k.min(40) as f32 / 40.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: if self.test_right { egui::PointerButton::Secondary } else { egui::PointerButton::Primary },
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        match n.checked_sub(TEST_WAIT) {
            None => {}
            Some(0) => raw.events.extend([egui::Event::PointerMoved(a), button(a, true)]),
            Some(k @ 1..=40) => raw.events.push(egui::Event::PointerMoved(at(k))),
            // The last drag stays down for the picture.
            Some(41) if self.test_drags.len() > 1 || self.test_drop => raw.events.push(button(b, false)),
            Some(60) if self.test_drags.len() > 1 => {
                self.test_drags.remove(0);
                self.test_step = 0;
            }
            _ => {}
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // 60 pictures a second, also on a faster screen. egui takes one frame (16.7 ms) off
        // this time, and the rest ends a little before the next refresh.
        // With no signal nothing moves, so some pictures a second are sufficient. A mouse or a
        // key always makes a new picture at once.
        let still = self.live.as_ref().is_none_or(|l| l.view().ended) && self.wait.is_empty() && self.shot.is_none();
        ctx.request_repaint_after(std::time::Duration::from_micros(if still { 200_000 } else { 31_100 }));
        let (dt, time) = ctx.input(|i| (f64::from(i.unstable_dt), i.time));
        self.frames.push_back(time);
        if self.frames.len() > 240 {
            self.frames.pop_front();
        }
        let rows = self.take(dt.min(0.25));
        if self.about {
            self.about_window(&ctx);
        }
        if self.kiwis.shown {
            let khz = self.kiwi_khz.trim().parse().ok();
            if let Some(address) = self.kiwis.show(&ctx, khz) {
                self.kiwi.clone_from(&address);
                self.kiwis.shown = false;
                if let Some(khz) = khz {
                    self.open(Source::Kiwi { address, khz });
                }
            }
        }
        egui::Panel::top("head")
            .frame(egui::Frame::new().fill(BAR).inner_margin(egui::Margin::symmetric(8, 5)))
            .show(ui, |ui| self.header(ui));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(LINE)).show(ui, |ui| {
            // Four columns: three views and a wider text column. Three rows.
            let full = ui.max_rect();
            let gap = 1.0;
            let text_w = (full.width() * 0.29).clamp(300.0, 460.0);
            let left = full.width() - text_w;
            let (h1, h2) = (full.height() * 0.36, full.height() * 0.32);
            let xs = [0.0, left / 3.0, left * 2.0 / 3.0, left, full.width()];
            let ys = [0.0, h1, h1 + h2, full.height()];
            let cell = |x0: usize, x1: usize, y: usize| {
                let a: Pos2 = full.min + vec2(xs[x0], ys[y] + if y > 0 { gap } else { 0.0 });
                let b: Pos2 = full.min + vec2(xs[x1] - if x1 < 4 { gap } else { 0.0 }, ys[y + 1]);
                Rect::from_min_max(a, b)
            };
            for y in 0..3 {
                ui.painter().rect_filled(cell(3, 4, y), 0.0, PANEL);
            }
            ui.painter().rect_filled(cell(0, 3, 0), 0.0, PANEL);
            let mut top = cell(0, 3, 0);
            if self.radio.on && self.live.is_some() && !self.failed {
                let (strip, rest) = top.split_top_bottom_at_y((top.top() + (top.height() * 0.40).clamp(85.0, 163.0)).round());
                match self.radio.strip(ui, strip.with_max_y(strip.bottom() - gap), self.khz, self.rate) {
                    // The receiver gets it after a short pause, as from the frequency display.
                    Some(Move::Dial(hz)) => (self.dial, self.dial_at) = (hz, Some(time)),
                    Some(Move::Middle(hz)) => {
                        if let Some(l) = &self.live {
                            l.set_middle(hz);
                        }
                    }
                    None => {}
                }
                top = rest;
            }
            self.waterfall(ui, top, rows);
            let (mut results, mut card) = (cell(3, 4, 0), cell(3, 4, 1));
            if self.radio.open {
                // The panel, the result and the card share the two upper cells.
                let all = results.union(card);
                let y1 = (all.top() + all.height() * 0.37).round();
                let y2 = (all.top() + all.height() * 0.75).round();
                ui.painter().rect_filled(all, 0.0, PANEL);
                for y in [y1, y2] {
                    ui.painter().rect_filled(Rect::from_x_y_ranges(all.x_range(), y..=y + gap), 0.0, LINE);
                }
                let start = inside(ui, all.with_max_y(y1), |ui| self.radio.panel(ui, self.live.as_ref(), &self.status, self.failed));
                if start {
                    let s = self.radio.source(self.dial);
                    self.open(s);
                }
                (results, card) = (Rect::from_x_y_ranges(all.x_range(), y1 + gap..=y2), all.with_min_y(y2 + gap));
            }
            inside(ui, results, |ui| self.result(ui));
            let proved = self.report.as_ref().filter(|r| r.state == State::Proved).and_then(|r| r.top()).map(|t| t.entry.id.clone());
            self.aircraft.mode(proved.as_deref(), self.clock);
            self.network.mode(proved.as_deref(), self.clock);
            let (hfdl, network) = (self.aircraft.shown(), self.network.shown());
            if network {
                self.network.symbols(ui, cell(0, 1, 1));
                self.network.phases(ui, cell(0, 1, 2));
            } else {
                self.symbols(ui, cell(0, 1, 1));
                self.tones(ui, cell(0, 1, 2));
            }
            if network {
                let (line, map) = cell(1, 3, 1).split_top_bottom_at_fraction(0.5);
                self.network.line(ui, line.with_max_y(line.bottom() - gap));
                self.network.map(ui, map);
            } else if hfdl {
                self.aircraft.map(ui, cell(1, 3, 1), self.clock);
            } else {
                self.acf(ui, cell(1, 2, 1));
                self.baud(ui, cell(2, 3, 1));
            }
            inside(ui, card, |ui| self.card(ui));
            if network {
                self.network.list(ui, cell(1, 3, 2));
            } else if hfdl {
                self.aircraft.list(ui, cell(1, 3, 2), self.clock);
            } else {
                self.raster(ui, cell(1, 3, 2));
            }
            {
                let r = cell(3, 4, 2);
                inside(ui, r, |ui| self.decoder(ui));
            }
        });
        let _ = SELECT;
        self.screenshot(&ctx);
    }
}
