// SPDX-License-Identifier: AGPL-3.0-or-later
//! The user-drawn transfer curve of the SHAPER stage.
//!
//! The shaper sits inside the oversampled section, between the input
//! booster (Q1) and the first diode clipping stage: it bends the waveform
//! *before* the diodes square it, so it changes where and how the fuzz
//! switches (duty cycle, dead zone, asymmetry, folding) at every gain. The
//! straight line (identity) leaves the circuit untouched.
//!
//! Domain and range are −1..1, where ±1 is the booster's rail (≈ 4.5 V).
//! Control points are interpolated with a monotonicity-preserving cubic
//! (Fritsch–Carlson): no overshoot between points, folds are allowed.
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub const MAX_POINTS: usize = 16;
pub const LUT_SIZE: usize = 1025;

#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    /// Sorted by x, strictly increasing; first x = −1, last x = 1.
    points: Vec<(f32, f32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Identity,
    Soft,
    DeadZone,
    Asymmetric,
    Fold,
}

impl Curve {
    pub fn identity() -> Self {
        Self {
            points: vec![(-1.0, -1.0), (0.0, 0.0), (1.0, 1.0)],
        }
    }

    pub fn shape(s: Shape) -> Self {
        let pts: Vec<(f32, f32)> = match s {
            Shape::Identity => return Self::identity(),
            Shape::Soft => vec![
                (-1.0, -0.8),
                (-0.5, -0.58),
                (-0.2, -0.3),
                (0.0, 0.0),
                (0.2, 0.3),
                (0.5, 0.58),
                (1.0, 0.8),
            ],
            // Starved / gated fuzz: nothing passes near zero.
            Shape::DeadZone => vec![
                (-1.0, -1.0),
                (-0.3, -0.12),
                (-0.12, 0.0),
                (0.12, 0.0),
                (0.3, 0.12),
                (1.0, 1.0),
            ],
            // Negative half squashed: strong even harmonics, shifted duty cycle.
            Shape::Asymmetric => vec![
                (-1.0, -0.25),
                (-0.4, -0.15),
                (0.0, 0.0),
                (0.4, 0.45),
                (1.0, 1.0),
            ],
            // Wave folding: the curve crosses zero again at ±0.5, so loud
            // peaks add zero crossings that survive the diodes (octave-up
            // sputter on the attack). A fold that does not cross zero is
            // squared away by the clipping stages.
            Shape::Fold => vec![
                (-1.0, 0.45),
                (-0.5, 0.0),
                (-0.22, -0.6),
                (0.0, 0.0),
                (0.22, 0.6),
                (0.5, 0.0),
                (1.0, -0.45),
            ],
        };
        Self::from_points(&pts).expect("valid built-in shape")
    }

    /// Validates and normalises: sorted, endpoints at ±1, y clamped.
    pub fn from_points(pts: &[(f32, f32)]) -> Option<Self> {
        if pts.len() < 2 || pts.len() > MAX_POINTS {
            return None;
        }
        let mut p: Vec<(f32, f32)> = pts
            .iter()
            .map(|&(x, y)| (x, y))
            .filter(|(x, y)| x.is_finite() && y.is_finite())
            .collect();
        if p.len() != pts.len() {
            return None;
        }
        p.sort_by(|a, b| a.0.total_cmp(&b.0));
        if p.windows(2).any(|w| w[1].0 - w[0].0 < 1e-3) {
            return None;
        }
        if (p[0].0 + 1.0).abs() > 1e-3 || (p[p.len() - 1].0 - 1.0).abs() > 1e-3 {
            return None;
        }
        let n = p.len();
        p[0].0 = -1.0;
        p[n - 1].0 = 1.0;
        for q in &mut p {
            q.1 = q.1.clamp(-1.0, 1.0);
        }
        Some(Self { points: p })
    }

    pub fn points(&self) -> &[(f32, f32)] {
        &self.points
    }

    pub fn is_identity(&self) -> bool {
        self.points.iter().all(|&(x, y)| (x - y).abs() < 1e-6)
    }

    /// Move point `i` (endpoints keep their x). Returns the new index.
    pub fn move_point(&mut self, i: usize, x: f32, y: f32) -> usize {
        let n = self.points.len();
        if i >= n {
            return i;
        }
        let y = y.clamp(-1.0, 1.0);
        if i == 0 || i == n - 1 {
            self.points[i].1 = y;
            return i;
        }
        let lo = self.points[i - 1].0 + 0.02;
        let hi = self.points[i + 1].0 - 0.02;
        self.points[i] = (x.clamp(lo, hi.max(lo)), y);
        i
    }

    /// Insert a point; returns its index, or `None` if full or too close.
    pub fn insert(&mut self, x: f32, y: f32) -> Option<usize> {
        if self.points.len() >= MAX_POINTS || !(-0.98..=0.98).contains(&x) {
            return None;
        }
        let at = self.points.iter().position(|p| p.0 > x)?;
        if (self.points[at].0 - x).abs() < 0.03 || (x - self.points[at - 1].0).abs() < 0.03 {
            return None;
        }
        self.points.insert(at, (x, y.clamp(-1.0, 1.0)));
        Some(at)
    }

    /// Remove an inner point (endpoints stay).
    pub fn remove(&mut self, i: usize) -> bool {
        if i == 0 || i + 1 >= self.points.len() {
            return false;
        }
        self.points.remove(i);
        true
    }

    /// Mirror the half x ≥ 0 onto x < 0 (odd symmetry: y(−x) = −y(x)).
    pub fn symmetrize(&mut self) {
        let mut pos: Vec<(f32, f32)> = self.points.iter().copied().filter(|p| p.0 > 1e-4).collect();
        if pos.len() + pos.len() + 1 > MAX_POINTS {
            pos.truncate((MAX_POINTS - 1) / 2);
            if let Some(l) = pos.last_mut() {
                l.0 = 1.0;
            }
        }
        let mut v: Vec<(f32, f32)> = pos.iter().rev().map(|&(x, y)| (-x, -y)).collect();
        v.push((0.0, 0.0));
        v.extend(pos);
        if let Some(c) = Curve::from_points(&v) {
            *self = c;
        }
    }

    /// Fritsch–Carlson tangents.
    fn tangents(&self) -> Vec<f32> {
        let p = &self.points;
        let n = p.len();
        let d: Vec<f32> = p
            .windows(2)
            .map(|w| (w[1].1 - w[0].1) / (w[1].0 - w[0].0))
            .collect();
        let mut m = vec![0.0; n];
        m[0] = d[0];
        m[n - 1] = d[n - 2];
        for i in 1..n - 1 {
            if d[i - 1] * d[i] <= 0.0 {
                m[i] = 0.0;
            } else {
                // Weighted harmonic mean (Fritsch–Butland), never overshoots.
                let (h0, h1) = (p[i].0 - p[i - 1].0, p[i + 1].0 - p[i].0);
                let (w1, w2) = (2.0 * h1 + h0, h1 + 2.0 * h0);
                m[i] = (w1 + w2) / (w1 / d[i - 1] + w2 / d[i]);
            }
        }
        m
    }

    /// Evaluate at `x` (clamped to −1..1).
    pub fn eval(&self, x: f32) -> f32 {
        let m = self.tangents();
        self.eval_with(&m, x)
    }

    fn eval_with(&self, m: &[f32], x: f32) -> f32 {
        let p = &self.points;
        let x = x.clamp(-1.0, 1.0);
        let i = p
            .windows(2)
            .position(|w| x <= w[1].0)
            .unwrap_or(p.len() - 2);
        let (x0, y0) = p[i];
        let (x1, y1) = p[i + 1];
        let h = x1 - x0;
        let t = (x - x0) / h;
        let (t2, t3) = (t * t, t * t * t);
        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        let h11 = t3 - t2;
        (h00 * y0 + h10 * h * m[i] + h01 * y1 + h11 * h * m[i + 1]).clamp(-1.0, 1.0)
    }

    /// Sampled table, `LUT_SIZE` points over −1..1.
    pub fn table(&self) -> [f32; LUT_SIZE] {
        let m = self.tangents();
        std::array::from_fn(|i| {
            let x = -1.0 + 2.0 * i as f32 / (LUT_SIZE - 1) as f32;
            self.eval_with(&m, x)
        })
    }

    /// `x:y x:y …` with 4 decimals.
    pub fn to_text(&self) -> String {
        self.points
            .iter()
            .map(|(x, y)| format!("{x:.4}:{y:.4}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn from_text(s: &str) -> Option<Self> {
        let pts: Option<Vec<(f32, f32)>> = s
            .split_whitespace()
            .map(|t| {
                let (x, y) = t.split_once(':')?;
                Some((x.parse().ok()?, y.parse().ok()?))
            })
            .collect();
        Self::from_points(&pts?)
    }
}

/// The curve as published to the audio thread: a table of atomics and a
/// version counter. One writer (GUI), one reader (audio).
pub struct CurveTable {
    version: AtomicU32,
    identity: AtomicBool,
    data: [AtomicU32; LUT_SIZE],
}

impl Default for CurveTable {
    fn default() -> Self {
        let t = Self {
            version: AtomicU32::new(0),
            identity: AtomicBool::new(true),
            data: std::array::from_fn(|_| AtomicU32::new(0)),
        };
        t.publish(&Curve::identity());
        t
    }
}

impl CurveTable {
    pub fn publish(&self, c: &Curve) {
        for (a, v) in self.data.iter().zip(c.table()) {
            a.store(v.to_bits(), Ordering::Relaxed);
        }
        self.identity.store(c.is_identity(), Ordering::Relaxed);
        self.version.fetch_add(1, Ordering::Release);
    }

    pub fn version(&self) -> u32 {
        self.version.load(Ordering::Acquire)
    }
}

/// The audio thread's own copy of the table.
pub struct CurveLut {
    version: u32,
    identity: bool,
    data: [f32; LUT_SIZE],
}

impl Default for CurveLut {
    fn default() -> Self {
        let c = Curve::identity();
        Self {
            version: u32::MAX,
            identity: true,
            data: c.table(),
        }
    }
}

impl CurveLut {
    /// Copy the table if it changed. Real-time safe. A copy torn by a
    /// concurrent publish is redone on the next block (version re-check).
    pub fn refresh(&mut self, t: &CurveTable) {
        let v = t.version();
        if v == self.version {
            return;
        }
        for (d, a) in self.data.iter_mut().zip(&t.data) {
            *d = f32::from_bits(a.load(Ordering::Relaxed));
        }
        self.identity = t.identity.load(Ordering::Relaxed);
        if t.version() == v {
            self.version = v;
        }
    }

    pub fn is_identity(&self) -> bool {
        self.identity
    }

    #[inline]
    pub fn eval(&self, x: f32) -> f32 {
        let pos = (x.clamp(-1.0, 1.0) + 1.0) * 0.5 * (LUT_SIZE - 1) as f32;
        let i = (pos as usize).min(LUT_SIZE - 2);
        let f = pos - i as f32;
        self.data[i] + (self.data[i + 1] - self.data[i]) * f
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_is_exact_enough() {
        let c = Curve::identity();
        assert!(c.is_identity());
        for i in 0..=40 {
            let x = -1.0 + i as f32 * 0.05;
            assert!((c.eval(x) - x).abs() < 1e-6);
        }
        let t = CurveTable::default();
        let mut l = CurveLut::default();
        l.refresh(&t);
        assert!(l.is_identity());
        assert!((l.eval(0.3333) - 0.3333).abs() < 1e-5);
    }

    #[test]
    fn no_overshoot_and_folds_allowed() {
        let c = Curve::shape(Shape::DeadZone);
        for i in 0..=200 {
            let x = -1.0 + i as f32 * 0.01;
            let y = c.eval(x);
            if x.abs() <= 0.12 {
                assert!(y.abs() < 1e-6, "dead zone at {x}: {y}");
            }
        }
        let f = Curve::shape(Shape::Fold);
        assert!(f.eval(0.7) < 0.0 && f.eval(0.3) > 0.4);
    }

    #[test]
    fn edit_and_text_round_trip() {
        let mut c = Curve::identity();
        let i = c.insert(0.5, 0.8).unwrap();
        assert_eq!(c.points().len(), 4);
        c.move_point(i, 0.4, 0.9);
        assert!(c.insert(0.41, 0.0).is_none(), "too close");
        let back = Curve::from_text(&c.to_text()).unwrap();
        assert_eq!(back.points().len(), 4);
        assert!((back.eval(0.4) - 0.9).abs() < 1e-3);
        assert!(c.remove(i));
        assert!(!c.remove(0));
        assert!(Curve::from_text("0:0 1:1").is_none(), "must start at -1");
        assert!(Curve::from_text("garbage").is_none());
    }

    #[test]
    fn symmetrize_mirrors_positive_half() {
        let mut c = Curve::shape(Shape::Asymmetric);
        c.symmetrize();
        for x in [0.2f32, 0.5, 0.9] {
            assert!((c.eval(-x) + c.eval(x)).abs() < 1e-4);
        }
    }
}
