// SPDX-License-Identifier: AGPL-3.0-or-later
//! Falco Distortion's face: the pedal drawn in Cairo, its two themes, the
//! suite's translations. Reusable by the future Falco Effects pedalboard:
//! it only needs the engine's `Telemetry` and reports edits as events.
pub mod draw;
pub mod face;
pub mod i18n;
pub mod theme;

pub use face::{FaceEvent, PedalFace, Status};
pub use theme::ThemeKind;
