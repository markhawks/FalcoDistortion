// SPDX-License-Identifier: AGPL-3.0-or-later
//! Circuit models. Each model is a real simulation of a circuit topology
//! (component values, nonlinear devices solved numerically), not a preset.
//!
//! Implemented: [`CircuitKind::SiliconFuzz`] (Big Muff Pi family).
//! Planned (see ROADMAP.md, not selectable): germanium fuzz, tube
//! (triode) overdrive, op-amp + diodes, MOSFET. A new model implements
//! [`Circuit`] and is added to [`CircuitKind`]; the engine, oversampling,
//! EQ, gate, blend and crossover stay the same.
pub mod silicon_fuzz;

use crate::curve::CurveLut;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CircuitKind {
    SiliconFuzz,
}

pub struct ModelInfo {
    pub kind: CircuitKind,
    pub key: &'static str,
    pub name: (&'static str, &'static str),
    pub detail: (&'static str, &'static str),
}

/// Models that can be selected, in [`crate::Param::Model`] index order.
pub const MODELS: [ModelInfo; 1] = [ModelInfo {
    kind: CircuitKind::SiliconFuzz,
    key: "silicon_fuzz",
    name: ("SILICON FUZZ", "FUZZ AL SILICIO"),
    detail: (
        "Big Muff Pi family: booster, 2 diode-feedback clipping stages (1N914), passive tone stack",
        "Famiglia Big Muff Pi: booster, 2 stadi di clipping a diodi in retroazione (1N914), tone stack passivo",
    ),
}];

/// Roadmap only: never shown as available.
pub const PLANNED: [(&str, &str); 4] = [
    ("Germanium fuzz", "Fuzz al germanio"),
    ("Tube overdrive", "Overdrive valvolare"),
    ("Op-amp distortion", "Distorsione Op-Amp"),
    ("MOSFET distortion", "Distorsione MOSFET"),
];

/// Controls a circuit receives once per chunk.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CircuitControls {
    /// 0..10, the circuit's drive (sustain) pot.
    pub gain: f32,
    /// 0..10, the circuit's own tone control.
    pub tone: f32,
    /// Pre-emphasis before clipping, dB.
    pub attack_db: f32,
}

/// Shaper input range seen in a chunk (normalised −1..1).
#[derive(Clone, Copy, Debug, Default)]
pub struct ShaperRange {
    pub pos: f32,
    pub neg: f32,
}

pub trait Circuit: Send {
    fn kind(&self) -> CircuitKind;
    /// Allocation happens here. `max_block` base samples per `process`.
    fn prepare(&mut self, rate: f64, max_block: usize);
    /// Oversampling factor ∈ {1, 2, 4, 8}; the caller resets afterwards.
    fn set_factor(&mut self, factor: usize);
    fn factor(&self) -> usize;
    /// Base-rate samples of latency (integer).
    fn latency(&self) -> usize;
    fn reset(&mut self);
    fn set_controls(&mut self, c: CircuitControls);
    /// `input` in volts at the instrument jack → `out` (same length).
    fn process(&mut self, input: &[f32], out: &mut [f32], curve: &CurveLut) -> ShaperRange;
}

pub fn new_circuit(kind: CircuitKind) -> Box<dyn Circuit> {
    match kind {
        CircuitKind::SiliconFuzz => Box::new(silicon_fuzz::SiliconFuzz::new()),
    }
}
