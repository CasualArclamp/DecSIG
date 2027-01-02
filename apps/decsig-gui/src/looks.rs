// made by CasualArclamp
//! The last looks at a radar: the echoes and the sweeps of each look, to go back in time.

use decsig_modes::Point;
use decsig_modes::radar::{Echo, Map};
use std::collections::VecDeque;

/// The window keeps this number of looks. Two looks have a second or more between them.
const MOST: usize = 300;
const DOTS: usize = 2000;
/// The range of the colours, dB.
pub const RANGE: f32 = 40.0;
/// The same for the moving echoes, from this level over the noise.
pub const MOVING: (f32, f32) = (3.0, 20.0);

/// A picture with one colour number for each place, the highest Doppler shift first.
pub struct Field {
    pub high: usize,
    /// Hz to each side of zero.
    pub doppler: f64,
    pub level: Vec<u8>,
}

pub struct Look {
    pub time: f64,
    pub wide: usize,
    pub delay: (f64, f64),
    pub shift: f64,
    pub lift: f64,
    pub all: Field,
    pub moving: Option<Field>,
    /// Hz, and no moving echo can show nearer to zero than this.
    pub still: f64,
    pub echoes: Vec<Echo>,
    pub dots: Vec<Point>,
}

#[derive(Default)]
pub struct Looks {
    list: VecDeque<Look>,
    /// The time of the look on show. None = the newest one.
    at: Option<f64>,
}

fn colours(db: &[f32], from: f32, to: f32) -> Vec<u8> {
    db.iter().map(|v| ((v - from) / (to - from) * 255.0).clamp(0.0, 255.0) as u8).collect()
}

impl Looks {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn push(&mut self, time: f64, m: &Map, mut dots: Vec<Point>) {
        let step = dots.len().div_ceil(DOTS).max(1);
        dots = dots.into_iter().step_by(step).collect();
        // A look can have no new sweeps.
        if dots.is_empty()
            && let Some(l) = self.list.back()
        {
            dots.clone_from(&l.dots);
        }
        self.list.push_back(Look {
            time,
            wide: m.wide,
            delay: m.delay,
            shift: m.shift,
            lift: m.lift,
            all: Field { high: m.high, doppler: m.doppler, level: colours(&m.db, -RANGE, 0.0) },
            moving: m.moving.as_ref().map(|v| Field { high: v.high, doppler: v.doppler, level: colours(&v.db, MOVING.0, MOVING.1) }),
            still: m.moving.as_ref().map_or(0.0, |v| v.still),
            echoes: m.echoes.clone(),
            dots,
        });
        if self.list.len() > MOST {
            self.list.pop_front();
        }
    }

    /// The number of the look on show.
    pub fn index(&self) -> usize {
        let last = self.list.len().saturating_sub(1);
        self.at.map_or(last, |t| self.list.iter().position(|l| l.time >= t).unwrap_or(last))
    }

    /// Show this look. The last one follows the radar.
    pub fn show(&mut self, i: usize) {
        self.at = self.list.get(i).filter(|_| i + 1 < self.list.len()).map(|l| l.time);
    }

    pub fn get(&self) -> Option<&Look> {
        self.list.get(self.index())
    }

    /// An old look is on show: the seconds from it to the newest one.
    pub fn back(&self) -> Option<f64> {
        self.at?;
        Some(self.list.back()?.time - self.get()?.time)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_look_stays_on_show() {
        let m = Map { wide: 2, high: 2, db: vec![0.0, -20.0, -40.0, -90.0], ..Default::default() };
        let mut l = Looks::default();
        (0..10).for_each(|k| l.push(f64::from(k), &m, vec![]));
        assert_eq!((l.index(), l.back()), (9, None));
        assert_eq!(l.get().unwrap().all.level, [255, 127, 0, 0]);
        l.show(4);
        (10..20).for_each(|k| l.push(f64::from(k), &m, vec![]));
        assert_eq!((l.index(), l.back()), (4, Some(15.0)));
        l.show(19);
        l.push(20.0, &m, vec![]);
        assert_eq!((l.index(), l.back()), (20, None));
        // The look on show goes away at the end of the list.
        l.show(0);
        (21..400).for_each(|k| l.push(f64::from(k), &m, vec![]));
        assert_eq!((l.len(), l.index()), (MOST, 0));
    }
}
