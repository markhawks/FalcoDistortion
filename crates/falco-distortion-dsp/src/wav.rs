// SPDX-License-Identifier: AGPL-3.0-or-later
//! Minimal WAV reader/writer (RIFF/WAVE): PCM 8/16/24/32-bit, IEEE float
//! 32/64-bit, WAVE_FORMAT_EXTENSIBLE. Written here to avoid a dependency.
//! Not used on the audio thread.

#[derive(Clone, Debug, PartialEq)]
pub struct Wav {
    pub rate: u32,
    pub channels: u16,
    /// Interleaved samples, −1..1.
    pub samples: Vec<f32>,
}

impl Wav {
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1) as usize
    }

    /// Average of the channels.
    pub fn mono(&self) -> Vec<f32> {
        let c = self.channels.max(1) as usize;
        self.samples
            .chunks_exact(c)
            .map(|f| f.iter().sum::<f32>() / c as f32)
            .collect()
    }
}

fn u16le(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}

fn u32le(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

pub fn parse(b: &[u8]) -> Result<Wav, String> {
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".into());
    }
    let mut pos = 12;
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    let mut data: Option<&[u8]> = None;
    while pos + 8 <= b.len() {
        let id = &b[pos..pos + 4];
        let len = u32le(b, pos + 4).ok_or("truncated chunk")? as usize;
        let body = &b[pos + 8..(pos + 8 + len).min(b.len())];
        match id {
            b"fmt " => {
                let mut tag = u16le(body, 0).ok_or("short fmt")?;
                let ch = u16le(body, 2).ok_or("short fmt")?;
                let rate = u32le(body, 4).ok_or("short fmt")?;
                let bits = u16le(body, 14).ok_or("short fmt")?;
                if tag == 0xFFFE {
                    // Extensible: the sub-format GUID starts with the tag.
                    tag = u16le(body, 24).ok_or("short extensible fmt")?;
                }
                fmt = Some((tag, ch, rate, bits));
            }
            b"data" => data = Some(body),
            _ => {}
        }
        pos += 8 + len + (len & 1);
    }
    let (tag, channels, rate, bits) = fmt.ok_or("missing fmt chunk")?;
    let data = data.ok_or("missing data chunk")?;
    if channels == 0 || rate == 0 {
        return Err("invalid format".into());
    }
    let samples: Vec<f32> = match (tag, bits) {
        (1, 8) => data
            .iter()
            .map(|&v| (f32::from(v) - 128.0) / 128.0)
            .collect(),
        (1, 16) => data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| f32::from(i16::from_le_bytes([c[0], c[1]])) / 32768.0)
            .collect(),
        (1, 24) => data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| (i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) as f32 / 8_388_608.0)
            .collect(),
        (1, 32) => data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f32 / 2_147_483_648.0)
            .collect(),
        (3, 32) => data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect(),
        (3, 64) => data
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| f64::from_le_bytes(*c) as f32)
            .collect(),
        _ => {
            return Err(format!(
                "unsupported WAV encoding (format {tag}, {bits} bit)"
            ));
        }
    };
    let samples = samples
        .into_iter()
        .map(|v| if v.is_finite() { v } else { 0.0 })
        .collect();
    Ok(Wav {
        rate,
        channels,
        samples,
    })
}

pub fn read(path: &std::path::Path) -> Result<Wav, String> {
    let b = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&b)
}

/// 32-bit float WAV.
pub fn encode(w: &Wav) -> Vec<u8> {
    let data_len = (w.samples.len() * 4) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&3u16.to_le_bytes());
    b.extend_from_slice(&w.channels.to_le_bytes());
    b.extend_from_slice(&w.rate.to_le_bytes());
    b.extend_from_slice(&(w.rate * u32::from(w.channels) * 4).to_le_bytes());
    b.extend_from_slice(&(w.channels * 4).to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in &w.samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

pub fn write(path: &std::path::Path, w: &Wav) -> Result<(), String> {
    std::fs::write(path, encode(w)).map_err(|e| format!("{}: {e}", path.display()))
}

/// Windowed-sinc (Lanczos, a = 8) resampling to `to` Hz. Offline only.
pub fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || x.is_empty() {
        return x.to_vec();
    }
    let ratio = f64::from(to) / f64::from(from);
    let n = (x.len() as f64 * ratio).round() as usize;
    let a = 8.0f64;
    // Lowpass when downsampling.
    let scale = ratio.min(1.0);
    let sinc = |t: f64| {
        if t.abs() < 1e-12 {
            1.0
        } else {
            let p = std::f64::consts::PI * t;
            p.sin() / p
        }
    };
    (0..n)
        .map(|i| {
            let c = i as f64 / ratio;
            let half = (a / scale).ceil() as i64;
            let base = c.floor() as i64;
            let mut acc = 0.0;
            let mut norm = 0.0;
            for k in base - half + 1..=base + half {
                if k < 0 || k as usize >= x.len() {
                    continue;
                }
                let t = (c - k as f64) * scale;
                if t.abs() >= a {
                    continue;
                }
                let w = sinc(t) * sinc(t / a);
                acc += w * f64::from(x[k as usize]);
                norm += w;
            }
            if norm.abs() > 1e-9 {
                (acc / norm) as f32
            } else {
                0.0
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcm16(ch: u16, rate: u32, s: &[i16]) -> Vec<u8> {
        let mut b = vec![];
        let dl = (s.len() * 2) as u32;
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + dl).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&ch.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * u32::from(ch) * 2).to_le_bytes());
        b.extend_from_slice(&(ch * 2).to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"LIST");
        b.extend_from_slice(&3u32.to_le_bytes());
        b.extend_from_slice(b"abc\0");
        b.extend_from_slice(b"data");
        b.extend_from_slice(&dl.to_le_bytes());
        for v in s {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b
    }

    #[test]
    fn reads_pcm16_stereo_with_odd_chunk() {
        let w = parse(&pcm16(2, 44_100, &[16384, -16384, 0, 32767])).unwrap();
        assert_eq!(w.rate, 44_100);
        assert_eq!(w.frames(), 2);
        assert_eq!(w.mono(), vec![0.0, 32767.0 / 65536.0]);
    }

    #[test]
    fn float_round_trip() {
        let w = Wav {
            rate: 48_000,
            channels: 1,
            samples: vec![0.5, -0.25, 1.0],
        };
        assert_eq!(parse(&encode(&w)).unwrap(), w);
        assert!(parse(b"nope").is_err());
    }

    #[test]
    fn resample_keeps_a_tone() {
        let x: Vec<f32> = (0..44_100)
            .map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 44_100.0).sin())
            .collect();
        let y = resample(&x, 44_100, 48_000);
        assert_eq!(y.len(), 48_000);
        let err = (1000..47_000)
            .map(|i| {
                (y[i] - (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin()).abs()
            })
            .fold(0.0f32, f32::max);
        assert!(err < 1e-2, "{err}");
    }
}
