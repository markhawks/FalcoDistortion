// SPDX-License-Identifier: AGPL-3.0-or-later
//! Linear building blocks: first-order sections (bilinear transform with
//! prewarping), biquads (RBJ cookbook formulas, transposed direct form II),
//! Linkwitz–Riley crossover, delay line and parameter smoothing.
//! All `process` functions are allocation-free.
use std::f64::consts::PI;

/// Flush values that would become denormals in feedback paths.
#[inline]
pub fn flush(x: f64) -> f64 {
    if x.abs() < 1e-30 { 0.0 } else { x }
}

/// First-order low- or high-pass, bilinear with prewarp.
#[derive(Clone, Debug, Default)]
pub struct OnePole {
    b0: f64,
    b1: f64,
    a1: f64,
    x1: f64,
    y1: f64,
}

impl OnePole {
    pub fn lowpass(fc: f64, rate: f64) -> Self {
        let mut f = Self::default();
        f.set_lowpass(fc, rate);
        f
    }

    pub fn highpass(fc: f64, rate: f64) -> Self {
        let mut f = Self::default();
        f.set_highpass(fc, rate);
        f
    }

    fn k(fc: f64, rate: f64) -> f64 {
        (PI * fc.min(rate * 0.49) / rate).tan()
    }

    pub fn set_lowpass(&mut self, fc: f64, rate: f64) {
        let k = Self::k(fc, rate);
        let n = 1.0 / (1.0 + k);
        self.b0 = k * n;
        self.b1 = k * n;
        self.a1 = (k - 1.0) * n;
    }

    pub fn set_highpass(&mut self, fc: f64, rate: f64) {
        let k = Self::k(fc, rate);
        let n = 1.0 / (1.0 + k);
        self.b0 = n;
        self.b1 = -n;
        self.a1 = (k - 1.0) * n;
    }

    #[inline]
    pub fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.b1 * self.x1 - self.a1 * self.y1;
        self.x1 = x;
        self.y1 = flush(y);
        y
    }

    pub fn reset(&mut self) {
        self.x1 = 0.0;
        self.y1 = 0.0;
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BiquadKind {
    LowPass,
    HighPass,
    Peak,
    LowShelf,
    HighShelf,
}

/// Biquad, transposed direct form II, f64 state.
#[derive(Clone, Debug)]
pub struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Default for Biquad {
    fn default() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: 0.0,
            z2: 0.0,
        }
    }
}

impl Biquad {
    pub fn new(kind: BiquadKind, fc: f64, q: f64, gain_db: f64, rate: f64) -> Self {
        let mut b = Self::default();
        b.set(kind, fc, q, gain_db, rate);
        b
    }

    /// RBJ "Audio EQ Cookbook" coefficients. For shelves `q` is the shelf
    /// slope S (1 = steepest without overshoot).
    pub fn set(&mut self, kind: BiquadKind, fc: f64, q: f64, gain_db: f64, rate: f64) {
        let fc = fc.clamp(1.0, rate * 0.45);
        let w0 = 2.0 * PI * fc / rate;
        let (sn, cs) = w0.sin_cos();
        let a = 10f64.powf(gain_db / 40.0);
        let (b0, b1, b2, a0, a1, a2);
        match kind {
            BiquadKind::LowPass | BiquadKind::HighPass => {
                let alpha = sn / (2.0 * q);
                let lp = kind == BiquadKind::LowPass;
                b1 = if lp { 1.0 - cs } else { -(1.0 + cs) };
                b0 = if lp {
                    (1.0 - cs) / 2.0
                } else {
                    (1.0 + cs) / 2.0
                };
                b2 = b0;
                a0 = 1.0 + alpha;
                a1 = -2.0 * cs;
                a2 = 1.0 - alpha;
            }
            BiquadKind::Peak => {
                let alpha = sn / (2.0 * q);
                b0 = 1.0 + alpha * a;
                b1 = -2.0 * cs;
                b2 = 1.0 - alpha * a;
                a0 = 1.0 + alpha / a;
                a1 = -2.0 * cs;
                a2 = 1.0 - alpha / a;
            }
            BiquadKind::LowShelf | BiquadKind::HighShelf => {
                let s = q;
                let alpha = sn / 2.0 * ((a + 1.0 / a) * (1.0 / s - 1.0) + 2.0).sqrt();
                let t = 2.0 * a.sqrt() * alpha;
                if kind == BiquadKind::LowShelf {
                    b0 = a * ((a + 1.0) - (a - 1.0) * cs + t);
                    b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cs);
                    b2 = a * ((a + 1.0) - (a - 1.0) * cs - t);
                    a0 = (a + 1.0) + (a - 1.0) * cs + t;
                    a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cs);
                    a2 = (a + 1.0) + (a - 1.0) * cs - t;
                } else {
                    b0 = a * ((a + 1.0) + (a - 1.0) * cs + t);
                    b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cs);
                    b2 = a * ((a + 1.0) + (a - 1.0) * cs - t);
                    a0 = (a + 1.0) - (a - 1.0) * cs + t;
                    a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cs);
                    a2 = (a + 1.0) - (a - 1.0) * cs - t;
                }
            }
        }
        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = a1 / a0;
        self.a2 = a2 / a0;
    }

    #[inline]
    pub fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = flush(self.b1 * x - self.a1 * y + self.z2);
        self.z2 = flush(self.b2 * x - self.a2 * y);
        y
    }

    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    /// Magnitude response at `f` (for tests and the GUI).
    pub fn magnitude(&self, f: f64, rate: f64) -> f64 {
        let w = 2.0 * PI * f / rate;
        let (c1, s1) = (w.cos(), -w.sin());
        let (c2, s2) = ((2.0 * w).cos(), -(2.0 * w).sin());
        let nr = self.b0 + self.b1 * c1 + self.b2 * c2;
        let ni = self.b1 * s1 + self.b2 * s2;
        let dr = 1.0 + self.a1 * c1 + self.a2 * c2;
        let di = self.a1 * s1 + self.a2 * s2;
        ((nr * nr + ni * ni) / (dr * dr + di * di)).sqrt()
    }
}

/// 4th-order Linkwitz–Riley split: two cascaded Butterworth sections per
/// side. Low + high = allpass (flat magnitude).
#[derive(Clone, Debug, Default)]
pub struct Lr4 {
    lp: [Biquad; 2],
    hp: [Biquad; 2],
}

impl Lr4 {
    pub fn set(&mut self, fc: f64, rate: f64) {
        let q = std::f64::consts::FRAC_1_SQRT_2;
        for b in &mut self.lp {
            b.set(BiquadKind::LowPass, fc, q, 0.0, rate);
        }
        for b in &mut self.hp {
            b.set(BiquadKind::HighPass, fc, q, 0.0, rate);
        }
    }

    /// Returns (low, high).
    #[inline]
    pub fn split(&mut self, x: f64) -> (f64, f64) {
        let l = self.lp[0].process(x);
        let l = self.lp[1].process(l);
        (l, self.high(x))
    }

    #[inline]
    pub fn high(&mut self, x: f64) -> f64 {
        let h = self.hp[0].process(x);
        self.hp[1].process(h)
    }

    pub fn reset(&mut self) {
        self.lp
            .iter_mut()
            .chain(&mut self.hp)
            .for_each(Biquad::reset);
    }
}

/// Integer delay line (allocates in `new` only).
#[derive(Clone, Debug, Default)]
pub struct Delay {
    buf: Vec<f32>,
    pos: usize,
    len: usize,
}

impl Delay {
    pub fn new(capacity: usize) -> Self {
        Self {
            buf: vec![0.0; capacity.max(1)],
            pos: 0,
            len: 0,
        }
    }

    /// Set the delay in samples (≤ capacity − 1). Clears the content.
    pub fn set_len(&mut self, len: usize) {
        self.len = len.min(self.buf.len() - 1);
        self.reset();
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        if self.len == 0 {
            return x;
        }
        let n = self.buf.len();
        self.buf[self.pos] = x;
        let r = (self.pos + n - self.len) % n;
        self.pos = (self.pos + 1) % n;
        self.buf[r]
    }

    pub fn reset(&mut self) {
        self.buf.fill(0.0);
        self.pos = 0;
    }
}

/// One-pole parameter smoother (per sample).
#[derive(Clone, Debug)]
pub struct Smoothed {
    value: f32,
    target: f32,
    coeff: f32,
}

impl Smoothed {
    pub fn new(v: f32) -> Self {
        Self {
            value: v,
            target: v,
            coeff: 0.0,
        }
    }

    /// Time constant in seconds at `rate`.
    pub fn set_time(&mut self, seconds: f32, rate: f32) {
        self.coeff = (-1.0 / (seconds * rate)).exp();
    }

    pub fn set_target(&mut self, t: f32) {
        self.target = t;
    }

    pub fn jump(&mut self, v: f32) {
        self.value = v;
        self.target = v;
    }

    pub fn value(&self) -> f32 {
        self.value
    }

    #[inline]
    pub fn step(&mut self) -> f32 {
        self.value = self.target + (self.value - self.target) * self.coeff;
        if (self.value - self.target).abs() < 1e-7 {
            self.value = self.target;
        }
        self.value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const R: f64 = 48_000.0;

    #[test]
    fn rbj_peak_and_shelves_hit_their_gain() {
        let p = Biquad::new(BiquadKind::Peak, 700.0, 0.8, 9.0, R);
        assert!((20.0 * p.magnitude(700.0, R).log10() - 9.0).abs() < 0.05);
        assert!((20.0 * p.magnitude(40.0, R).log10()).abs() < 0.5);
        let ls = Biquad::new(BiquadKind::LowShelf, 100.0, 0.7, -6.0, R);
        assert!((20.0 * ls.magnitude(15.0, R).log10() + 6.0).abs() < 0.3);
        assert!((20.0 * ls.magnitude(5000.0, R).log10()).abs() < 0.1);
        let hs = Biquad::new(BiquadKind::HighShelf, 2500.0, 0.7, 12.0, R);
        assert!((20.0 * hs.magnitude(18000.0, R).log10() - 12.0).abs() < 0.6);
    }

    #[test]
    fn linkwitz_riley_sums_flat() {
        let mut x = Lr4::default();
        x.set(150.0, R);
        for f in [40.0, 150.0, 400.0, 3000.0] {
            let n = 48_000;
            let mut e_in = 0.0;
            let mut e_out = 0.0;
            for i in 0..n {
                let s = (2.0 * PI * f * i as f64 / R).sin();
                let (l, h) = x.split(s);
                if i > n / 2 {
                    e_in += s * s;
                    e_out += (l + h) * (l + h);
                }
            }
            assert!((e_out / e_in - 1.0).abs() < 0.01, "{f} Hz");
        }
    }

    #[test]
    fn delay_and_smoother() {
        let mut d = Delay::new(16);
        d.set_len(3);
        let out: Vec<f32> = (1..=6).map(|i| d.process(i as f32)).collect();
        assert_eq!(out, [0.0, 0.0, 0.0, 1.0, 2.0, 3.0]);
        let mut s = Smoothed::new(0.0);
        s.set_time(0.01, 48_000.0);
        s.set_target(1.0);
        for _ in 0..4800 {
            s.step();
        }
        assert!(s.value() > 0.99);
    }
}
