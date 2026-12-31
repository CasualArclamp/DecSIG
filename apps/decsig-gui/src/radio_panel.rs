// made by CasualArclamp
//! The SDR part of the window: the band strip and the radio panel.

use crate::app::title;
use crate::bands;
use crate::look::{AXIS, BAD, DIM, FILL, GOOD, HEAD, TEXT, TRACE, WELL, font};
use crate::views::{Picture, Waterfall, shift, snap};
use decsig_engine::live::radio::{Control, Kind, Model, Options, connected};
use decsig_engine::live::{BandView, Live, SPANS, Source};
use eframe::egui::{self, Align2, Color32, ColorImage, PointerButton, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

/// Receivers for which an up-converter is usual.
const WITH_CONVERTER: [Model; 5] = [Model::RtlSdr, Model::Airspy, Model::HackRf, Model::SdrPlay, Model::RtlTcp];
/// One label and its control.
const LABEL: f32 = 84.0;

pub struct Radio {
    /// The panel is open.
    pub open: bool,
    /// The source is a radio.
    pub on: bool,
    model: Model,
    rate: f64,
    span: f64,
    address: String,
    converter: String,
    firmware: Option<PathBuf>,
    /// The recording for the test band.
    test: Option<PathBuf>,
    /// The controls that the user changed: "receiver.key" and the value. The last one is the newest.
    kept: Vec<(String, f64)>,
    found: Vec<Model>,
    looking: Option<Receiver<Vec<Model>>>,
    looked: f64,
    /// Do not select a receiver for the user after this.
    chosen: bool,
    save: bool,
    name: String,
    lost: u64,
    controls: Vec<Control>,
    edges: (f64, f64),
    /// The part of the band on show, 0 to 1.
    part: (f64, f64),
    rows: Vec<Vec<f32>>,
    mean: Vec<f32>,
    waterfall: Waterfall,
    trace: Picture,
    fixed: bool,
    /// The right button moves the band.
    pull: Option<Pull>,
}

/// A move of the band with the right button.
struct Pull {
    /// The frequency under the pointer at the start, Hz.
    at: f64,
    /// The band centre that the pointer asks for, Hz.
    centre: f64,
    /// The last centre that the receiver got, and the time.
    sent: (f64, f64),
    held: bool,
}

/// What the user did in the band strip.
pub enum Move {
    /// A new frequency for the channel, Hz.
    Dial(f64),
    /// A new centre for the band, Hz.
    Middle(f64),
}

/// Seconds between two moves of the receiver.
const PAUSE: f64 = 0.25;

fn rate_text(r: f64) -> String {
    let m = r / 1e6;
    if (m - m.round()).abs() < 1e-6 { format!("{m:.0} MS/s") } else { format!("{m:.3} MS/s") }
}

impl Radio {
    /// `save`: keep the settings in a file.
    pub fn new(save: bool) -> Self {
        let mut r = Self {
            open: false,
            on: false,
            model: Model::RtlSdr,
            rate: 0.0,
            span: SPANS[0],
            address: String::new(),
            converter: String::new(),
            firmware: None,
            test: None,
            kept: vec![],
            found: vec![],
            looking: None,
            looked: f64::NEG_INFINITY,
            chosen: false,
            save,
            name: String::new(),
            lost: 0,
            controls: vec![],
            edges: (0.0, 0.0),
            part: (0.0, 1.0),
            rows: vec![],
            mean: vec![],
            waterfall: Waterfall::new(),
            trace: Picture::default(),
            fixed: false,
            pull: None,
        };
        if save && let Some(t) = file().and_then(|p| std::fs::read_to_string(p).ok()) {
            r.read(&t);
        }
        r
    }

    fn read(&mut self, text: &str) {
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            let number = v.parse::<f64>().ok().filter(|v| v.is_finite());
            match k {
                "receiver" => {
                    (self.model, self.chosen) = Model::parse(v).filter(|m| *m != Model::Test).map_or((self.model, false), |m| (m, true))
                }
                "rate" => self.rate = number.unwrap_or(0.0),
                "width" => self.span = SPANS.into_iter().find(|s| Some(*s) == number).unwrap_or(SPANS[0]),
                "address" => self.address = v.into(),
                "converter" => self.converter = v.into(),
                "firmware" if !v.is_empty() => self.firmware = Some(v.into()),
                k if k.contains('.') => self.kept.extend(number.map(|n| (k.to_string(), n))),
                _ => {}
            }
        }
    }

    fn text(&self) -> String {
        let mut t = format!(
            "receiver={}\nrate={}\nwidth={}\naddress={}\nconverter={}\nfirmware={}\n",
            self.model.key(),
            self.rate,
            self.span,
            self.address,
            self.converter,
            self.firmware.as_ref().map_or(String::new(), |p| p.display().to_string())
        );
        self.kept.iter().for_each(|(k, v)| t += &format!("{k}={v}\n"));
        t
    }

    fn write(&self) {
        if let (true, Some(p)) = (self.save && self.model != Model::Test, file()) {
            let _ = p.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(p, self.text());
        }
    }

    /// Use the values of a source from the command line.
    pub fn follow(&mut self, o: &Options, span: f64) {
        (self.model, self.rate, self.span, self.chosen) = (o.model, o.rate, span, true);
        self.address.clone_from(&o.address);
        match o.model {
            Model::Test => self.test.clone_from(&o.file),
            _ if o.file.is_some() => self.firmware.clone_from(&o.file),
            _ => {}
        }
        if o.converter > 0.0 {
            self.converter = format!("{}", o.converter / 1e6);
        }
    }

    pub fn source(&self, hz: f64) -> Source {
        let converter = if WITH_CONVERTER.contains(&self.model) { self.converter.trim().parse().unwrap_or(0.0) * 1e6 } else { 0.0 };
        let file = if self.model == Model::Test { self.test.clone() } else { self.firmware.clone() };
        let options = Options { model: self.model, hz, rate: self.rate, address: self.address.trim().into(), file, converter };
        Source::Radio { options, span: self.span }
    }

    /// A new source: forget the old band. The radio gets the values that the user gave it before.
    pub fn start(&mut self, live: Option<&Live>) {
        self.on = live.is_some();
        self.rows.clear();
        self.mean.clear();
        self.waterfall = Waterfall::new();
        (self.edges, self.part, self.lost, self.pull) = ((0.0, 0.0), (0.0, 1.0), 0, None);
        (self.name, self.controls) = (String::new(), vec![]);
        if let Some(l) = live {
            for (k, v) in &self.kept {
                if let Some(key) = k.strip_prefix(self.model.key()).and_then(|k| k.strip_prefix('.')) {
                    l.set_control(key, *v);
                }
            }
            self.write();
        }
    }

    pub fn take(&mut self, b: &mut BandView) {
        self.fixed = b.fixed;
        if self.edges != (b.from, b.to) {
            let (old, wide) = (self.edges, b.to - b.from);
            self.edges = (b.from, b.to);
            self.rows.clear();
            let same = wide > 0.0 && ((old.1 - old.0) / wide - 1.0).abs() < 1e-6;
            if same && (b.from - old.0).abs() < wide {
                // The same width at a different place: the common part stays on show.
                let bins = ((b.from - old.0) / wide * self.mean.len() as f64).round() as i64;
                shift(&mut self.mean, bins);
                self.waterfall.shift(bins);
            } else {
                self.mean.clear();
                self.waterfall = Waterfall::new();
            }
        }
        self.rows.append(&mut b.rows);
        if self.controls != b.controls {
            self.controls.clone_from(&b.controls);
        }
        self.name.clone_from(&b.name);
        self.lost = b.lost;
    }

    /// The band strip.
    pub fn strip(&mut self, ui: &mut Ui, rect: Rect, khz: Option<f64>, rate: f64) -> Option<Move> {
        // The band names and the scale are below the picture.
        let (names, scale) = (13.0, 14.0);
        let pic = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - names - scale));
        let (top, low) = pic.split_top_bottom_at_y((pic.top() + pic.height() * 0.42).round());
        for r in &self.rows {
            if self.mean.len() == r.len() {
                self.mean.iter_mut().zip(r).for_each(|(m, v)| *m += (v - *m) * 0.25);
            } else {
                self.mean.clone_from(r);
            }
        }
        let rows = std::mem::take(&mut self.rows);
        // The picture follows the pointer at once. The receiver comes a moment later.
        let late =
            self.pull.as_ref().map_or(0.0, |p| (p.centre - (self.edges.0 + self.edges.1) / 2.0) / (self.edges.1 - self.edges.0).max(1.0));
        let part = (self.part.0 + late, self.part.1 + late);
        self.waterfall.show(ui, low, part, rows);
        self.spectrum(ui, top, part);
        let p = ui.painter_at(rect);
        let row = Rect::from_x_y_ranges(rect.x_range(), pic.bottom()..=pic.bottom() + names);
        let (from, to) = self.edges;
        if to <= from {
            p.rect_filled(pic, 0.0, WELL);
            p.text(pic.center(), Align2::CENTER_CENTER, "Opening the receiver", font(11.0), DIM);
            title(&p, pic, "BAND");
            return None;
        }
        let (a, b) = part;
        let wide = (b - a) * (to - from);
        let hz = |x: f32| from + (to - from) * a + wide * f64::from((x - pic.left()) / pic.width());
        let x_of = |f: f64| pic.left() + ((f - hz(pic.left())) / wide) as f32 * pic.width();
        // The scale, in MHz.
        let step = [1e4, 2e4, 5e4, 1e5, 2e5, 5e5, 1e6, 2e6, 5e6].into_iter().find(|s| wide / s < 18.0).unwrap_or(1e7);
        let mut f = (hz(pic.left()) / step).ceil() * step;
        while f <= hz(pic.right()) {
            let x = x_of(f);
            p.line_segment([pos2(x, row.bottom()), pos2(x, row.bottom() + 3.0)], Stroke::new(1.0, DIM));
            let t = if step >= 1e6 { format!("{:.0}", f / 1e6) } else { format!("{:.2}", f / 1e6) };
            let half = t.len() as f32 * 3.0;
            p.text(pos2(x.clamp(rect.left() + half, rect.right() - half), rect.bottom()), Align2::CENTER_BOTTOM, t, font(9.0), DIM);
            f += step;
        }
        for b in &bands::BANDS {
            let r = Rect::from_x_y_ranges(x_of(b.from * 1e3)..=x_of(b.to * 1e3), row.top() + 1.0..=row.bottom()).intersect(rect);
            if r.width() < 1.0 {
                continue;
            }
            p.rect_filled(r, 0.0, b.kind.colour());
            // The longest name that has space.
            let fit = b.names().into_iter().map(|n| p.layout_no_wrap(n, font(9.0), Color32::WHITE)).find(|g| g.size().x + 2.0 <= r.width());
            if let Some(g) = fit {
                p.galley(r.center() - g.size() / 2.0, g, Color32::WHITE);
            }
        }
        // The channel of the decoder.
        if let Some(k) = khz {
            let (c, half) = (x_of(k * 1000.0), ((rate / wide) as f32 * pic.width() / 2.0).max(4.0));
            let r = Rect::from_x_y_ranges(c - half..=c + half, pic.top() + 0.5..=pic.bottom() - 0.5);
            p.rect_stroke(r, 0.0, Stroke::new(1.0, GOOD), egui::StrokeKind::Inside);
            p.rect_filled(Rect::from_x_y_ranges(r.x_range(), pic.top()..=pic.top() + 3.0), 0.0, GOOD);
        }
        let label = format!("BAND  {:.3} to {:.3} MHz", hz(pic.left()).max(0.0) / 1e6, hz(pic.right()) / 1e6);
        title(&p, pic, &label);
        let hit = ui.interact(pic.union(row), ui.id().with("band"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Crosshair);
        if let Some(q) = hit.hover_pos() {
            let khz = hz(q.x) / 1000.0;
            let name = bands::at(khz).map_or(String::new(), |b| b.names()[0].clone() + "  ");
            p.line_segment([pos2(q.x, pic.top()), pos2(q.x, pic.bottom())], Stroke::new(1.0, Color32::from_white_alpha(70)));
            p.text(pic.right_top() + vec2(-5.0, 2.0), Align2::RIGHT_TOP, format!("{name}{khz:.0} kHz"), font(11.0), Color32::WHITE);
            let wheel = ui.input(|i| i.smooth_scroll_delta().y);
            if wheel != 0.0 {
                let (a, b) = self.part;
                let at = a + (b - a) * f64::from((q.x - pic.left()) / pic.width());
                let least = 400.0 / self.mean.len().max(400) as f64;
                let w = ((b - a) * (-f64::from(wheel) / 200.0).exp()).clamp(least, 1.0);
                let s = (at - (at - a) / (b - a) * w).clamp(0.0, 1.0 - w);
                self.part = (s, s + w);
            }
        }
        if let Some(m) = self.pull(ui, &hit, &hz) {
            return Some(m);
        }
        let left = hit.clicked() || hit.dragged_by(PointerButton::Primary);
        let q = hit.interact_pointer_pos().filter(|_| left)?;
        // One pixel is usually wider than 1 kHz.
        Some(Move::Dial((hz(q.x.clamp(pic.left(), pic.right())) / 1000.0).round().max(1.0) * 1000.0))
    }

    /// The right button takes the band and moves it. `hz` gives the frequency at a place.
    fn pull(&mut self, ui: &Ui, hit: &egui::Response, hz: &dyn Fn(f32) -> f64) -> Option<Move> {
        let (from, to) = self.edges;
        let (now, middle) = (ui.input(|i| i.time), (from + to) / 2.0);
        if hit.drag_started_by(PointerButton::Secondary)
            && let Some(q) = ui.input(|i| i.pointer.press_origin())
        {
            let centre = self.pull.as_ref().map_or(middle, |p| p.centre);
            self.pull = Some(Pull { at: hz(q.x), centre, sent: (middle, f64::NEG_INFINITY), held: true });
        }
        let p = self.pull.as_mut()?;
        ui.ctx().request_repaint();
        p.held = hit.dragged_by(PointerButton::Secondary);
        if let Some(q) = hit.interact_pointer_pos().filter(|_| p.held) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            let step = p.at - hz(q.x);
            if self.fixed {
                // This receiver has no centre to move: only the zoomed part moves.
                let (a, b) = self.part;
                let s = (a + step / (to - from)).clamp(0.0, 1.0 - (b - a));
                self.part = (s, s + b - a);
                return None;
            }
            p.centre = (p.centre + step).max(0.0);
        }
        let news = !self.fixed && (p.centre - p.sent.0).abs() > 500.0;
        if news && now - p.sent.1 > PAUSE {
            p.sent = (p.centre, now);
            return Some(Move::Middle(p.centre));
        }
        // The receiver is there, or it cannot go there.
        if !p.held && !news && ((p.centre - middle).abs() < 1000.0 || now - p.sent.1 > 1.0) {
            self.pull = None;
        }
        None
    }

    /// The mean spectrum over the waterfall, one column for each pixel.
    fn spectrum(&mut self, ui: &Ui, rect: Rect, part: (f64, f64)) {
        let (rect, [w, h]) = snap(ui.ctx(), rect);
        let mut img = ColorImage::filled([w, h], WELL);
        for y in [h / 3, h * 2 / 3] {
            img.pixels[y * w..(y + 1) * w].fill(AXIS);
        }
        let v = Waterfall::columns(&self.mean, part, w);
        let (lo, hi) = self.waterfall.range;
        let y = |p: f32| {
            let t = (10.0 * p.max(1e-20).log10() - lo) / (hi - lo).max(1.0);
            ((1.0 - t.clamp(0.0, 1.0)) * (h - 1) as f32) as usize
        };
        let mut last = v.first().map_or(0, |v| y(*v));
        for (x, p) in v.iter().enumerate() {
            let top = y(*p);
            for k in top..h {
                img.pixels[k * w + x] = FILL;
            }
            for k in top.min(last)..=top.max(last) {
                img.pixels[k * w + x] = TRACE;
            }
            last = top;
        }
        self.trace.show(ui, rect, img);
    }

    fn look(&mut self, time: f64) {
        if let Some(l) = self.looking.as_ref().and_then(|l| l.try_recv().ok()) {
            self.looking = None;
            if let (false, Some(m)) = (self.chosen, l.first()) {
                self.model = *m;
            }
            self.found = l;
        }
        if self.looking.is_none() && time - self.looked > 3.0 {
            self.looked = time;
            let (tell, l) = channel();
            std::thread::spawn(move || {
                let _ = tell.send(connected());
            });
            self.looking = Some(l);
        }
    }

    /// The radio panel. True = start the receiver, also again with new values.
    pub fn panel(&mut self, ui: &mut Ui, live: Option<&Live>, status: &str, failed: bool) -> bool {
        self.look(ui.input(|i| i.time));
        let before = (self.model, self.rate, self.span);
        let mut start = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("RADIO").color(HEAD).strong());
            let missing = match self.model {
                Model::Rx888 if self.firmware.is_none() => Some("Select the firmware file first"),
                m if m.network() && self.address.trim().is_empty() => Some("Give the address of the server first"),
                _ => None,
            };
            let b = ui.add_enabled(missing.is_none(), egui::Button::new(if self.on { "Start again" } else { "Start" }));
            start = b.on_disabled_hover_text(missing.unwrap_or_default()).clicked();
            let (t, c) = if failed {
                (String::new(), DIM)
            } else if self.on && self.name.is_empty() {
                (status.to_string(), DIM)
            } else if self.on {
                (format!("{}, {} blocks lost", self.name, self.lost), if self.lost > 0 { HEAD } else { DIM })
            } else {
                (String::new(), DIM)
            };
            ui.add(egui::Label::new(RichText::new(&t).color(c).size(11.0)).truncate()).on_hover_text(t);
        });
        ui.add_space(2.0);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if failed && self.on {
                ui.label(RichText::new(status).color(BAD).size(11.0));
            }
            row(ui, "Receiver", |ui| {
                egui::ComboBox::from_id_salt("model").width(ui.available_width() - 8.0).selected_text(self.model.name()).show_ui(
                    ui,
                    |ui| {
                        for m in Model::ALL {
                            let is = self.found.contains(&m);
                            let t = if is { format!("{} (connected)", m.name()) } else { m.name().into() };
                            let t = RichText::new(t).color(if is { GOOD } else { TEXT });
                            self.chosen |= ui.selectable_value(&mut self.model, m, t).clicked();
                        }
                    },
                );
            });
            if self.model != before.0 {
                self.rate = 0.0;
            }
            if self.model == Model::Rx888 {
                row(ui, "Firmware", |ui| {
                    if ui
                        .button("Select")
                        .on_hover_text("The RX-888 needs its firmware file. docs/RADIOS.md tells where to get it.")
                        .clicked()
                        && let Some(p) = rfd::FileDialog::new().add_filter("FX3 image", &["img"]).pick_file()
                    {
                        self.firmware = Some(p);
                        self.write();
                    }
                    let n =
                        self.firmware.as_ref().and_then(|p| p.file_name()).map_or("no file".into(), |n| n.to_string_lossy().into_owned());
                    ui.add(egui::Label::new(RichText::new(n).color(DIM)).truncate());
                });
            }
            if self.model.network() {
                let hint = if self.model == Model::RtlTcp { "host:1234" } else { "host:5259" };
                row(ui, "Address", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.address).hint_text(hint).desired_width(ui.available_width() - 8.0));
                });
            }
            row(ui, "Rate, width", |ui| {
                let rates = self.model.rates();
                if let Some(first) = rates.first() {
                    let now = if self.rate > 0.0 { self.rate } else { *first };
                    egui::ComboBox::from_id_salt("rate").width(96.0).selected_text(rate_text(now)).show_ui(ui, |ui| {
                        for r in rates {
                            ui.selectable_value(&mut self.rate, *r, rate_text(*r));
                        }
                    });
                }
                egui::ComboBox::from_id_salt("span").width(80.0).selected_text(format!("{:.0} kHz", self.span / 1e3)).show_ui(ui, |ui| {
                    for s in SPANS {
                        ui.selectable_value(&mut self.span, s, format!("{:.0} kHz", s / 1e3));
                    }
                });
            });
            if WITH_CONVERTER.contains(&self.model) {
                row(ui, "Up-converter", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.converter).hint_text("none").desired_width(52.0))
                        .on_hover_text("The frequency of an external up-converter, for example 120 or 125. Then select Start.");
                    ui.label(RichText::new("MHz").color(DIM));
                });
            }
            if self.on && !failed {
                self.controls(ui, live);
            }
        });
        // A new rate or width needs a new start. A new receiver waits for the button.
        start || (self.on && !failed && before.0 == self.model && (before.1, before.2) != (self.rate, self.span))
    }

    fn controls(&mut self, ui: &mut Ui, live: Option<&Live>) {
        let mut new = None;
        for c in &mut self.controls {
            row(ui, c.name, |ui| {
                let changed = match &c.kind {
                    Kind::Slider { min, max, step, unit } => {
                        ui.spacing_mut().slider_width = (ui.available_width() - 82.0).clamp(60.0, 220.0);
                        let digits = if *step < 1.0 { 1 } else { 0 };
                        let s =
                            egui::Slider::new(&mut c.value, *min..=*max).step_by(*step).fixed_decimals(digits).suffix(format!(" {unit}"));
                        ui.add(s).changed()
                    }
                    Kind::Switch => {
                        let on = c.value > 0.5;
                        let hit = ui.selectable_label(on, if on { "On" } else { "Off" }).clicked();
                        if hit {
                            c.value = f64::from(u8::from(!on));
                        }
                        hit
                    }
                    Kind::Choice(of) => {
                        let mut k = (c.value as usize).min(of.len().saturating_sub(1));
                        let old = k;
                        egui::ComboBox::from_id_salt(c.key).width(130.0).selected_text(of.get(k).map_or("", String::as_str)).show_ui(
                            ui,
                            |ui| {
                                for (i, t) in of.iter().enumerate() {
                                    ui.selectable_value(&mut k, i, t);
                                }
                            },
                        );
                        c.value = k as f64;
                        k != old
                    }
                };
                if changed {
                    new = Some((c.key, c.value));
                }
            });
        }
        if let Some((k, v)) = new {
            if let Some(l) = live {
                l.set_control(k, v);
            }
            let name = format!("{}.{k}", self.model.key());
            self.kept.retain(|x| x.0 != name);
            self.kept.push((name, v));
            self.write();
        }
    }
}

fn file() -> Option<PathBuf> {
    crate::history::folder().map(|p| p.join("radio.txt"))
}

fn row(ui: &mut Ui, name: &str, f: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(LABEL, 18.0), Sense::hover());
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, name, font(12.0), DIM);
        f(ui);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_file_keeps_all_values() {
        let mut r = Radio::new(false);
        r.read(
            "receiver=rx888\nrate=32000000\nwidth=96000\naddress=\nconverter=\nfirmware=C:/a=b/x.img\nrx888.gain=12\nrx888.att=NaN\nbad\n",
        );
        assert_eq!((r.model, r.rate, r.span, r.kept.len()), (Model::Rx888, 32e6, 96e3, 1));
        assert_eq!(r.firmware.as_ref().unwrap().to_str(), Some("C:/a=b/x.img"));
        let mut s = Radio::new(false);
        s.read(&r.text());
        assert_eq!(s.text(), r.text());
        // A value that is not in the list is not used.
        s.read("width=1\nreceiver=none\n");
        assert_eq!((s.span, s.model), (SPANS[0], Model::Rx888));
    }
}
