// SPDX-License-Identifier: AGPL-3.0-or-later
//! Falco Distortion, standalone: a silicon fuzz (Big Muff Pi family) for
//! guitar and bass on PipeWire. Part of Falco Studio.
mod app;
mod audio;
mod settings;

use falco_distortion_ui::i18n::{self, Lang, tr};
use gtk4::{self as gtk, glib, prelude::*};
use settings::{PresetStore, Settings};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub const APP_ID: &str = "io.github.markhawks.FalcoDistortion";
pub const APP_NAME: &str = "Falco Distortion";
pub const STAGE: &str = "Alpha 1";

#[derive(Debug, PartialEq, Default)]
pub struct Args {
    pub list: bool,
    pub headless: bool,
    pub render: Option<(PathBuf, PathBuf)>,
    pub input: Option<String>,
    pub output: Option<String>,
    pub preset: Option<String>,
    pub engage: bool,
    pub seconds: Option<f64>,
    pub wav: Option<PathBuf>,
    pub size: Option<(i32, i32)>,
    pub snapshot: Option<PathBuf>,
    pub theme: Option<String>,
    pub lang: Option<Lang>,
}

fn usage() -> &'static str {
    tr(
        "\
Usage: falcodistortion [--lang en|it] [--theme falco-studio|space-pirate|hellfire] [--size WxH]
       falcodistortion --list
       falcodistortion --headless --input KEY --output NAME [--preset NAME] [--engage] [--seconds N] [--wav FILE]
       falcodistortion --render IN.wav OUT.wav [--preset NAME]

  (no option)  the pedal: PipeWire input → distortion → PipeWire output
  --list       print capture channels (KEY) and playback devices (NAME)
  --headless   run the pedal without a window (Ctrl+C to stop)
  --input      capture channel, as printed by --list (node.name#POSITION)
  --output     playback device node.name, as printed by --list
  --preset     start from this preset (factory or user)
  --engage     start with the pedal on (default: bypass)
  --seconds    headless: stop after N seconds
  --wav        headless: play this WAV through the pedal instead of the input
  --render     process a WAV file offline (32-bit float output) and report
  --snapshot   development: save the window as PNG and quit",
        "\
Uso: falcodistortion [--lang en|it] [--theme falco-studio|space-pirate|hellfire] [--size LxA]
     falcodistortion --list
     falcodistortion --headless --input CHIAVE --output NOME [--preset NOME] [--engage] [--seconds N] [--wav FILE]
     falcodistortion --render IN.wav OUT.wav [--preset NOME]

  (nessuna)    il pedale: ingresso PipeWire → distorsione → uscita PipeWire
  --list       mostra canali d'ingresso (CHIAVE) e dispositivi d'uscita (NOME)
  --headless   pedale senza finestra (Ctrl+C per fermare)
  --input      canale d'ingresso come mostrato da --list (node.name#POSIZIONE)
  --output     dispositivo d'uscita (node.name) come mostrato da --list
  --preset     parte da questo preset (di fabbrica o utente)
  --engage     parte con il pedale acceso (predefinito: bypass)
  --seconds    headless: si ferma dopo N secondi
  --wav        headless: suona questo WAV nel pedale al posto dell'ingresso
  --render     elabora un file WAV offline (uscita float 32 bit) con resoconto
  --snapshot   sviluppo: salva la finestra in PNG ed esce",
    )
}

fn parse(mut it: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut a = Args::default();
    let need = |what: &str| format!("{what} {}", tr("needs a value", "richiede un valore"));
    while let Some(arg) = it.next() {
        let mut val = |k: &str| it.next().ok_or_else(|| need(k));
        match arg.as_str() {
            "--list" => a.list = true,
            "--headless" => a.headless = true,
            "--engage" => a.engage = true,
            "--render" => {
                let i = val("--render")?;
                let o = val("--render")?;
                a.render = Some((i.into(), o.into()));
            }
            "--input" => a.input = Some(val("--input")?),
            "--output" => a.output = Some(val("--output")?),
            "--preset" => a.preset = Some(val("--preset")?),
            "--wav" => a.wav = Some(val("--wav")?.into()),
            "--snapshot" => a.snapshot = Some(val("--snapshot")?.into()),
            "--theme" => {
                let t = val("--theme")?;
                if !["falco-studio", "space-pirate", "hellfire"].contains(&t.as_str()) {
                    return Err("--theme: falco-studio | space-pirate | hellfire".into());
                }
                a.theme = Some(t);
            }
            "--seconds" => {
                a.seconds = Some(
                    val("--seconds")?
                        .parse::<f64>()
                        .ok()
                        .filter(|s| *s > 0.0)
                        .ok_or("--seconds: N > 0")?,
                )
            }
            "--lang" => {
                a.lang = Some(
                    Lang::parse(&val("--lang")?)
                        .ok_or(tr("--lang: use en or it", "--lang: usare en o it"))?,
                )
            }
            "--size" => {
                let v = val("--size")?;
                let n = |s: &str| s.parse::<i32>().ok().filter(|n| (320..=8000).contains(n));
                a.size = Some(
                    v.split_once('x')
                        .and_then(|(w, h)| Some((n(w)?, n(h)?)))
                        .ok_or("--size: WIDTHxHEIGHT, 320..8000")?,
                );
            }
            "-h" | "--help" => return Err(String::new()),
            other => {
                return Err(format!(
                    "{}: {other}",
                    tr("unknown argument", "argomento sconosciuto")
                ));
            }
        }
    }
    let modes = [a.list, a.headless, a.render.is_some()]
        .iter()
        .filter(|&&m| m)
        .count();
    if modes > 1 {
        return Err(tr(
            "--list, --headless and --render are separate modes",
            "--list, --headless e --render sono modalità distinte",
        )
        .into());
    }
    Ok(a)
}

pub fn pw_options(latency: Option<String>) -> falco_pw_fx::Options {
    falco_pw_fx::Options {
        app_name: APP_NAME.into(),
        app_id: APP_ID.into(),
        node_name: audio::NODE_NAME.into(),
        node_description: APP_NAME.into(),
        latency,
    }
}

/// Starting sound: `--preset`, else the saved session.
fn initial_sound(
    args: &Args,
    saved: &Settings,
    store: &PresetStore,
) -> Result<(falco_distortion_dsp::ParamSet, Option<String>), String> {
    match &args.preset {
        Some(name) => store
            .find(name)
            .map(|p| (p.settings.clone(), Some(p.name.clone())))
            .ok_or_else(|| format!("{}: {name}", tr("unknown preset", "preset sconosciuto"))),
        None => Ok((saved.sound.clone(), saved.preset.clone())),
    }
}

fn list() -> glib::ExitCode {
    let shared = audio::Shared::new(Arc::new(falco_distortion_dsp::Controls::default()));
    let h = falco_pw_fx::spawn(pw_options(None), shared.processor(48_000), None, None);
    let deadline = Instant::now() + Duration::from_millis(1500);
    let mut devices = None;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match h.events.recv_timeout(left) {
            Ok(falco_pw_fx::Event::Devices { inputs, outputs }) => {
                devices = Some((inputs, outputs))
            }
            Ok(falco_pw_fx::Event::Fatal(e)) => {
                eprintln!("PipeWire: {e}");
                return glib::ExitCode::FAILURE;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let (inputs, outputs) = devices.unwrap_or_default();
    println!(
        "{}",
        tr("Inputs (--input KEY):", "Ingressi (--input CHIAVE):")
    );
    for p in &inputs {
        println!("  {:<6} {}  [{}]", p.position, p.description, p.key());
    }
    if inputs.is_empty() {
        println!("  {}", tr("none", "nessuno"));
    }
    println!(
        "{}",
        tr("Outputs (--output NAME):", "Uscite (--output NOME):")
    );
    for o in &outputs {
        println!(
            "  {} ({})  [{}]",
            o.description,
            o.channels.join(" "),
            o.node_name
        );
    }
    if outputs.is_empty() {
        println!("  {}", tr("none", "nessuna"));
    }
    glib::ExitCode::SUCCESS
}

fn render(args: &Args, inp: &Path, outp: &Path) -> glib::ExitCode {
    use falco_distortion_dsp::analysis;
    let store = PresetStore::open(PresetStore::default_dir());
    let saved = Settings::load(&Settings::path());
    let (sound, name) = match initial_sound(args, &saved, &store) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("falcodistortion: {e}");
            return glib::ExitCode::from(2);
        }
    };
    let w = match falco_distortion_dsp::wav::read(inp) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("falcodistortion: {e}");
            return glib::ExitCode::FAILURE;
        }
    };
    let mono = w.mono();
    let start = Instant::now();
    let y = analysis::render(&sound, &mono, w.rate, 128);
    let took = start.elapsed().as_secs_f64();
    let out = falco_distortion_dsp::wav::Wav {
        rate: w.rate,
        channels: 1,
        samples: y.clone(),
    };
    if let Err(e) = falco_distortion_dsp::wav::write(outp, &out) {
        eprintln!("falcodistortion: {e}");
        return glib::ExitCode::FAILURE;
    }
    let db = |v: f64| 20.0 * v.max(1e-12).log10();
    let peak = |x: &[f32]| x.iter().fold(0.0f32, |m, v| m.max(v.abs())) as f64;
    println!(
        "{}: {}",
        tr("Preset", "Preset"),
        name.unwrap_or_else(|| tr("(saved session)", "(sessione salvata)").into())
    );
    println!(
        "{} {} Hz, {} {}, {:.2} s",
        tr("Input:", "Ingresso:"),
        w.rate,
        w.channels,
        tr("ch (mixed to mono)", "can. (mixati in mono)"),
        mono.len() as f64 / f64::from(w.rate)
    );
    println!(
        "  in : peak {:.1} dBFS, RMS {:.1} dBFS",
        db(peak(&mono)),
        db(analysis::rms(&mono))
    );
    println!(
        "  out: peak {:.1} dBFS, RMS {:.1} dBFS",
        db(peak(&y)),
        db(analysis::rms(&y))
    );
    println!(
        "{} {:.1}× {}",
        tr("Speed:", "Velocità:"),
        mono.len() as f64 / f64::from(w.rate) / took,
        tr("real time", "tempo reale")
    );
    println!("→ {}", outp.display());
    glib::ExitCode::SUCCESS
}

fn headless(args: &Args) -> glib::ExitCode {
    let store = PresetStore::open(PresetStore::default_dir());
    let saved = Settings::load(&Settings::path());
    let (sound, name) = match initial_sound(args, &saved, &store) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("falcodistortion: {e}");
            return glib::ExitCode::from(2);
        }
    };
    let controls = Arc::new(falco_distortion_dsp::Controls::default());
    controls.apply(&sound);
    controls.set_engaged(args.engage);
    let shared = audio::Shared::new(controls.clone());
    let mut keeper = audio::PlayerKeeper::default();
    if let Some(w) = &args.wav {
        match audio::read_wav_mono(w, 48_000) {
            Ok((s, _, _)) => {
                keeper.load(&shared.player, s);
                shared.player.playing.store(true, Ordering::Release);
            }
            Err(e) => {
                eprintln!("falcodistortion: {e}");
                return glib::ExitCode::FAILURE;
            }
        }
    }
    let input = args.input.clone().or(saved.input.clone());
    let output = args.output.clone().or(saved.output.clone());
    let h = falco_pw_fx::spawn(
        pw_options(saved.latency.property()),
        shared.processor(48_000),
        input.clone(),
        output.clone(),
    );
    println!(
        "Falco Distortion headless — preset: {} — {}: {} — {}: {} — {}",
        name.as_deref().unwrap_or("-"),
        tr("in", "ingresso"),
        input.as_deref().unwrap_or(tr("manual", "manuale")),
        tr("out", "uscita"),
        output.as_deref().unwrap_or(tr("manual", "manuale")),
        if args.engage { "ON" } else { "BYPASS" }
    );
    // Ctrl+C ends the process: PipeWire removes the node and its links
    // (they are not persistent), nothing is left in the graph.
    let start = Instant::now();
    let mut last_report = Instant::now();
    let t = shared.telemetry.clone();
    loop {
        if args
            .seconds
            .is_some_and(|s| start.elapsed().as_secs_f64() >= s)
        {
            break;
        }
        while let Ok(ev) = h.events.try_recv() {
            match ev {
                falco_pw_fx::Event::Links { input, output } => {
                    println!("links: input {input:?}, output {output:?}")
                }
                falco_pw_fx::Event::Ready(id) => println!("node id {id}"),
                falco_pw_fx::Event::Fatal(e) => {
                    eprintln!("PipeWire: {e}");
                    return glib::ExitCode::FAILURE;
                }
                falco_pw_fx::Event::Devices { .. } => {}
            }
        }
        shared.service(&mut keeper);
        if last_report.elapsed() > Duration::from_secs(1) {
            last_report = Instant::now();
            let db = |v: f32| 20.0 * v.max(1e-9).log10();
            println!(
                "rate {} block {} latency {} os {}x | in {:6.1} dBFS out {:6.1} dBFS | load {:4.1} % | cycles {}",
                t.rate.load(Ordering::Relaxed),
                t.block.load(Ordering::Relaxed),
                t.latency.load(Ordering::Relaxed),
                t.factor.load(Ordering::Relaxed),
                db(falco_distortion_dsp::telemetry::take(&t.in_peak)),
                db(falco_distortion_dsp::telemetry::take(&t.out_peak)),
                audio::take_load(&t) * 100.0,
                shared.cycles.load(Ordering::Relaxed),
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(h);
    glib::ExitCode::SUCCESS
}

fn main() -> glib::ExitCode {
    i18n::set(i18n::from_config());
    let args = match parse(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(e) if e.is_empty() => {
            println!("{}", usage());
            return glib::ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("falcodistortion: {e}\n\n{}", usage());
            return glib::ExitCode::from(2);
        }
    };
    if let Some(l) = args.lang {
        i18n::set(l);
    }
    if args.list {
        return list();
    }
    if let Some((i, o)) = &args.render {
        return render(&args, i, o);
    }
    if args.headless {
        return headless(&args);
    }
    let args = Rc::new(args);
    let app = gtk::Application::builder()
        .application_id(APP_ID)
        .flags(gtk::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.connect_activate(move |app| {
        gtk::Window::set_default_icon_name(APP_ID);
        app::build(app, &args);
    });
    app.run_with_args(&["falcodistortion"])
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(s: &str) -> Result<Args, String> {
        parse(s.split_whitespace().map(String::from))
    }

    #[test]
    fn arguments() {
        assert_eq!(p("").unwrap(), Args::default());
        let a = p("--headless --input a#FL --output b --engage --seconds 2").unwrap();
        assert!(a.headless && a.engage);
        assert_eq!(a.input.as_deref(), Some("a#FL"));
        assert_eq!(a.seconds, Some(2.0));
        assert!(p("--list --headless").is_err());
        assert!(p("--render a.wav").is_err());
        assert!(p("--theme pink").is_err());
        assert!(p("--size 10x10").is_err());
        assert_eq!(p("--size 1366x768").unwrap().size, Some((1366, 768)));
        assert_eq!(p("--help").unwrap_err(), "");
        assert!(p("--bogus").is_err());
    }
}
