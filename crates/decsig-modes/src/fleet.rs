// made by CasualArclamp
//! What the HFDL messages say of the aircraft, and a table that joins them. The fields follow
//! dumphfdl (GPL-3.0-or-later).

/// The ground stations: number, name, latitude, longitude.
pub const STATIONS: [(u8, &str, f64, f64); 16] = [
    (1, "San Francisco", 38.38, -121.76),
    (2, "Molokai", 21.18, -157.19),
    (3, "Reykjavik", 63.85, -22.46),
    (4, "Riverhead", 40.88, -72.64),
    (5, "Auckland", -37.02, 174.81),
    (6, "Hat Yai", 6.94, 100.39),
    (7, "Shannon", 52.74, -8.93),
    (8, "Johannesburg", -26.13, 28.21),
    (9, "Barrow", 71.26, -156.58),
    (10, "Muan", 35.03, 126.24),
    (11, "Albrook", 9.08, -79.37),
    (13, "Santa Cruz", -17.67, -63.16),
    (14, "Krasnoyarsk", 56.15, 92.58),
    (15, "Al Muharraq", 26.31, 50.47),
    (16, "Agana", 13.49, 144.83),
    (17, "Canarias", 27.96, -15.41),
];

/// One message to or from an aircraft. Empty = the message does not give it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plane {
    /// The ground station.
    pub station: u8,
    /// The number that the ground station gave to the aircraft.
    pub link: Option<u8>,
    /// The ICAO address.
    pub icao: Option<u32>,
    pub reg: String,
    pub flight: String,
    /// Latitude and longitude, degrees.
    pub at: Option<(f64, f64)>,
    pub what: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    /// This number does not change.
    pub id: u32,
    pub plane: Plane,
    /// The time and the count of the messages.
    pub t: f64,
    pub count: usize,
    /// The positions, the newest last.
    pub track: Vec<(f64, f64)>,
}

/// The aircraft, the newest first.
#[derive(Default)]
pub struct Fleet(pub Vec<Row>, u32);

fn same<T: PartialEq>(a: &T, b: &T, none: &T) -> Option<bool> {
    (a != none && b != none).then_some(a == b)
}

impl Fleet {
    /// A new frequency: the numbers of the ground station are different there.
    pub fn unlink(&mut self) {
        self.0.iter_mut().for_each(|r| r.plane.link = None);
    }

    pub fn add(&mut self, t: f64, p: &Plane) {
        // The names that do not change come first. The link number is good only with one station.
        let fits = |r: &Row| {
            let o = &r.plane;
            let names = [same(&o.icao, &p.icao, &None), same(&o.reg, &p.reg, &String::new()), same(&o.flight, &p.flight, &String::new())];
            if names.contains(&Some(false)) {
                return false;
            }
            names.contains(&Some(true)) || o.station == p.station && p.link.is_some() && o.link == p.link
        };
        let row = self.0.iter().position(fits).map(|i| self.0.remove(i));
        let mut row = row.unwrap_or_else(|| {
            self.1 += 1;
            Row { id: self.1, ..Row::default() }
        });
        if p.link.is_some() {
            // The number went to a different aircraft.
            self.0.iter_mut().filter(|r| r.plane.station == p.station && r.plane.link == p.link).for_each(|r| r.plane.link = None);
        }
        let o = &mut row.plane;
        if o.station != p.station {
            o.link = None;
        }
        o.station = p.station;
        o.what.clone_from(&p.what);
        o.link = p.link.or(o.link);
        o.icao = p.icao.or(o.icao);
        o.at = p.at.or(o.at);
        for (a, b) in [(&mut o.reg, &p.reg), (&mut o.flight, &p.flight)] {
            if !b.is_empty() {
                a.clone_from(b);
            }
        }
        if let Some(at) = p.at.filter(|a| row.track.last() != Some(a)) {
            row.track.push(at);
        }
        (row.t, row.count) = (t, row.count + 1);
        self.0.insert(0, row);
        self.0.truncate(500);
    }
}

/// 20 bits with a sign, 180 degrees = all ones.
fn degrees(v: u32) -> f64 {
    f64::from((v << 12) as i32 >> 12) * 180.0 / f64::from(0x7FFFF)
}

fn icao(d: &[u8]) -> u32 {
    d.iter().take(3).fold(0, |v, b| v << 8 | u32::from(b.reverse_bits()))
}

/// Read the fields of a data unit (its check sum is correct and not in `d`).
pub fn read(d: &[u8], down: bool, p: &mut Plane) {
    match (d[0], d.len()) {
        (0x2F | 0x3F | 0x4F | 0x8F | 0xBF, 4..) => p.icao = Some(icao(&d[1..])),
        (0x5F | 0x9F, 5..) => (p.icao, p.link) = (Some(icao(&d[1..])), Some(d[4])),
        // The performance and frequency reports start in the same way.
        (0x0D | 0x1D, 16..) if d[1] == 0xFF && matches!(d[2], 0xD1 | 0xD5) => {
            let d = &d[1..];
            p.flight = d[2..8].iter().map(|b| *b as char).filter(char::is_ascii_alphanumeric).collect();
            let b = |i: usize| u32::from(d[i]);
            let lat = degrees(b(8) | b(9) << 8 | (b(10) & 0xF) << 16);
            let lon = degrees(b(10) >> 4 | b(11) << 4 | b(12) << 12);
            // An aircraft with no position sends zero or a value that is not possible.
            p.at = (lat.abs() <= 90.0 && (lat, lon) != (0.0, 0.0)).then_some((lat, lon));
        }
        (0x0D | 0x1D, 4..) if d[1] == 0xFF && d[2] == 0xFF => {
            let Some(at) = d[3..].iter().position(|b| b & 0x7F == 1) else { return };
            let t: Vec<char> = d[3 + at + 2..].iter().map(|b| (b & 0x7F) as char).collect();
            p.reg = t.iter().take(7).filter(|c| c.is_ascii_graphic() && **c != '.').collect();
            // After the start of the text: the message number and the flight.
            if down && t.get(11) == Some(&'\u{2}') && t.len() >= 22 {
                p.flight = t[16..22].iter().filter(|c| c.is_ascii_alphanumeric()).collect();
            }
        }
        _ => {}
    }
}

/// "ICAO 7C6B2D, flight QF0063, 33.95 S 151.18 E".
pub fn text(p: &Plane) -> String {
    let mut s = vec![];
    if let Some(i) = p.icao {
        s.push(format!("ICAO {i:06X}"));
    }
    if !p.flight.is_empty() {
        s.push(format!("flight {}", p.flight));
    }
    if let Some((lat, lon)) = p.at {
        s.push(place(lat, lon));
    }
    s.join(", ")
}

pub fn place(lat: f64, lon: f64) -> String {
    format!("{:.2} {} {:.2} {}", lat.abs(), if lat < 0.0 { 'S' } else { 'N' }, lon.abs(), if lon < 0.0 { 'W' } else { 'E' })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_report_has_its_fields() {
        let put = |v: f64| (v * f64::from(0x7FFFF) / 180.0).round() as i32 as u32 & 0xF_FFFF;
        let (a, o) = (put(-33.95), put(151.18));
        let mut d = vec![0x0D, 0xFF, 0xD1];
        d.extend(b"QF0063");
        d.extend([a as u8, (a >> 8) as u8, (a >> 16) as u8 | (o << 4) as u8, (o >> 4) as u8, (o >> 12) as u8, 0, 0]);
        let mut p = Plane::default();
        read(&d, true, &mut p);
        assert_eq!(text(&p), "flight QF0063, 33.95 S 151.18 E");
        let mut p = Plane::default();
        read(&[0x9F, 0x7Cu8.reverse_bits(), 0x6Bu8.reverse_bits(), 0x2Du8.reverse_bits(), 45, 0], false, &mut p);
        assert_eq!((text(&p).as_str(), p.link), ("ICAO 7C6B2D", Some(45)));
    }

    #[test]
    fn the_table_joins_the_messages_of_one_aircraft() {
        let mut f = Fleet::default();
        let p = |link, icao, flight: &str| Plane { station: 5, link, icao, flight: flight.into(), ..Default::default() };
        f.add(1.0, &p(Some(45), Some(0x7C6B2D), ""));
        f.add(2.0, &Plane { at: Some((-33.0, 151.0)), ..p(Some(45), None, "QF0063") });
        f.add(3.0, &p(Some(46), None, ""));
        assert_eq!(f.0.len(), 2);
        assert_eq!((f.0[1].plane.icao, f.0[1].plane.flight.as_str(), f.0[1].count), (Some(0x7C6B2D), "QF0063", 2));
        // The number 45 goes to a different aircraft.
        f.add(4.0, &p(Some(45), Some(0xC81D2F), ""));
        f.add(5.0, &p(Some(45), None, "NZ0104"));
        assert_eq!((f.0.len(), f.0[0].plane.icao), (3, Some(0xC81D2F)));
        assert!(f.0.iter().any(|r| r.plane.flight == "QF0063" && r.plane.link.is_none()));
    }
}
