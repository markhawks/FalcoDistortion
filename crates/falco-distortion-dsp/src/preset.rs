// SPDX-License-Identifier: AGPL-3.0-or-later
//! Presets: a name and a full [`ParamSet`] (every knob, switch and the
//! shaper curve). Text format, one `key = value` per line:
//!
//! ```text
//! # Falco Distortion preset
//! format = 1
//! name = Doom Bass
//! gain = 8
//! curve = -1.0000:-1.0000 0.0000:0.0000 1.0000:1.0000
//! ```
//!
//! Unknown keys are ignored, missing keys take the default, values are
//! clamped: an old or hand-edited file never breaks the pedal.
use crate::curve::{Curve, Shape};
use crate::params::{ALL, Param, ParamSet};

pub const FORMAT: u32 = 1;
pub const MAX_NAME: usize = 40;

#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub name: String,
    pub settings: ParamSet,
    pub factory: bool,
}

/// Printable name, at most [`MAX_NAME`] characters, never empty.
pub fn clean_name(s: &str) -> String {
    let n: String = s
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect();
    let n = n.trim().to_string();
    if n.is_empty() { "Untitled".into() } else { n }
}

/// File name for a preset name: lowercase ASCII, digits and dashes.
pub fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
        } else if !s.ends_with('-') {
            s.push('-');
        }
    }
    let s = s.trim_matches('-').to_string();
    if s.is_empty() { "preset".into() } else { s }
}

impl Preset {
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "# Falco Distortion preset\nformat = {FORMAT}\nname = {}\n",
            clean_name(&self.name)
        );
        for p in ALL {
            out.push_str(&format!("{} = {}\n", p.spec().key, self.settings.get(p)));
        }
        out.push_str(&format!("curve = {}\n", self.settings.curve.to_text()));
        out
    }

    pub fn from_text(text: &str) -> Option<Preset> {
        let mut settings = ParamSet::default();
        let mut name = None;
        let mut format_ok = false;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            match k {
                "format" => format_ok = v.parse::<u32>().is_ok_and(|f| f <= FORMAT),
                "name" => name = Some(clean_name(v)),
                "curve" => {
                    if let Some(c) = Curve::from_text(v) {
                        settings.curve = c;
                    }
                }
                _ => {
                    if let (Some(p), Ok(x)) = (Param::from_key(k), v.parse::<f32>()) {
                        settings.set(p, x);
                    }
                }
            }
        }
        if !format_ok {
            return None;
        }
        Some(Preset {
            name: name?,
            settings,
            factory: false,
        })
    }
}

fn set(pairs: &[(Param, f32)], curve: Curve) -> ParamSet {
    let mut s = ParamSet::default();
    for &(p, v) in pairs {
        s.set(p, v);
    }
    s.curve = curve;
    s
}

/// Factory presets. Each one is a distinct sound (checked by a test that
/// renders them and compares the outputs).
pub fn factory() -> Vec<Preset> {
    use Param::*;
    let id = Curve::identity;
    let list: Vec<(&str, ParamSet)> = vec![
        ("Classic Muff", set(&[(Gain, 7.0), (Tone, 5.0)], id())),
        (
            "Velvet Low Gain",
            set(
                &[
                    (Gain, 2.5),
                    (Tone, 6.0),
                    (Attack, -3.0),
                    (Bass, 2.0),
                    (Treble, -2.0),
                ],
                id(),
            ),
        ),
        (
            "Scooped Lead",
            set(
                &[
                    (Gain, 9.0),
                    (Tone, 6.5),
                    (Mid, -6.0),
                    (MidFreq, 600.0),
                    (Treble, 3.0),
                    (Presence, 4.0),
                    (Gate, -65.0),
                ],
                id(),
            ),
        ),
        (
            "Doom Bass",
            set(
                &[
                    (Gain, 8.0),
                    (Tone, 3.0),
                    (Xover, 1.0),
                    (XoverFreq, 120.0),
                    (Bass, 4.0),
                    (Mid, 3.0),
                    (MidFreq, 800.0),
                    (Presence, -3.0),
                    (Gate, -70.0),
                ],
                id(),
            ),
        ),
        (
            "Bass Blend Growl",
            set(
                &[
                    (Gain, 6.5),
                    (Tone, 5.5),
                    (Blend, 55.0),
                    (Mid, 5.0),
                    (MidFreq, 1200.0),
                    (Attack, 4.0),
                ],
                id(),
            ),
        ),
        (
            "Crossover Grind",
            set(
                &[
                    (Gain, 9.5),
                    (Tone, 6.0),
                    (Xover, 1.0),
                    (XoverFreq, 250.0),
                    (Attack, 6.0),
                    (Presence, 6.0),
                    (Blend, 85.0),
                ],
                id(),
            ),
        ),
        (
            "Gated Riff",
            set(&[(Gain, 9.0), (Gate, -50.0), (Mid, 2.0)], id()),
        ),
        (
            "Starved Sputter",
            set(&[(Gain, 8.0), (Tone, 4.0)], Curve::shape(Shape::DeadZone)),
        ),
        (
            "Octave Fold",
            set(
                &[(Gain, 5.0), (Tone, 7.0), (Attack, 3.0)],
                Curve::shape(Shape::Fold),
            ),
        ),
        (
            "Hellfire",
            set(
                &[
                    (Gain, 10.0),
                    (Attack, 9.0),
                    (Tone, 7.0),
                    (Presence, 6.0),
                    (Treble, 2.0),
                    (Gate, -60.0),
                ],
                Curve::shape(Shape::Asymmetric),
            ),
        ),
        (
            "Space Pirate",
            set(
                &[
                    (Gain, 8.5),
                    (Tone, 4.5),
                    (Mid, 4.0),
                    (MidFreq, 450.0),
                    (Blend, 90.0),
                    (Bass, 3.0),
                    (Presence, 2.0),
                ],
                Curve::shape(Shape::Soft),
            ),
        ),
    ];
    list.into_iter()
        .map(|(name, settings)| Preset {
            name: name.into(),
            settings,
            factory: true,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_round_trip() {
        for p in factory() {
            let back = Preset::from_text(&p.to_text()).unwrap();
            assert_eq!(back.name, p.name);
            for q in ALL {
                assert!((back.settings.get(q) - p.settings.get(q)).abs() < 1e-4);
            }
            assert_eq!(
                back.settings.curve.points().len(),
                p.settings.curve.points().len()
            );
        }
    }

    #[test]
    fn tolerant_parsing() {
        let p =
            Preset::from_text("format = 1\nname = X\ngain = 99\nfoo = 3\ntone = abc\n").unwrap();
        assert_eq!(p.settings.get(Param::Gain), 10.0);
        assert_eq!(p.settings.get(Param::Tone), 5.0);
        assert!(Preset::from_text("name = no format").is_none());
        assert!(Preset::from_text("format = 99\nname = future").is_none());
    }

    #[test]
    fn names() {
        assert_eq!(slug("Doom Bass #2!"), "doom-bass-2");
        assert_eq!(slug("???"), "preset");
        assert_eq!(clean_name("  "), "Untitled");
        assert_eq!(clean_name(&"x".repeat(80)).len(), MAX_NAME);
        let n: Vec<String> = factory().into_iter().map(|p| p.name).collect();
        let mut d = n.clone();
        d.dedup();
        assert_eq!(n, d);
    }
}
