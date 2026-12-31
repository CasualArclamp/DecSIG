// made by CasualArclamp
//! The land of the map. The coastline is Natural Earth, 1:50 000 000 (public domain).

use crate::look::WELL;
use eframe::egui::{Color32, ColorImage};
use std::sync::OnceLock;

const LAND: Color32 = Color32::from_rgb(38, 46, 52);
const COAST: Color32 = Color32::from_rgb(92, 106, 116);

/// Lines of (latitude, longitude). The file has a count, then the points in 0.01 degree.
fn lines() -> &'static [Vec<(f64, f64)>] {
    static LINES: OnceLock<Vec<Vec<(f64, f64)>>> = OnceLock::new();
    LINES.get_or_init(|| {
        let mut words = include_bytes!("coast.bin").chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]));
        let mut all = vec![];
        while let Some(n) = words.next() {
            let mut next = || f64::from(words.next().unwrap_or(0)) / 100.0;
            all.push((0..n as u16).map(|_| (next(), next())).collect());
        }
        all
    })
}

/// A picture of the land: the middle of the picture and the pixels for a degree.
pub fn picture([w, h]: [usize; 2], lat: f64, lon: f64, scale: f64) -> ColorImage {
    let mut img = ColorImage::filled([w, h], WELL);
    let x_of = |o: f64| (o - lon) * scale + w as f64 / 2.0;
    let y_of = |a: f64| (lat - a) * scale + h as f64 / 2.0;
    // Each column starts in the sea at the north pole. Each coast changes sea and land.
    let mut cuts: Vec<Vec<f32>> = vec![vec![]; w];
    for l in lines() {
        for p in l.windows(2) {
            let (a, b) = if p[0].1 <= p[1].1 { (p[0], p[1]) } else { (p[1], p[0]) };
            for turn in [-360.0, 0.0, 360.0] {
                let (x0, x1) = (x_of(a.1 + turn), x_of(b.1 + turn));
                if x1 < 0.0 || x0 > w as f64 {
                    continue;
                }
                let (y0, y1) = (y_of(a.0), y_of(b.0));
                let first = (x0 - 0.5).ceil().max(0.0) as usize;
                let end = ((x1 - 0.5).ceil().max(0.0) as usize).min(w);
                for (x, cut) in cuts.iter_mut().enumerate().take(end).skip(first) {
                    let f = (x as f64 + 0.5 - x0) / (x1 - x0);
                    cut.push((y0 + (y1 - y0) * f) as f32);
                }
                // An island can be smaller than one pixel.
                if x0 >= 0.0 && y0 >= 0.0 && (x0 as usize) < w && (y0 as usize) < h {
                    img.pixels[y0 as usize * w + x0 as usize] = COAST;
                }
            }
        }
    }
    let mut land = vec![false; w * h];
    for (x, cut) in cuts.iter_mut().enumerate() {
        cut.sort_unstable_by(f32::total_cmp);
        // Without a second cut the land goes to the south pole.
        for c in cut.chunks(2) {
            let y = |v: f32| ((v - 0.5).ceil().max(0.0) as usize).min(h);
            let south = y_of(-90.0) as f32;
            for y in y(c[0])..y(c.get(1).copied().unwrap_or(south)) {
                land[y * w + x] = true;
            }
        }
    }
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if land[i] {
                let edge = x > 0 && !land[i - 1] || x + 1 < w && !land[i + 1] || y > 0 && !land[i - w] || y + 1 < h && !land[i + w];
                img.pixels[i] = if edge { COAST } else { LAND };
            }
        }
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_land_is_in_the_correct_place() {
        // The colour of a place in a picture that has this place in its middle.
        let at = |lat: f64, lon: f64| picture([9, 9], lat, lon, 8.0).pixels[4 * 9 + 4];
        for (lat, lon) in [
            (-25.0, 134.0),
            (-37.9, 175.6),
            (55.0, 40.0),
            (67.0, 179.0),
            (67.0, -179.0),
            (-85.0, 10.0),
            (-88.0, 180.0),
            (10.0, 20.0),
            (45.0, -100.0),
            (70.0, -112.0),
        ] {
            assert_eq!(at(lat, lon), LAND, "{lat} {lon}");
        }
        for (lat, lon) in [(-35.0, 160.0), (0.0, 180.0), (0.0, -30.0), (88.0, 0.0), (-20.0, 80.0), (38.0, 123.0)] {
            assert_eq!(at(lat, lon), WELL, "{lat} {lon}");
        }
    }
}
