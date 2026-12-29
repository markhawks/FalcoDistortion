// SPDX-License-Identifier: AGPL-3.0-or-later
//! Measurement helpers for objective tests and `falcodistortion --render`
//! reports: Goertzel tone power, harmonic distortion, RMS, offline render.
use crate::engine::Engine;
use crate::params::{Controls, ParamSet};
use crate::telemetry::Telemetry;
use std::sync::Arc;

/// Amplitude of the component at `f` Hz (Hann-windowed Goertzel).
pub fn tone_amplitude(x: &[f32], f: f64, rate: f64) -> f64 {
    let n = x.len();
    if n == 0 {
        return 0.0;
    }
    let w = 2.0 * std::f64::consts::PI * f / rate;
    let c = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    let mut wsum = 0.0;
    for (i, &v) in x.iter().enumerate() {
        let win = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos();
        wsum += win;
        let s = f64::from(v) * win + c * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    let p = s1 * s1 + s2 * s2 - c * s1 * s2;
    2.0 * p.max(0.0).sqrt() / wsum
}

/// Harmonic amplitudes 1..=count of fundamental `f`.
pub fn harmonics(x: &[f32], f: f64, rate: f64, count: usize) -> Vec<f64> {
    (1..=count)
        .map(|k| {
            let fk = f * k as f64;
            if fk < rate / 2.0 {
                tone_amplitude(x, fk, rate)
            } else {
                0.0
            }
        })
        .collect()
}

/// THD (ratio, not %) over harmonics 2..=10.
pub fn thd(x: &[f32], f: f64, rate: f64) -> f64 {
    let h = harmonics(x, f, rate, 10);
    let rest: f64 = h[1..].iter().map(|a| a * a).sum();
    rest.sqrt() / h[0].max(1e-12)
}

pub fn rms(x: &[f32]) -> f64 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|&v| f64::from(v) * f64::from(v)).sum::<f64>() / x.len() as f64).sqrt()
}

pub fn sine(f: f64, amp: f64, rate: f64, n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| (amp * (2.0 * std::f64::consts::PI * f * i as f64 / rate).sin()) as f32)
        .collect()
}

/// Run `input` through a fresh engine with `settings`, engaged, in blocks
/// of `block` samples (as PipeWire would).
pub fn render(settings: &ParamSet, input: &[f32], rate: u32, block: usize) -> Vec<f32> {
    let controls = Arc::new(Controls::default());
    controls.apply(settings);
    controls.set_engaged(true);
    let mut e = Engine::new(controls, Arc::new(Telemetry::default()), rate);
    let mut out = input.to_vec();
    for b in out.chunks_mut(block.max(1)) {
        e.process(b);
    }
    out
}
