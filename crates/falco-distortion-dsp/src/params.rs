// SPDX-License-Identifier: AGPL-3.0-or-later
//! Parameters of the pedal: identity, range, taper, default, and the shared
//! [`Controls`] that the GUI writes and the audio thread reads (atomics only,
//! no lock, no allocation).
use crate::curve::{Curve, CurveTable};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Every user parameter. The order is the storage order of [`ParamSet`] and
/// of [`Controls`]; append only, never reorder (saved sessions use the key).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Param {
    Input,
    Gain,
    Tone,
    Attack,
    Blend,
    Volume,
    Bass,
    Mid,
    MidFreq,
    Treble,
    Presence,
    Gate,
    XoverFreq,
    Xover,
    Oversampling,
    Model,
}

pub const PARAM_COUNT: usize = 16;

pub const ALL: [Param; PARAM_COUNT] = [
    Param::Input,
    Param::Gain,
    Param::Tone,
    Param::Attack,
    Param::Blend,
    Param::Volume,
    Param::Bass,
    Param::Mid,
    Param::MidFreq,
    Param::Treble,
    Param::Presence,
    Param::Gate,
    Param::XoverFreq,
    Param::Xover,
    Param::Oversampling,
    Param::Model,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Db,
    /// 0..10 like a pedal knob.
    Dial,
    Percent,
    Hz,
    /// On/off or a choice index.
    Choice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taper {
    Linear,
    /// Logarithmic (frequencies).
    Log,
    /// Integer steps.
    Stepped,
}

#[derive(Clone, Copy, Debug)]
pub struct Spec {
    /// Stable key used in presets and settings.
    pub key: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub unit: Unit,
    pub taper: Taper,
}

/// Gate threshold at or below this value means "gate off".
pub const GATE_OFF_DB: f32 = -90.0;
/// Oversampling factors selectable by [`Param::Oversampling`].
pub const OVERSAMPLING: [usize; 4] = [1, 2, 4, 8];

impl Param {
    pub fn index(self) -> usize {
        self as usize
    }

    pub fn spec(self) -> Spec {
        use Taper::*;
        use Unit::*;
        let s = |key, min, max, default, unit, taper| Spec {
            key,
            min,
            max,
            default,
            unit,
            taper,
        };
        match self {
            Param::Input => s("input", -12.0, 24.0, 0.0, Db, Linear),
            Param::Gain => s("gain", 0.0, 10.0, 6.0, Dial, Linear),
            Param::Tone => s("tone", 0.0, 10.0, 5.0, Dial, Linear),
            Param::Attack => s("attack", -6.0, 12.0, 0.0, Db, Linear),
            Param::Blend => s("blend", 0.0, 100.0, 100.0, Percent, Linear),
            Param::Volume => s("volume", -36.0, 12.0, 0.0, Db, Linear),
            Param::Bass => s("bass", -12.0, 12.0, 0.0, Db, Linear),
            Param::Mid => s("mid", -12.0, 12.0, 0.0, Db, Linear),
            Param::MidFreq => s("mid_freq", 150.0, 3000.0, 700.0, Hz, Log),
            Param::Treble => s("treble", -12.0, 12.0, 0.0, Db, Linear),
            Param::Presence => s("presence", -12.0, 12.0, 0.0, Db, Linear),
            Param::Gate => s("gate", GATE_OFF_DB, -30.0, GATE_OFF_DB, Db, Linear),
            Param::XoverFreq => s("xover_freq", 40.0, 500.0, 150.0, Hz, Log),
            Param::Xover => s("xover", 0.0, 1.0, 0.0, Choice, Stepped),
            Param::Oversampling => s("oversampling", 0.0, 3.0, 2.0, Choice, Stepped),
            Param::Model => s("model", 0.0, 0.0, 0.0, Choice, Stepped),
        }
    }

    pub fn from_key(key: &str) -> Option<Param> {
        ALL.into_iter().find(|p| p.spec().key == key)
    }

    /// Clamp (and round stepped values) into the legal range.
    pub fn clamp(self, v: f32) -> f32 {
        let s = self.spec();
        if !v.is_finite() {
            return s.default;
        }
        let v = v.clamp(s.min, s.max);
        if s.taper == Taper::Stepped {
            v.round()
        } else {
            v
        }
    }

    /// Value → knob position 0..1.
    pub fn to_norm(self, v: f32) -> f32 {
        let s = self.spec();
        if s.max <= s.min {
            return 0.0;
        }
        let v = self.clamp(v);
        match s.taper {
            Taper::Log => (v / s.min).ln() / (s.max / s.min).ln(),
            _ => (v - s.min) / (s.max - s.min),
        }
    }

    /// Knob position 0..1 → value.
    pub fn from_norm(self, n: f32) -> f32 {
        let s = self.spec();
        let n = n.clamp(0.0, 1.0);
        let v = match s.taper {
            Taper::Log => s.min * (s.max / s.min).powf(n),
            _ => s.min + n * (s.max - s.min),
        };
        self.clamp(v)
    }
}

pub fn db_to_lin(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn lin_to_db(lin: f32) -> f32 {
    20.0 * lin.max(1e-12).log10()
}

/// A full pedal setting: every parameter plus the shaper curve. This is what
/// presets store (the footswitch state is not part of it).
#[derive(Clone, Debug, PartialEq)]
pub struct ParamSet {
    pub values: [f32; PARAM_COUNT],
    pub curve: Curve,
}

impl Default for ParamSet {
    fn default() -> Self {
        Self {
            values: ALL.map(|p| p.spec().default),
            curve: Curve::identity(),
        }
    }
}

impl ParamSet {
    pub fn get(&self, p: Param) -> f32 {
        self.values[p.index()]
    }

    pub fn set(&mut self, p: Param, v: f32) {
        self.values[p.index()] = p.clamp(v);
    }

    pub fn with(mut self, p: Param, v: f32) -> Self {
        self.set(p, v);
        self
    }

    pub fn oversampling(&self) -> usize {
        OVERSAMPLING[self.get(Param::Oversampling) as usize]
    }
}

/// Shared between the GUI (writer) and the audio thread (reader).
pub struct Controls {
    values: [AtomicU32; PARAM_COUNT],
    engaged: AtomicBool,
    pub curve: CurveTable,
}

impl Default for Controls {
    fn default() -> Self {
        let c = Self {
            values: std::array::from_fn(|_| AtomicU32::new(0)),
            engaged: AtomicBool::new(false),
            curve: CurveTable::default(),
        };
        c.apply(&ParamSet::default());
        c
    }
}

impl Controls {
    pub fn get(&self, p: Param) -> f32 {
        f32::from_bits(self.values[p.index()].load(Ordering::Acquire))
    }

    pub fn set(&self, p: Param, v: f32) {
        self.values[p.index()].store(p.clamp(v).to_bits(), Ordering::Release);
    }

    /// Every value in one read (audio thread: once per block).
    pub fn snapshot(&self) -> [f32; PARAM_COUNT] {
        std::array::from_fn(|i| f32::from_bits(self.values[i].load(Ordering::Acquire)))
    }

    /// Load a whole setting (preset recall). GUI thread.
    pub fn apply(&self, s: &ParamSet) {
        for p in ALL {
            self.set(p, s.get(p));
        }
        self.curve.publish(&s.curve);
    }

    pub fn engaged(&self) -> bool {
        self.engaged.load(Ordering::Acquire)
    }

    pub fn set_engaged(&self, on: bool) {
        self.engaged.store(on, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_unique_and_ordered() {
        for (i, p) in ALL.iter().enumerate() {
            assert_eq!(p.index(), i);
            assert_eq!(Param::from_key(p.spec().key), Some(*p));
        }
        assert_eq!(Param::from_key("nope"), None);
    }

    #[test]
    fn norm_round_trip() {
        for p in ALL {
            let s = p.spec();
            for n in [0.0, 0.25, 0.5, 1.0] {
                let v = p.from_norm(n);
                assert!(v >= s.min && v <= s.max, "{p:?}");
                if s.taper != Taper::Stepped && s.max > s.min {
                    assert!((p.to_norm(v) - n).abs() < 1e-4, "{p:?} {n}");
                }
            }
        }
        assert!((Param::MidFreq.from_norm(0.5) - (150.0f32 * 3000.0).sqrt()).abs() < 0.5);
    }

    #[test]
    fn clamps_and_rounds() {
        assert_eq!(Param::Gain.clamp(42.0), 10.0);
        assert_eq!(Param::Oversampling.clamp(1.6), 2.0);
        assert_eq!(Param::Volume.clamp(f32::NAN), 0.0);
    }
}
