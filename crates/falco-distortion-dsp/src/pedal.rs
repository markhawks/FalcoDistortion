// SPDX-License-Identifier: AGPL-3.0-or-later
//! Falco Distortion as a Falco Studio pedal ([`falco_pedal::Pedal`]), for
//! the future Falco Effects pedalboard. The same [`Engine`] runs in the
//! standalone app; the host keeps the [`Controls`] to drive the knobs.
use crate::engine::Engine;
use crate::params::Controls;
use crate::telemetry::Telemetry;
use falco_pedal::{Pedal, PedalInfo, PedalKind};
use std::sync::Arc;

pub const PEDAL_ID: &str = "falco.distortion";

pub struct DistortionPedal {
    engine: Engine,
}

impl DistortionPedal {
    /// Returns the pedal and the handles a GUI needs.
    pub fn new(rate: u32) -> (Self, Arc<Controls>, Arc<Telemetry>) {
        let c = Arc::new(Controls::default());
        let t = Arc::new(Telemetry::default());
        (
            Self {
                engine: Engine::new(c.clone(), t.clone(), rate),
            },
            c,
            t,
        )
    }
}

impl Pedal for DistortionPedal {
    fn info(&self) -> PedalInfo {
        PedalInfo {
            id: PEDAL_ID,
            name: "Falco Distortion",
            kind: PedalKind::Effect,
        }
    }

    fn prepare(&mut self, sample_rate: u32, _max_block: usize) {
        // The engine works in fixed internal chunks: any block size is fine.
        self.engine.prepare(sample_rate);
    }

    fn process(&mut self, buf: &mut [f32]) {
        self.engine.process(buf);
    }

    fn engaged(&self) -> bool {
        self.engine.controls().engaged()
    }

    fn set_engaged(&mut self, on: bool) {
        self.engine.controls().set_engaged(on);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use falco_pedal::Chain;

    #[test]
    fn works_in_a_falco_chain() {
        let (pedal, _c, t) = DistortionPedal::new(48_000);
        let mut chain = Chain::new(48_000, 128);
        chain.push(Box::new(pedal));
        let mut buf: Vec<f32> = (0..128).map(|i| 0.2 * (i as f32 * 0.05).sin()).collect();
        let dry = buf.clone();
        chain.process(&mut buf);
        assert_eq!(buf, dry, "bypassed pedal is transparent");
        chain.toggle(0);
        for _ in 0..50 {
            buf.copy_from_slice(&dry);
            chain.process(&mut buf);
        }
        assert_ne!(buf, dry, "engaged pedal changes the sound");
        assert!(t.blocks.load(std::sync::atomic::Ordering::Relaxed) > 0);
    }
}
