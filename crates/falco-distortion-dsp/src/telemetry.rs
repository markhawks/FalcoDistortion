// SPDX-License-Identifier: AGPL-3.0-or-later
//! What the audio thread publishes for the GUI: peaks, gate state, shaper
//! operating range, latency, load, and a scope ring with the real input and
//! output samples. Atomics only: the audio thread never waits for the GUI.
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

pub const SCOPE_LEN: usize = 16384;

/// Positive floats order like their bit patterns: `fetch_max` on the bits
/// is a lock-free float max.
pub fn store_max(a: &AtomicU32, v: f32) {
    if v.is_finite() && v >= 0.0 {
        a.fetch_max(v.to_bits(), Ordering::AcqRel);
    }
}

/// Read and reset a peak.
pub fn take(a: &AtomicU32) -> f32 {
    f32::from_bits(a.swap(0, Ordering::AcqRel))
}

pub fn load_f32(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Ordering::Acquire))
}

pub fn store_f32(a: &AtomicU32, v: f32) {
    a.store(v.to_bits(), Ordering::Release);
}

/// Input (raw instrument) and output (after the pedal) samples.
pub struct Scope {
    written: AtomicUsize,
    dry: Box<[AtomicU32]>,
    wet: Box<[AtomicU32]>,
}

impl Default for Scope {
    fn default() -> Self {
        Self {
            written: AtomicUsize::new(0),
            dry: (0..SCOPE_LEN).map(|_| AtomicU32::new(0)).collect(),
            wet: (0..SCOPE_LEN).map(|_| AtomicU32::new(0)).collect(),
        }
    }
}

impl Scope {
    /// Audio thread.
    pub fn push(&self, dry: &[f32], wet: &[f32]) {
        let mut w = self.written.load(Ordering::Relaxed);
        for (d, o) in dry.iter().zip(wet) {
            let i = w % SCOPE_LEN;
            self.dry[i].store(d.to_bits(), Ordering::Relaxed);
            self.wet[i].store(o.to_bits(), Ordering::Relaxed);
            w = w.wrapping_add(1);
        }
        self.written.store(w, Ordering::Release);
    }

    /// Total samples written so far (wraps).
    pub fn written(&self) -> usize {
        self.written.load(Ordering::Acquire)
    }

    /// GUI: the most recent `dry.len()` pairs, oldest first. Returns the
    /// write counter at the time of the read.
    pub fn latest(&self, dry: &mut [f32], wet: &mut [f32]) -> usize {
        let n = dry.len().min(wet.len()).min(SCOPE_LEN - 1024);
        let end = self.written();
        for k in 0..n {
            let i = end.wrapping_sub(n - k) % SCOPE_LEN;
            dry[k] = f32::from_bits(self.dry[i].load(Ordering::Relaxed));
            wet[k] = f32::from_bits(self.wet[i].load(Ordering::Relaxed));
        }
        end
    }
}

#[derive(Default)]
pub struct Telemetry {
    /// Peak of the raw input since the last GUI read.
    pub in_peak: AtomicU32,
    /// Peak of the output since the last GUI read.
    pub out_peak: AtomicU32,
    /// Lowest gate gain (0..1) since the last GUI read, stored as 1 − gain
    /// so `fetch_max` keeps the deepest closure.
    pub gate_closed: AtomicU32,
    /// Shaper input range (normalised −1..1) since the last GUI read.
    pub shaper_pos: AtomicU32,
    pub shaper_neg: AtomicU32,
    /// Processing latency added by the pedal, in samples (0 in bypass).
    pub latency: AtomicU32,
    /// Oversampling factor actually running.
    pub factor: AtomicU32,
    /// Sample rate and last block size seen by the engine.
    pub rate: AtomicU32,
    pub block: AtomicU32,
    /// 1 while the processed path is audible (engaged or fading).
    pub active: AtomicU32,
    /// DSP time / block duration, max since the last GUI read (host fills).
    pub load: AtomicU32,
    /// Blocks processed (host can tell the audio is running).
    pub blocks: AtomicU64,
    /// Numerical faults recovered (non-finite state reset).
    pub faults: AtomicU64,
    pub scope: Scope,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_returns_latest_in_order() {
        let s = Scope::default();
        let a: Vec<f32> = (0..20000).map(|i| i as f32).collect();
        s.push(&a, &a);
        let mut d = vec![0.0; 4];
        let mut w = vec![0.0; 4];
        s.latest(&mut d, &mut w);
        assert_eq!(d, [19996.0, 19997.0, 19998.0, 19999.0]);
    }

    #[test]
    fn float_max_on_bits() {
        let a = AtomicU32::new(0);
        store_max(&a, 0.25);
        store_max(&a, 0.75);
        store_max(&a, 0.5);
        store_max(&a, f32::NAN);
        assert_eq!(take(&a), 0.75);
        assert_eq!(take(&a), 0.0);
    }
}
