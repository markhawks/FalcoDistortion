// SPDX-License-Identifier: AGPL-3.0-or-later
//! Persistence (XDG): `~/.config/falcodistortion/settings` (routing, theme,
//! latency request, current sound) and `~/.config/falcodistortion/presets/`
//! (user presets, one `.preset` file each). Text `key = value`, atomic
//! writes (temporary file + rename).
use falco_distortion_dsp::curve::Curve;
use falco_distortion_dsp::params::{ALL, ParamSet};
use falco_distortion_dsp::preset::{self, Preset};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("falcodistortion")
}

pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LatencyRequest {
    Q128,
    Q256,
    /// No request: follow the graph (other apps decide the quantum).
    Graph,
}

impl LatencyRequest {
    pub fn key(self) -> &'static str {
        match self {
            Self::Q128 => "128",
            Self::Q256 => "256",
            Self::Graph => "graph",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "128" => Some(Self::Q128),
            "256" => Some(Self::Q256),
            "graph" => Some(Self::Graph),
            _ => None,
        }
    }

    /// `node.latency` value (the graph rate is the reference, 48 kHz).
    pub fn property(self) -> Option<String> {
        match self {
            Self::Q128 => Some("128/48000".into()),
            Self::Q256 => Some("256/48000".into()),
            Self::Graph => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Capture channel key `node.name#POSITION`.
    pub input: Option<String>,
    /// Playback device `node.name`.
    pub output: Option<String>,
    pub latency: LatencyRequest,
    pub theme: String,
    /// Name of the preset the current sound came from.
    pub preset: Option<String>,
    pub sound: ParamSet,
    pub last_wav: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            input: None,
            output: None,
            latency: LatencyRequest::Graph,
            theme: "falco-studio".into(),
            preset: None,
            sound: ParamSet::default(),
            last_wav: None,
        }
    }
}

fn parse_kv(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

impl Settings {
    pub fn path() -> PathBuf {
        config_dir().join("settings")
    }

    pub fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let kv = parse_kv(&text);
        let mut s = Self::default();
        let get = |k: &str| kv.get(k).filter(|v| !v.is_empty()).cloned();
        s.input = get("input");
        s.output = get("output");
        if let Some(l) = get("latency").as_deref().and_then(LatencyRequest::parse) {
            s.latency = l;
        }
        if let Some(t) = get("theme") {
            s.theme = t;
        }
        s.preset = get("preset");
        s.last_wav = get("last_wav").map(PathBuf::from);
        for p in ALL {
            if let Some(v) = kv
                .get(&format!("sound.{}", p.spec().key))
                .and_then(|v| v.parse::<f32>().ok())
            {
                s.sound.set(p, v);
            }
        }
        if let Some(c) = kv.get("sound.curve").and_then(|t| Curve::from_text(t)) {
            s.sound.curve = c;
        }
        s
    }

    pub fn to_text(&self) -> String {
        let mut o = String::from("# Falco Distortion settings\n");
        let opt = |v: &Option<String>| v.clone().unwrap_or_default();
        o += &format!("input = {}\n", opt(&self.input));
        o += &format!("output = {}\n", opt(&self.output));
        o += &format!("latency = {}\n", self.latency.key());
        o += &format!("theme = {}\n", self.theme);
        o += &format!("preset = {}\n", opt(&self.preset));
        o += &format!(
            "last_wav = {}\n",
            self.last_wav
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default()
        );
        for p in ALL {
            o += &format!("sound.{} = {}\n", p.spec().key, self.sound.get(p));
        }
        o += &format!("sound.curve = {}\n", self.sound.curve.to_text());
        o
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        write_atomic(path, &self.to_text())
    }
}

/// Factory presets plus the user's, factory first.
pub struct PresetStore {
    dir: PathBuf,
    pub list: Vec<Preset>,
}

impl PresetStore {
    pub fn open(dir: PathBuf) -> Self {
        let mut s = Self { dir, list: vec![] };
        s.reload();
        s
    }

    pub fn default_dir() -> PathBuf {
        config_dir().join("presets")
    }

    pub fn reload(&mut self) {
        let mut user: Vec<Preset> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "preset"))
            .filter_map(|p| Preset::from_text(&std::fs::read_to_string(p).ok()?))
            .collect();
        user.sort_by_key(|p| p.name.to_lowercase());
        self.list = preset::factory();
        let factory_names: Vec<String> = self.list.iter().map(|p| p.name.clone()).collect();
        for p in user {
            if !factory_names.contains(&p.name) {
                self.list.push(p);
            }
        }
    }

    pub fn find(&self, name: &str) -> Option<&Preset> {
        self.list.iter().find(|p| p.name == name)
    }

    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.list.iter().position(|p| p.name == name)
    }

    pub fn is_factory(&self, name: &str) -> bool {
        self.find(name).is_some_and(|p| p.factory)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{}.preset", preset::slug(name)))
    }

    /// Save (or overwrite) a user preset. Factory names are refused.
    pub fn save(&mut self, name: &str, sound: &ParamSet) -> Result<String, String> {
        let name = preset::clean_name(name);
        if self.is_factory(&name) {
            return Err(format!("\"{name}\" is a factory preset"));
        }
        // Another user preset may share the slug with a different name.
        let path = self.file(&name);
        let p = Preset {
            name: name.clone(),
            settings: sound.clone(),
            factory: false,
        };
        write_atomic(&path, &p.to_text()).map_err(|e| format!("{}: {e}", path.display()))?;
        self.reload();
        Ok(name)
    }

    pub fn delete(&mut self, name: &str) -> Result<(), String> {
        if self.is_factory(name) {
            return Err(format!("\"{name}\" is a factory preset"));
        }
        let path = self.file(name);
        std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        self.reload();
        Ok(())
    }

    /// Does the sound differ from the named preset (unsaved edits)?
    pub fn modified(&self, name: Option<&str>, sound: &ParamSet) -> bool {
        match name.and_then(|n| self.find(n)) {
            Some(p) => {
                ALL.iter()
                    .any(|&q| (p.settings.get(q) - sound.get(q)).abs() > 1e-3)
                    || p.settings.curve != sound.curve
            }
            None => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use falco_distortion_dsp::params::Param;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("falcodist-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn settings_round_trip() {
        let d = tmp("settings");
        let p = d.join("settings");
        let mut s = Settings {
            input: Some("alsa_input.x#FL".into()),
            output: Some("alsa_output.y".into()),
            latency: LatencyRequest::Q256,
            theme: "hellfire".into(),
            preset: Some("Doom Bass".into()),
            ..Settings::default()
        };
        s.sound.set(Param::Gain, 3.5);
        s.sound.curve = Curve::shape(falco_distortion_dsp::curve::Shape::Fold);
        s.save(&p).unwrap();
        assert_eq!(Settings::load(&p), s);
        assert_eq!(Settings::load(&d.join("missing")), Settings::default());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn user_presets_save_list_delete() {
        let d = tmp("presets");
        let mut store = PresetStore::open(d.clone());
        let n = store.list.len();
        let mut sound = ParamSet::default();
        sound.set(Param::Gain, 9.9);
        let name = store.save("My Fuzz", &sound).unwrap();
        assert_eq!(store.list.len(), n + 1);
        assert!(!store.modified(Some(&name), &sound));
        sound.set(Param::Gain, 1.0);
        assert!(store.modified(Some(&name), &sound));
        assert!(store.save("Classic Muff", &sound).is_err());
        assert!(store.delete("Classic Muff").is_err());
        store.delete(&name).unwrap();
        assert_eq!(store.list.len(), n);
        let _ = std::fs::remove_dir_all(&d);
    }
}
