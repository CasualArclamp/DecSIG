// made by CasualArclamp
//! Weather fax: a picture by frequency modulation, 1500 Hz black to 2300 Hz white.

use crate::{Found, Item, Out, View};
use decsig_dsp::{C32, FS, Rng, cis, lowpass, spec};
use std::collections::VecDeque;
use std::f64::consts::TAU;

/// Points in one line of the picture.
pub const WIDTH: usize = 900;

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    // A drawn chart: a frame, slow curves and text marks, 120 lines a minute.
    let n = (secs * FS) as usize;
    let a: Vec<f64> = (0..6).map(|_| r.unit()).collect();
    let mut p = 0f64;
    let x: Vec<C32> = (0..n)
        .map(|i| {
            let t = i as f64 / FS;
            let (line, u) = ((t / 0.5).floor(), (t / 0.5).fract());
            let curve = |k: usize| 0.2 + 0.6 * (a[k] + 0.12 * (line * 0.05 * (1.0 + a[k + 1])).sin()).fract();
            let black = !(0.04..0.96).contains(&u)
                || (0..4).any(|k| (u - curve(k)).abs() < 0.004)
                || (0.1..0.3).contains(&u) && (u * 90.0 + a[4]).fract() < 0.4 && (line * 0.12 + a[5]).fract() < 0.5;
            p = (p + TAU * if black { -400.0 } else { 400.0 } / FS) % TAU;
            cis(p)
        })
        .collect();
    lowpass(&x, 1000.0, 400.0)
}

pub fn test(x: &[C32]) -> Option<Found> {
    if x.len() < (4.0 * FS) as usize {
        return None;
    }
    // Frequency for each sample, as a mean over 3 samples.
    let y = lowpass(x, 900.0, 300.0);
    let d: Vec<f32> =
        (0..y.len()).map(|n| if n < 3 { 0.0 } else { (y[n] * y[n - 3].conj()).arg() / std::f32::consts::TAU * FS as f32 / 3.0 }).collect();
    let mut s: Vec<f32> = d.iter().step_by(7).copied().collect();
    s.sort_by(f32::total_cmp);
    let (mut lo, mut hi) = (s[s.len() / 20], s[s.len() * 19 / 20]);
    // The pulse of the phasing signal fills less than 5 % of a line.
    let (low, high) = (s[s.len() / 50], s[s.len() * 49 / 50]);
    if hi - lo < 0.6 * (high - low) {
        (lo, hi) = (low, high);
    }
    let (mid, span) = ((lo + hi) / 2.0, hi - lo);
    if !(250.0..1100.0).contains(&span) {
        return None;
    }
    let v: Vec<C32> = d.chunks_exact(5).map(|c| C32::new((c.iter().sum::<f32>() / 5.0 - mid).clamp(-500.0, 500.0), 0.0)).collect();
    let rate = FS / 5.0;
    // The mean of one second goes away: a black part before a white part is not a repeat.
    let half = (rate / 2.0) as usize;
    let mut sum = vec![0f64];
    v.iter().for_each(|a| sum.push(sum[sum.len() - 1] + f64::from(a.re)));
    let v: Vec<C32> = (0..v.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(half), (i + half).min(v.len()));
            v[i] - ((sum[b] - sum[a]) / (b - a) as f64) as f32
        })
        .collect();
    let a = spec::acf(&v, (2.2 * rate) as usize);
    let peak = |t: f64| {
        let c = (t * rate).round() as usize;
        (c - 3..=c + 3).map(|i| a.get(i).copied().unwrap_or(0.0)).fold(0.0, f32::max)
    };
    // Each line repeats most of the line before it, for 1, 2 and 3 lines.
    let mut best = (0.02f32, 120.0);
    for lpm in [240.0, 120.0, 90.0, 60.0] {
        let t = 60.0 / lpm;
        let near = peak(t).min(peak(2.0 * t)).min(if 3.0 * t < 2.1 { peak(3.0 * t) } else { 1.0 });
        let off = [0.13, 0.31, 0.43, 0.57, 0.71].iter().map(|u| peak(t * u)).fold(0.0, f32::max);
        let q = near - off * 0.7;
        // A multiple of the true line time also repeats, so the short one wins.
        if q > best.0 * 1.5 {
            best = (q, lpm);
        }
    }
    let (q, lpm) = best;
    // A radar repeats many times in one line. A picture does not.
    let t = 60.0 / lpm * rate;
    let inside = a[(0.12 * t) as usize..(0.88 * t) as usize].iter().copied().fold(0.0, f32::max);
    if inside > 0.9 * peak(60.0 / lpm) {
        return None;
    }
    // A time signal has ticks that repeat too, but it is silent before and after each tick.
    if gap(&y, 60.0 / lpm * FS) < 0.5 {
        return None;
    }
    // A frequency-modulated signal has a constant level. Phase modulation does not.
    let e: Vec<f32> = y.iter().step_by(7).map(|v| v.norm()).collect();
    let mut near: Vec<f32> = e
        .chunks_exact(170)
        .map(|c| {
            let m = c.iter().sum::<f32>() / 170.0;
            (c.iter().map(|v| (v - m).powi(2)).sum::<f32>() / 170.0).sqrt() / m.max(1e-9)
        })
        .collect();
    let ripple = decsig_dsp::median(&mut near);
    if q < if ripple < 0.2 { 0.09 } else { 0.12 } || ripple > 0.28 && q < 0.35 {
        return None;
    }
    let line = 60.0 / lpm * FS;
    let items = (0..(d.len() as f64 / line) as usize)
        .map(|k| {
            let row = (0..WIDTH)
                .map(|i| {
                    let (a, b) = (
                        ((k as f64 + i as f64 / WIDTH as f64) * line) as usize,
                        ((k as f64 + (i + 1) as f64 / WIDTH as f64) * line) as usize,
                    );
                    let m = d[a..b.max(a + 1)].iter().sum::<f32>() / (b - a).max(1) as f32;
                    ((m - mid) / 800.0 * 255.0 + 127.0).clamp(0.0, 255.0) as u8
                })
                .collect();
            Item { t: (k + 1) as f64 * line / FS, out: Out::Row(row) }
        })
        .collect();
    Some(Found {
        map: None,
        mode: "wefax",
        proved: q > 0.25,
        quality: (q * 1.5).min(1.0),
        why: format!("The picture lines repeat at {lpm} lines a minute"),
        offset_hz: f64::from(mid),
        baud: 0.0,
        detail: format!("FM, {span:.0} Hz, {lpm} lines a minute"),
        view: View::Picture,
        points: vec![],
        items,
    })
}

/// Turn a line that ends at the time `end`, so that its points depend only on the clock and not
/// on the start of the window. `line` is the time of one line.
pub fn in_place(row: &mut [u8], end: f64, line: f64) {
    if line > 0.0 && !row.is_empty() {
        let k = (end / line).rem_euclid(1.0) * row.len() as f64;
        let k = k.round() as usize % row.len();
        row.rotate_right(k);
    }
}

/// Lines that a page keeps: two charts.
const KEEP: usize = 3000;
/// Lines of one check for the phasing signal.
const PHASING: usize = 12;
/// Lines that the search for the margin needs. With fewer lines, a white area looks the same.
const ENOUGH: usize = 200;

/// A part of the page with one left edge.
#[derive(Clone)]
struct Part {
    from: usize,
    /// The point of the raw line where the picture starts.
    edge: Option<usize>,
    /// From the phasing signal, so it is exact.
    sure: bool,
}

/// The lines of a picture with their left edge in place.
///
/// The phasing signal before a chart gives the edge. Without it, the edge is the middle of the
/// widest margin: the points that stay white in all lines.
#[derive(Clone, Default)]
pub struct Page {
    rows: VecDeque<Vec<u8>>,
    parts: Vec<Part>,
    /// Lines with a dark point, for each point of the line, in the last part.
    dark: Vec<usize>,
}

impl Page {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Where the left edge of the newest lines comes from.
    pub fn note(&self) -> &'static str {
        match self.parts.last() {
            Some(p) if p.sure => "left edge from the phasing signal",
            Some(p) if p.edge.is_some() => "left edge from the margin",
            _ => "left edge not known yet",
        }
    }

    pub fn push(&mut self, row: Vec<u8>) {
        if row.is_empty() {
            return;
        }
        if self.rows.front().is_some_and(|r| r.len() != row.len()) {
            self.clear();
        }
        if self.parts.is_empty() {
            self.parts.push(Part { from: 0, edge: None, sure: false });
            self.dark = vec![0; row.len()];
        }
        self.dark.iter_mut().zip(&row).for_each(|(n, v)| *n += usize::from(*v < 127));
        self.rows.push_back(row);
        let n = self.rows.len();
        let last = &self.parts[self.parts.len() - 1];
        let (from, old, sure) = (last.from, last.edge, last.sure);
        if let Some(edge) = self.phasing() {
            let start = n - PHASING;
            if sure && start < from + 100 {
                // The same phasing signal goes on.
            } else {
                self.parts.retain(|p| p.from < start);
                self.parts.push(Part { from: start, edge: Some(edge), sure: true });
                self.dark.fill(0);
            }
        } else if !sure
            && (n - from).is_multiple_of(20)
            && n - from >= ENOUGH
            && let Some(edge) = self.margin(n - from)
        {
            // A small change is not worth a jump of the picture.
            let wide = self.dark.len();
            let near = old.is_some_and(|o| {
                let d = (edge + wide - o) % wide;
                d.min(wide - d) < wide / 50
            });
            if !near && let Some(p) = self.parts.last_mut() {
                p.edge = Some(edge);
            }
        }
        if self.rows.len() > KEEP {
            if self.parts.len() == 1
                && let Some(old) = self.rows.front()
            {
                self.dark.iter_mut().zip(old).for_each(|(n, v)| *n = n.saturating_sub(usize::from(*v < 127)));
            }
            self.rows.pop_front();
            self.parts.iter_mut().for_each(|p| p.from = p.from.saturating_sub(1));
            while self.parts.get(1).is_some_and(|p| p.from == 0) {
                self.parts.remove(0);
            }
        }
    }

    /// The edge of a line of the page, and the line.
    fn at(&self, i: usize) -> Option<(usize, &[u8])> {
        let edge = self.parts.iter().rev().find(|p| p.from <= i).and_then(|p| p.edge).unwrap_or(0);
        self.rows.get(i).map(|r| (edge, r.as_slice()))
    }

    /// A line from its left edge.
    pub fn row(&self, i: usize) -> Option<Vec<u8>> {
        self.at(i).map(|(e, r)| r[e..].iter().chain(&r[..e]).copied().collect())
    }

    /// All lines of the page as grey levels, one pixel line for each. The width gives the true
    /// proportions of a chart.
    pub fn full(&self) -> (Vec<u8>, [usize; 2]) {
        let w = (std::f64::consts::PI * 576.0).round() as usize;
        let wide = self.dark.len();
        let mut out = Vec::with_capacity(w * self.len());
        for r in (0..self.len()).filter_map(|i| self.row(i)) {
            out.extend((0..w).map(|x| {
                let c = ((x as f32 + 0.5) * wide as f32 / w as f32 - 0.5).clamp(0.0, wide as f32 - 1.0);
                let (k, u) = (c as usize, c.fract());
                (f32::from(r[k]) * (1.0 - u) + f32::from(r[(k + 1).min(wide - 1)]) * u).round() as u8
            }));
        }
        (out, [w, self.len()])
    }

    /// Lines of the page for each pixel line of a picture `w` pixels wide.
    pub fn step(w: usize) -> f64 {
        std::f64::consts::PI * 576.0 / w.max(1) as f64
    }

    /// The page without its last `back` lines, in `w` x `h` pixels, with the true proportions of a chart (index of
    /// cooperation 576: a line is 1810 times longer than high). Returns the grey levels and the
    /// number of pixel lines in use. The last line is at the bottom of them.
    pub fn image(&self, w: usize, h: usize, back: usize) -> (Vec<u8>, usize) {
        let wide = self.dark.len();
        let lines = self.rows.len().saturating_sub(back);
        if lines == 0 || w == 0 {
            return (vec![], 0);
        }
        let step = Self::step(w);
        let used = ((lines as f64 / step).ceil() as usize).min(h);
        let mut out = vec![0; w * used];
        let mut sum = vec![0f32; wide];
        for y in 0..used {
            let end = lines as f64 - (used - 1 - y) as f64 * step;
            let b = (end.ceil() as usize).clamp(1, lines);
            let a = ((end - step).max(0.0) as usize).min(b - 1);
            sum.fill(0.0);
            for (e, r) in (a..b).filter_map(|i| self.at(i)) {
                sum.iter_mut().zip(r[e..].iter().chain(&r[..e])).for_each(|(s, v)| *s += f32::from(*v));
            }
            let part = 1.0 / (b - a) as f32;
            for (x, v) in out[y * w..][..w].iter_mut().enumerate() {
                let (f, g) = (x as f32 * wide as f32 / w as f32, (x + 1) as f32 * wide as f32 / w as f32);
                *v = if w < wide {
                    let c = &sum[f as usize..(g.ceil() as usize).min(wide)];
                    c.iter().sum::<f32>() * part / c.len() as f32
                } else {
                    let c = ((f + g) / 2.0 - 0.5).clamp(0.0, wide as f32 - 1.0);
                    let (k, u) = (c as usize, c.fract());
                    (sum[k] * (1.0 - u) + sum[(k + 1).min(wide - 1)] * u) * part
                } as u8;
            }
        }
        (out, used)
    }

    /// The phasing signal: each line is black with a short white pulse, or the opposite.
    fn phasing(&self) -> Option<usize> {
        let first = self.rows.len().checked_sub(PHASING)?;
        let wide = self.dark.len();
        let mut white = vec![0usize; wide];
        for r in self.rows.range(first..) {
            white.iter_mut().zip(r).for_each(|(n, v)| *n += usize::from(*v >= 127));
        }
        [false, true].into_iter().find_map(|turn| {
            let count = |n: usize| if turn { PHASING - n } else { n };
            let (long, middle) = longest(wide, |i| count(white[i]) * 10 >= PHASING * 8);
            // The other points must be clean: a chart has lines there.
            let rest: usize = (0..wide).filter(|i| (i + wide - middle + long) % wide > 2 * long).map(|i| count(white[i])).sum();
            ((wide * 3 / 100..=wide * 8 / 100).contains(&long) && rest * 20 < wide * PHASING).then_some(middle)
        })
    }

    /// The middle of the widest white margin in the last `lines` lines.
    fn margin(&self, lines: usize) -> Option<usize> {
        let wide = self.dark.len();
        let (long, middle) = longest(wide, |i| self.dark[i] * 50 < lines);
        // An empty page has no edge.
        (wide / 50..wide * 7 / 10).contains(&long).then_some(middle)
    }
}

/// The lowest level in a line against the usual level, as a mean over all lines.
fn gap(y: &[C32], line: f64) -> f32 {
    const N: usize = 100;
    let mut sum = [(0f32, 0f32); N];
    for (i, v) in y.iter().enumerate() {
        let s = &mut sum[((i as f64 / line).fract() * N as f64) as usize % N];
        *s = (s.0 + v.norm(), s.1 + 1.0);
    }
    let mut level: Vec<f32> = sum.iter().map(|s| s.0 / s.1.max(1.0)).collect();
    let low = level.iter().copied().fold(f32::MAX, f32::min);
    low / decsig_dsp::median(&mut level).max(1e-9)
}

/// The longest run of a rule on a circle: its length and its middle.
fn longest(n: usize, rule: impl Fn(usize) -> bool) -> (usize, usize) {
    let (mut run, mut best) = (0, (0, 0));
    for i in 0..2 * n {
        run = if rule(i % n) { run + 1 } else { 0 };
        if run > best.0 && run <= n {
            best = (run, (i + n - run / 2) % n);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line of a chart that starts at point `at` of the raw line.
    fn chart(r: &mut Rng, at: usize, k: usize) -> Vec<u8> {
        let mut v = vec![230u8; WIDTH];
        for c in 0..9 {
            let x = 40 + c * 92 + (r.unit() * 6.0) as usize + (k * (c + 3) / 9) % 80;
            (x..x + 3).for_each(|x| v[(x.min(WIDTH - 25) + at) % WIDTH] = 20);
        }
        v
    }

    fn far(a: usize, b: usize) -> usize {
        let d = (a + WIDTH - b) % WIDTH;
        d.min(WIDTH - d)
    }

    #[test]
    fn the_phasing_signal_has_the_name() {
        // Black with a white pulse of 4.8 %, and the opposite.
        for side in [1.0, -1.0] {
            let mut r = Rng::new(5);
            let mut p = 0f64;
            let x: Vec<C32> = (0..(8.0 * FS) as usize)
                .map(|i| {
                    let u = (i as f64 / FS / 0.5).fract();
                    p = (p + TAU * side * if u < 0.048 { 400.0 } else { -400.0 } / FS) % TAU;
                    cis(p) + r.gauss() * 0.1
                })
                .collect();
            assert!(test(&x).is_some_and(|f| f.proved && f.detail.contains("120 lines")));
        }
    }

    #[test]
    fn the_margin_gives_the_edge_of_a_late_start() {
        let mut r = Rng::new(3);
        let mut p = Page::default();
        (0..190).for_each(|k| p.push(chart(&mut r, 600, k)));
        assert!(p.parts[0].edge.is_none());
        (190..600).for_each(|k| p.push(chart(&mut r, 600, k)));
        let e = p.parts[0].edge.unwrap();
        assert!(far(e, 600) < 30, "{e}");
        assert!(!p.parts[0].sure);
    }

    #[test]
    fn the_phasing_signal_starts_a_new_part() {
        let mut r = Rng::new(4);
        for turn in [false, true] {
            let mut p = Page::default();
            (0..300).for_each(|k| p.push(chart(&mut r, 600, k)));
            for _ in 0..60 {
                p.push((0..WIDTH).map(|i| if ((100..145).contains(&i)) != turn { 240 } else { 10 }).collect());
            }
            (0..300).for_each(|k| p.push(chart(&mut r, 122, k)));
            assert_eq!(p.parts.len(), 2);
            assert!(p.parts[1].sure && far(p.parts[1].edge.unwrap(), 122) < 4 && p.parts[1].from.abs_diff(300) < 4);
            assert!(far(p.parts[0].edge.unwrap(), 600) < 30);
            // The first part leaves the page when it is full.
            (0..KEEP).for_each(|k| p.push(chart(&mut r, 122, k)));
            assert!(p.len() == KEEP && p.parts.len() == 1 && p.parts[0].sure);
        }
    }

    #[test]
    fn the_view_stays_when_new_lines_come() {
        let mut p = Page::default();
        (0..900).for_each(|k| p.push(vec![(k % 250) as u8; WIDTH]));
        let old = p.image(600, 100, 300);
        (0..40).for_each(|_| p.push(vec![9; WIDTH]));
        assert!(old == p.image(600, 100, 340) && old != p.image(600, 100, 300));
        assert_eq!(old.1, 100);
        assert_eq!(p.image(600, 100, 940).1, 0);
    }

    #[test]
    fn the_image_has_the_proportions_of_a_chart() {
        let mut p = Page::default();
        (0..905).for_each(|k| p.push(vec![if k == 904 { 0 } else { 200 }; WIDTH]));
        let (v, used) = p.image(905, 1000, 0);
        assert!((450..=453).contains(&used), "{used}");
        assert_eq!(v.len(), 905 * used);
        assert!(v[0] == 200 && v[905 * used - 1] < 150);
        assert_eq!(p.image(300, 40, 0).1, 40);
    }
}
