// made by CasualArclamp
//! The pictures: waterfall, symbols and the measurement views. Each picture is drawn
//! 1:1 on the physical pixels of the screen.

use crate::look::{AXIS, DOT, FILL, HEAD, TRACE, WARN, WELL, font};
use eframe::egui::{Align2, Color32, ColorImage, Context, Pos2, Rect, Stroke, TextureHandle, TextureOptions, Ui, pos2, vec2};
use std::collections::VecDeque;

/// A rectangle on whole physical pixels, and its size in pixels.
pub fn snap(ctx: &Context, r: Rect) -> (Rect, [usize; 2]) {
    let k = ctx.pixels_per_point();
    let a = pos2((r.min.x * k).ceil() / k, (r.min.y * k).ceil() / k);
    let w = ((r.max.x - a.x) * k).floor().max(1.0);
    let h = ((r.max.y - a.y) * k).floor().max(1.0);
    (Rect::from_min_size(a, vec2(w / k, h / k)), [w as usize, h as usize])
}

/// A texture that follows its size.
#[derive(Default)]
pub struct Picture(Option<TextureHandle>);

impl Picture {
    pub fn show(&mut self, ui: &Ui, rect: Rect, image: ColorImage) {
        self.set(ui, image);
        self.draw(ui, rect);
    }

    pub fn set(&mut self, ui: &Ui, image: ColorImage) {
        match &mut self.0 {
            Some(t) => t.set(image, TextureOptions::NEAREST),
            None => self.0 = Some(ui.ctx().load_texture("picture", image, TextureOptions::NEAREST)),
        }
    }

    pub fn draw(&self, ui: &Ui, rect: Rect) {
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        if let Some(t) = &self.0 {
            ui.painter().image(t.id(), rect, uv, Color32::WHITE);
        }
    }
}

/// Move the values `bins` places down. The places with no value become 0.
pub fn shift(row: &mut [f32], bins: i64) {
    let n = row.len();
    let k = (bins.unsigned_abs() as usize).min(n);
    if bins >= 0 {
        row.copy_within(k.., 0);
        row[n - k..].fill(0.0);
    } else {
        row.copy_within(..n - k, k);
        row[..k].fill(0.0);
    }
}

/// The waterfall keeps the last rows at full resolution, and one ring texture.
pub struct Waterfall {
    rows: VecDeque<Vec<f32>>,
    texture: Option<TextureHandle>,
    size: [usize; 2],
    span: (f64, f64),
    /// The ring line of the newest row.
    head: usize,
    palette: Vec<Color32>,
    /// dB at the two ends of the colours.
    pub range: (f32, f32),
}

const KEEP: usize = 1400;

impl Waterfall {
    pub fn new() -> Self {
        Self {
            rows: VecDeque::new(),
            texture: None,
            size: [0, 0],
            span: (0.0, 1.0),
            head: 0,
            palette: crate::look::palette(),
            range: (-60.0, 0.0),
        }
    }

    pub fn clear(&mut self) {
        *self = Self::new();
    }

    /// The band of the rows moved up by `bins`: the old rows keep their frequencies.
    pub fn shift(&mut self, bins: i64) {
        self.rows.iter_mut().for_each(|r| shift(r, bins));
        self.texture = None;
    }

    /// The strongest bin under each pixel, or a mix of two bins when a bin is wider than a pixel.
    pub fn columns(row: &[f32], (a, b): (f64, f64), w: usize) -> Vec<f32> {
        let n = row.len() as f64;
        if row.len() < 2 {
            return vec![0.0; w];
        }
        let step = (b - a) * n / w as f64;
        (0..w)
            .map(|i| {
                let f = a * n + i as f64 * step;
                if step >= 1.0 {
                    let (s, e) = (f.max(0.0) as usize, ((f + step).ceil().max(0.0) as usize).min(row.len()));
                    row.get(s..e).map_or(0.0, |v| v.iter().copied().fold(0.0, f32::max))
                } else {
                    if f < 0.0 || f >= n {
                        return 0.0;
                    }
                    let c = (f + step / 2.0 - 0.5).clamp(0.0, n - 1.001);
                    let (k, u) = (c as usize, c.fract() as f32);
                    row[k] * (1.0 - u) + row[k + 1] * u
                }
            })
            .collect()
    }

    /// One line of pixels.
    fn line(&self, row: &[f32], w: usize) -> Vec<Color32> {
        let (lo, hi) = self.range;
        Self::columns(row, self.span, w)
            .into_iter()
            .map(|p| {
                let v = (10.0 * p.max(1e-20).log10() - lo) / (hi - lo).max(1.0);
                self.palette[(v.clamp(0.0, 1.0) * 255.0) as usize]
            })
            .collect()
    }

    fn level(&mut self, row: &[f32]) {
        // The colours follow the noise and the peaks slowly.
        let n = row.len() as f64;
        let (a, b) = ((self.span.0 * n) as usize, ((self.span.1 * n) as usize).min(row.len()));
        let Some(v) = row.get(a..b).filter(|v| v.len() > 8) else { return };
        let mut v = v.to_vec();
        let k = v.len() * 3 / 10;
        let low = *v.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1;
        let top = v.iter().copied().fold(0.0, f32::max);
        let db = |v: f32| 10.0 * v.max(1e-12).log10();
        let (lo, hi) = (db(low).max(db(top) - 80.0) - 4.0, (db(top) + 2.0).max(db(low) + 25.0));
        let g = if self.rows.len() < 10 { 0.5 } else { 0.02 };
        self.range.0 += (lo - self.range.0) * g;
        self.range.1 += (hi - self.range.1) * g;
    }

    /// `span` = the part of the spectrum on show, 0 to 1.
    pub fn show(&mut self, ui: &Ui, rect: Rect, span: (f64, f64), new: Vec<Vec<f32>>) {
        let (rect, size) = snap(ui.ctx(), rect);
        let [w, h] = size;
        let again = self.size != size || self.span != span || self.texture.is_none();
        (self.size, self.span) = (size, span);
        for row in new {
            self.level(&row);
            if !again {
                self.head = (self.head + h - 1) % h;
                let img = ColorImage::new([w, 1], self.line(&row, w));
                self.texture.as_mut().unwrap().set_partial([0, self.head], img, TextureOptions::NEAREST);
            }
            self.rows.push_front(row);
            self.rows.truncate(KEEP.max(h));
        }
        if again {
            let mut px = Vec::with_capacity(w * h);
            for y in 0..h {
                match self.rows.get(y) {
                    Some(r) => px.extend(self.line(r, w)),
                    None => px.extend(std::iter::repeat_n(self.palette[0], w)),
                }
            }
            self.head = 0;
            let img = ColorImage::new([w, h], px);
            match &mut self.texture {
                Some(t) => t.set(img, TextureOptions::NEAREST),
                None => self.texture = Some(ui.ctx().load_texture("waterfall", img, TextureOptions::NEAREST)),
            }
        }
        // Two parts of the ring: the newest line is at the top.
        let id = self.texture.as_ref().unwrap().id();
        let u = self.head as f32 / h as f32;
        let mid = rect.top() + rect.height() * (1.0 - u);
        let p = ui.painter_at(rect);
        p.image(
            id,
            Rect::from_min_max(rect.min, pos2(rect.right(), mid)),
            Rect::from_min_max(pos2(0.0, u), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        if self.head > 0 {
            p.image(
                id,
                Rect::from_min_max(pos2(rect.left(), mid), rect.max),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, u)),
                Color32::WHITE,
            );
        }
    }
}

/// Dots of about 1.2 pixels: a full pixel and a weak edge.
pub struct Dots {
    pub image: ColorImage,
    w: usize,
    h: usize,
    sum: Vec<f32>,
}

impl Dots {
    pub fn new([w, h]: [usize; 2]) -> Self {
        Self { image: ColorImage::filled([w, h], WELL), w, h, sum: vec![0.0; w * h] }
    }
    pub fn dot(&mut self, x: f32, y: f32) {
        self.add(x, y, 1.2);
    }
    /// A thin line. Places with many lines become bright.
    pub fn line(&mut self, (x0, y0): (f32, f32), (x1, y1): (f32, f32)) {
        let n = (x1 - x0).abs().max((y1 - y0).abs()).ceil().max(1.0);
        for k in 0..n as usize {
            let u = k as f32 / n;
            self.add(x0 + (x1 - x0) * u, y0 + (y1 - y0) * u, 0.3);
        }
    }
    fn add(&mut self, x: f32, y: f32, level: f32) {
        let (x0, y0) = ((x - 0.5).floor(), (y - 0.5).floor());
        let (u, v) = (x - 0.5 - x0, y - 0.5 - y0);
        for (dx, dy, a) in [(0, 0, (1.0 - u) * (1.0 - v)), (1, 0, u * (1.0 - v)), (0, 1, (1.0 - u) * v), (1, 1, u * v)] {
            let (px, py) = (x0 as i64 + dx, y0 as i64 + dy);
            if (0..self.w as i64).contains(&px) && (0..self.h as i64).contains(&py) {
                self.sum[py as usize * self.w + px as usize] += a * level;
            }
        }
    }
    pub fn finish(mut self) -> ColorImage {
        let mix = |a: u8, b: u8, t: f32| (f32::from(a) + (f32::from(b) - f32::from(a)) * t) as u8;
        for (p, s) in self.image.pixels.iter_mut().zip(&self.sum) {
            if *s > 0.0 {
                let t = s.min(1.0);
                *p = Color32::from_rgb(mix(p.r(), DOT.r(), t), mix(p.g(), DOT.g(), t), mix(p.b(), DOT.b(), t));
            }
        }
        self.image
    }
    pub fn vline(&mut self, x: usize, c: Color32) {
        (0..self.h).for_each(|y| self.image.pixels[y * self.w + x.min(self.w - 1)] = c);
    }
    pub fn hline(&mut self, y: usize, c: Color32) {
        (0..self.w).for_each(|x| self.image.pixels[y.min(self.h - 1) * self.w + x] = c);
    }
}

/// A vertical mark at an expected value.
pub struct Mark {
    pub at: f64,
    pub label: String,
    pub strong: bool,
}

/// A graph of values against a scale, with the peaks kept, the expected-value marks,
/// and a cursor under the pointer. Returns the value at a click.
pub struct Graph<'a> {
    pub title: &'a str,
    pub values: &'a [f32],
    /// The scale of the first and the last value.
    pub scale: (f64, f64),
    pub top: f32,
    pub unit: &'a str,
    pub marks: Vec<Mark>,
    pub cursor: Option<f64>,
    /// Round to this many digits.
    pub digits: usize,
}

impl Graph<'_> {
    pub fn show(self, ui: &mut Ui, rect: Rect) -> Option<f64> {
        let hit = ui.interact(rect, ui.id().with(self.title), eframe::egui::Sense::click_and_drag());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0.0, WELL);
        let k = ui.ctx().pixels_per_point();
        let head = 17.0;
        let foot = 13.0;
        let plot = Rect::from_min_max(pos2(rect.left(), rect.top() + head), pos2(rect.right(), rect.bottom() - foot));
        let w = (plot.width() * k) as usize;
        let n = self.values.len();
        let (a, b) = self.scale;
        let x_of = |v: f64| plot.left() + ((v - a) / (b - a)) as f32 * plot.width();
        if n > 1 && w > 1 {
            let y = |v: f32| plot.bottom() - (v / self.top).clamp(0.0, 1.0) * plot.height();
            let mut line = Vec::with_capacity(w);
            for i in 0..w {
                let (s, e) = (i * n / w, ((i + 1) * n / w).max(i * n / w + 1).min(n));
                let v = self.values[s..e].iter().copied().fold(0.0, f32::max);
                let x = plot.left() + (i as f32 + 0.5) / k;
                p.line_segment([pos2(x, plot.bottom()), pos2(x, y(v))], Stroke::new(1.0 / k, FILL));
                line.push(pos2(x, y(v)));
            }
            p.line(line, Stroke::new(1.0, TRACE));
        }
        // Four scale labels.
        for i in 0..=4 {
            let v = a + (b - a) * f64::from(i) / 4.0;
            let x = x_of(v);
            p.line_segment([pos2(x, plot.bottom()), pos2(x, plot.bottom() + 3.0)], Stroke::new(1.0, AXIS));
            let al = [Align2::LEFT_BOTTOM, Align2::CENTER_BOTTOM, Align2::CENTER_BOTTOM, Align2::CENTER_BOTTOM, Align2::RIGHT_BOTTOM]
                [i as usize];
            p.text(pos2(x, rect.bottom()), al, format!("{v:.0}"), font(9.0), crate::look::DIM);
        }
        let mut right = 0.0;
        for (i, m) in self.marks.iter().enumerate() {
            if !(a..=b).contains(&m.at) {
                continue;
            }
            let x = (x_of(m.at) * k).round() / k;
            let c = if m.strong { crate::look::GOOD } else { WARN };
            // A dashed line, so that the peak under it stays visible.
            let mut y = plot.top();
            while y < plot.bottom() {
                p.line_segment([pos2(x, y), pos2(x, (y + 4.0).min(plot.bottom()))], Stroke::new(1.0, c));
                y += 7.0;
            }
            if i == 0 {
                let side = if x > plot.center().x { Align2::RIGHT_TOP } else { Align2::LEFT_TOP };
                let dx = if x > plot.center().x { -4.0 } else { 4.0 };
                let g = p.text(pos2(x + dx, plot.top()), side, &m.label, font(10.0), c);
                right = g.right();
            }
        }
        let _ = right;
        if let Some(c) = self.cursor.filter(|c| (a..=b).contains(c)) {
            let x = x_of(c);
            p.line_segment([pos2(x, plot.top()), pos2(x, plot.bottom())], Stroke::new(1.0, Color32::WHITE));
        }
        p.text(rect.left_top() + vec2(5.0, 2.0), Align2::LEFT_TOP, self.title, font(11.0), HEAD);
        let value = |x: f32| a + (b - a) * f64::from((x - plot.left()) / plot.width());
        let show = hit.hover_pos().map(|q| value(q.x)).or(self.cursor);
        if let Some(v) = show {
            p.text(
                rect.right_top() + vec2(-5.0, 2.0),
                Align2::RIGHT_TOP,
                format!("{v:.*} {}", self.digits, self.unit),
                font(11.0),
                Color32::WHITE,
            );
        }
        if hit.secondary_clicked() {
            return Some(f64::NAN);
        }
        hit.interact_pointer_pos().filter(|_| hit.clicked() || hit.dragged()).map(|q| value(q.x).clamp(a, b))
    }
}
