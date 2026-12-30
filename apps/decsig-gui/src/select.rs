// made by CasualArclamp
//! The box round the signal on the waterfall: its edges, and how the mouse changes them.

use decsig_engine::monitor::Band;
use std::ops::RangeInclusive;

/// The widest channel. Over 10 kHz only the reader for phase-shift signals operates.
const MOST: f64 = 100_000.0;
const LEAST: f64 = 50.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    /// Nothing of the box: a drag makes a new one.
    New,
    Left,
    Right,
    /// The bar at the top moves the box.
    Bar,
}

/// A drag that is not at its end.
#[derive(Clone, Copy, Debug)]
pub struct Drag {
    pub part: Part,
    /// Where the button went down, Hz, and the box at that time.
    from: f64,
    old: Band,
}

/// The part of the box at a point. `near` = Hz for the reach of the mouse, `bar` = the
/// point is as high as the top bar.
pub fn part(b: Option<Band>, hz: f64, near: f64, bar: bool) -> Part {
    let Some(b) = b else { return Part::New };
    let (l, r) = ((hz - b.centre + b.width / 2.0).abs(), (hz - b.centre - b.width / 2.0).abs());
    // In a small box the nearer edge wins.
    if l.min(r) <= near {
        if l < r { Part::Left } else { Part::Right }
    } else if bar && (hz - b.centre).abs() < b.width / 2.0 {
        Part::Bar
    } else {
        Part::New
    }
}

impl Drag {
    pub fn new(part: Part, from: f64, old: Option<Band>) -> Self {
        Self { part, from, old: old.unwrap_or(Band { centre: from, width: 0.0 }) }
    }

    /// The box with the mouse at `to`. The box stays in `room`.
    pub fn to(&self, to: f64, room: &RangeInclusive<f64>) -> Band {
        let to = to.clamp(*room.start(), *room.end());
        let (l, r) = (self.old.centre - self.old.width / 2.0, self.old.centre + self.old.width / 2.0);
        // The edge that does not move, and the one that does.
        let (stay, go) = match self.part {
            Part::New => (self.from, to),
            Part::Left => (r, l + to - self.from),
            Part::Right => (l, r + to - self.from),
            Part::Bar => {
                let half = self.old.width / 2.0;
                let (a, b) = (room.start() + half, room.end() - half);
                let centre = self.old.centre + to - self.from;
                return Band { centre: if a < b { centre.clamp(a, b) } else { self.old.centre }, width: self.old.width };
            }
        };
        let side = if go < stay { -1.0 } else { 1.0 };
        let width = (go - stay).abs().clamp(LEAST, MOST);
        Band { centre: stay + side * width / 2.0, width }
    }
}

/// Follow the measured edges slowly, so that the box does not shake.
pub fn follow(old: Option<Band>, new: Band, dt: f64) -> Band {
    let Some(o) = old else { return new };
    let far = (o.centre - new.centre).abs() > 0.3 * new.width || (o.width / new.width).ln().abs() > 0.4;
    if far {
        return new;
    }
    let k = 1.0 - (-dt / 0.4).exp();
    Band { centre: o.centre + (new.centre - o.centre) * k, width: o.width + (new.width - o.width) * k }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: Band = Band { centre: 1500.0, width: 1000.0 };
    const ROOM: RangeInclusive<f64> = 0.0..=5000.0;

    fn drag(from: f64, to: f64, bar: bool) -> (Part, f64, f64) {
        let p = part(Some(BOX), from, 30.0, bar);
        let b = Drag::new(p, from, Some(BOX)).to(to, &ROOM);
        (p, b.centre - b.width / 2.0, b.centre + b.width / 2.0)
    }

    #[test]
    fn each_part_moves_as_it_must() {
        // The edge keeps its distance from the mouse.
        assert_eq!(drag(1010.0, 710.0, false), (Part::Left, 700.0, 2000.0));
        assert_eq!(drag(1990.0, 2490.0, false), (Part::Right, 1000.0, 2500.0));
        assert_eq!(drag(1500.0, 1700.0, true), (Part::Bar, 1200.0, 2200.0));
        // Inside the box, below the bar, and to the left: a new box.
        assert_eq!(drag(1500.0, 1300.0, false), (Part::New, 1300.0, 1500.0));
        // One edge across the other one, and the limits.
        assert_eq!(drag(1000.0, 2600.0, false), (Part::Left, 2000.0, 2600.0));
        assert_eq!(drag(1500.0, 9000.0, true), (Part::Bar, 4000.0, 5000.0));
        assert_eq!(drag(1500.0, 1501.0, false), (Part::New, 1500.0, 1550.0));
        assert_eq!(drag(1000.0, -900.0, false), (Part::Left, 0.0, 2000.0));
    }
}
