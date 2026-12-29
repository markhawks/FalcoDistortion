// SPDX-License-Identifier: AGPL-3.0-or-later
//! Audio core shared by the GUI and `--headless`: the engine on the
//! PipeWire data thread, the WAV test source, rate changes.
//!
//! Real-time rules in the process closure: no allocation, no blocking lock
//! (only `try_lock`), no I/O. Objects that must be freed (an engine for the
//! old rate, a replaced WAV) are always freed on the control thread.
use falco_distortion_dsp::telemetry::{store_max, take};
use falco_distortion_dsp::{Controls, Engine, Telemetry};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const NODE_NAME: &str = "falco-distortion";

/// A WAV loaded for the test mode: mono, at the graph rate.
pub struct FilePlayer {
    slot: Mutex<Option<Arc<[f32]>>>,
    generation: AtomicU32,
    acked: AtomicU32,
    pub playing: AtomicBool,
    pub position: AtomicUsize,
    pub length: AtomicUsize,
}

impl Default for FilePlayer {
    fn default() -> Self {
        Self {
            slot: Mutex::new(None),
            generation: AtomicU32::new(0),
            acked: AtomicU32::new(0),
            playing: AtomicBool::new(false),
            position: AtomicUsize::new(0),
            length: AtomicUsize::new(0),
        }
    }
}

/// Control-thread side of the player: keeps replaced files alive until the
/// audio thread has let go of them.
#[derive(Default)]
pub struct PlayerKeeper {
    current: Option<Arc<[f32]>>,
    retired: Vec<Arc<[f32]>>,
}

impl PlayerKeeper {
    pub fn load(&mut self, p: &FilePlayer, samples: Vec<f32>) {
        let a: Arc<[f32]> = samples.into();
        p.length.store(a.len(), Ordering::Release);
        if let Some(old) = self.current.replace(a.clone()) {
            self.retired.push(old);
        }
        *p.slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(a);
        p.generation.fetch_add(1, Ordering::AcqRel);
        p.position.store(0, Ordering::Release);
    }

    /// Drop files the audio thread no longer holds.
    pub fn collect(&mut self, p: &FilePlayer) {
        if p.acked.load(Ordering::Acquire) == p.generation.load(Ordering::Acquire) {
            self.retired.clear();
        }
    }

    pub fn loaded(&self) -> bool {
        self.current.is_some()
    }
}

/// An engine prepared off the audio thread for a new rate.
#[derive(Default)]
pub struct EngineSwap {
    wanted_rate: AtomicU32,
    slot: Mutex<Option<Box<Engine>>>,
}

pub struct Shared {
    pub controls: Arc<Controls>,
    pub telemetry: Arc<Telemetry>,
    pub player: Arc<FilePlayer>,
    pub swap: Arc<EngineSwap>,
    /// Graph cycles seen (the node is running).
    pub cycles: Arc<AtomicUsize>,
}

impl Shared {
    pub fn new(controls: Arc<Controls>) -> Self {
        Self {
            controls,
            telemetry: Arc::new(Telemetry::default()),
            player: Arc::new(FilePlayer::default()),
            swap: Arc::new(EngineSwap::default()),
            cycles: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Control thread: build an engine if the graph runs at another rate.
    /// Call periodically (GUI timer, headless loop).
    pub fn service(&self, keeper: &mut PlayerKeeper) {
        keeper.collect(&self.player);
        let want = self.swap.wanted_rate.load(Ordering::Acquire);
        if want == 0 {
            return;
        }
        let mut slot = self.swap.slot.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_ref() {
            Some(e) if e.rate() == want => {}
            _ => {
                // Replaces (and frees here) an old engine handed back.
                *slot = Some(Box::new(Engine::new(
                    self.controls.clone(),
                    self.telemetry.clone(),
                    want,
                )));
            }
        }
    }

    /// The closure run by PipeWire for every cycle.
    pub fn processor(&self, initial_rate: u32) -> falco_pw_fx::ProcessFn {
        let mut engine = Box::new(Engine::new(
            self.controls.clone(),
            self.telemetry.clone(),
            initial_rate,
        ));
        let telemetry = self.telemetry.clone();
        let player = self.player.clone();
        let swap = self.swap.clone();
        let cycles = self.cycles.clone();
        let mut file: Option<Arc<[f32]>> = None;
        let mut file_gen = 0u32;
        let mut pos = 0usize;
        Box::new(move |input: &[f32], out: &mut [f32], rate: u32| {
            let start = Instant::now();
            cycles.fetch_add(1, Ordering::Relaxed);
            if rate != engine.rate() && rate > 0 {
                swap.wanted_rate.store(rate, Ordering::Release);
                if let Ok(mut slot) = swap.slot.try_lock()
                    && slot.as_ref().is_some_and(|e| e.rate() == rate)
                    && let Some(new) = slot.take()
                {
                    // The old engine goes back to be freed by the control thread.
                    *slot = Some(std::mem::replace(&mut engine, new));
                }
                if rate != engine.rate() {
                    out.copy_from_slice(input);
                    return;
                }
            }
            // Test source: a WAV instead of the live input.
            let g = player.generation.load(Ordering::Acquire);
            if g != file_gen
                && let Ok(slot) = player.slot.try_lock()
            {
                // Cloning an Arc does not allocate; the previous one is
                // still held by the control thread, so no free happens here.
                file = slot.clone();
                file_gen = g;
                pos = 0;
                player.acked.store(g, Ordering::Release);
            }
            match (&file, player.playing.load(Ordering::Acquire)) {
                (Some(f), true) if !f.is_empty() => {
                    for o in out.iter_mut() {
                        if pos >= f.len() {
                            pos = 0;
                        }
                        *o = f[pos];
                        pos += 1;
                    }
                    player.position.store(pos, Ordering::Relaxed);
                }
                _ => out.copy_from_slice(input),
            }
            engine.process(out);
            let budget = out.len() as f32 / rate.max(1) as f32;
            store_max(&telemetry.load, start.elapsed().as_secs_f32() / budget);
        })
    }
}

/// Load share since the last read (0..1+).
pub fn take_load(t: &Telemetry) -> f32 {
    take(&t.load)
}

/// Load a WAV for the test mode, converted to mono at `rate`.
pub fn read_wav_mono(path: &std::path::Path, rate: u32) -> Result<(Vec<f32>, u32, u16), String> {
    let w = falco_distortion_dsp::wav::read(path)?;
    let mono = w.mono();
    Ok((
        falco_distortion_dsp::wav::resample(&mono, w.rate, rate),
        w.rate,
        w.channels,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use falco_distortion_dsp::params::Param;

    #[test]
    fn processor_plays_a_file_through_the_engine() {
        let c = Arc::new(Controls::default());
        c.set_engaged(true);
        c.set(Param::Gain, 10.0);
        let s = Shared::new(c);
        let mut keeper = PlayerKeeper::default();
        let tone: Vec<f32> = (0..4800).map(|i| 0.2 * (i as f32 * 0.03).sin()).collect();
        keeper.load(&s.player, tone.clone());
        s.player.playing.store(true, Ordering::Release);
        let mut p = s.processor(48_000);
        let silence = vec![0.0f32; 128];
        let mut out = vec![0.0f32; 128];
        for _ in 0..40 {
            p(&silence, &mut out, 48_000);
        }
        assert!(
            out.iter().any(|v| v.abs() > 0.05),
            "file reaches the output"
        );
        assert_ne!(&out[..], &tone[..128]);
        // Replace the file: the old one stays alive until acknowledged.
        keeper.load(&s.player, vec![0.0; 100]);
        p(&silence, &mut out, 48_000);
        keeper.collect(&s.player);
        assert!(keeper.retired.is_empty());
    }

    #[test]
    fn rate_change_swaps_engines_off_the_audio_thread() {
        let s = Shared::new(Arc::new(Controls::default()));
        let mut keeper = PlayerKeeper::default();
        let mut p = s.processor(48_000);
        let input = vec![0.1f32; 64];
        let mut out = vec![0.0f32; 64];
        p(&input, &mut out, 44_100);
        assert_eq!(out, input, "pass-through while the new engine is built");
        s.service(&mut keeper);
        p(&input, &mut out, 44_100);
        assert_eq!(s.telemetry.rate.load(Ordering::Acquire), 44_100);
        // The old 48 kHz engine is now in the slot, freed by the next service.
        assert!(
            s.swap
                .slot
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|e| e.rate() == 48_000)
        );
    }
}
