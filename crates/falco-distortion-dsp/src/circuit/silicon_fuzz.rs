// SPDX-License-Identifier: AGPL-3.0-or-later
//! Silicon fuzz, Big Muff Pi family (inspired, not a clone of one revision).
//!
//! ```text
//!  jack ─ C 1µF ─► ATTACK ─► Q1 booster ─► SHAPER ─► SUSTAIN ─► Q2 clip ─► Q3 clip ─► TONE ─► Q4
//!        (20 Hz)   (shelf)   ×−12, rails   (curve)   (pot)      diodes     diodes     stack   recovery
//!                            +4.2/−3.6 V                         ║ 470 pF   ║ 470 pF  LP+HP   ×−k
//!                 └──── base rate ────┘└──────── oversampled (×1…×8) ────────┘└── base rate ──┘
//! ```
//!
//! Each clipping stage is a common-emitter inverting amplifier with a
//! 100 kΩ ∥ 470 pF ∥ antiparallel 1N914 pair from collector to base, fed
//! through a coupling capacitor and a 10 kΩ resistor. With the base as a
//! virtual ground, Kirchhoff's current law at the base gives the ODE
//!
//! ```text
//!   C·dy/dt = −u/Rin − y/Rf − 2·Is·sinh(y / (n·Vt))
//! ```
//!
//! (u: coupled input, y: collector voltage), discretised with the
//! trapezoidal rule and solved per sample by Newton–Raphson in f64. The
//! diode current, the feedback capacitor (≈ 3.4 kHz corner with Rf) and the
//! coupling high-passes are what make the sound: no static `tanh` stands in
//! for the clipping. The booster's rails are a soft saturation (asymmetric
//! bias). The tone stack is the passive LP (39 kΩ / 10 nF ≈ 408 Hz) and HP
//! (4 nF / 22 kΩ ≈ 1.8 kHz) blended by the tone pot (mid scoop at noon).
use super::{Circuit, CircuitControls, CircuitKind, ShaperRange};
use crate::curve::CurveLut;
use crate::filters::{Biquad, BiquadKind, OnePole, Smoothed};
use crate::oversample::Oversampler;

/// 1N914 / 1N4148 (typical SPICE values).
pub const DIODE_IS: f64 = 2.52e-9;
pub const DIODE_N: f64 = 1.752;
pub const VT: f64 = 0.02585;

pub const Q1_GAIN: f64 = 12.0;
pub const RAIL_POS: f64 = 4.2;
pub const RAIL_NEG: f64 = 3.6;
/// Shaper normalisation: ±1 on the curve = ±4.5 V at the booster output.
pub const SHAPER_VOLTS: f64 = 4.5;
pub const RIN: f64 = 10e3;
pub const RF: f64 = 100e3;
pub const CF: f64 = 470e-12;
/// Coupling capacitors of the two clipping stages (into RIN).
pub const C_COUPLE: [f64; 2] = [1e-6, 470e-9];
pub const TONE_LP_HZ: f64 = 1.0 / (2.0 * std::f64::consts::PI * 39e3 * 10e-9);
pub const TONE_HP_HZ: f64 = 1.0 / (2.0 * std::f64::consts::PI * 22e3 * 4e-9);
/// Output recovery stage (Q4), inverting; scales the ≈ ±0.55 V clipped
/// signal back to an instrument-like level.
pub const RECOVERY: f64 = -0.9;
pub const ATTACK_HZ: f64 = 1200.0;

/// Sustain pot: 0..10 → attenuation from −62 dB to −6 dB (log taper).
/// The two ×10 clipping stages make −60…−20 dB the useful range for an
/// instrument-level signal: 0 is nearly clean, 3 crunch, 5 fuzz, 10 a
/// saturated wall with long sustain.
pub const SUSTAIN_MIN_DB: f64 = -62.0;
pub const SUSTAIN_MAX_DB: f64 = -6.0;

pub fn sustain(gain: f32) -> f64 {
    let g = f64::from(gain.clamp(0.0, 10.0)) / 10.0;
    10f64.powf((SUSTAIN_MIN_DB + (SUSTAIN_MAX_DB - SUSTAIN_MIN_DB) * g) / 20.0)
}

/// One diode-feedback clipping stage.
#[derive(Clone, Debug)]
pub struct ClipStage {
    rin: f64,
    rf: f64,
    c: f64,
    is: f64,
    nvt: f64,
    k: f64,
    y: f64,
    f_prev: f64,
    coupling: OnePole,
    c_couple: f64,
    /// Newton iterations of the last sample (diagnostics, tests).
    pub iterations: u32,
}

impl ClipStage {
    pub fn new(c_couple: f64) -> Self {
        Self {
            rin: RIN,
            rf: RF,
            c: CF,
            is: DIODE_IS,
            nvt: DIODE_N * VT,
            k: 0.0,
            y: 0.0,
            f_prev: 0.0,
            coupling: OnePole::default(),
            c_couple,
            iterations: 0,
        }
    }

    pub fn prepare(&mut self, rate: f64) {
        self.k = 1.0 / (rate * 2.0 * self.c);
        self.coupling.set_highpass(
            1.0 / (2.0 * std::f64::consts::PI * self.rin * self.c_couple),
            rate,
        );
        self.reset();
    }

    pub fn reset(&mut self) {
        self.y = 0.0;
        self.f_prev = 0.0;
        self.coupling.reset();
    }

    /// KCL residual current at the base for collector voltage `y`.
    #[inline]
    fn current(&self, a: f64, y: f64) -> f64 {
        a - y / self.rf - 2.0 * self.is * (y / self.nvt).sinh()
    }

    /// Steady-state output for a DC input current (tests).
    pub fn dc_solution(&self, u: f64) -> f64 {
        // Bisection on the monotone residual.
        let a = -u / self.rin;
        let (mut lo, mut hi) = (-3.0f64, 3.0f64);
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if self.current(a, mid) > 0.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    }

    #[inline]
    pub fn process(&mut self, u_raw: f64) -> f64 {
        let u = self.coupling.process(u_raw);
        let a = -u / self.rin;
        let base = self.y + self.k * (a + self.f_prev);
        let mut y = self.y;
        let mut it = 0;
        while it < 24 {
            it += 1;
            let e = (y / self.nvt).clamp(-80.0, 80.0).exp();
            let ei = 1.0 / e;
            let sh = 0.5 * (e - ei);
            let ch = 0.5 * (e + ei);
            let g = y + self.k * (y / self.rf + 2.0 * self.is * sh) - base;
            let dg = 1.0 + self.k * (1.0 / self.rf + 2.0 * self.is * ch / self.nvt);
            let step = (g / dg).clamp(-0.2, 0.2);
            y -= step;
            if step.abs() < 1e-9 {
                break;
            }
        }
        self.iterations = it;
        if !y.is_finite() {
            self.reset();
            return 0.0;
        }
        self.y = if y.abs() < 1e-30 { 0.0 } else { y };
        self.f_prev = self.current(a, self.y);
        self.y
    }
}

/// Booster rails: soft, asymmetric saturation.
#[inline]
pub fn rails(v: f64) -> f64 {
    if v >= 0.0 {
        RAIL_POS * (v / RAIL_POS).tanh()
    } else {
        RAIL_NEG * (v / RAIL_NEG).tanh()
    }
}

pub struct SiliconFuzz {
    rate: f64,
    factor: usize,
    /// One oversampler per factor, allocated in `prepare`.
    os: Vec<Oversampler>,
    os_buf: Vec<f32>,
    input_hp: OnePole,
    attack: Biquad,
    attack_db: f32,
    sustain: Smoothed,
    stages: [ClipStage; 2],
    dc: OnePole,
    tone_lp: OnePole,
    tone_hp: OnePole,
    tone: Smoothed,
    controls: CircuitControls,
}

impl Default for SiliconFuzz {
    fn default() -> Self {
        Self::new()
    }
}

impl SiliconFuzz {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            factor: 1,
            os: vec![],
            os_buf: vec![],
            input_hp: OnePole::default(),
            attack: Biquad::default(),
            attack_db: f32::NAN,
            sustain: Smoothed::new(sustain(6.0) as f32),
            stages: [ClipStage::new(C_COUPLE[0]), ClipStage::new(C_COUPLE[1])],
            dc: OnePole::default(),
            tone_lp: OnePole::default(),
            tone_hp: OnePole::default(),
            tone: Smoothed::new(0.5),
            controls: CircuitControls {
                gain: 6.0,
                tone: 5.0,
                attack_db: 0.0,
            },
        }
    }

    fn os_rate(&self) -> f64 {
        self.rate * self.factor as f64
    }

    fn current_os(&mut self) -> &mut Oversampler {
        let i = self.factor.trailing_zeros() as usize;
        &mut self.os[i]
    }

    /// Newton iterations of the last sample, both stages (tests).
    pub fn iterations(&self) -> [u32; 2] {
        [self.stages[0].iterations, self.stages[1].iterations]
    }
}

impl Circuit for SiliconFuzz {
    fn kind(&self) -> CircuitKind {
        CircuitKind::SiliconFuzz
    }

    fn prepare(&mut self, rate: f64, max_block: usize) {
        self.rate = rate;
        self.os = [1, 2, 4, 8]
            .iter()
            .map(|&f| Oversampler::new(f, max_block))
            .collect();
        self.os_buf = vec![0.0; max_block * 8];
        self.input_hp.set_highpass(20.0, rate);
        self.dc.set_highpass(8.0, rate);
        self.tone_lp.set_lowpass(TONE_LP_HZ, rate);
        self.tone_hp.set_highpass(TONE_HP_HZ, rate);
        self.tone.set_time(0.02, rate as f32);
        self.attack_db = f32::NAN;
        let f = self.factor;
        self.set_factor(f);
    }

    fn set_factor(&mut self, factor: usize) {
        self.factor = factor;
        let r = self.os_rate();
        for s in &mut self.stages {
            s.prepare(r);
        }
        self.sustain.set_time(0.02, r as f32);
    }

    fn factor(&self) -> usize {
        self.factor
    }

    fn latency(&self) -> usize {
        let i = self.factor.trailing_zeros() as usize;
        self.os.get(i).map_or(0, Oversampler::latency)
    }

    fn reset(&mut self) {
        self.os.iter_mut().for_each(Oversampler::reset);
        self.input_hp.reset();
        self.attack.reset();
        self.stages.iter_mut().for_each(ClipStage::reset);
        self.dc.reset();
        self.tone_lp.reset();
        self.tone_hp.reset();
        self.sustain.jump(sustain(self.controls.gain) as f32);
        self.tone.jump(self.controls.tone / 10.0);
    }

    fn set_controls(&mut self, c: CircuitControls) {
        self.controls = c;
        self.sustain.set_target(sustain(c.gain) as f32);
        self.tone.set_target(c.tone.clamp(0.0, 10.0) / 10.0);
        if c.attack_db != self.attack_db {
            self.attack_db = c.attack_db;
            self.attack.set(
                BiquadKind::HighShelf,
                ATTACK_HZ,
                0.7,
                f64::from(c.attack_db),
                self.rate,
            );
        }
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], curve: &CurveLut) -> ShaperRange {
        let n = input.len();
        let f = self.factor;
        // Base rate, linear: input coupling and attack pre-emphasis.
        for (o, &x) in out.iter_mut().zip(input) {
            let v = self.input_hp.process(f64::from(x));
            *o = self.attack.process(v) as f32;
        }
        // Oversampled, nonlinear.
        let mut os_buf = std::mem::take(&mut self.os_buf);
        self.current_os().up(&out[..n], &mut os_buf[..n * f]);
        let shaped = !curve.is_identity();
        let mut range = ShaperRange::default();
        for s in &mut os_buf[..n * f] {
            let mut v = rails(-Q1_GAIN * f64::from(*s));
            // Shaper in instrument polarity (Q1 inverts).
            let xn = (-v / SHAPER_VOLTS) as f32;
            range.pos = range.pos.max(xn);
            range.neg = range.neg.max(-xn);
            if shaped {
                v = -f64::from(curve.eval(xn)) * SHAPER_VOLTS;
            }
            v *= f64::from(self.sustain.step());
            let y1 = self.stages[0].process(v);
            let y2 = self.stages[1].process(y1);
            *s = y2 as f32;
        }
        self.current_os().down(&mut os_buf[..n * f], &mut out[..n]);
        self.os_buf = os_buf;
        // Base rate, linear: DC block, tone stack, recovery.
        for o in &mut out[..n] {
            let v = self.dc.process(f64::from(*o));
            let t = f64::from(self.tone.step());
            let lp = self.tone_lp.process(v);
            let hp = self.tone_hp.process(v);
            *o = (RECOVERY * ((1.0 - t) * lp + t * hp)) as f32;
        }
        range
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_stage_matches_dc_solution() {
        // Long DC input through a stage without coupling: settles on the
        // implicit KCL solution (diodes limit near ±0.5 V).
        for u in [0.001, 0.02, 0.1, 1.0, -0.3] {
            let mut s = ClipStage::new(1.0);
            s.prepare(192_000.0);
            // Bypass coupling by feeding through an enormous capacitor.
            s.coupling = OnePole::default();
            s.coupling.set_lowpass(90_000.0, 192_000.0);
            let mut y = 0.0;
            for _ in 0..20_000 {
                y = s.process(u);
            }
            let want = s.dc_solution(u);
            assert!((y - want).abs() < 2e-3, "u={u}: {y} vs {want}");
            if u.abs() >= 0.1 {
                assert!(y.abs() > 0.35 && y.abs() < 0.7, "clipped level {y}");
            }
            if u.abs() <= 0.001 {
                // Linear region: gain −Rf/Rin = −10.
                assert!((y / u + 10.0).abs() < 0.2, "small-signal gain {}", y / u);
            }
        }
    }

    #[test]
    fn newton_converges_quickly_under_heavy_drive() {
        let mut s = ClipStage::new(1e-6);
        s.prepare(192_000.0);
        let mut worst = 0;
        for i in 0..19_200 {
            let u = 4.0 * (2.0 * std::f64::consts::PI * 220.0 * i as f64 / 192_000.0).sin();
            s.process(u);
            worst = worst.max(s.iterations);
        }
        assert!(worst <= 12, "worst {worst} iterations");
    }

    #[test]
    fn sustain_taper() {
        assert!((20.0 * sustain(10.0).log10() + 6.0).abs() < 1e-9);
        assert!((20.0 * sustain(0.0).log10() + 62.0).abs() < 1e-9);
        assert!(sustain(5.0) > sustain(4.0));
    }
}
