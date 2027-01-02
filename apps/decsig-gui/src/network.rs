// made by CasualArclamp
//! The views of a power-line network: the symbols and the phases of its headers, a time line, a
//! picture of the adapters and a list of the headers.

use crate::app::title;
use crate::look::{AXIS, BAD, DIM, FILL, GOOD, HEAD, LINE, PANEL, TEXT, TRACE, WELL, font};
use crate::views::{Dots, Picture, snap};
use decsig_dsp::C32;
use decsig_modes::homeplug::{Header, Kind, Slice};
use eframe::egui::{self, Align2, Color32, ColorImage, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use std::collections::{BTreeMap, VecDeque};

/// The views stay for this time without the name, seconds.
const STAY: f64 = 20.0;
/// The headers in the symbol views, in the list, and the time for the counts, s.
const SHOWN: usize = 60;
const ROWS: usize = 2000;
const COUNTS: f64 = 10.0;

type Column = (&'static str, f32, fn(&Header) -> String);
const COLUMNS: [Column; 8] = [
    ("Time s", 72.0, |h| format!("{:.4}", h.t)),
    ("Type", 66.0, |h| h.kind.name().into()),
    ("From", 42.0, |h| h.from.map_or(String::new(), node)),
    ("To", 36.0, |h| h.to.map_or(String::new(), node)),
    ("Length us", 70.0, |h| h.long.map_or(String::new(), |l| format!("{l:.0}"))),
    ("Symbols", 60.0, |h| h.symbols.map_or(String::new(), |s| if s >= 3 { "3+".into() } else { s.to_string() })),
    ("Speed code", 76.0, |h| h.speed.map_or(String::new(), |s| s.to_string())),
    ("Tone map", 62.0, |h| h.map.map_or(String::new(), |m| m.to_string())),
];

/// The number of an adapter. 255 is for all adapters.
fn node(n: u8) -> String {
    if n == 255 { "all".into() } else { n.to_string() }
}

fn colour(k: Kind) -> Color32 {
    match k {
        Kind::Beacon => Color32::from_rgb(199, 155, 255),
        Kind::Data => GOOD,
        Kind::Ack => HEAD,
        Kind::Reverse => Color32::WHITE,
        _ => BAD,
    }
}

#[derive(Default)]
pub struct Network {
    /// The symbols of the next headers and the time to show them, and the ones on show.
    wait: VecDeque<(f64, Vec<C32>)>,
    dots: VecDeque<Vec<C32>>,
    tones: Vec<f64>,
    headers: VecDeque<Header>,
    /// The last part with headers.
    part: Slice,
    seen: Option<f64>,
    p_dots: Picture,
    p_phase: Picture,
    p_line: Picture,
}

/// The counts of the last seconds.
#[derive(Default, Debug, PartialEq)]
struct Counts {
    /// Data frames from an adapter to an adapter.
    data: BTreeMap<(u8, u8), usize>,
    /// Acknowledgements to an adapter.
    acks: BTreeMap<u8, usize>,
    networks: Vec<u8>,
    beacons: Vec<(f64, u32)>,
}

fn count<'a>(h: impl Iterator<Item = &'a Header>) -> Counts {
    let mut c = Counts::default();
    for h in h {
        if !c.networks.contains(&h.network) {
            c.networks.push(h.network);
        }
        match (h.kind, h.from, h.to) {
            (Kind::Data, Some(a), Some(b)) => *c.data.entry((a, b)).or_default() += 1,
            (Kind::Ack, _, Some(b)) => *c.acks.entry(b).or_default() += 1,
            _ => {}
        }
        c.beacons.extend(h.clock.map(|k| (h.t, k)));
    }
    c.networks.sort_unstable();
    c
}

impl Counts {
    /// The adapters. 0 has no number yet, and 255 is for all.
    fn nodes(&self) -> Vec<u8> {
        let mut n: Vec<u8> =
            self.data.keys().flat_map(|k| [k.0, k.1]).chain(self.acks.keys().copied()).filter(|n| !matches!(n, 0 | 255)).collect();
        n.sort_unstable();
        n.dedup();
        n
    }

    /// The mains frequency, Hz, and the time between two beacons, ms. Only times near two cycles of
    /// a real mains frequency count, because the reader does not get each beacon.
    fn beacon(&self) -> Option<(f64, f64)> {
        let d: Vec<f64> = self.beacons.windows(2).map(|w| (w[1].0 - w[0].0) * 1e3).collect();
        let near = |hz: f64| {
            let mut v: Vec<f64> = d.iter().copied().filter(|d| (d * hz / 2000.0 - 1.0).abs() < 0.02).collect();
            v.sort_by(f64::total_cmp);
            v
        };
        let (a, b) = (near(50.0), near(60.0));
        let (hz, v) = if a.len() >= b.len() { (50.0, a) } else { (60.0, b) };
        v.get(v.len() / 2).filter(|_| v.len() >= 3).map(|d| (hz, *d))
    }
}

impl Network {
    /// Take the new parts. Their symbols go on show evenly until the next part comes.
    pub fn take(&mut self, parts: Vec<Slice>, clock: f64) {
        for s in parts.into_iter().filter(|s| !s.headers.is_empty()) {
            if self.tones != s.tones {
                self.dots.clear();
                self.wait.clear();
                self.tones.clone_from(&s.tones);
            }
            let n = s.headers.len() as f64;
            self.wait.extend(s.headers.iter().enumerate().map(|(i, h)| (clock + i as f64 / n, h.dots.clone())));
            self.headers.extend(s.headers.iter().map(|h| Header { dots: vec![], ..h.clone() }));
            self.headers.drain(..self.headers.len().saturating_sub(ROWS));
            self.part = s;
        }
        while self.wait.front().is_some_and(|w| w.0 <= clock) {
            self.dots.extend(self.wait.pop_front().map(|w| w.1));
        }
        self.dots.drain(..self.dots.len().saturating_sub(SHOWN));
    }

    /// Take the present mode. A different proved mode or a long silence closes the views.
    pub fn mode(&mut self, proved: Option<&str>, now: f64) {
        match proved {
            Some("power-line") if !self.headers.is_empty() => self.seen = Some(now),
            Some(_) => self.seen = None,
            None => self.seen = self.seen.filter(|t| now - t < STAY),
        }
    }

    pub fn shown(&self) -> bool {
        self.seen.is_some()
    }

    /// The dial moved: the views close until the next name.
    pub fn moved(&mut self) {
        self.seen = None;
    }

    pub fn symbols(&mut self, ui: &mut Ui, rect: Rect) {
        let (r, [w, h]) = snap(ui.ctx(), rect);
        let mut d = Dots::new([w, h]);
        let (s, cx, cy) = (w.min(h) as f32 * 0.36, w as f32 / 2.0, h as f32 / 2.0);
        d.vline(cx as usize, AXIS);
        d.hline(cy as usize, AXIS);
        for v in self.dots.iter().flatten() {
            d.dot(cx + v.re * s, cy - v.im * s);
        }
        self.p_dots.show(ui, r, d.finish());
        let p = ui.painter_at(rect);
        title(&p, rect, "HEADER SYMBOLS 60 Hz");
        p.text(rect.right_top() + vec2(-5.0, 2.0), Align2::RIGHT_TOP, format!("last {} headers", self.dots.len()), font(10.0), DIM);
    }

    pub fn phases(&mut self, ui: &mut Ui, rect: Rect) {
        let (r, [w, h]) = snap(ui.ctx(), rect);
        let k = ui.ctx().pixels_per_point();
        let (top, low) = (20.0 * k, 16.0 * k);
        let (mut d, room) = (Dots::new([w, h]), h as f32 - top - low);
        let (Some(a), Some(b)) = (self.tones.first().copied(), self.tones.last().copied()) else { return };
        let (left, wide) = (6.0 * k, w as f32 - 12.0 * k);
        let x = |f: f64| left + ((f - a) / (b - a).max(1.0)) as f32 * wide;
        // The dots of one tone have their own place in its column.
        let column = wide / self.tones.len() as f32 * 0.7;
        for (i, v) in self.dots.iter().enumerate() {
            let side = ((i as f32 * 0.618).fract() - 0.5) * column;
            for (v, f) in v.iter().zip(&self.tones) {
                let turn = (v.arg() / std::f32::consts::TAU).rem_euclid(1.0);
                d.dot(x(*f) + side, top + room * (1.0 - turn));
            }
        }
        self.p_phase.show(ui, r, d.finish());
        let p = ui.painter_at(rect);
        title(&p, rect, "PHASE OF EACH TONE");
        p.text(rect.right_top() + vec2(-5.0, 2.0), Align2::RIGHT_TOP, format!("{} tones", self.tones.len()), font(10.0), DIM);
        for (i, side) in [Align2::LEFT_BOTTOM, Align2::CENTER_BOTTOM, Align2::RIGHT_BOTTOM].into_iter().enumerate() {
            let f = a + (b - a) * i as f64 / 2.0;
            p.text(pos2(r.left() + x(f) / k, rect.bottom() - 1.0), side, format!("{:.2} MHz", f / 1e6), font(10.0), DIM);
        }
    }

    pub fn line(&mut self, ui: &mut Ui, rect: Rect) {
        let (r, [w, h]) = snap(ui.ctx(), rect);
        let k = ui.ctx().pixels_per_point();
        let (t0, step, level) = &self.part.level;
        let most = level.iter().copied().fold(1e-9, f32::max);
        let base = h.saturating_sub((16.0 * k) as usize);
        let room = (base as f32 - 48.0 * k).max(8.0);
        let mut image = ColorImage::filled([w, h], WELL);
        // Each column has the highest level of its time, so that no short frame is lost.
        for x in 0..w {
            let (a, b) = (x * level.len() / w, ((x + 1) * level.len()).div_ceil(w));
            let v = level.get(a..b.min(level.len())).unwrap_or(&[]).iter().copied().fold(0.0, f32::max) / most;
            let y0 = (base as f32 - v * room) as usize;
            for y in y0..base {
                image.pixels[y * w + x] = if y < y0 + 1 { TRACE } else { FILL };
            }
        }
        self.p_line.show(ui, r, image);
        let p = ui.painter_at(rect);
        let long = step * level.len() as f64;
        let x = |t: f64| rect.left() + ((t - t0) / long.max(1e-9)) as f32 * rect.width();
        let bottom = r.top() + base as f32 / k;
        // A label takes the first of two rows with space.
        let mut free = [rect.left() + 90.0, rect.left()];
        for h in self.part.headers.iter().filter(|h| (*t0..t0 + long).contains(&h.t)) {
            let (x, c) = (x(h.t), colour(h.kind));
            let text = match (h.kind, h.from, h.to) {
                (_, Some(a), Some(b)) => format!("{}>{}", node(a), node(b)),
                (Kind::Ack, _, Some(b)) => format!("ack>{}", node(b)),
                _ => h.kind.name().into(),
            };
            let g = p.layout_no_wrap(text, font(10.0), c);
            let row = (0..2).find(|i| free[*i] <= x);
            let y = rect.top() + 18.0 + 13.0 * row.unwrap_or(1) as f32;
            p.line_segment([pos2(x, if row.is_some() { y } else { rect.top() + 44.0 }), pos2(x, bottom)], Stroke::new(1.0, c));
            if let Some(i) = row {
                free[i] = x + g.size().x + 6.0;
                p.galley(pos2(x + 3.0, y), g, c);
            }
        }
        for i in 0..(long * 1e3).round() as i32 {
            p.text(pos2(x(t0 + f64::from(i) * 1e-3) + 2.0, rect.bottom() - 1.0), Align2::LEFT_BOTTOM, format!("{i} ms"), font(10.0), DIM);
        }
        title(&p, rect, "LINE");
        let note = format!("{} of {} headers read in {:.0} ms", self.part.headers.len(), self.part.starts, self.part.long * 1e3);
        p.text(rect.right_top() + vec2(-5.0, 2.0), Align2::RIGHT_TOP, note, font(10.0), DIM);
    }

    pub fn map(&mut self, ui: &mut Ui, rect: Rect) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0.0, WELL);
        let end = self.headers.back().map_or(0.0, |h| h.t);
        let c = count(self.headers.iter().filter(|h| h.t > end - COUNTS));
        let nodes = c.nodes();
        let half = vec2(40.0, 20.0);
        let mid = rect.center() + vec2(0.0, 2.0);
        // Two adapters side by side, more on a ring.
        let place = |i: usize| -> Pos2 {
            let a = std::f32::consts::TAU * i as f32 / nodes.len() as f32 + std::f32::consts::PI;
            let ring = vec2(rect.width() * 0.32, (rect.height() / 2.0 - 46.0).max(10.0));
            mid + vec2(a.cos() * ring.x, a.sin() * ring.y)
        };
        let at = |n: u8| nodes.iter().position(|v| *v == n).map(place);
        let most = c.data.values().copied().max().unwrap_or(1).max(1) as f32;
        for ((a, b), n) in &c.data {
            let (Some(from), Some(to)) = (at(*a), at(*b)) else { continue };
            if a == b {
                continue;
            }
            let way = (to - from).normalized();
            // The two directions have a line each.
            let side = vec2(-way.y, way.x) * 9.0;
            let edge = half.x + 6.0;
            let (q0, q1) = (from + way * edge - side, to - way * (edge + 6.0) - side);
            let col = if *n as f32 > most * 0.5 { GOOD } else { TRACE };
            p.line_segment([q0, q1], Stroke::new(1.0 + 4.0 * *n as f32 / most, col));
            let wing = vec2(-way.y, way.x) * 6.0;
            p.add(egui::Shape::convex_polygon(vec![q1 + way * 9.0, q1 + wing, q1 - wing], col, Stroke::NONE));
            // With two adapters, an acknowledgement has only one sender.
            let acks = c.acks.get(b).filter(|_| nodes.len() == 2).map_or(String::new(), |k| format!(", ack {k}"));
            let text = q0 + (q1 - q0) * 0.5 - side.normalized() * 11.0;
            p.text(text, Align2::CENTER_CENTER, format!("data {n}{acks}"), font(11.0), col);
        }
        for (i, n) in nodes.iter().enumerate() {
            let r = Rect::from_center_size(place(i), half * 2.0);
            p.rect_filled(r, 0.0, PANEL);
            p.rect_stroke(r, 0.0, Stroke::new(1.0, TRACE), egui::StrokeKind::Inside);
            p.text(r.center_top() + vec2(0.0, 4.0), Align2::CENTER_TOP, "ADAPTER", font(10.0), DIM);
            p.text(r.center_bottom() - vec2(0.0, 3.0), Align2::CENTER_BOTTOM, n.to_string(), font(15.0), TEXT);
            if nodes.len() != 2
                && let Some(k) = c.acks.get(n)
            {
                p.text(r.center_bottom() + vec2(0.0, 2.0), Align2::CENTER_TOP, format!("ack {k}"), font(10.0), HEAD);
            }
        }
        if nodes.is_empty() {
            p.text(mid, Align2::CENTER_CENTER, "Only beacons: no data between the adapters", font(11.0), DIM);
        }
        let list: Vec<String> = c.networks.iter().map(u8::to_string).collect();
        title(&p, rect, &format!("NETWORK {}", list.join(", ")));
        p.text(rect.right_top() + vec2(-5.0, 2.0), Align2::RIGHT_TOP, format!("read in the last {COUNTS:.0} s"), font(10.0), DIM);
        if let Some((hz, each)) = c.beacon() {
            let text = format!("a beacon each {each:.1} ms: two cycles of {hz:.0} Hz mains");
            p.text(rect.left_bottom() + vec2(6.0, -2.0), Align2::LEFT_BOTTOM, text, font(10.0), DIM);
        }
    }

    pub fn list(&mut self, ui: &mut Ui, rect: Rect) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0.0, WELL);
        let mut inner = rect.shrink2(vec2(5.0, 2.0));
        inner.min.y += 16.0;
        let mut x = inner.left();
        let columns: Vec<(f32, &Column)> = COLUMNS
            .iter()
            .filter_map(|c| {
                let at = x;
                (at + c.1 <= inner.right()).then(|| x += c.1)?;
                Some((at, c))
            })
            .collect();
        for (x, c) in &columns {
            p.text(pos2(*x, inner.top()), Align2::LEFT_TOP, c.0, font(10.0), DIM);
        }
        inner.min.y += 14.0;
        p.line_segment([inner.left_top(), inner.right_top()], Stroke::new(1.0, LINE));
        inner.min.y += 2.0;
        let mut u = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        u.spacing_mut().item_spacing.y = 0.0;
        let n = self.headers.len();
        egui::ScrollArea::vertical().id_salt("headers").auto_shrink(false).show_rows(&mut u, 14.0, n, |ui, range| {
            for i in range {
                // The newest first.
                let h = &self.headers[n - 1 - i];
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::hover());
                let p = ui.painter_at(line.intersect(ui.clip_rect()));
                for (x, c) in &columns {
                    let col = match c.0 {
                        "Type" => colour(h.kind),
                        "From" | "To" => TEXT,
                        _ => DIM,
                    };
                    p.text(pos2(*x, line.center().y), Align2::LEFT_CENTER, c.2(h), font(10.0), col);
                }
            }
        });
        title(&p, rect, "HEADERS");
        p.text(rect.right_top() + vec2(-5.0, 2.0), Align2::RIGHT_TOP, format!("last {n}. The data is encrypted."), font(10.0), DIM);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(t: f64, kind: Kind, from: Option<u8>, to: Option<u8>, clock: Option<u32>) -> Header {
        Header { t, kind, network: 12, from, to, long: None, symbols: None, speed: None, map: None, clock, dots: vec![C32::ONE] }
    }

    #[test]
    fn the_counts_of_a_network() {
        let h = [
            header(0.0, Kind::Beacon, None, None, Some(0)),
            header(0.01, Kind::Data, Some(6), Some(4), None),
            header(0.02, Kind::Ack, None, Some(6), None),
            header(0.03, Kind::Data, Some(4), Some(255), None),
            header(0.04, Kind::Beacon, None, None, Some(1_000_000)),
        ];
        let c = count(h.iter());
        assert_eq!((c.nodes(), c.networks.clone()), (vec![4, 6], vec![12]));
        // One time is not sufficient, and times with other values do not count.
        assert_eq!(c.beacon(), None);
        let at = [0.0, 0.0401, 0.08, 0.1218, 0.16, 0.2, 0.2401];
        let h: Vec<Header> = at.iter().map(|t| header(*t, Kind::Beacon, None, None, Some(0))).collect();
        let (hz, each) = count(h.iter()).beacon().unwrap();
        assert!(hz == 50.0 && (each - 40.0).abs() < 0.2, "{hz} {each}");
    }

    #[test]
    fn the_views_need_headers() {
        let mut n = Network::default();
        n.mode(Some("power-line"), 1.0);
        assert!(!n.shown());
        n.take(vec![Slice { headers: vec![header(1.0, Kind::Beacon, None, None, None)], ..Default::default() }], 1.0);
        n.mode(Some("power-line"), 2.0);
        assert!(n.shown() && n.dots.len() == 1);
        n.mode(None, 10.0);
        assert!(n.shown());
        n.mode(Some("hfdl"), 11.0);
        assert!(!n.shown());
    }
}
