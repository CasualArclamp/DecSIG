// made by CasualArclamp
//! Adaptive equaliser for the single-tone PSK modes: a feed-forward filter with two
//! samples for each symbol and decision feedback, trained by recursive least squares.
//! Also the search for a known symbol sequence.

use decsig_dsp::{C32, C64, Rng, mix, spec};

pub struct Rls {
    span: usize,
    back: usize,
    lambda: f64,
    w: Vec<C64>,
    p: Vec<C64>,
    u: Vec<C64>,
    dither: Vec<C64>,
}

fn wide(v: C32) -> C64 {
    C64::new(v.re.into(), v.im.into())
}

impl Rls {
    /// `span` half symbols to each side, `back` old decisions.
    pub fn new(span: usize, back: usize, lambda: f64) -> Self {
        let n = 2 * span + 1 + back;
        let mut r = Rng::new(9);
        let mut p = vec![C64::new(0.0, 0.0); n * n];
        (0..n).for_each(|i| p[i * n + i] = C64::new(2.0, 0.0));
        Self {
            span,
            back,
            lambda,
            w: vec![C64::new(0.0, 0.0); n],
            p,
            u: vec![C64::new(0.0, 0.0); n],
            dither: (0..1021).map(|_| wide(r.gauss()) * 0.05).collect(),
        }
    }

    /// The equalised symbol at half symbol `at` of `x`. `past(1)` is the last decision.
    pub fn output(&mut self, x: &[C32], at: i64, past: impl Fn(usize) -> C32) -> C32 {
        let n = 2 * self.span + 1;
        for i in 0..n {
            let j = at + i as i64 - self.span as i64;
            // A little noise keeps the matrix sound: a clean signal has empty bands.
            self.u[i] = usize::try_from(j).ok().and_then(|j| x.get(j)).map_or(C64::new(0.0, 0.0), |v| wide(*v))
                + self.dither[j.rem_euclid(1021) as usize];
        }
        for i in 0..self.back {
            self.u[n + i] = wide(past(i + 1));
        }
        let y: C64 = self.w.iter().zip(&self.u).map(|(w, u)| w.conj() * u).sum();
        C32::new(y.re as f32, y.im as f32)
    }

    /// Learn from the last [`Rls::output`], where the right symbol was `want`.
    pub fn learn(&mut self, got: C32, want: C32) {
        let n = self.w.len();
        let mut pu = vec![C64::new(0.0, 0.0); n];
        for (r, v) in self.p.chunks_exact(n).zip(&mut pu) {
            *v = r.iter().zip(&self.u).map(|(p, u)| p * u).sum();
        }
        let den = self.lambda + self.u.iter().zip(&pu).map(|(u, v)| (u.conj() * v).re).sum::<f64>();
        let e = (wide(want) - wide(got)).conj() / den;
        for i in 0..n {
            self.w[i] += pu[i] * e;
        }
        let g = 1.0 / self.lambda;
        for i in 0..n {
            let k = pu[i] / den;
            for j in 0..n {
                self.p[i * n + j] = (self.p[i * n + j] - k * pu[j].conj()) * g;
            }
        }
        // Rounding must not make the matrix lose its symmetry.
        for i in 0..n {
            self.p[i * n + i].im = 0.0;
            for j in 0..i {
                self.p[i * n + j] = self.p[j * n + i].conj();
            }
        }
        // A quiet input lets the matrix grow without a limit.
        if self.p[0].re > 1e4 || !self.p[0].re.is_finite() {
            self.p.fill(C64::new(0.0, 0.0));
            (0..n).for_each(|i| self.p[i * n + i] = C64::new(2.0, 0.0));
        }
    }
}

/// One frequency of a sequence search: |correlation|^2 over the energy under the
/// sequence, for each start in half symbols. 1 = a perfect match.
pub struct Search {
    pub hz: f64,
    pub hit: Vec<f32>,
}

/// Look for `seq` (one value a symbol) in a signal of two samples a symbol.
pub fn search(x: &[C32], seq: &[C32], baud: f64, range: f64, step: f64) -> Vec<Search> {
    let len = 2 * seq.len();
    if x.len() < len + 2 {
        return vec![];
    }
    let n = spec::fast_len(x.len() + len);
    // The energy over the sequence, and over a longer time against short pulses.
    let mut e = vec![0f64; x.len() + 1];
    for (i, v) in x.iter().enumerate() {
        e[i + 1] = e[i] + f64::from(v.norm_sqr());
    }
    let mean = e[x.len()] / x.len() as f64;
    let mut s = vec![C32::ZERO; n];
    seq.iter().enumerate().for_each(|(i, v)| s[2 * i] = *v);
    spec::fft(&mut s);
    let steps = (range / step).round() as i32;
    (-steps..=steps)
        .map(|k| {
            let hz = f64::from(k) * step;
            let mut b = mix(x, -hz, 2.0 * baud);
            b.resize(n, C32::ZERO);
            spec::fft(&mut b);
            b.iter_mut().zip(&s).for_each(|(a, s)| *a *= s.conj());
            spec::ifft(&mut b);
            let hit = (0..x.len() - len)
                .map(|i| {
                    let en = ((e[i + len] - e[i]) / 2.0).max(mean * seq.len() as f64 * 0.02);
                    b[i].norm_sqr() / (en * seq.len() as f64).max(1e-20) as f32
                })
                .collect();
            Search { hz, hit }
        })
        .collect()
}

/// A better frequency from the phase between the repeats of `seq`, `period` half
/// symbols apart. An equaliser follows a tuning error late, so the error must be small.
pub fn refine(x: &[C32], seq: &[C32], baud: f64, start: usize, period: usize, hz: f64) -> f64 {
    let y = mix(x, -hz, 2.0 * baud);
    let c: Vec<C32> = (start..)
        .step_by(period)
        .take_while(|s| s + 2 * seq.len() <= y.len())
        .map(|s| seq.iter().enumerate().map(|(k, v)| y[s + 2 * k] * v.conj()).sum())
        .collect();
    let d: C32 = c.windows(2).map(|w| w[1] * w[0].conj()).sum();
    hz + f64::from(d.arg()) / std::f64::consts::TAU * 2.0 * baud / period as f64
}

/// The nearest point of an M-point PSK set that starts at 0 degrees.
pub fn slice(v: C32, m: usize) -> usize {
    let a = v.arg() / std::f32::consts::TAU * m as f32;
    (a.round() as i32).rem_euclid(m as i32) as usize
}

pub fn psk(i: usize, m: usize) -> C32 {
    decsig_dsp::cis(std::f64::consts::TAU * i as f64 / m as f64)
}

/// Soft bits (positive = 1) of a Gray-coded PSK symbol, most significant bit first.
pub fn soft(v: C32, bits: usize) -> Vec<f32> {
    let m = 1 << bits;
    let d: Vec<(usize, f32)> = (0..m).map(|p| (p ^ p >> 1, (v * psk(p, m).conj()).re)).collect();
    (0..bits)
        .map(|b| {
            let top = |want: usize| d.iter().filter(|v| v.0 >> (bits - 1 - b) & 1 == want).map(|v| v.1).fold(-9.0, f32::max);
            top(1) - top(0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equaliser_opens_a_two_path_channel() {
        let mut r = Rng::new(2);
        let s: Vec<C32> = (0..3000).map(|_| psk(r.below(4), 4)).collect();
        let mut x = vec![C32::ZERO; 6000];
        for (i, v) in s.iter().enumerate() {
            for (d, g) in [(0, C32::new(0.8, 0.0)), (1, C32::new(0.4, 0.2)), (4, C32::new(0.0, 0.6))] {
                if let Some(y) = x.get_mut(2 * i + d) {
                    *y += v * g;
                }
            }
        }
        let mut q = Rls::new(8, 4, 0.995);
        let mut bad = 0;
        for k in 0..s.len() {
            let y = q.output(&x, 2 * k as i64, |i| if k >= i { s[k - i] } else { C32::ZERO });
            if k > 500 {
                bad += usize::from((y - s[k]).norm() > 0.3);
            }
            q.learn(y, s[k]);
        }
        assert_eq!(bad, 0);
    }
}
