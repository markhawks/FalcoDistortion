// SPDX-License-Identifier: AGPL-3.0-or-later
//! Real-time safety: no heap allocation or deallocation inside
//! `Engine::process`, in any state (bypass, engage, oversampling and
//! crossover changes, curve edits, preset recall), plus a CPU budget check.
use falco_distortion_dsp::analysis::sine;
use falco_distortion_dsp::curve::{Curve, Shape};
use falco_distortion_dsp::params::Param;
use falco_distortion_dsp::preset::factory;
use falco_distortion_dsp::{Controls, Engine, Telemetry};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Counting;
static COUNT: AtomicUsize = AtomicUsize::new(0);
thread_local! {
    // Per thread: tests run in parallel and the others allocate freely.
    static ARMED: Cell<bool> = const { Cell::new(false) };
}

fn count() {
    if ARMED.try_with(Cell::get).unwrap_or(false) {
        COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        count();
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static A: Counting = Counting;

#[test]
fn process_never_allocates() {
    let c = Arc::new(Controls::default());
    let t = Arc::new(Telemetry::default());
    let mut e = Engine::new(c.clone(), t, 48_000);
    let x = sine(110.0, 0.3, 48_000.0, 256);
    let presets = factory();
    // Precomputed outside the armed region.
    let shapes: Vec<Curve> = [Shape::Fold, Shape::DeadZone, Shape::Identity]
        .into_iter()
        .map(Curve::shape)
        .collect();
    let mut buf = x.clone();
    for step in 0..2000 {
        // State changes happen on the "GUI side" before arming.
        match step % 200 {
            10 => c.set_engaged(true),
            40 => c.set(Param::Oversampling, (step / 200 % 4) as f32),
            60 => c.set(Param::Xover, ((step / 200) % 2) as f32),
            80 => c.curve.publish(&shapes[step / 200 % 3]),
            100 => c.apply(&presets[step / 200 % presets.len()].settings),
            150 => c.set_engaged(false),
            _ => {}
        }
        buf.copy_from_slice(&x);
        let n = [256, 128, 64, 37][step % 4];
        ARMED.with(|a| a.set(true));
        e.process(&mut buf[..n]);
        ARMED.with(|a| a.set(false));
    }
    assert_eq!(
        COUNT.load(Ordering::SeqCst),
        0,
        "allocations on the audio path"
    );
}

#[test]
fn cpu_budget_at_quantum_128() {
    // Worst case: 8x oversampling, full gain, crossover on. Report the
    // share of one core at 48 kHz; fail only if it could not run at all.
    for os in [2.0f32, 3.0] {
        let c = Arc::new(Controls::default());
        c.set(Param::Gain, 10.0);
        c.set(Param::Oversampling, os);
        c.set(Param::Xover, 1.0);
        c.set_engaged(true);
        let mut e = Engine::new(c, Arc::new(Telemetry::default()), 48_000);
        let x = sine(82.4, 0.5, 48_000.0, 128);
        let mut buf = x.clone();
        let blocks = 48_000 * 5 / 128;
        let start = std::time::Instant::now();
        for _ in 0..blocks {
            buf.copy_from_slice(&x);
            e.process(&mut buf);
        }
        let secs = start.elapsed().as_secs_f64();
        let share = secs / 5.0;
        println!(
            "{}x: {:.2} % of one core ({:.1} µs per 128-sample block, budget 2667 µs)",
            [1, 2, 4, 8][os as usize],
            share * 100.0,
            secs / blocks as f64 * 1e6
        );
        assert!(share < 0.5, "too slow for real time: {share}");
    }
}
