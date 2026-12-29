// SPDX-License-Identifier: AGPL-3.0-or-later
//! Objective DSP tests on the whole pedal: measurements on rendered audio,
//! no listening involved. Run with `cargo test --release`.
use falco_distortion_dsp::analysis::{harmonics, render, rms, sine, thd, tone_amplitude};
use falco_distortion_dsp::curve::{Curve, Shape};
use falco_distortion_dsp::params::{GATE_OFF_DB, Param, ParamSet};
use falco_distortion_dsp::preset::factory;
use falco_distortion_dsp::{Controls, Engine, Telemetry};
use std::sync::Arc;
use std::sync::atomic::Ordering;

const RATE: u32 = 48_000;
const R: f64 = 48_000.0;

/// Steady-state part of a render (skip the first 0.25 s).
fn tail(x: &[f32]) -> &[f32] {
    &x[(RATE as usize / 4)..]
}

fn base() -> ParamSet {
    ParamSet::default()
}

#[test]
fn bypass_is_bit_exact() {
    let c = Arc::new(Controls::default());
    let mut e = Engine::new(c.clone(), Arc::new(Telemetry::default()), RATE);
    let input = sine(110.0, 0.3, R, 48_000);
    // Engage, play, then bypass: after the 10 ms fade the input is copied.
    c.set_engaged(true);
    let mut buf = input.clone();
    for b in buf.chunks_mut(128) {
        e.process(b);
    }
    assert_ne!(buf, input);
    c.set_engaged(false);
    let mut buf = input.clone();
    for b in buf.chunks_mut(128) {
        e.process(b);
    }
    let after = 480 + 128;
    assert_eq!(&buf[after..], &input[after..], "true bypass after the fade");
    // A never-engaged pedal never touches the signal.
    let c2 = Arc::new(Controls::default());
    let mut e2 = Engine::new(c2, Arc::new(Telemetry::default()), RATE);
    let mut buf = input.clone();
    for b in buf.chunks_mut(256) {
        e2.process(b);
    }
    assert_eq!(buf, input);
}

#[test]
fn engage_and_bypass_are_click_free() {
    let c = Arc::new(Controls::default());
    let mut e = Engine::new(c.clone(), Arc::new(Telemetry::default()), RATE);
    let input = sine(82.4, 0.2, R, 96_000);
    let mut out = input.clone();
    for (i, b) in out.chunks_mut(128).enumerate() {
        if i == 100 {
            c.set_engaged(true);
        }
        if i == 500 {
            c.set_engaged(false);
        }
        e.process(b);
    }
    // No sample-to-sample jump larger than what the signal itself does
    // at full fuzz (square edges are smoothed by the 470 pF caps).
    let max_step = out
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max);
    assert!(max_step < 0.25, "step {max_step}");
}

#[test]
fn gain_increases_distortion_monotonically() {
    let x = sine(220.0, 0.1, R, 48_000);
    let mut last = 0.0;
    for g in [0.0, 2.0, 4.0, 6.0, 8.0, 10.0] {
        let y = render(&base().with(Param::Gain, g), &x, RATE, 128);
        let d = thd(tail(&y), 220.0, R);
        println!("gain {g}: THD {:.1} %", d * 100.0);
        assert!(d > last * 0.98, "gain {g}: {d} after {last}");
        last = d;
    }
    // Gain 0 is near clean, gain 10 is a fuzz.
    // THD after the scooped tone stack (noon): gain 0 is nearly clean,
    // gain 10 is a fuzz.
    let clean = thd(
        tail(&render(&base().with(Param::Gain, 0.0), &x, RATE, 128)),
        220.0,
        R,
    );
    assert!(clean < 0.03, "gain 0 THD {clean}");
    assert!(last > 0.2, "gain 10 THD {last}");
}

#[test]
fn symmetric_clipping_is_odd_and_curve_adds_even_harmonics() {
    let x = sine(220.0, 0.1, R, 48_000);
    let sym = render(&base().with(Param::Gain, 5.0), &x, RATE, 128);
    let h = harmonics(tail(&sym), 220.0, R, 4);
    println!("symmetric H1..H4: {h:?}");
    assert!(h[2] > 5.0 * h[1], "H3 dominates H2: {h:?}");
    let mut asym = base().with(Param::Gain, 5.0);
    asym.curve = Curve::shape(Shape::Asymmetric);
    let a = render(&asym, &x, RATE, 128);
    let ha = harmonics(tail(&a), 220.0, R, 4);
    println!("asymmetric curve H1..H4: {ha:?}");
    assert!(ha[1] / ha[0] > 4.0 * h[1] / h[0], "even harmonics grow");
}

#[test]
fn every_curve_shape_changes_the_sound() {
    // 0.25 V (a hot pickup) drives the shaper to x ≈ ±0.7: through the
    // edited regions of every shape. The editor shows this window live.
    let x = sine(196.0, 0.25, R, 24_000);
    let s = base().with(Param::Gain, 4.0);
    let reference = render(&s, &x, RATE, 128);
    for shape in [Shape::Soft, Shape::DeadZone, Shape::Asymmetric, Shape::Fold] {
        let mut p = s.clone();
        p.curve = Curve::shape(shape);
        let y = render(&p, &x, RATE, 128);
        let diff: Vec<f32> = y.iter().zip(&reference).map(|(a, b)| a - b).collect();
        let rel = rms(tail(&diff)) / rms(tail(&reference));
        println!("{shape:?}: relative difference {rel:.3}");
        // Soft only pre-compresses before the diodes: subtle but measurable.
        let min = if shape == Shape::Soft { 0.05 } else { 0.1 };
        assert!(rel > min, "{shape:?} {rel}");
    }
}

/// Energy of everything that is not a harmonic of `f` (aliasing + noise).
fn inharmonic_ratio(x: &[f32], f: f64) -> f64 {
    // Probe a grid of frequencies away from the harmonics.
    let mut alias = 0.0;
    let mut harm = 0.0;
    let mut k = 1;
    while (k as f64) * f < 20_000.0 {
        harm += tone_amplitude(x, k as f64 * f, R).powi(2);
        k += 1;
    }
    let mut probe = 100.0;
    while probe < 20_000.0 {
        let nearest = (probe / f).round() * f;
        if (probe - nearest).abs() > 60.0 {
            alias += tone_amplitude(x, probe, R).powi(2);
        }
        probe += 37.0;
    }
    (alias / harm).sqrt()
}

#[test]
fn oversampling_reduces_aliasing() {
    // A high note at full fuzz: harmonics far above Nyquist.
    let f = 2489.0; // D#7
    let x = sine(f, 0.3, R, 48_000);
    let mut r = vec![];
    for (os, label) in [(0.0, 1), (1.0, 2), (2.0, 4), (3.0, 8)] {
        let s = base().with(Param::Gain, 10.0).with(Param::Oversampling, os);
        let y = render(&s, &x, RATE, 128);
        let a = inharmonic_ratio(tail(&y), f);
        println!("{label}x: inharmonic/harmonic = {:.1} dB", 20.0 * a.log10());
        r.push(a);
    }
    assert!(
        20.0 * (r[0] / r[2]).log10() > 12.0,
        "4x at least 12 dB cleaner than 1x"
    );
    assert!(r[3] <= r[2] * 1.1, "8x not worse than 4x");
}

#[test]
fn blend_zero_is_the_delayed_dry_signal() {
    for os in [0.0, 1.0, 2.0, 3.0] {
        let s = base()
            .with(Param::Blend, 0.0)
            .with(Param::Oversampling, os)
            .with(Param::Input, 6.0)
            .with(Param::Volume, -6.0);
        let x = sine(330.0, 0.2, R, 9600);
        let c = Arc::new(Controls::default());
        c.apply(&s);
        c.set_engaged(true);
        let mut e = Engine::new(c, Arc::new(Telemetry::default()), RATE);
        let lat = e.latency();
        let mut y = x.clone();
        for b in y.chunks_mut(128) {
            e.process(b);
        }
        // Input +6 dB and volume −6 dB cancel: y[n] = x[n − latency].
        let g = 10f32.powf(6.0 / 20.0) * 10f32.powf(-6.0 / 20.0);
        let err = (2400..9600)
            .map(|i| (y[i] - g * x[i - lat]).abs())
            .fold(0.0, f32::max);
        println!("oversampling index {os}: latency {lat}, err {err:e}");
        assert!(err < 1e-5, "os {os}: {err}");
    }
}

#[test]
fn blend_is_an_exact_mix_of_aligned_paths() {
    // Mixing is linear and both paths are time-aligned: out(50 %) equals
    // the average of out(0 %) and out(100 %), sample by sample.
    let x = sine(147.0, 0.2, R, 24_000);
    let s = base().with(Param::Gain, 7.0);
    let dry = render(&s.clone().with(Param::Blend, 0.0), &x, RATE, 128);
    let wet = render(&s.clone().with(Param::Blend, 100.0), &x, RATE, 128);
    let half = render(&s.clone().with(Param::Blend, 50.0), &x, RATE, 128);
    let err = (2400..24_000)
        .map(|i| (half[i] - 0.5 * (dry[i] + wet[i])).abs())
        .fold(0.0, f32::max);
    assert!(err < 1e-5, "{err}");
    // Alignment: a tiny impulse (linear region) peaks in the wet path at
    // the same sample as in the delayed dry path, give or take the
    // circuit's own filters (a few samples), for every oversampling.
    for os in [0.0, 1.0, 2.0, 3.0] {
        let mut imp = vec![0.0f32; 4800];
        imp[1000] = 1e-4;
        let s = base()
            .with(Param::Gain, 0.0)
            .with(Param::Tone, 10.0)
            .with(Param::Oversampling, os);
        let argmax = |y: &[f32]| {
            y.iter()
                .enumerate()
                .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
                .unwrap()
                .0
        };
        let d = argmax(&render(&s.clone().with(Param::Blend, 0.0), &imp, RATE, 128));
        let w = argmax(&render(
            &s.clone().with(Param::Blend, 100.0),
            &imp,
            RATE,
            128,
        ));
        println!("oversampling index {os}: dry peak {d}, wet peak {w}");
        assert!(w >= d && w <= d + 4, "os {os}: dry {d} wet {w}");
    }
}

#[test]
fn crossover_keeps_lows_clean() {
    let mut s = base().with(Param::Gain, 10.0);
    s.set(Param::Xover, 1.0);
    s.set(Param::XoverFreq, 200.0);
    let low = render(&s, &sine(41.2, 0.2, R, 48_000), RATE, 128);
    let low_thd = thd(tail(&low), 41.2, R);
    let high = render(&s, &sine(1000.0, 0.2, R, 48_000), RATE, 128);
    let high_thd = thd(tail(&high), 1000.0, R);
    println!("crossover: 41 Hz THD {low_thd:.3}, 1 kHz THD {high_thd:.3}");
    assert!(low_thd < 0.1, "low E stays clean: {low_thd}");
    assert!(high_thd > 0.3, "highs distorted: {high_thd}");
    // Without crossover the low E is distorted.
    let s2 = base().with(Param::Gain, 10.0);
    let d = thd(
        tail(&render(&s2, &sine(41.2, 0.2, R, 48_000), RATE, 128)),
        41.2,
        R,
    );
    assert!(d > 0.3, "{d}");
}

#[test]
fn crossover_with_blend_zero_is_an_allpass() {
    let mut s = base().with(Param::Blend, 0.0);
    s.set(Param::Xover, 1.0);
    for f in [50.0, 150.0, 500.0, 5000.0] {
        let x = sine(f, 0.2, R, 48_000);
        let y = render(&s, &x, RATE, 128);
        let ratio = rms(tail(&y)) / rms(tail(&x));
        assert!((ratio - 1.0).abs() < 0.02, "{f} Hz: {ratio}");
    }
}

#[test]
fn tone_knob_moves_the_spectrum() {
    let x = sine(110.0, 0.1, R, 48_000);
    let centroid = |tone: f32| {
        let y = render(
            &base().with(Param::Gain, 8.0).with(Param::Tone, tone),
            &x,
            RATE,
            128,
        );
        let h = harmonics(tail(&y), 110.0, R, 60);
        let num: f64 = h
            .iter()
            .enumerate()
            .map(|(k, a)| (k + 1) as f64 * a * a)
            .sum();
        let den: f64 = h.iter().map(|a| a * a).sum();
        110.0 * num / den
    };
    let (dark, bright) = (centroid(0.0), centroid(10.0));
    println!("tone 0: {dark:.0} Hz, tone 10: {bright:.0} Hz");
    assert!(bright > 2.0 * dark);
}

#[test]
fn eq_mid_attack_presence_and_volume_act() {
    let x = sine(110.0, 0.1, R, 48_000);
    let s = base().with(Param::Gain, 8.0);
    let y0 = render(&s, &x, RATE, 128);
    let amp = |y: &[f32], f: f64| tone_amplitude(tail(y), f, R);
    // Mid +12 dB at 770 Hz (7th harmonic).
    let y = render(
        &s.clone().with(Param::Mid, 12.0).with(Param::MidFreq, 770.0),
        &x,
        RATE,
        128,
    );
    let db = 20.0 * (amp(&y, 770.0) / amp(&y0, 770.0)).log10();
    println!("mid +12 dB at 770 Hz: {db:.1} dB");
    assert!(db > 8.0);
    // Bass −12 dB.
    // Bass −12 dB (shelf at 100 Hz: about −6 dB at the 110 Hz fundamental).
    let y = render(&s.clone().with(Param::Bass, -12.0), &x, RATE, 128);
    assert!(amp(&y, 110.0) < 0.6 * amp(&y0, 110.0));
    // Presence +12 dB around 4.5 kHz.
    let y = render(&s.clone().with(Param::Presence, 12.0), &x, RATE, 128);
    assert!(amp(&y, 4510.0) > 2.0 * amp(&y0, 4510.0));
    // Treble −12 dB.
    let y = render(&s.clone().with(Param::Treble, -12.0), &x, RATE, 128);
    assert!(amp(&y, 6050.0) < 0.5 * amp(&y0, 6050.0));
    // Volume −6 dB halves the output.
    let y = render(&s.clone().with(Param::Volume, -6.0), &x, RATE, 128);
    let r = rms(tail(&y)) / rms(tail(&y0));
    assert!((r - 0.501).abs() < 0.01, "{r}");
    // Attack changes the harmonic balance before clipping.
    let y = render(&s.clone().with(Param::Attack, 12.0), &x, RATE, 128);
    let d: f64 = y
        .iter()
        .zip(&y0)
        .map(|(a, b)| f64::from(a - b).powi(2))
        .sum();
    assert!(d.sqrt() / rms(&y0) / (y.len() as f64).sqrt() > 0.05);
}

#[test]
fn input_gain_drives_harder() {
    let x = sine(220.0, 0.02, R, 48_000);
    let lo = thd(
        tail(&render(&base().with(Param::Gain, 3.0), &x, RATE, 128)),
        220.0,
        R,
    );
    let hi = thd(
        tail(&render(
            &base().with(Param::Gain, 3.0).with(Param::Input, 18.0),
            &x,
            RATE,
            128,
        )),
        220.0,
        R,
    );
    println!("input 0 dB THD {lo:.3}, +18 dB THD {hi:.3}");
    assert!(hi > 2.0 * lo);
}

#[test]
fn gate_silences_hiss_and_passes_notes() {
    let mut noise = vec![0.0f32; 48_000];
    let mut seed = 1u32;
    for v in &mut noise {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *v = ((seed >> 8) as f32 / 8_388_608.0 - 1.0) * 3e-4; // ≈ −73 dBFS
    }
    let s = base().with(Param::Gain, 10.0);
    let open = rms(tail(&render(&s, &noise, RATE, 128)));
    let gated = rms(tail(&render(
        &s.clone().with(Param::Gate, -55.0),
        &noise,
        RATE,
        128,
    )));
    println!(
        "hiss through fuzz: {:.1} dBFS, gated: {:.1} dBFS",
        20.0 * open.log10(),
        20.0 * gated.max(1e-12).log10()
    );
    assert!(20.0 * (open / gated.max(1e-12)).log10() > 40.0);
    let note = sine(110.0, 0.1, R, 48_000);
    let a = rms(tail(&render(&s, &note, RATE, 128)));
    let b = rms(tail(&render(
        &s.clone().with(Param::Gate, -55.0),
        &note,
        RATE,
        128,
    )));
    assert!((a / b - 1.0).abs() < 0.01);
    assert_eq!(GATE_OFF_DB, -90.0);
}

#[test]
fn factory_presets_all_sound_different() {
    // A plucked-like test signal: decaying low E plus an A.
    let n = 48_000;
    let x: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f64 / R;
            let env = (-t * 3.0).exp();
            (0.15
                * env
                * ((2.0 * std::f64::consts::PI * 82.41 * t).sin()
                    + 0.5 * (2.0 * std::f64::consts::PI * 110.0 * t).sin())) as f32
        })
        .collect();
    let presets = factory();
    let outs: Vec<Vec<f32>> = presets
        .iter()
        .map(|p| render(&p.settings, &x, RATE, 256))
        .collect();
    for i in 0..presets.len() {
        assert!(rms(&outs[i]) > 0.01, "{} is not silent", presets[i].name);
        for j in i + 1..presets.len() {
            let d: Vec<f32> = outs[i].iter().zip(&outs[j]).map(|(a, b)| a - b).collect();
            let rel = rms(&d) / rms(&outs[i]).max(rms(&outs[j]));
            assert!(
                rel > 0.1,
                "{} vs {}: relative difference {rel:.3}",
                presets[i].name,
                presets[j].name
            );
        }
    }
}

#[test]
fn robust_to_extreme_input() {
    let s = base()
        .with(Param::Gain, 10.0)
        .with(Param::Input, 24.0)
        .with(Param::Oversampling, 3.0);
    let mut x = vec![0.0f32; 24_000];
    for (i, v) in x.iter_mut().enumerate() {
        *v = match (i / 2000) % 4 {
            0 => 10.0, // DC far beyond full scale
            1 => {
                if i % 2 == 0 {
                    8.0
                } else {
                    -8.0
                }
            } // Nyquist square
            2 => 1e-38, // denormal territory
            _ => 0.0,
        };
    }
    let c = Arc::new(Controls::default());
    c.apply(&s);
    c.set_engaged(true);
    let t = Arc::new(Telemetry::default());
    let mut e = Engine::new(c, t.clone(), RATE);
    let mut y = x.clone();
    for b in y.chunks_mut(128) {
        e.process(b);
    }
    assert!(y.iter().all(|v| v.is_finite() && v.abs() < 10.0));
    assert_eq!(t.faults.load(Ordering::Relaxed), 0);
    // Silence decays to silence.
    let mut z = vec![0.0f32; 48_000];
    for b in z.chunks_mut(128) {
        e.process(b);
    }
    assert!(z[47_000..].iter().all(|v| v.abs() < 1e-6));
}

#[test]
fn any_block_size_gives_the_same_result() {
    let p = &factory()[3].settings;
    let x = sine(98.0, 0.2, R, 9600);
    let a = render(p, &x, RATE, 128);
    let b = render(p, &x, RATE, 256);
    let c = render(p, &x, RATE, 37);
    assert_eq!(a, b);
    assert_eq!(a, c);
}

#[test]
fn works_at_44100_and_96000() {
    for rate in [44_100u32, 96_000] {
        let x = sine(110.0, 0.1, f64::from(rate), rate as usize);
        let y = render(&base(), &x, rate, 128);
        let d = thd(&y[rate as usize / 4..], 110.0, f64::from(rate));
        assert!(d > 0.2 && y.iter().all(|v| v.is_finite()), "{rate}: {d}");
    }
}

#[test]
fn levels_are_instrument_like() {
    // A typical DI guitar note (−20 dBFS peak) at default settings comes
    // out between −30 and −6 dBFS RMS: usable without touching Volume.
    let x = sine(196.0, 0.1, R, 48_000);
    let y = render(&base(), &x, RATE, 128);
    let db = 20.0 * rms(tail(&y)).log10();
    println!("default output {db:.1} dBFS RMS");
    assert!((-30.0..=-6.0).contains(&db), "{db}");
}
