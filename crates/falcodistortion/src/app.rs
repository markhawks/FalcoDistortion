// SPDX-License-Identifier: AGPL-3.0-or-later
//! The standalone window: Studio Dark title bar with routing selectors, the
//! pedal face, a status line. Glue between the face, the engine's
//! `Controls`, PipeWire, presets and settings.
use crate::audio::{self, PlayerKeeper, Shared};
use crate::settings::{LatencyRequest, PresetStore, Settings};
use crate::{APP_NAME, Args, STAGE};
use falco_distortion_dsp::params::ParamSet;
use falco_distortion_dsp::{Controls, preset};
use falco_distortion_ui::i18n::{self, Lang, tr};
use falco_distortion_ui::theme::{self, ThemeKind};
use falco_distortion_ui::{FaceEvent, PedalFace};
use falco_pw_fx::{Cmd, Event, InputPort, OutputDevice, Side};
use gtk4::{self as gtk, gdk, gio, glib, prelude::*};
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

struct App {
    win: gtk::ApplicationWindow,
    face: PedalFace,
    settings: Settings,
    store: PresetStore,
    controls: Arc<Controls>,
    shared: Shared,
    keeper: PlayerKeeper,
    pw: Option<falco_pw_fx::Handle>,
    inputs: Vec<InputPort>,
    outputs: Vec<OutputDevice>,
    input_keys: Vec<Option<String>>,
    input_labels: Vec<String>,
    output_labels: Vec<String>,
    output_keys: Vec<Option<String>>,
    input_dd: gtk::DropDown,
    output_dd: gtk::DropDown,
    input_state: gtk::Label,
    output_state: gtk::Label,
    status: gtk::Label,
    sides: (Side, Side),
    dirty: bool,
    last_save: Instant,
    wav_name: Option<String>,
    fatal: Option<String>,
    devices_seen: bool,
    /// Saved input waiting for the device list (checked for other users).
    pending_input: Option<String>,
    /// No settings file yet: propose a routing once.
    first_run: bool,
    last_cycles: usize,
    stalled_since: Option<Instant>,
}

type Shared_ = Rc<RefCell<App>>;

fn wav_rate(app: &App) -> u32 {
    match app.shared.telemetry.rate.load(Ordering::Acquire) {
        0 => 48_000,
        r => r,
    }
}

fn language_path() -> std::path::PathBuf {
    crate::settings::config_dir().join("language")
}

pub fn build(gapp: &gtk::Application, args: &Args) {
    theme::install();
    let first_run = !Settings::path().exists();
    let settings = Settings::load(&Settings::path());
    let store = PresetStore::open(PresetStore::default_dir());
    let (sound, preset_name) = match args.preset.as_deref().and_then(|n| store.find(n)) {
        Some(p) => (p.settings.clone(), Some(p.name.clone())),
        None => (settings.sound.clone(), settings.preset.clone()),
    };
    let theme_kind = args
        .theme
        .as_deref()
        .or(Some(settings.theme.as_str()))
        .and_then(ThemeKind::parse)
        .unwrap_or(ThemeKind::Studio);
    let controls = Arc::new(Controls::default());
    controls.apply(&sound);
    controls.set_engaged(args.engage);
    let shared = Shared::new(controls.clone());

    let win = gtk::ApplicationWindow::builder()
        .application(gapp)
        .title(APP_NAME)
        .build();
    win.add_css_class("pedal-window");
    let (w, h) = args.size.unwrap_or((1366, 900));
    win.set_default_size(w, h);
    win.set_size_request(800, 560);

    // Face (events go to the App once it exists).
    let slot: Rc<RefCell<Option<Weak<RefCell<App>>>>> = Rc::new(RefCell::new(None));
    let s2 = slot.clone();
    let face = PedalFace::new(
        shared.telemetry.clone(),
        sound.clone(),
        theme_kind,
        move |ev| {
            let app = s2.borrow().as_ref().and_then(Weak::upgrade);
            if let Some(app) = app {
                on_face(&app, ev);
            }
        },
    );

    // Title bar.
    let outer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    outer.add_css_class("top");
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    bar.set_hexpand(true);
    bar.set_margin_start(8);
    outer.append(&bar);
    let controls_box = gtk::WindowControls::new(gtk::PackType::End);
    controls_box.set_valign(gtk::Align::Center);
    outer.append(&controls_box);
    let handle = gtk::WindowHandle::new();
    handle.set_child(Some(&outer));
    win.set_titlebar(Some(&handle));
    bar.append(&about_button());

    let legend = |en: &'static str, it: &'static str| {
        let l = gtk::Label::new(None);
        l.add_css_class("legend");
        i18n::bind(&l, move |w| w.set_text(tr(en, it)));
        l
    };
    let input_dd = route_dropdown();
    let output_dd = route_dropdown();
    let input_state = gtk::Label::new(None);
    input_state.add_css_class("route-state");
    let output_state = gtk::Label::new(None);
    output_state.add_css_class("route-state");
    bar.append(&legend("INPUT", "INGRESSO"));
    bar.append(&input_dd);
    bar.append(&input_state);
    bar.append(&legend("OUTPUT", "USCITA"));
    bar.append(&output_dd);
    bar.append(&output_state);

    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    bar.append(&spacer);
    // Session options live in one popover so the bar fits 1366 px screens.
    let grid = gtk::Grid::new();
    grid.set_row_spacing(8);
    grid.set_column_spacing(12);
    for m in [0, 1, 2, 3] {
        match m {
            0 => grid.set_margin_top(10),
            1 => grid.set_margin_bottom(10),
            2 => grid.set_margin_start(12),
            _ => grid.set_margin_end(12),
        }
    }
    let latency_dd = gtk::DropDown::from_strings(&["128", "256", "graph"]);
    latency_dd.set_selected(match settings.latency {
        LatencyRequest::Q128 => 0,
        LatencyRequest::Q256 => 1,
        LatencyRequest::Graph => 2,
    });
    i18n::bind(&latency_dd, |w| {
        w.set_tooltip_text(Some(tr(
            "Quantum this node requests (node.latency): 128 or 256 samples at 48 kHz, or none (follow the graph). Global PipeWire settings are never changed.",
            "Quantum richiesto da questo nodo (node.latency): 128 o 256 campioni a 48 kHz, oppure nessuna richiesta (segue il grafo). Le impostazioni globali di PipeWire non vengono mai modificate.",
        )))
    });
    let lat_legend = legend("LATENCY", "LATENZA");
    lat_legend.set_xalign(0.0);
    grid.attach(&lat_legend, 0, 0, 1, 1);
    grid.attach(&latency_dd, 1, 0, 1, 1);
    let theme_names: Vec<&str> = ThemeKind::ALL.iter().map(|t| t.name()).collect();
    let theme_dd = gtk::DropDown::from_strings(&theme_names);
    theme_dd.set_selected(
        ThemeKind::ALL
            .iter()
            .position(|t| *t == theme_kind)
            .unwrap_or(0) as u32,
    );
    let theme_legend = legend("THEME", "TEMA");
    theme_legend.set_xalign(0.0);
    grid.attach(&theme_legend, 0, 1, 1, 1);
    grid.attach(&theme_dd, 1, 1, 1, 1);
    let lang_dd = gtk::DropDown::from_strings(&["English", "Italiano"]);
    lang_dd.set_selected(u32::from(i18n::lang() == Lang::It));
    let lang_legend = legend("LANGUAGE", "LINGUA");
    lang_legend.set_xalign(0.0);
    grid.attach(&lang_legend, 0, 2, 1, 1);
    grid.attach(&lang_dd, 1, 2, 1, 1);
    let options = gtk::MenuButton::new();
    options.set_icon_name("open-menu-symbolic");
    options.set_valign(gtk::Align::Center);
    i18n::bind(&options, |w| {
        w.set_tooltip_text(Some(tr(
            "Latency, theme, language",
            "Latenza, tema, lingua",
        )))
    });
    let pop = gtk::Popover::new();
    pop.set_child(Some(&grid));
    options.set_popover(Some(&pop));
    bar.append(&options);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(face.widget());
    let status = gtk::Label::new(None);
    status.set_xalign(0.0);
    status.add_css_class("statusline");
    status.set_ellipsize(gtk::pango::EllipsizeMode::End);
    body.append(&status);
    win.set_child(Some(&body));

    let pw = falco_pw_fx::spawn(
        crate::pw_options(settings.latency.property()),
        shared.processor(48_000),
        // The saved input is linked only once we know nobody else (e.g.
        // Falco Mixer) reads it: see `pending_input`.
        None,
        settings.output.clone(),
    );
    let mut settings = settings;
    settings.preset = preset_name.clone();
    settings.sound = sound;
    let app = Rc::new(RefCell::new(App {
        win: win.clone(),
        face: face.clone(),
        settings,
        store,
        controls,
        shared,
        keeper: PlayerKeeper::default(),
        pw: Some(pw),
        inputs: vec![],
        outputs: vec![],
        input_keys: vec![],
        input_labels: vec![],
        output_labels: vec![],
        output_keys: vec![],
        input_dd: input_dd.clone(),
        output_dd: output_dd.clone(),
        input_state,
        output_state,
        status,
        sides: (Side::Manual, Side::Manual),
        dirty: false,
        last_save: Instant::now(),
        wav_name: None,
        fatal: None,
        devices_seen: false,
        first_run,
        pending_input: None,
        last_cycles: 0,
        stalled_since: None,
    }));
    *slot.borrow_mut() = Some(Rc::downgrade(&app));
    {
        let mut a = app.borrow_mut();
        a.pending_input = a.settings.input.clone();
    }
    {
        let mut a = app.borrow_mut();
        a.face.state().engaged = args.engage;
        refresh_preset(&mut a);
        refresh_routes(&mut a);
    }

    // Selector callbacks (try_borrow: programmatic changes are ignored).
    let a = Rc::downgrade(&app);
    input_dd.connect_selected_notify(move |dd| {
        let Some(app) = a.upgrade() else { return };
        let Ok(mut s) = app.try_borrow_mut() else {
            return;
        };
        let key = s.input_keys.get(dd.selected() as usize).cloned().flatten();
        if key != s.settings.input {
            let users = key
                .as_deref()
                .map(|k| channel_users(&s, k))
                .unwrap_or_default();
            if users.is_empty() {
                set_input(&mut s, key);
            } else {
                // Another program (typically Falco Mixer) reads this channel:
                // ask first. Deferred: never touch the selector from inside
                // its own selection signal (GTK is still using the popup row).
                let w = Rc::downgrade(&app);
                drop(s);
                glib::idle_add_local_once(move || {
                    if let Some(app) = w.upgrade() {
                        confirm_shared_input(&app, key.unwrap_or_default(), users);
                    }
                });
            }
        }
    });
    let a = Rc::downgrade(&app);
    output_dd.connect_selected_notify(move |dd| {
        let Some(app) = a.upgrade() else { return };
        let Ok(mut s) = app.try_borrow_mut() else {
            return;
        };
        let key = s.output_keys.get(dd.selected() as usize).cloned().flatten();
        if key != s.settings.output {
            s.first_run = false;
            s.settings.output = key.clone();
            s.send(Cmd::Output(key));
            s.dirty = true;
            update_status(&mut s);
        }
    });
    let a = Rc::downgrade(&app);
    latency_dd.connect_selected_notify(move |dd| {
        let Some(app) = a.upgrade() else { return };
        let mut s = app.borrow_mut();
        let l = [
            LatencyRequest::Q128,
            LatencyRequest::Q256,
            LatencyRequest::Graph,
        ][dd.selected().min(2) as usize];
        s.settings.latency = l;
        s.send(Cmd::Latency(l.property()));
        s.dirty = true;
    });
    let a = Rc::downgrade(&app);
    theme_dd.connect_selected_notify(move |dd| {
        let Some(app) = a.upgrade() else { return };
        let mut s = app.borrow_mut();
        let t = ThemeKind::ALL
            .get(dd.selected() as usize)
            .copied()
            .unwrap_or(ThemeKind::Studio);
        s.settings.theme = t.key().into();
        {
            let mut f = s.face.state();
            f.theme = t;
            f.invalidate();
        }
        s.face.widget().queue_draw();
        s.dirty = true;
    });
    let a = Rc::downgrade(&app);
    lang_dd.connect_selected_notify(move |dd| {
        let l = if dd.selected() == 1 {
            Lang::It
        } else {
            Lang::En
        };
        let _ = crate::settings::write_atomic(
            &language_path(),
            if l == Lang::It { "it\n" } else { "en\n" },
        );
        i18n::set(l);
        if let Some(app) = a.upgrade() {
            let mut s = app.borrow_mut();
            s.face.state().invalidate();
            refresh_routes(&mut s);
            refresh_preset(&mut s);
        }
    });

    // 30 Hz: telemetry, PipeWire events, housekeeping.
    let a = Rc::downgrade(&app);
    glib::timeout_add_local(Duration::from_millis(33), move || {
        let Some(app) = a.upgrade() else {
            return glib::ControlFlow::Break;
        };
        tick(&app);
        glib::ControlFlow::Continue
    });

    let a = app.clone();
    win.connect_close_request(move |_| {
        let mut s = a.borrow_mut();
        s.save_now();
        // Stop PipeWire first: the node and its links leave the graph.
        s.pw.take();
        glib::Propagation::Proceed
    });

    win.present();
    face.widget().grab_focus();

    if let Some(path) = args.snapshot.clone() {
        let delay = std::env::var("FALCO_SNAPSHOT_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1500);
        let (w, g) = (win.clone(), gapp.clone());
        let tries = std::cell::Cell::new(0);
        glib::timeout_add_local(Duration::from_millis(delay), move || {
            tries.set(tries.get() + 1);
            match theme::save_png(&w, &path) {
                Ok(()) => println!("snapshot saved: {}", path.display()),
                Err(e) if tries.get() < 20 => {
                    eprintln!("snapshot not ready ({e}), retrying");
                    return glib::ControlFlow::Continue;
                }
                Err(e) => eprintln!("snapshot failed: {e}"),
            }
            w.close();
            g.quit();
            glib::ControlFlow::Break
        });
    }
}

impl App {
    fn send(&self, c: Cmd) {
        if let Some(p) = &self.pw {
            p.send(c);
        }
    }

    fn save_now(&mut self) {
        self.settings.sound = self.face.state().sound.clone();
        if let Err(e) = self.settings.save(&Settings::path()) {
            eprintln!("falcodistortion: {e}");
        }
        self.dirty = false;
        self.last_save = Instant::now();
    }

    fn sound(&self) -> ParamSet {
        self.face.state().sound.clone()
    }

    fn load_sound(&mut self, s: &ParamSet, name: Option<String>) {
        self.controls.apply(s);
        {
            let mut f = self.face.state();
            f.sound = s.clone();
        }
        self.settings.preset = name;
        self.dirty = true;
        refresh_preset(self);
    }
}

fn refresh_preset(a: &mut App) {
    let sound = a.sound();
    let name = a.settings.preset.clone();
    let modified = name.is_some() && a.store.modified(name.as_deref(), &sound);
    let pos = name
        .as_deref()
        .and_then(|n| a.store.index_of(n))
        .map(|i| (i, a.store.list.len()))
        .unwrap_or((0, 0));
    let mut f = a.face.state();
    f.preset = name.unwrap_or_else(|| tr("(no preset)", "(nessun preset)").into());
    f.modified = modified;
    f.preset_pos = pos;
}

fn side_label(s: &Side) -> (&'static str, &'static str) {
    match s {
        Side::Manual => (tr("MANUAL", "MANUALE"), "off"),
        Side::Waiting => (tr("WAITING", "IN ATTESA"), "wait"),
        Side::Connecting => (tr("LINKING", "COLLEGO"), "wait"),
        Side::Linked => (tr("LINKED", "COLLEGATO"), "ok"),
        Side::Failed(_) => (tr("ERROR", "ERRORE"), "bad"),
    }
}

/// Rebuild the selectors and the status texts.
fn refresh_routes(a: &mut App) {
    let manual = tr("— manual routing —", "— collegamento manuale —");
    // Inputs.
    let mut labels = vec![manual.to_string()];
    let mut keys = vec![None];
    for p in &a.inputs {
        if p.users.is_empty() {
            labels.push(format!("{} · {}", p.description, p.position));
        } else {
            labels.push(format!(
                "{} · {} ({} {})",
                p.description,
                p.position,
                tr("used by", "usato da"),
                p.users.join(", ")
            ));
        }
        keys.push(Some(p.key()));
    }
    if let Some(k) = &a.settings.input
        && !keys.contains(&Some(k.clone()))
    {
        labels.push(format!("{} ({})", k, tr("not connected", "non collegato")));
        keys.push(Some(k.clone()));
    }
    let sel = keys
        .iter()
        .position(|k| *k == a.settings.input)
        .unwrap_or(0);
    sync_dropdown(&a.input_dd, &mut a.input_labels, labels, sel);
    a.input_keys = keys;
    // Outputs.
    let mut labels = vec![manual.to_string()];
    let mut keys = vec![None];
    for o in &a.outputs {
        labels.push(o.description.clone());
        keys.push(Some(o.node_name.clone()));
    }
    if let Some(k) = &a.settings.output
        && !keys.contains(&Some(k.clone()))
    {
        labels.push(format!("{} ({})", k, tr("not connected", "non collegato")));
        keys.push(Some(k.clone()));
    }
    let sel = keys
        .iter()
        .position(|k| *k == a.settings.output)
        .unwrap_or(0);
    sync_dropdown(&a.output_dd, &mut a.output_labels, labels, sel);
    a.output_keys = keys;
    update_status(a);
}

/// Replace a selector's list only when its entries really changed, so an
/// open popup is not rebuilt under the pointer.
fn sync_dropdown(dd: &gtk::DropDown, shown: &mut Vec<String>, labels: Vec<String>, sel: usize) {
    if *shown != labels {
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        dd.set_model(Some(&gtk::StringList::new(&refs)));
        *shown = labels;
    }
    if dd.selected() != sel as u32 {
        dd.set_selected(sel as u32);
    }
}

fn update_status(a: &mut App) {
    for (label, side) in [(&a.input_state, &a.sides.0), (&a.output_state, &a.sides.1)] {
        let (t, class) = side_label(side);
        label.set_text(t);
        for c in ["ok", "wait", "off", "bad"] {
            label.remove_css_class(c);
        }
        label.add_css_class(class);
        if let Side::Failed(e) = side {
            label.set_tooltip_text(Some(e));
        } else {
            label.set_tooltip_text(None);
        }
    }
    let input_name = a
        .settings
        .input
        .as_ref()
        .map(|k| {
            a.inputs
                .iter()
                .find(|p| p.key() == *k)
                .map(|p| format!("{} {}", p.description, p.position))
                .unwrap_or_else(|| k.clone())
        })
        .unwrap_or_else(|| tr("manual", "manuale").into());
    let output_name = a
        .settings
        .output
        .as_ref()
        .map(|k| {
            a.outputs
                .iter()
                .find(|o| o.node_name == *k)
                .map(|o| o.description.clone())
                .unwrap_or_else(|| k.clone())
        })
        .unwrap_or_else(|| tr("manual", "manuale").into());
    let playing = a.shared.player.playing.load(Ordering::Acquire);
    let mic = a
        .settings
        .input
        .as_deref()
        .is_some_and(|k| k.contains("Mic") || k.to_lowercase().contains("microphone"));
    let warning = if let Some(e) = &a.fatal {
        Some(e.clone())
    } else if let Some(k) = a.settings.input.as_deref()
        && !channel_users(a, k).is_empty()
    {
        Some(format!(
            "{} {}",
            tr("Input shared with", "Ingresso condiviso con"),
            channel_users(a, k).join(", ")
        ))
    } else if mic {
        Some(
            tr(
                "Microphone input: use headphones (feedback)",
                "Ingresso microfono: usa le cuffie (larsen)",
            )
            .into(),
        )
    } else {
        None
    };
    {
        let mut f = a.face.state();
        f.status.input = input_name.clone();
        f.status.output = output_name.clone();
        f.status.source = if playing {
            format!("WAV {}", a.wav_name.clone().unwrap_or_default())
        } else {
            tr("LIVE INPUT", "INGRESSO LIVE").into()
        };
        f.status.warning = warning.clone();
        f.status.wav_loaded = a.keeper.loaded();
        f.status.wav_playing = playing;
    }
    let mut text = String::new();
    if let Some(e) = &a.fatal {
        text = format!("PipeWire: {e}");
    } else if a.settings.input.is_none() && !playing {
        text = tr(
            "Choose the INPUT channel your instrument is plugged into, and the OUTPUT device you listen to. Footswitch: click or Space.",
            "Scegli il canale d'INGRESSO dello strumento e il dispositivo d'USCITA che ascolti. Footswitch: clic o Spazio.",
        )
        .into();
    } else if a.settings.output.is_none() {
        text = tr(
            "Output on manual routing: Falco Mixer (Falco Distortion as a channel source) or pw-link/qpwgraph connect falco-distortion:output_FL/FR; or choose a device.",
            "Uscita in collegamento manuale: la collega Falco Mixer (Falco Distortion come sorgente di un canale) o pw-link/qpwgraph su falco-distortion:output_FL/FR; oppure scegli un dispositivo.",
        )
        .into();
    } else if let Some(since) = a.stalled_since
        && since.elapsed() > Duration::from_secs(2)
    {
        text = tr(
            "The node is not running: no PipeWire driver reaches it (is the output device suspended or busy?).",
            "Il nodo non gira: nessun driver PipeWire lo raggiunge (dispositivo d'uscita sospeso o occupato?).",
        )
        .into();
    }
    if text.is_empty() {
        text = format!(
            "{}: {input_name}  →  Falco Distortion  →  {}: {output_name}   ·   {} {}",
            tr("In", "Ingresso"),
            tr("Out", "Uscita"),
            tr("node.latency request:", "richiesta node.latency:"),
            a.settings
                .latency
                .property()
                .unwrap_or_else(|| tr("none", "nessuna").into()),
        );
    }
    a.status.set_text(&text);
}

fn tick(app: &Shared_) {
    let mut a = app.borrow_mut();
    let events: Vec<Event> =
        a.pw.as_ref()
            .map(|p| p.events.try_iter().collect())
            .unwrap_or_default();
    let mut routes = false;
    for e in events {
        match e {
            Event::Devices { inputs, outputs } => {
                a.inputs = inputs;
                a.outputs = outputs;
                if let Some(key) = a.pending_input.clone()
                    && a.inputs.iter().any(|p| p.key() == key)
                {
                    a.pending_input = None;
                    let users = channel_users(&a, &key);
                    if users.is_empty() {
                        a.send(Cmd::Input(Some(key)));
                    } else {
                        // Shared since last time: back to manual until the
                        // user confirms.
                        a.settings.input = None;
                        a.dirty = true;
                        let w = Rc::downgrade(app);
                        glib::idle_add_local_once(move || {
                            if let Some(app) = w.upgrade() {
                                confirm_shared_input(&app, key, users);
                            }
                        });
                    }
                }
                // First start: propose the first channel of a USB interface
                // and that interface's playback side, never a laptop
                // microphone. The first lists can arrive before the registry
                // is complete: keep trying until both are found or the user
                // chooses something.
                if a.first_run {
                    propose_routing(&mut a);
                }
                a.devices_seen = true;
                routes = true;
            }
            Event::Links { input, output } => {
                a.sides = (input, output);
                routes = true;
            }
            Event::Ready(_) => {}
            Event::Fatal(e) => {
                a.fatal = Some(e);
                routes = true;
            }
        }
    }
    // Is the graph running our node?
    let cycles = a.shared.cycles.load(Ordering::Relaxed);
    if cycles == a.last_cycles && a.sides.1 == Side::Linked {
        a.stalled_since.get_or_insert_with(Instant::now);
    } else {
        a.stalled_since = None;
    }
    a.last_cycles = cycles;
    {
        let App { shared, keeper, .. } = &mut *a;
        shared.service(keeper);
    }
    let load = audio::take_load(&a.shared.telemetry);
    a.face.state().set_load(load);
    if routes {
        refresh_routes(&mut a);
    } else {
        update_status(&mut a);
    }
    if a.dirty && a.last_save.elapsed() > Duration::from_secs(1) {
        a.save_now();
    }
    a.face.tick();
}

fn channel_users(a: &App, key: &str) -> Vec<String> {
    a.inputs
        .iter()
        .find(|p| p.key() == key)
        .map(|p| p.users.clone())
        .unwrap_or_default()
}

fn set_input(a: &mut App, key: Option<String>) {
    a.first_run = false;
    a.pending_input = None;
    a.settings.input = key.clone();
    a.send(Cmd::Input(key));
    a.dirty = true;
    update_status(a);
}

/// Restore the selector to the current choice (idle, outside its signals).
fn show_current_input(app: &Shared_) {
    let a = app.borrow_mut();
    let sel = a
        .input_keys
        .iter()
        .position(|k| *k == a.settings.input)
        .unwrap_or(0) as u32;
    let dd = a.input_dd.clone();
    drop(a);
    // The notify handler sees the same key and does nothing.
    dd.set_selected(sel);
    let mut a = app.borrow_mut();
    update_status(&mut a);
}

fn confirm_shared_input(app: &Shared_, key: String, users: Vec<String>) {
    show_current_input(app);
    let a = app.borrow();
    let who = users.join(", ");
    let dialog = gtk::AlertDialog::builder()
        .modal(true)
        .message(format!("{} {who}", tr("This channel is in use by", "Questo canale è usato da")))
        .detail(tr(
            "Falco Mixer gives up a channel that another program also reads, and stops managing it (volume, mute, master). To keep the Mixer on this channel, leave the pedal's input on manual and choose Falco Distortion as the channel source in Falco Mixer, when your Mixer version supports Falco pedals.",
            "Falco Mixer rinuncia a un canale letto anche da un altro programma e smette di gestirlo (volume, mute, master). Per tenere il Mixer su questo canale lascia l'ingresso del pedale in manuale e scegli Falco Distortion come sorgente del canale in Falco Mixer, quando la tua versione del Mixer supporta i pedali Falco.",
        ))
        .buttons([tr("Cancel", "Annulla"), tr("Use it anyway", "Usalo comunque")])
        .cancel_button(0)
        .default_button(0)
        .build();
    let w = Rc::downgrade(app);
    let win = a.win.clone();
    drop(a);
    dialog.choose(Some(&win), gio::Cancellable::NONE, move |r| {
        let Some(app) = w.upgrade() else { return };
        if r == Ok(1) {
            set_input(&mut app.borrow_mut(), Some(key));
            show_current_input(&app);
        }
    });
}

fn propose_routing(a: &mut App) {
    // Never propose a channel another program (e.g. Falco Mixer) reads.
    if a.settings.input.is_none()
        && let Some(p) = a
            .inputs
            .iter()
            .find(|p| p.node_name.contains("usb") && p.channel == 0 && p.users.is_empty())
            .cloned()
    {
        a.settings.input = Some(p.key());
        a.send(Cmd::Input(Some(p.key())));
        a.dirty = true;
    }
    let Some(input) = a.settings.input.clone() else {
        return;
    };
    let base = input
        .trim_start_matches("alsa_input.")
        .split(['.', '#'])
        .next()
        .unwrap_or("")
        .to_string();
    if a.settings.output.is_none()
        && !base.is_empty()
        && let Some(o) = a
            .outputs
            .iter()
            .find(|o| o.node_name.contains(&base))
            .cloned()
    {
        a.settings.output = Some(o.node_name.clone());
        a.send(Cmd::Output(Some(o.node_name)));
        a.dirty = true;
        a.first_run = false;
    }
}

fn on_face(app: &Shared_, ev: FaceEvent) {
    match ev {
        FaceEvent::Param(p, v) => {
            let mut a = app.borrow_mut();
            a.controls.set(p, v);
            a.dirty = true;
            refresh_preset(&mut a);
        }
        FaceEvent::Curve(c) => {
            let mut a = app.borrow_mut();
            a.controls.curve.publish(&c);
            a.dirty = true;
            refresh_preset(&mut a);
        }
        FaceEvent::Footswitch => {
            let a = app.borrow_mut();
            let on = !a.controls.engaged();
            a.controls.set_engaged(on);
            a.face.state().engaged = on;
        }
        FaceEvent::PresetStep(d) => {
            let mut a = app.borrow_mut();
            let n = a.store.list.len() as i32;
            let cur = a
                .settings
                .preset
                .as_deref()
                .and_then(|n| a.store.index_of(n))
                .map(|i| i as i32)
                .unwrap_or(if d > 0 { -1 } else { 0 });
            let i = (cur + d).rem_euclid(n) as usize;
            let p = a.store.list[i].clone();
            a.load_sound(&p.settings, Some(p.name.clone()));
            a.face.state().flash(p.name.clone());
        }
        FaceEvent::PresetMenu(rect) => preset_menu(app, rect),
        FaceEvent::Save => {
            let mut a = app.borrow_mut();
            match a.settings.preset.clone() {
                Some(n) if !a.store.is_factory(&n) => {
                    let s = a.sound();
                    match a.store.save(&n, &s) {
                        Ok(_) => a
                            .face
                            .state()
                            .flash(format!("{} {n}", tr("Saved", "Salvato"))),
                        Err(e) => a.face.state().flash(e),
                    }
                    refresh_preset(&mut a);
                }
                _ => {
                    drop(a);
                    save_as(app);
                }
            }
        }
        FaceEvent::SaveAs => save_as(app),
        FaceEvent::Delete => delete_preset(app),
        FaceEvent::LoadWav => load_wav(app),
        FaceEvent::PlayWav => {
            let mut a = app.borrow_mut();
            if a.keeper.loaded() {
                let p = &a.shared.player.playing;
                let on = !p.load(Ordering::Acquire);
                p.store(on, Ordering::Release);
                a.face.state().flash(if on {
                    tr(
                        "WAV test: playing through the pedal (loop)",
                        "Test WAV: in riproduzione nel pedale (loop)",
                    )
                } else {
                    tr("Live input", "Ingresso live")
                });
                update_status(&mut a);
            } else {
                drop(a);
                load_wav(app);
            }
        }
    }
}

fn preset_menu(app: &Shared_, rect: gdk::Rectangle) {
    let a = app.borrow();
    let pop = gtk::Popover::new();
    pop.set_parent(a.face.widget());
    pop.set_pointing_to(Some(&rect));
    pop.set_has_arrow(true);
    let list = gtk::ListBox::new();
    list.add_css_class("preset-list");
    list.set_selection_mode(gtk::SelectionMode::Single);
    let current = a.settings.preset.clone();
    for (i, p) in a.store.list.iter().enumerate() {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let name = gtk::Label::new(Some(&p.name));
        name.set_xalign(0.0);
        name.set_hexpand(true);
        let tag = gtk::Label::new(Some(if p.factory {
            tr("factory", "fabbrica")
        } else {
            tr("user", "utente")
        }));
        tag.add_css_class("factory");
        row.append(&name);
        row.append(&tag);
        list.append(&row);
        if current.as_deref() == Some(p.name.as_str())
            && let Some(r) = list.row_at_index(i as i32)
        {
            list.select_row(Some(&r));
        }
    }
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_child(Some(&list));
    scroll.set_min_content_height(360);
    scroll.set_min_content_width(300);
    pop.set_child(Some(&scroll));
    let (w, p2) = (Rc::downgrade(app), pop.clone());
    list.connect_row_activated(move |_, row| {
        if let Some(app) = w.upgrade() {
            let mut a = app.borrow_mut();
            if let Some(p) = a.store.list.get(row.index() as usize).cloned() {
                a.load_sound(&p.settings, Some(p.name.clone()));
                a.face.state().flash(p.name);
            }
        }
        p2.popdown();
    });
    pop.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    drop(a);
    pop.popup();
}

fn save_as(app: &Shared_) {
    let a = app.borrow();
    let dialog = gtk::Window::builder()
        .transient_for(&a.win)
        .modal(true)
        .title(tr("Save preset as", "Salva preset come"))
        .default_width(380)
        .resizable(false)
        .build();
    let b = gtk::Box::new(gtk::Orientation::Vertical, 10);
    for m in ["top", "bottom", "start", "end"] {
        match m {
            "top" => b.set_margin_top(16),
            "bottom" => b.set_margin_bottom(16),
            "start" => b.set_margin_start(16),
            _ => b.set_margin_end(16),
        }
    }
    let entry = gtk::Entry::new();
    entry.set_max_length(preset::MAX_NAME as i32);
    let suggestion = a
        .settings
        .preset
        .clone()
        .filter(|n| !a.store.is_factory(n))
        .unwrap_or_else(|| tr("My sound", "Il mio suono").into());
    entry.set_text(&suggestion);
    entry.select_region(0, -1);
    let hint = gtk::Label::new(Some(tr(
        "Saved in ~/.config/falcodistortion/presets/",
        "Salvato in ~/.config/falcodistortion/presets/",
    )));
    hint.add_css_class("dim-label");
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    let cancel = gtk::Button::with_label(tr("Cancel", "Annulla"));
    let ok = gtk::Button::with_label(tr("Save", "Salva"));
    ok.add_css_class("suggested-action");
    buttons.append(&cancel);
    buttons.append(&ok);
    b.append(&entry);
    b.append(&hint);
    b.append(&buttons);
    dialog.set_child(Some(&b));
    let d = dialog.clone();
    cancel.connect_clicked(move |_| d.close());
    let (w, d) = (Rc::downgrade(app), dialog.clone());
    let commit = Rc::new(move |name: String| {
        if let Some(app) = w.upgrade() {
            let mut a = app.borrow_mut();
            let s = a.sound();
            match a.store.save(&name, &s) {
                Ok(saved) => {
                    a.settings.preset = Some(saved.clone());
                    a.dirty = true;
                    a.face
                        .state()
                        .flash(format!("{} {saved}", tr("Saved", "Salvato")));
                    refresh_preset(&mut a);
                    d.close();
                }
                Err(e) => a.face.state().flash(e),
            }
        }
    });
    let (c, e) = (commit.clone(), entry.clone());
    ok.connect_clicked(move |_| c(e.text().to_string()));
    let c = commit.clone();
    entry.connect_activate(move |e| c(e.text().to_string()));
    drop(a);
    dialog.present();
}

fn delete_preset(app: &Shared_) {
    let a = app.borrow();
    let Some(name) = a.settings.preset.clone() else {
        return;
    };
    if a.store.is_factory(&name) {
        a.face.state().flash(tr(
            "Factory presets cannot be deleted",
            "I preset di fabbrica non si possono eliminare",
        ));
        return;
    }
    let dialog = gtk::AlertDialog::builder()
        .modal(true)
        .message(format!(
            "{} \"{name}\"?",
            tr("Delete preset", "Eliminare il preset")
        ))
        .buttons([tr("Cancel", "Annulla"), tr("Delete", "Elimina")])
        .cancel_button(0)
        .default_button(0)
        .build();
    let w = Rc::downgrade(app);
    let win = a.win.clone();
    drop(a);
    dialog.choose(Some(&win), gio::Cancellable::NONE, move |r| {
        if r != Ok(1) {
            return;
        }
        if let Some(app) = w.upgrade() {
            let mut a = app.borrow_mut();
            match a.store.delete(&name) {
                Ok(()) => {
                    a.settings.preset = None;
                    a.dirty = true;
                    a.face
                        .state()
                        .flash(format!("{} {name}", tr("Deleted", "Eliminato")));
                    refresh_preset(&mut a);
                }
                Err(e) => a.face.state().flash(e),
            }
        }
    });
}

fn load_wav(app: &Shared_) {
    let a = app.borrow();
    let filter = gtk::FileFilter::new();
    filter.add_pattern("*.wav");
    filter.add_pattern("*.WAV");
    filter.set_name(Some("WAV"));
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let dialog = gtk::FileDialog::builder()
        .title(tr(
            "WAV test file (played through the pedal)",
            "File WAV di prova (suonato nel pedale)",
        ))
        .modal(true)
        .filters(&filters)
        .build();
    if let Some(dir) = a.settings.last_wav.as_ref().and_then(|p| p.parent()) {
        dialog.set_initial_folder(Some(&gio::File::for_path(dir)));
    }
    let w = Rc::downgrade(app);
    let win = a.win.clone();
    drop(a);
    dialog.open(Some(&win), gio::Cancellable::NONE, move |r| {
        let (Ok(file), Some(app)) = (r, w.upgrade()) else {
            return;
        };
        let Some(path) = file.path() else { return };
        let mut a = app.borrow_mut();
        let rate = wav_rate(&a);
        match audio::read_wav_mono(&path, rate) {
            Ok((samples, src_rate, ch)) => {
                let secs = samples.len() as f64 / f64::from(rate);
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                {
                    let App { keeper, shared, .. } = &mut *a;
                    keeper.load(&shared.player, samples);
                    shared.player.playing.store(true, Ordering::Release);
                }
                a.face.state().flash(format!(
                    "WAV {name}: {} s, {src_rate} Hz, {ch} ch → {} Hz mono",
                    i18n::num(secs, 1),
                    rate
                ));
                a.wav_name = Some(name);
                a.settings.last_wav = Some(path);
                a.dirty = true;
                update_status(&mut a);
            }
            Err(e) => a.face.state().flash(e),
        }
    });
}

/// Routing selector whose labels ellipsize, so long device names never
/// widen the title bar.
fn route_dropdown() -> gtk::DropDown {
    let dd = gtk::DropDown::from_strings(&["—"]);
    dd.add_css_class("route");
    let button = gtk::SignalListItemFactory::new();
    button.connect_setup(|_, item| {
        let l = gtk::Label::new(None);
        l.set_xalign(0.0);
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        l.set_max_width_chars(22);
        l.set_width_chars(10);
        if let Some(i) = item.downcast_ref::<gtk::ListItem>() {
            i.set_child(Some(&l));
        }
    });
    button.connect_bind(|_, item| {
        let Some(i) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let text = i
            .item()
            .and_downcast::<gtk::StringObject>()
            .map(|s| s.string().to_string())
            .unwrap_or_default();
        if let Some(l) = i.child().and_downcast::<gtk::Label>() {
            l.set_text(&text);
            l.set_tooltip_text(Some(&text));
        }
    });
    dd.set_factory(Some(&button));
    let list = gtk::SignalListItemFactory::new();
    list.connect_setup(|_, item| {
        let l = gtk::Label::new(None);
        l.set_xalign(0.0);
        if let Some(i) = item.downcast_ref::<gtk::ListItem>() {
            i.set_child(Some(&l));
        }
    });
    list.connect_bind(|_, item| {
        let Some(i) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let text = i
            .item()
            .and_downcast::<gtk::StringObject>()
            .map(|s| s.string().to_string())
            .unwrap_or_default();
        if let Some(l) = i.child().and_downcast::<gtk::Label>() {
            l.set_text(&text);
        }
    });
    dd.set_list_factory(Some(&list));
    dd
}

fn about_button() -> gtk::MenuButton {
    let logo = gtk::Image::new();
    if let Some(t) = theme::falcon_texture() {
        logo.set_paintable(Some(&t));
    }
    logo.set_pixel_size(36);
    let wordmark = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    wordmark.append(&logo);
    let title = gtk::Label::new(Some(APP_NAME));
    title.add_css_class("brand");
    wordmark.append(&title);
    let button = gtk::MenuButton::new();
    button.set_child(Some(&wordmark));
    button.set_has_frame(false);
    button.set_valign(gtk::Align::Center);
    button.add_css_class("about");
    let pop = gtk::Popover::new();
    pop.add_css_class("rename");
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    b.set_margin_top(10);
    b.set_margin_bottom(10);
    b.set_margin_start(14);
    b.set_margin_end(14);
    let t = gtk::Label::new(Some(APP_NAME));
    t.add_css_class("brand");
    let v = gtk::Label::new(Some(&format!(
        "{} {} {STAGE}",
        tr("Version", "Versione"),
        env!("CARGO_PKG_VERSION")
    )));
    let suite = gtk::Label::new(Some("Falco Studio"));
    let model = gtk::Label::new(Some(tr(
        "Silicon fuzz circuit model (Big Muff Pi family topology).\nNot affiliated with Electro-Harmonix.",
        "Modello circuitale fuzz al silicio (topologia della famiglia Big Muff Pi).\nNessuna affiliazione con Electro-Harmonix.",
    )));
    model.set_justify(gtk::Justification::Center);
    let license = gtk::Label::new(Some("AGPL-3.0-or-later"));
    license.add_css_class("dim-label");
    let keys = gtk::Label::new(Some(tr(
        "Space/B: footswitch · ←/→: presets · double-click knob: default · Shift: fine",
        "Spazio/B: footswitch · ←/→: preset · doppio clic manopola: predefinito · Shift: fine",
    )));
    keys.add_css_class("dim-label");
    for w in [&t, &v, &suite, &model, &keys, &license] {
        b.append(w);
    }
    pop.set_child(Some(&b));
    button.set_popover(Some(&pop));
    button
}
