// SPDX-License-Identifier: AGPL-3.0-or-later
//! Falco Distortion DSP engine. No GTK, no PipeWire: the same engine runs
//! in the standalone app, in offline renders and, through [`pedal`], in the
//! future Falco Effects pedalboard.
//!
//! - [`engine::Engine`]: the whole pedal, mono in place, real-time safe.
//! - [`circuit`]: circuit models ([`circuit::silicon_fuzz`] implemented).
//! - [`params`]: parameters and the shared [`params::Controls`].
//! - [`curve`]: the user-drawn shaper curve.
//! - [`telemetry`]: meters and scope fed from the audio thread.
//! - [`preset`]: preset format and factory presets.
pub mod analysis;
pub mod circuit;
pub mod curve;
pub mod dynamics;
pub mod engine;
pub mod filters;
pub mod oversample;
pub mod params;
pub mod pedal;
pub mod preset;
pub mod telemetry;
pub mod wav;

pub use engine::Engine;
pub use params::{Controls, Param, ParamSet};
pub use telemetry::Telemetry;
