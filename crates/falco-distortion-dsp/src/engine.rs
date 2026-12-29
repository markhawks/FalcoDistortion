// SPDX-License-Identifier: AGPL-3.0-or-later
//! The whole pedal as one mono, in-place, real-time block processor.
//!
//! ```text
//!            ┌──────────────────────────────── raw input ───────────────────────────────┐ (true bypass)
//! in ─ INPUT ┤                                                                           │
//!  gain      ├─ gate detector                                                            │
//!            ├─ [X-OVER HP] ─► circuit (oversampled) ─► EQ ─► wet ┐                      │
//!            └─ delay = latency ─► [X-OVER LP | HP] ─► dry ───── BLEND ─► GATE ─► VOLUME ┴─► out
//! ```
//!
//! - Blend: with the crossover off, `(1 − b)·dry + b·wet`. With it on, the
//!   clean lows always pass and only the highs are blended:
//!   `low + (1 − b)·high + b·wet(high)`; at b = 0 the pedal is an allpass.
//! - The dry path is delayed by the circuit's oversampling latency (integer
//!   samples) so blending never comb-filters.
//! - Footswitch: 10 ms crossfade to the raw input; once faded the input is
//!   copied untouched (bit-exact) and the circuit does not run.
//! - Structural changes (oversampling, crossover on/off, model) fade the
//!   processed path out for 5 ms, reconfigure, and fade back in.
//!
//! Real-time rules: no allocation, lock, I/O or logging in `process`.
use crate::circuit::{self, Circuit, CircuitControls, CircuitKind};
use crate::curve::CurveLut;
use crate::dynamics::{Equalizer, Gate};
use crate::filters::{Delay, Lr4, Smoothed};
use crate::params::{Controls, OVERSAMPLING, PARAM_COUNT, Param, db_to_lin};
use crate::telemetry::{Telemetry, store_max};
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// Internal processing chunk (control-rate granularity).
pub const CHUNK: usize = 64;
const ENGAGE_SECONDS: f32 = 0.010;
const RECONFIG_SECONDS: f32 = 0.005;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Structure {
    factor: usize,
    xover: bool,
    model: CircuitKind,
}

pub struct Engine {
    controls: Arc<Controls>,
    telemetry: Arc<Telemetry>,
    rate: f32,
    circuit: Box<dyn Circuit>,
    structure: Structure,
    curve: CurveLut,
    input_gain: Smoothed,
    blend: Smoothed,
    volume: Smoothed,
    eq: Equalizer,
    gate: Gate,
    dry_delay: Delay,
    xover_wet: Lr4,
    xover_dry: Lr4,
    xover_hz: f32,
    /// 0 = bypassed, 1 = engaged.
    engage: f32,
    engage_step: f32,
    /// Fade of the processed path for structural changes.
    reconfig: f32,
    reconfig_step: f32,
    raw: Vec<f32>,
    x: Vec<f32>,
    wet_in: Vec<f32>,
    wet: Vec<f32>,
    gates: Vec<f32>,
}

impl Engine {
    pub fn new(controls: Arc<Controls>, telemetry: Arc<Telemetry>, rate: u32) -> Self {
        let rate_f = rate.max(8000) as f32;
        let mut e = Self {
            controls,
            telemetry,
            rate: rate_f,
            circuit: circuit::new_circuit(CircuitKind::SiliconFuzz),
            structure: Structure {
                factor: 4,
                xover: false,
                model: CircuitKind::SiliconFuzz,
            },
            curve: CurveLut::default(),
            input_gain: Smoothed::new(1.0),
            blend: Smoothed::new(1.0),
            volume: Smoothed::new(1.0),
            eq: Equalizer::new(f64::from(rate_f), CHUNK),
            gate: Gate::new(rate_f),
            dry_delay: Delay::new(64),
            xover_wet: Lr4::default(),
            xover_dry: Lr4::default(),
            xover_hz: 0.0,
            engage: 0.0,
            engage_step: 0.0,
            reconfig: 1.0,
            reconfig_step: 0.0,
            raw: vec![0.0; CHUNK],
            x: vec![0.0; CHUNK],
            wet_in: vec![0.0; CHUNK],
            wet: vec![0.0; CHUNK],
            gates: vec![0.0; CHUNK],
        };
        e.prepare(rate);
        e
    }

    /// (Re)allocate for a sample rate. Not real-time safe.
    pub fn prepare(&mut self, rate: u32) {
        let r = rate.max(8000) as f32;
        self.rate = r;
        self.circuit.prepare(f64::from(r), CHUNK);
        for s in [&mut self.input_gain, &mut self.blend, &mut self.volume] {
            s.set_time(0.015, r);
        }
        self.eq = Equalizer::new(f64::from(r), CHUNK);
        self.gate = Gate::new(r);
        self.engage_step = 1.0 / (ENGAGE_SECONDS * r);
        self.reconfig_step = 1.0 / (RECONFIG_SECONDS * r);
        self.xover_hz = 0.0;
        let v = self.controls.snapshot();
        self.structure = Self::wanted(&v);
        self.apply_structure();
        self.load_params(&v, true);
        self.reset_dsp();
        self.telemetry.rate.store(rate, Ordering::Release);
    }

    pub fn rate(&self) -> u32 {
        self.rate as u32
    }

    pub fn controls(&self) -> &Arc<Controls> {
        &self.controls
    }

    pub fn telemetry(&self) -> &Arc<Telemetry> {
        &self.telemetry
    }

    /// Latency of the processed path, in samples.
    pub fn latency(&self) -> usize {
        self.circuit.latency()
    }

    fn wanted(v: &[f32; PARAM_COUNT]) -> Structure {
        Structure {
            factor: OVERSAMPLING[(v[Param::Oversampling.index()] as usize).min(3)],
            xover: v[Param::Xover.index()] > 0.5,
            model: CircuitKind::SiliconFuzz,
        }
    }

    fn apply_structure(&mut self) {
        if self.circuit.kind() != self.structure.model {
            // Only one model today; a new kind would be swapped here from a
            // preallocated set (never allocated on the audio thread).
        }
        self.circuit.set_factor(self.structure.factor);
        self.dry_delay.set_len(self.circuit.latency());
    }

    fn reset_dsp(&mut self) {
        self.circuit.reset();
        self.eq.reset();
        self.gate.reset();
        self.dry_delay.reset();
        self.xover_wet.reset();
        self.xover_dry.reset();
    }

    fn load_params(&mut self, v: &[f32; PARAM_COUNT], jump: bool) {
        let g = |p: Param| v[p.index()];
        self.input_gain.set_target(db_to_lin(g(Param::Input)));
        self.blend.set_target(g(Param::Blend) / 100.0);
        self.volume.set_target(db_to_lin(g(Param::Volume)));
        self.circuit.set_controls(CircuitControls {
            gain: g(Param::Gain),
            tone: g(Param::Tone),
            attack_db: g(Param::Attack),
        });
        self.eq.set([
            g(Param::Bass),
            g(Param::Mid),
            g(Param::MidFreq),
            g(Param::Treble),
            g(Param::Presence),
        ]);
        self.gate.set_threshold(g(Param::Gate));
        let hz = g(Param::XoverFreq);
        if (hz - self.xover_hz).abs() > 0.01 {
            self.xover_hz = hz;
            self.xover_wet.set(f64::from(hz), f64::from(self.rate));
            self.xover_dry.set(f64::from(hz), f64::from(self.rate));
        }
        if jump {
            self.input_gain.jump(db_to_lin(g(Param::Input)));
            self.blend.jump(g(Param::Blend) / 100.0);
            self.volume.jump(db_to_lin(g(Param::Volume)));
            self.eq.jump();
            self.circuit.reset();
        }
    }

    /// Process one block in place. Real-time safe.
    pub fn process(&mut self, buf: &mut [f32]) {
        let v = self.controls.snapshot();
        let engaged = self.controls.engaged();
        self.curve.refresh(&self.controls.curve);
        let t = &self.telemetry;
        t.block.store(buf.len() as u32, Ordering::Relaxed);
        for chunk in buf.chunks_mut(CHUNK) {
            self.chunk(chunk, &v, engaged);
        }
        let t = &self.telemetry;
        let active = self.engage > 0.0;
        t.active.store(u32::from(active), Ordering::Relaxed);
        t.latency.store(
            if active {
                self.circuit.latency() as u32
            } else {
                0
            },
            Ordering::Relaxed,
        );
        t.factor
            .store(self.circuit.factor() as u32, Ordering::Relaxed);
        t.blocks.fetch_add(1, Ordering::Relaxed);
    }

    fn chunk(&mut self, buf: &mut [f32], v: &[f32; PARAM_COUNT], engaged: bool) {
        let n = buf.len();
        self.raw[..n].copy_from_slice(buf);
        let in_peak = buf.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        store_max(&self.telemetry.in_peak, in_peak);

        if !engaged && self.engage == 0.0 {
            // True bypass: the input is not touched.
            store_max(&self.telemetry.out_peak, in_peak);
            self.telemetry.scope.push(&self.raw[..n], buf);
            return;
        }
        if engaged && self.engage == 0.0 {
            // Re-engaging: start from clean state with current settings.
            self.structure = Self::wanted(v);
            self.apply_structure();
            self.load_params(v, true);
            self.reset_dsp();
            self.reconfig = 1.0;
        }

        self.load_params(v, false);
        self.eq.tick();
        let wanted = Self::wanted(v);
        let changing = wanted != self.structure;
        if changing && self.reconfig <= 0.0 {
            self.structure = wanted;
            self.apply_structure();
            self.reset_dsp();
        }
        let reconfig_dir = if wanted != self.structure { -1.0 } else { 1.0 };
        let engage_dir = if engaged { 1.0 } else { -1.0 };

        let xover = self.structure.xover;
        for i in 0..n {
            let x = self.raw[i] * self.input_gain.step();
            self.x[i] = x;
            self.gates[i] = self.gate.process(x);
            self.wet_in[i] = if xover {
                self.xover_wet.high(f64::from(x)) as f32
            } else {
                x
            };
        }
        // Disjoint field borrows: circuit, its input, its output, the curve.
        let range = self
            .circuit
            .process(&self.wet_in[..n], &mut self.wet[..n], &self.curve);
        store_max(&self.telemetry.shaper_pos, range.pos);
        store_max(&self.telemetry.shaper_neg, range.neg);

        let mut gate_min = 1.0f32;
        let mut out_peak = 0.0f32;
        let mut bad = false;
        for i in 0..n {
            let raw = self.raw[i];
            let d = self.dry_delay.process(self.x[i]);
            let w = self.eq.process(f64::from(self.wet[i])) as f32;
            let b = self.blend.step();
            let mixed = if xover {
                let (lo, hi) = self.xover_dry.split(f64::from(d));
                lo as f32 + (1.0 - b) * hi as f32 + b * w
            } else {
                (1.0 - b) * d + b * w
            };
            let g = self.gates[i];
            gate_min = gate_min.min(g);
            let processed = mixed * g * self.volume.step();
            self.reconfig = (self.reconfig + reconfig_dir * self.reconfig_step).clamp(0.0, 1.0);
            self.engage = (self.engage + engage_dir * self.engage_step).clamp(0.0, 1.0);
            let y = self.engage * self.reconfig * processed + (1.0 - self.engage) * raw;
            bad |= !y.is_finite();
            buf[i] = y;
            out_peak = out_peak.max(y.abs());
        }
        if bad {
            // Never let a numerical fault reach the speakers.
            buf.copy_from_slice(&self.raw[..n]);
            self.reset_dsp();
            self.telemetry.faults.fetch_add(1, Ordering::Relaxed);
            out_peak = in_peak;
        }
        store_max(&self.telemetry.out_peak, out_peak);
        store_max(&self.telemetry.gate_closed, 1.0 - gate_min);
        self.telemetry.scope.push(&self.raw[..n], buf);
    }
}
