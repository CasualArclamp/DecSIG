// made by CasualArclamp
//! Morse code by on-off keying.

use crate::{Found, Item, Out, Point, View};
use decsig_dsp::{C32, FS, Rng, lowpass, median, mix, spec::psd};

const CODES: &[(&str, char)] = &[
    (".-", 'A'),
    ("-...", 'B'),
    ("-.-.", 'C'),
    ("-..", 'D'),
    (".", 'E'),
    ("..-.", 'F'),
    ("--.", 'G'),
    ("....", 'H'),
    ("..", 'I'),
    (".---", 'J'),
    ("-.-", 'K'),
    (".-..", 'L'),
    ("--", 'M'),
    ("-.", 'N'),
    ("---", 'O'),
    (".--.", 'P'),
    ("--.-", 'Q'),
    (".-.", 'R'),
    ("...", 'S'),
    ("-", 'T'),
    ("..-", 'U'),
    ("...-", 'V'),
    (".--", 'W'),
    ("-..-", 'X'),
    ("-.--", 'Y'),
    ("--..", 'Z'),
    ("-----", '0'),
    (".----", '1'),
    ("..---", '2'),
    ("...--", '3'),
    ("....-", '4'),
    (".....", '5'),
    ("-....", '6'),
    ("--...", '7'),
    ("---..", '8'),
    ("----.", '9'),
    (".-.-.-", '.'),
    ("--..--", ','),
    ("..--..", '?'),
    ("-..-.", '/'),
    ("-...-", '='),
    (".-.-.", '+'),
    ("-....-", '-'),
    ("---...", ':'),
    (".--.-.", '@'),
];

pub fn modulate(text: &str, dot: f64) -> Vec<C32> {
    let mut keys = vec![];
    for c in text.chars() {
        if c == ' ' {
            keys.extend([false; 4]);
        } else if let Some(v) = CODES.iter().find(|v| v.1 == c) {
            for e in v.0.bytes() {
                keys.extend(std::iter::repeat_n(true, if e == b'-' { 3 } else { 1 }));
                keys.push(false);
            }
            keys.extend([false; 2]);
        }
    }
    let n = (keys.len() as f64 * dot * FS) as usize;
    let x: Vec<C32> =
        (0..n).map(|i| if keys[((i as f64 / FS / dot) as usize).min(keys.len() - 1)] { C32::ONE } else { C32::ZERO }).collect();
    lowpass(&x, 60.0, 120.0)
}

pub fn generate(r: &mut Rng, secs: f64) -> Vec<C32> {
    let wpm = 13.0 + r.unit() * 15.0;
    let mut text = String::new();
    while text.len() as f64 * 1.2 / wpm * 10.0 < secs {
        text += ["CQ CQ DE G4ABC G4ABC K ", "UR RST 599 5NN TU ", "VVV VVV DE FAV22 = QTH PARIS "][r.below(3)];
    }
    let mut x = modulate(&text, 1.2 / wpm);
    x.truncate((secs * FS) as usize);
    x
}

const RATE: f64 = 500.0;

pub fn test(x: &[C32]) -> Option<Found> {
    let p = psd(x, 1200);
    let k = (0..p.len()).max_by(|&a, &b| p[a].total_cmp(&p[b]))?;
    let f = (k as f64 - 600.0) * 10.0;
    let step = (FS / RATE) as usize;
    let y = lowpass(&mix(x, -f, FS), 45.0, 60.0);
    let env: Vec<f32> = y.iter().step_by(step).map(|v| v.norm()).collect();
    if env.len() < 1000 {
        return None;
    }
    // On and off levels for each 3 s, so that fading does not stop the slicer.
    let w = (3.0 * RATE) as usize;
    let levels: Vec<(f32, f32)> = (0..env.len())
        .step_by(w / 4)
        .map(|c| {
            let mut s = env[c.saturating_sub(w / 2)..(c + w / 2).min(env.len())].to_vec();
            s.sort_by(f32::total_cmp);
            (s[s.len() / 10], s[s.len() * 9 / 10])
        })
        .collect();
    let top = levels.iter().map(|l| l.1).fold(0.0, f32::max);
    let (mut runs, mut state, mut since) = (Vec::<(bool, usize, usize)>::new(), false, 0);
    let mut contrast = vec![];
    for (i, &v) in env.iter().enumerate() {
        let (lo, hi) = levels[i / (w / 4)];
        contrast.push(hi / lo.max(1e-6));
        let on_off = hi > top * 0.1 && hi > lo * 2.0;
        let t = lo + (hi - lo) * if state { 0.4 } else { 0.55 };
        let on = on_off && v > t;
        if on != state {
            runs.push((state, since, i - since));
            (state, since) = (on, i);
        }
    }
    let inner = runs.get(1..)?;
    let ons: Vec<f32> = inner.iter().filter(|r| r.0).map(|r| r.2 as f32).collect();
    let gaps: Vec<f32> = inner.iter().filter(|r| !r.0).map(|r| r.2 as f32).collect();
    if ons.len() < 12 {
        return None;
    }
    // The dot time that explains the on times (1 or 3 dots) and the gaps (1, 3 or 7).
    let miss = |d: f32, u: f32, set: &[f32]| set.iter().map(|k| (d / u - k).abs() / k.sqrt()).fold(9.0, f32::min).min(1.0);
    let cost = |u: f32| {
        let a: f32 = ons.iter().map(|&d| miss(d, u, &[1.0, 3.0])).sum::<f32>() / ons.len() as f32;
        let b: f32 = gaps.iter().map(|&d| if d > 5.0 * u { 0.0 } else { miss(d, u, &[1.0, 3.0]) }).sum::<f32>() / gaps.len().max(1) as f32;
        (a, b)
    };
    let u = (12..=100).map(|i| i as f32).min_by(|&a, &b| (cost(a).0 + cost(a).1).total_cmp(&(cost(b).0 + cost(b).1)))?;
    let (a, b) = cost(u);
    let long = ons.iter().filter(|&&d| d > 2.0 * u).count();
    let quality = (1.0 - 2.0 * (a + b) / 2.0).max(0.0);
    let (mut items, mut sym, mut good, mut chars) = (vec![], String::new(), 0, 0);
    let close = |sym: &mut String, t: f64, items: &mut Vec<Item>, good: &mut i32, chars: &mut i32| {
        if !sym.is_empty() {
            *chars += 1;
            let c = CODES.iter().find(|v| v.0 == sym).map(|v| v.1);
            *good += i32::from(c.is_some());
            items.push(Item { t, out: Out::Text(c.unwrap_or('_').to_string()) });
            sym.clear();
        }
    };
    for r in inner {
        let t = r.1 as f64 / RATE;
        if r.0 {
            sym.push(if r.2 as f32 > 2.0 * u { '-' } else { '.' });
        } else if r.2 as f32 > 2.0 * u {
            close(&mut sym, t, &mut items, &mut good, &mut chars);
            if r.2 as f32 > 5.0 * u {
                items.push(Item { t: t + 1e-3, out: Out::Text(" ".into()) });
            }
        }
    }
    close(&mut sym, env.len() as f64 / RATE, &mut items, &mut good, &mut chars);
    let share = good as f32 / chars.max(1) as f32;
    // Regular pulses give one letter all the time, for example E or T.
    let same = |t: &str| items.iter().filter(|i| matches!(&i.out, Out::Text(v) if v == t)).count() as i32;
    let varied = CODES.iter().map(|c| same(&c.1.to_string())).max().unwrap_or(0) * 5 < chars * 3;
    let c = median(&mut contrast);
    if quality < 0.45 || share < 0.7 || c < 3.0 || long < 3 || long + 3 > ons.len() || chars < 5 {
        return None;
    }
    Some(Found {
        map: None,
        mode: "cw",
        proved: quality > 0.62 && share > 0.9 && chars >= 8 && varied,
        quality,
        why: format!("{good} of {chars} Morse characters are valid, on times are 1 or 3 dots"),
        offset_hz: f,
        baud: f64::from(RATE as f32 / u),
        detail: format!("{:.0} words a minute", 1.2 * RATE as f32 / u),
        view: View::Envelope,
        points: env.iter().enumerate().map(|(i, v)| Point { t: i as f64 / RATE, v: C32::new(v / top, 0.0) }).collect(),
        items,
    })
}
