// made by CasualArclamp
//! The aircraft of HFDL: a list and a small map.

use crate::app::title;
use crate::look::{AXIS, DIM, GOOD, HEAD, LINE, SELECT, TEXT, TRACE, WELL, font};
use crate::views::{Picture, snap};
use decsig_modes::fleet::{Fleet, Row, STATIONS, place};
use eframe::egui::{self, Align2, Color32, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};

/// The columns: name, width and a function for the text. The last one takes the rest.
type Column = (&'static str, f32, fn(&Row, f64) -> String);
const COLUMNS: [Column; 7] = [
    ("Flight", 54.0, |r, _| r.plane.flight.clone()),
    ("Reg", 58.0, |r, _| r.plane.reg.clone()),
    ("ICAO", 48.0, |r, _| r.plane.icao.map_or(String::new(), |i| format!("{i:06X}"))),
    ("Position", 116.0, |r, _| r.plane.at.map_or(String::new(), |a| place(a.0, a.1))),
    ("Age", 40.0, |r, now| age(now - r.t)),
    ("Station", 84.0, |r, _| station(r.plane.station)),
    ("Message", 60.0, |r, _| r.plane.what.clone()),
];

fn age(s: f64) -> String {
    let s = s.max(0.0);
    if s < 60.0 { format!("{s:.0} s") } else { format!("{:.0} min", s / 60.0) }
}

fn station(id: u8) -> String {
    STATIONS.iter().find(|s| s.0 == id).map_or_else(|| id.to_string(), |s| s.1.into())
}

/// The best short name of an aircraft.
fn name(r: &Row) -> String {
    let p = &r.plane;
    [&p.flight, &p.reg].into_iter().find(|n| !n.is_empty()).cloned().unwrap_or_else(|| match (p.icao, p.link) {
        (Some(i), _) => format!("{i:06X}"),
        (_, Some(l)) => format!("no. {l}"),
        _ => "-".into(),
    })
}

/// The part of the world on show: the middle and the pixels for a degree.
#[derive(Clone, Copy, PartialEq)]
struct Place {
    lat: f64,
    lon: f64,
    scale: f64,
}

#[derive(Default)]
pub struct Aircraft {
    pub fleet: Fleet,
    /// The user moved the map. Without this it shows all aircraft.
    hand: Option<Place>,
    picked: Option<u32>,
    land: Picture,
    land_at: Option<(Place, [usize; 2])>,
    /// The time of the last HFDL signal. The map and the list are on show.
    seen: Option<f64>,
}

/// The views stay for this time without a new HFDL signal, seconds.
const STAY: f64 = 300.0;

impl Aircraft {
    /// Take the present mode. A different proved mode or a long silence closes the views.
    pub fn mode(&mut self, proved: Option<&str>, now: f64) {
        match proved {
            Some("hfdl") => self.seen = Some(now),
            Some(_) => self.seen = None,
            None => self.seen = self.seen.filter(|t| now - t < STAY),
        }
    }

    pub fn shown(&self) -> bool {
        self.seen.is_some()
    }

    /// The dial moved: the views close until the next HFDL signal. The aircraft stay.
    pub fn moved(&mut self) {
        self.seen = None;
        self.fleet.unlink();
    }

    pub fn list(&mut self, ui: &mut Ui, rect: Rect, now: f64) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0.0, WELL);
        let mut inner = rect.shrink2(vec2(5.0, 2.0));
        inner.min.y += 16.0;
        // The columns that have space. The message comes last.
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
        let rows = &self.fleet.0;
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(&mut u, 14.0, rows.len(), |ui, range| {
            for r in &rows[range] {
                let (line, hit) = ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::click());
                let picked = self.picked == Some(r.id);
                let p = ui.painter_at(line.intersect(ui.clip_rect()));
                if picked || hit.hovered() {
                    p.rect_filled(line, 0.0, if picked { SELECT } else { AXIS });
                }
                for (k, (x, c)) in columns.iter().enumerate() {
                    let mut text = c.2(r, now);
                    if k == 0 && text.is_empty() && r.plane.reg.is_empty() {
                        text = name(r);
                    }
                    let end = columns.get(k + 1).map_or(line.right(), |n| n.0 - 4.0);
                    let cell = Rect::from_min_max(pos2(*x, line.top()), pos2(end, line.bottom()));
                    let colour = if c.0 == "Position" {
                        GOOD
                    } else if k < 2 {
                        TEXT
                    } else {
                        DIM
                    };
                    ui.painter_at(cell.intersect(p.clip_rect())).text(cell.left_center(), Align2::LEFT_CENTER, text, font(10.0), colour);
                }
                if hit.clicked() {
                    self.picked = if picked { None } else { Some(r.id) };
                }
            }
        });
        title(&p, rect, "AIRCRAFT");
        let n = rows.len();
        if n == 0 {
            p.text(rect.center(), Align2::CENTER_CENTER, "No aircraft yet", font(11.0), DIM);
        } else {
            let of = rows.iter().filter(|r| r.plane.at.is_some()).count();
            p.text(rect.right_top() + vec2(-5.0, 2.0), Align2::RIGHT_TOP, format!("{n}, {of} with a position"), font(10.0), DIM);
        }
    }

    /// The station and all positions in the picture.
    fn fit(&self, rect: Rect) -> Place {
        let mut all: Vec<(f64, f64)> = self.fleet.0.iter().filter_map(|r| r.plane.at).collect();
        let used = |id: u8| self.fleet.0.iter().any(|r| r.plane.station == id);
        all.extend(STATIONS.iter().filter(|s| used(s.0)).map(|s| (s.2, s.3)));
        let Some(&(_, first)) = all.first() else { return Place { lat: 0.0, lon: 0.0, scale: f64::from(rect.width()) / 360.0 } };
        // Longitudes round the first one, so that the date line is not a limit.
        let lon = |o: f64| first + (o - first + 540.0).rem_euclid(360.0) - 180.0;
        let ends = |v: &mut dyn Iterator<Item = f64>| v.fold((f64::MAX, f64::MIN), |m, x| (m.0.min(x), m.1.max(x)));
        let (a0, a1) = ends(&mut all.iter().map(|p| p.0));
        let (o0, o1) = ends(&mut all.iter().map(|p| lon(p.1)));
        let scale = (f64::from(rect.width()) * 0.75 / (o1 - o0).max(30.0)).min(f64::from(rect.height()) * 0.75 / (a1 - a0).max(20.0));
        Place { lat: (a0 + a1) / 2.0, lon: ((o0 + o1) / 2.0 + 540.0).rem_euclid(360.0) - 180.0, scale }
    }

    pub fn map(&mut self, ui: &mut Ui, rect: Rect, now: f64) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0.0, WELL);
        let mut v = self.hand.unwrap_or_else(|| self.fit(rect));
        let hit = ui.interact(rect, ui.id().with("map"), Sense::click_and_drag());
        if let Some(q) = hit.hover_pos() {
            let wheel = ui.input(|i| i.smooth_scroll_delta().y);
            if wheel != 0.0 {
                // The place under the mouse stays.
                let d = q - rect.center();
                let new = (v.scale * (f64::from(wheel) / 200.0).exp()).clamp(0.8, 200.0);
                let k = 1.0 / v.scale - 1.0 / new;
                v = Place { lat: v.lat - f64::from(d.y) * k, lon: v.lon + f64::from(d.x) * k, scale: new };
                self.hand = Some(v);
            }
        }
        if hit.dragged() {
            let d = hit.drag_delta();
            v.lat = (v.lat + f64::from(d.y) / v.scale).clamp(-90.0, 90.0);
            v.lon = (v.lon - f64::from(d.x) / v.scale + 540.0).rem_euclid(360.0) - 180.0;
            self.hand = Some(v);
        }
        if hit.double_clicked() {
            self.hand = None;
        }
        let at = |lat: f64, lon: f64| -> Pos2 {
            let o = (lon - v.lon + 540.0).rem_euclid(360.0) - 180.0;
            rect.center() + vec2((o * v.scale) as f32, ((v.lat - lat) * v.scale) as f32)
        };
        // The land stays as a texture until the map moves.
        let (r, size) = snap(ui.ctx(), rect);
        let k = f64::from(ui.ctx().pixels_per_point());
        let shift = (r.center() - rect.center()) / v.scale as f32;
        let place = Place { lat: v.lat - f64::from(shift.y), lon: v.lon + f64::from(shift.x), scale: v.scale * k };
        if self.land_at != Some((place, size)) {
            self.land_at = Some((place, size));
            self.land.set(ui, crate::coast::picture(size, place.lat, place.lon, place.scale));
        }
        self.land.draw(ui, r);
        let step = [1.0, 2.0, 5.0, 10.0, 20.0, 30.0].into_iter().find(|s| s * v.scale > 40.0).unwrap_or(60.0);
        let grid = Stroke::new(1.0, AXIS);
        for k in 0..(360.0 / step) as i32 {
            let x = at(0.0, f64::from(k) * step).x;
            p.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], grid);
        }
        for k in (-90.0 / step) as i32..=(90.0 / step) as i32 {
            let y = at(f64::from(k) * step, v.lon).y;
            p.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], grid);
        }
        let used = |id: u8| self.fleet.0.iter().any(|r| r.plane.station == id);
        for s in STATIONS {
            let c = at(s.2, s.3);
            let colour = if used(s.0) { HEAD } else { DIM };
            p.add(egui::Shape::convex_polygon(vec![c + vec2(0.0, -4.0), c + vec2(-4.0, 3.0), c + vec2(4.0, 3.0)], colour, Stroke::NONE));
            if used(s.0) {
                p.text(c + vec2(6.0, 0.0), Align2::LEFT_CENTER, s.1, font(9.0), colour);
            }
        }
        for r in self.fleet.0.iter().rev() {
            let Some((lat, lon)) = r.plane.at else { continue };
            let (c, n) = (at(lat, lon), name(r));
            let picked = self.picked == Some(r.id);
            for w in r.track.windows(2) {
                p.line_segment([at(w[0].0, w[0].1), at(w[1].0, w[1].1)], Stroke::new(1.0, TRACE));
            }
            if picked && let Some(s) = STATIONS.iter().find(|s| s.0 == r.plane.station) {
                p.line_segment([at(s.2, s.3), c], Stroke::new(1.0, GOOD.gamma_multiply(0.5)));
            }
            let old = now - r.t > 600.0;
            p.circle_filled(c, if picked { 4.0 } else { 3.0 }, if old { DIM } else { GOOD });
            p.text(c + vec2(6.0, 0.0), Align2::LEFT_CENTER, &n, font(9.0), if picked { Color32::WHITE } else { TEXT });
            if hit.clicked() && hit.interact_pointer_pos().is_some_and(|q| q.distance(c) < 8.0) {
                self.picked = Some(r.id);
            }
        }
        title(&p, rect, "MAP");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_views_stay_between_the_bursts() {
        let mut a = Aircraft::default();
        a.mode(None, 0.0);
        assert!(!a.shown());
        a.mode(Some("hfdl"), 10.0);
        a.mode(None, 200.0);
        assert!(a.shown());
        a.mode(None, 311.0);
        assert!(!a.shown());
        a.mode(Some("hfdl"), 320.0);
        a.mode(Some("ft8"), 321.0);
        assert!(!a.shown());
    }
}
