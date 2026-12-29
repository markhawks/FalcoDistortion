// SPDX-License-Identifier: AGPL-3.0-or-later
//! Noise gate and post-distortion equaliser.
use crate::filters::{Biquad, BiquadKind};
use crate::params::{GATE_OFF_DB, db_to_lin};

/// Noise gate keyed by the (gained) input, applied to the pedal output:
/// it silences the fuzz hiss between notes without choking the attack.
/// Hysteresis 6 dB, hold 40 ms, attack 0.5 ms, release 60 ms.
#[derive(Clone, Debug)]
pub struct Gate {
    enabled: bool,
    open_at: f32,
    close_at: f32,
    env: f32,
    env_rel: f32,
    open: bool,
    hold: u32,
    hold_len: u32,
    gain: f32,
    att: f32,
    rel: f32,
}

impl Gate {
    pub fn new(rate: f32) -> Self {
        let c = |s: f32| (-1.0 / (s * rate)).exp();
        Self {
            enabled: false,
            open_at: 0.0,
            close_at: 0.0,
            env: 0.0,
            env_rel: c(0.02),
            open: true,
            hold: 0,
            hold_len: (0.04 * rate) as u32,
            gain: 1.0,
            att: c(0.0005),
            rel: c(0.06),
        }
    }

    pub fn set_threshold(&mut self, db: f32) {
        let on = db > GATE_OFF_DB + 0.5;
        if on && !self.enabled {
            self.open = true;
            self.hold = self.hold_len;
        }
        self.enabled = on;
        self.open_at = db_to_lin(db);
        self.close_at = db_to_lin(db - 6.0);
    }

    pub fn reset(&mut self) {
        self.env = 0.0;
        self.open = true;
        self.hold = self.hold_len;
        self.gain = 1.0;
    }

    /// Gain to apply for this input sample.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        if !self.enabled {
            self.gain = 1.0;
            return 1.0;
        }
        let a = x.abs();
        self.env = if a > self.env {
            a
        } else {
            self.env * self.env_rel
        };
        if self.env >= self.open_at {
            self.open = true;
            self.hold = self.hold_len;
        } else if self.env < self.close_at {
            if self.hold > 0 {
                self.hold -= 1;
            } else {
                self.open = false;
            }
        }
        let (target, c) = if self.open {
            (1.0, self.att)
        } else {
            (0.0, self.rel)
        };
        self.gain = target + (self.gain - target) * c;
        if self.gain < 1e-6 {
            self.gain = 0.0;
        }
        self.gain
    }
}

/// Bass (low shelf 100 Hz), Mid (peak, sweepable 150 Hz–3 kHz), Treble
/// (high shelf 2.5 kHz), Presence (peak 4.5 kHz). Gains are smoothed per
/// chunk and the coefficients follow.
#[derive(Clone, Debug)]
pub struct Equalizer {
    rate: f64,
    bands: [Biquad; 4],
    current: [f32; 5],
    target: [f32; 5],
    coeff: f32,
}

pub const BASS_HZ: f64 = 100.0;
pub const TREBLE_HZ: f64 = 2500.0;
pub const PRESENCE_HZ: f64 = 4500.0;
pub const MID_Q: f64 = 0.8;

impl Equalizer {
    pub fn new(rate: f64, chunk: usize) -> Self {
        let mut e = Self {
            rate,
            bands: Default::default(),
            current: [0.0, 0.0, 700.0, 0.0, 0.0],
            target: [0.0, 0.0, 700.0, 0.0, 0.0],
            // ≈ 30 ms time constant at the chunk rate.
            coeff: (-(chunk as f32) / (0.03 * rate as f32)).exp(),
        };
        e.update_coeffs();
        e
    }

    /// bass, mid, mid_freq, treble, presence (dB, dB, Hz, dB, dB).
    pub fn set(&mut self, v: [f32; 5]) {
        self.target = v;
    }

    pub fn jump(&mut self) {
        self.current = self.target;
        self.update_coeffs();
    }

    fn update_coeffs(&mut self) {
        let c = self.current.map(f64::from);
        let r = self.rate;
        self.bands[0].set(BiquadKind::LowShelf, BASS_HZ, 0.7, c[0], r);
        self.bands[1].set(BiquadKind::Peak, c[2], MID_Q, c[1], r);
        self.bands[2].set(BiquadKind::HighShelf, TREBLE_HZ, 0.7, c[3], r);
        self.bands[3].set(BiquadKind::Peak, PRESENCE_HZ, 0.9, c[4], r);
    }

    /// Advance the smoothing by one chunk.
    pub fn tick(&mut self) {
        if self.current == self.target {
            return;
        }
        for (c, t) in self.current.iter_mut().zip(self.target) {
            let next = t + (*c - t) * self.coeff;
            *c = if (next - t).abs() < 1e-3 { t } else { next };
        }
        self.update_coeffs();
    }

    pub fn is_flat(&self) -> bool {
        let c = self.current;
        c[0] == 0.0 && c[1] == 0.0 && c[3] == 0.0 && c[4] == 0.0
    }

    #[inline]
    pub fn process(&mut self, x: f64) -> f64 {
        let mut y = x;
        for b in &mut self.bands {
            y = b.process(y);
        }
        y
    }

    pub fn reset(&mut self) {
        self.bands.iter_mut().for_each(Biquad::reset);
    }

    /// Overall magnitude (linear) at `f` with the current settings.
    pub fn magnitude(&self, f: f64) -> f64 {
        self.bands
            .iter()
            .map(|b| b.magnitude(f, self.rate))
            .product()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_closes_on_noise_and_opens_on_notes() {
        let mut g = Gate::new(48_000.0);
        g.set_threshold(-50.0);
        let mut last = 1.0;
        // −70 dBFS hiss for 0.5 s.
        for i in 0..24_000 {
            let x = 3e-4 * ((i * 7919 % 1000) as f32 / 500.0 - 1.0);
            last = g.process(x);
        }
        assert!(last < 1e-3, "closed: {last}");
        // A −20 dBFS note opens it within 2 ms.
        for i in 0..96 {
            last = g.process(0.1 * (i as f32 * 0.1).sin());
        }
        assert!(last > 0.9, "open: {last}");
        g.set_threshold(GATE_OFF_DB);
        assert_eq!(g.process(0.0), 1.0);
    }

    #[test]
    fn eq_reaches_target() {
        let mut e = Equalizer::new(48_000.0, 64);
        e.set([6.0, -9.0, 1000.0, 3.0, 4.0]);
        for _ in 0..2000 {
            e.tick();
        }
        let db = |f| 20.0 * e.magnitude(f).log10();
        assert!((db(1000.0) + 9.0).abs() < 1.0, "{}", db(1000.0));
        assert!(db(30.0) > 5.0);
        assert!(!e.is_flat());
    }
}
