// SPDX-License-Identifier: AGPL-3.0-or-later
//! Oversampling by 1, 2, 4 or 8 with cascaded linear-phase half-band FIR
//! stages (Kaiser-windowed sinc, ≈ 80 dB stopband), polyphase.
//!
//! A half-band filter of length N = 4L + 3 has every other tap equal to
//! zero except the centre (0.5), so:
//! - upsampling: the odd output is a pure delay of the input, the even
//!   output is a (2L + 2)-tap convolution;
//! - downsampling: one (2L + 2)-tap convolution plus half a delayed sample.
//!
//! The total latency is padded at the top rate to an integer number of base
//! samples, so the dry path of the blend can be aligned exactly.

/// Taps per stage, from the base rate up: stage 1 is the steepest (it
/// protects the audio band), higher stages only remove images far away.
const STAGE_L: [usize; 3] = [10, 5, 3];
const KAISER_BETA: f64 = 7.86; // ≈ 80 dB

fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let q = x * x / 4.0;
    for k in 1..64 {
        term *= q / (k * k) as f64;
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

/// Even-index taps h[0], h[2], … h[4L+2] of a half-band filter of length
/// 4L + 3, normalised so they sum to 0.5 (unity DC gain overall).
pub fn halfband_even_taps(l: usize) -> Vec<f64> {
    let n = 4 * l + 3;
    let m = (n - 1) as f64 / 2.0;
    let i0b = bessel_i0(KAISER_BETA);
    let mut even: Vec<f64> = (0..n)
        .step_by(2)
        .map(|i| {
            let t = (i as f64 - m) / 2.0;
            let sinc = (std::f64::consts::PI * t).sin() / (std::f64::consts::PI * t);
            let r = (i as f64 - m) / m;
            let w = bessel_i0(KAISER_BETA * (1.0 - r * r).max(0.0).sqrt()) / i0b;
            0.5 * sinc * w
        })
        .collect();
    let s: f64 = even.iter().sum();
    even.iter_mut().for_each(|v| *v *= 0.5 / s);
    even
}

/// History of the last `taps` inputs, stored twice for contiguous reads.
#[derive(Clone, Debug)]
struct History {
    buf: Vec<f32>,
    n: usize,
    pos: usize,
}

impl History {
    fn new(n: usize) -> Self {
        Self {
            buf: vec![0.0; 2 * n],
            n,
            pos: 0,
        }
    }

    /// Push `x`; returns the window, oldest first, newest last.
    #[inline]
    fn push(&mut self, x: f32) -> &[f32] {
        self.buf[self.pos] = x;
        self.buf[self.pos + self.n] = x;
        self.pos = (self.pos + 1) % self.n;
        &self.buf[self.pos..self.pos + self.n]
    }

    /// Value pushed `k` pushes ago (0 = newest), after a push.
    #[inline]
    fn ago(&self, k: usize) -> f32 {
        self.buf[self.pos + self.n - 1 - k]
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.pos = 0;
    }
}

#[derive(Clone, Debug)]
struct Stage {
    /// Even taps reversed (newest sample multiplies `taps_rev[last]`).
    taps_rev: Vec<f32>,
    l: usize,
    up: History,
    down_even: History,
    down_odd: History,
}

impl Stage {
    fn new(l: usize) -> Self {
        let mut t: Vec<f32> = halfband_even_taps(l).iter().map(|&v| v as f32).collect();
        t.reverse();
        let n = t.len();
        Self {
            taps_rev: t,
            l,
            up: History::new(n),
            down_even: History::new(n),
            down_odd: History::new(l + 2),
        }
    }

    /// Group delay of one filter, in samples of this stage's (high) rate.
    fn delay(&self) -> usize {
        2 * self.l + 1
    }

    #[inline]
    fn dot(taps: &[f32], w: &[f32]) -> f32 {
        // Newest sample last in `w`; taps reversed so h[0] meets the newest.
        let mut acc = 0.0f32;
        for (a, b) in taps.iter().zip(w) {
            acc += a * b;
        }
        acc
    }

    /// One input sample → two output samples.
    #[inline]
    fn up(&mut self, x: f32) -> [f32; 2] {
        let w = self.up.push(x);
        let even = 2.0 * Self::dot(&self.taps_rev, w);
        let odd = self.up.ago(self.l);
        [even, odd]
    }

    /// Two input samples → one output sample.
    #[inline]
    fn down(&mut self, v: [f32; 2]) -> f32 {
        let w = self.down_even.push(v[0]);
        let a = Self::dot(&self.taps_rev, w);
        self.down_odd.push(v[1]);
        a + 0.5 * self.down_odd.ago(self.l + 1)
    }

    fn reset(&mut self) {
        self.up.reset();
        self.down_even.reset();
        self.down_odd.reset();
    }
}

/// Cascade for one factor. Buffers are allocated in [`Oversampler::new`].
#[derive(Clone, Debug)]
pub struct Oversampler {
    factor: usize,
    stages: Vec<Stage>,
    pad: Vec<f32>,
    pad_pos: usize,
    latency: usize,
    scratch: Vec<f32>,
}

impl Oversampler {
    /// `factor` ∈ {1, 2, 4, 8}; `max_block` base samples per call.
    pub fn new(factor: usize, max_block: usize) -> Self {
        let k = match factor {
            1 => 0,
            2 => 1,
            4 => 2,
            8 => 3,
            _ => panic!("unsupported oversampling factor {factor}"),
        };
        let stages: Vec<Stage> = STAGE_L[..k].iter().map(|&l| Stage::new(l)).collect();
        // Total delay at the top rate: each stage delays twice (up + down)
        // by its own group delay, scaled to the top rate.
        let total: usize = stages
            .iter()
            .enumerate()
            .map(|(i, s)| 2 * s.delay() * (factor >> (i + 1)))
            .sum();
        let pad = (factor - total % factor) % factor;
        Self {
            factor,
            stages,
            pad: vec![0.0; pad + 1],
            pad_pos: 0,
            latency: (total + pad) / factor,
            scratch: vec![0.0; max_block * factor],
        }
    }

    pub fn factor(&self) -> usize {
        self.factor
    }

    /// Latency in base-rate samples (integer by construction).
    pub fn latency(&self) -> usize {
        self.latency
    }

    pub fn reset(&mut self) {
        self.stages.iter_mut().for_each(Stage::reset);
        self.pad.fill(0.0);
        self.pad_pos = 0;
    }

    /// Upsample `input` into `out` (len = input.len() × factor).
    pub fn up(&mut self, input: &[f32], out: &mut [f32]) {
        let n = input.len();
        debug_assert!(out.len() >= n * self.factor);
        out[..n].copy_from_slice(input);
        let mut len = n;
        for s in &mut self.stages {
            // Expand in place from the end so nothing is overwritten early.
            self.scratch[..len].copy_from_slice(&out[..len]);
            for i in 0..len {
                let [a, b] = s.up(self.scratch[i]);
                out[2 * i] = a;
                out[2 * i + 1] = b;
            }
            len *= 2;
        }
        // Integer-latency padding at the top rate.
        let p = self.pad.len();
        if p > 1 {
            for x in &mut out[..len] {
                self.pad[self.pad_pos] = *x;
                self.pad_pos = (self.pad_pos + 1) % p;
                *x = self.pad[self.pad_pos];
            }
        }
    }

    /// Downsample `input` (len = out.len() × factor) into `out`.
    pub fn down(&mut self, input: &mut [f32], out: &mut [f32]) {
        let mut len = out.len() * self.factor;
        for s in self.stages.iter_mut().rev() {
            let half = len / 2;
            for i in 0..half {
                let v = [input[2 * i], input[2 * i + 1]];
                input[i] = s.down(v);
            }
            len = half;
        }
        out.copy_from_slice(&input[..out.len()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halfband_shape() {
        let t = halfband_even_taps(10);
        assert_eq!(t.len(), 22);
        assert!((t.iter().sum::<f64>() - 0.5).abs() < 1e-12);
        // Symmetric.
        for i in 0..t.len() {
            assert!((t[i] - t[t.len() - 1 - i]).abs() < 1e-12);
        }
    }

    #[test]
    fn identity_round_trip_with_integer_latency() {
        for f in [1usize, 2, 4, 8] {
            let mut o = Oversampler::new(f, 256);
            let lat = o.latency();
            let mut input = vec![0.0f32; 256];
            input[10] = 1.0;
            let mut hi = vec![0.0; 256 * f];
            let mut out = vec![0.0; 256];
            o.up(&input, &mut hi);
            o.down(&mut hi, &mut out);
            let peak = out
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
                .unwrap()
                .0;
            assert_eq!(peak, 10 + lat, "factor {f}");
            assert!(out[peak] > 0.95, "factor {f}: {}", out[peak]);
            // A low sine survives unchanged (delayed).
            let mut o = Oversampler::new(f, 256);
            let mut err = 0.0f32;
            let mut prev: Vec<f32> = vec![];
            for b in 0..20 {
                let x: Vec<f32> = (0..256)
                    .map(|i| {
                        (2.0 * std::f32::consts::PI * 1000.0 * (b * 256 + i) as f32 / 48000.0).sin()
                    })
                    .collect();
                o.up(&x, &mut hi);
                o.down(&mut hi, &mut out);
                prev.extend_from_slice(&x);
                if b > 2 {
                    for (i, o) in out.iter().enumerate().take(256) {
                        let src = b * 256 + i - lat;
                        err = err.max((o - prev[src]).abs());
                    }
                }
            }
            assert!(err < 2e-3, "factor {f}: err {err}");
        }
    }

    #[test]
    fn latencies_are_small() {
        let l: Vec<usize> = [1, 2, 4, 8]
            .map(|f| Oversampler::new(f, 64).latency())
            .into();
        assert_eq!(l[0], 0);
        assert!(l.iter().all(|&x| x <= 32), "{l:?}");
    }
}
