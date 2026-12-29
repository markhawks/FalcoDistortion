// SPDX-License-Identifier: AGPL-3.0-or-later
//! The pedal face: one Cairo canvas in logical units (1600 × 1000) scaled
//! to the window (letterboxed, any size). Every control on it is live:
//! knobs, toggle, oversampling selector, footswitch, preset display with
//! soft keys, shaper-curve editor; scope and meters show the real audio
//! from [`Telemetry`]. Nothing here is simulated.
//!
//! The face edits its own copy of the sound and reports each change as a
//! [`FaceEvent`]; the host applies it to the engine's `Controls`.
use crate::draw::{self, Align, rgb, rgba};
use crate::i18n::{self, tr};
use crate::theme::{Palette, ThemeKind};
use falco_distortion_dsp::circuit::MODELS;
use falco_distortion_dsp::curve::{Curve, Shape};
use falco_distortion_dsp::params::{GATE_OFF_DB, OVERSAMPLING, Param, ParamSet, Unit};
use falco_distortion_dsp::telemetry::{self, Telemetry};
use gtk4::{self as gtk, cairo, gdk, glib, prelude::*};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

pub const W: f64 = 1600.0;
pub const H: f64 = 1000.0;

/// What the face asks the host to do.
#[derive(Clone, Debug, PartialEq)]
pub enum FaceEvent {
    Param(Param, f32),
    Curve(Curve),
    Footswitch,
    PresetStep(i32),
    /// Open the preset list anchored at this widget rectangle.
    PresetMenu(gdk::Rectangle),
    Save,
    SaveAs,
    Delete,
    LoadWav,
    PlayWav,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoftKey {
    Save,
    SaveAs,
    Delete,
    Wav,
    Play,
}

const SOFT_KEYS: [SoftKey; 5] = [
    SoftKey::Save,
    SoftKey::SaveAs,
    SoftKey::Delete,
    SoftKey::Wav,
    SoftKey::Play,
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    None,
    Knob(Param),
    Footswitch,
    Xover,
    Os(usize),
    PresetPrev,
    PresetNext,
    PresetName,
    Soft(SoftKey),
    Point(usize),
    CurveArea,
    ShapeButton(usize),
}

struct KnobDef {
    p: Param,
    x: f64,
    y: f64,
    r: f64,
}

fn knob_defs() -> Vec<KnobDef> {
    let big = [
        Param::Input,
        Param::Gain,
        Param::Tone,
        Param::Attack,
        Param::Blend,
        Param::Volume,
    ];
    let small = [
        Param::Bass,
        Param::Mid,
        Param::MidFreq,
        Param::Treble,
        Param::Presence,
        Param::Gate,
        Param::XoverFreq,
    ];
    let mut v: Vec<KnobDef> = big
        .iter()
        .enumerate()
        .map(|(i, &p)| KnobDef {
            p,
            x: 150.0 + i as f64 * 260.0,
            y: 568.0,
            r: 50.0,
        })
        .collect();
    v.extend(small.iter().enumerate().map(|(i, &p)| KnobDef {
        p,
        x: 130.0 + i as f64 * 223.0,
        y: 750.0,
        r: 35.0,
    }));
    v
}

fn bipolar(p: Param) -> bool {
    matches!(
        p,
        Param::Attack | Param::Bass | Param::Mid | Param::Treble | Param::Presence
    )
}

pub fn param_label(p: Param) -> &'static str {
    match p {
        Param::Input => tr("INPUT", "INGRESSO"),
        Param::Gain => tr("GAIN", "GAIN"),
        Param::Tone => tr("TONE", "TONO"),
        Param::Attack => tr("ATTACK", "ATTACCO"),
        Param::Blend => tr("BLEND", "MIX"),
        Param::Volume => tr("VOLUME", "VOLUME"),
        Param::Bass => tr("BASS", "BASSI"),
        Param::Mid => tr("MID", "MEDI"),
        Param::MidFreq => tr("MID FREQ", "FREQ MEDI"),
        Param::Treble => tr("TREBLE", "ALTI"),
        Param::Presence => tr("PRESENCE", "PRESENZA"),
        Param::Gate => tr("GATE", "GATE"),
        Param::XoverFreq => tr("X-OVER", "CROSSOVER"),
        Param::Xover => tr("X-OVER", "CROSSOVER"),
        Param::Oversampling => tr("OVERSAMPLING", "SOVRACAMPIONAMENTO"),
        Param::Model => tr("MODEL", "MODELLO"),
    }
}

/// Value as printed on the pedal and the display.
pub fn format_value(p: Param, v: f32) -> String {
    let s = p.spec();
    match (p, s.unit) {
        (Param::Gate, _) if v <= GATE_OFF_DB + 0.5 => tr("OFF", "SPENTO").into(),
        (Param::Xover, _) => if v > 0.5 { "ON" } else { "OFF" }.into(),
        (Param::Oversampling, _) => format!("{}×", OVERSAMPLING[(v as usize).min(3)]),
        (Param::Model, _) => tr(MODELS[0].name.0, MODELS[0].name.1).into(),
        (_, Unit::Db) => format!(
            "{}{} dB",
            if v > 0.05 { "+" } else { "" },
            i18n::num(f64::from(v), 1)
        ),
        (_, Unit::Dial) => i18n::num(f64::from(v), 1),
        (_, Unit::Percent) => format!("{} %", v.round()),
        (_, Unit::Hz) if v >= 1000.0 => format!("{} kHz", i18n::num(f64::from(v) / 1000.0, 2)),
        (_, Unit::Hz) => format!("{} Hz", v.round()),
        (_, Unit::Choice) => format!("{v}"),
    }
}

/// Live status shown on the display (filled by the host).
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub input: String,
    pub output: String,
    pub source: String,
    pub warning: Option<String>,
    pub wav_loaded: bool,
    pub wav_playing: bool,
}

enum Drag {
    Knob { p: Param, start: f32 },
    Point(usize),
}

pub struct FaceState {
    pub sound: ParamSet,
    pub engaged: bool,
    pub preset: String,
    pub preset_pos: (usize, usize),
    pub modified: bool,
    pub theme: ThemeKind,
    pub status: Status,
    telemetry: Arc<Telemetry>,
    touched: Option<(Param, Instant)>,
    message: Option<(String, Instant)>,
    drag: Option<Drag>,
    drag_origin: (f64, f64),
    hover: Hit,
    foot_down: bool,
    // Live data.
    scope_in: Vec<f32>,
    scope_out: Vec<f32>,
    in_level: f32,
    out_level: f32,
    in_clip: Option<Instant>,
    out_clip: Option<Instant>,
    gate_closed: f32,
    range: (f32, f32),
    zoom: f32,
    rate: u32,
    block: u32,
    latency: u32,
    factor: u32,
    load: f32,
    load_shown: f32,
    cache: Option<(i32, i32, i32, ThemeKind, i18n::Lang, cairo::ImageSurface)>,
    falcon: Option<gtk::gdk_pixbuf::Pixbuf>,
}

impl FaceState {
    pub fn flash(&mut self, msg: impl Into<String>) {
        self.message = Some((msg.into(), Instant::now()));
    }

    /// Show a parameter on the display (also used for host-side changes).
    pub fn touch(&mut self, p: Param) {
        self.touched = Some((p, Instant::now()));
    }

    /// Forget the cached static layer (theme or language changed).
    pub fn invalidate(&mut self) {
        self.cache = None;
    }

    /// Host-measured DSP load (0..1, peak).
    pub fn set_load(&mut self, l: f32) {
        self.load = l;
    }
}

type Handler = Rc<dyn Fn(FaceEvent)>;

#[derive(Clone)]
pub struct PedalFace {
    area: gtk::DrawingArea,
    state: Rc<RefCell<FaceState>>,
}

struct Geometry {
    s: f64,
    ox: f64,
    oy: f64,
}

impl Geometry {
    fn new(w: f64, h: f64) -> Self {
        let s = (w / W).min(h / H).max(0.05);
        Self {
            s,
            ox: (w - W * s) / 2.0,
            oy: (h - H * s) / 2.0,
        }
    }
    fn to_logical(&self, x: f64, y: f64) -> (f64, f64) {
        ((x - self.ox) / self.s, (y - self.oy) / self.s)
    }
    fn to_widget(&self, x: f64, y: f64) -> (f64, f64) {
        (x * self.s + self.ox, y * self.s + self.oy)
    }
}

// Layout (logical units).
const SCOPE: (f64, f64, f64, f64) = (50.0, 165.0, 560.0, 290.0);
const DISPLAY: (f64, f64, f64, f64) = (630.0, 165.0, 340.0, 290.0);
const CURVE: (f64, f64, f64, f64) = (990.0, 165.0, 560.0, 290.0);
const PLOT: (f64, f64, f64) = (1040.0, 202.0, 222.0); // curve plot x, y, size
const FOOT: (f64, f64, f64) = (800.0, 912.0, 46.0);
const LED: (f64, f64, f64) = (800.0, 842.0, 10.0);
const XOVER_SW: (f64, f64) = (130.0, 905.0);
const SHAPES: [(Shape, &str, &str); 5] = [
    (Shape::Identity, "LINEAR", "LINEARE"),
    (Shape::Soft, "SOFT", "MORBIDA"),
    (Shape::DeadZone, "STARVE", "AFFAMATA"),
    (Shape::Asymmetric, "ASYMMETRIC", "ASIMMETRICA"),
    (Shape::Fold, "FOLD", "PIEGATA"),
];

fn os_button(i: usize) -> (f64, f64, f64, f64) {
    (290.0 + i as f64 * 78.0, 888.0, 66.0, 34.0)
}

fn soft_key_rect(i: usize) -> (f64, f64, f64, f64) {
    let (x, y, w, h) = DISPLAY;
    let kw = (w - 24.0 - 4.0 * 6.0) / 5.0;
    (x + 12.0 + i as f64 * (kw + 6.0), y + h - 42.0, kw, 30.0)
}

fn shape_button(i: usize) -> (f64, f64, f64, f64) {
    (1296.0, 194.0 + i as f64 * 40.0, 236.0, 32.0)
}

fn inside(r: (f64, f64, f64, f64), x: f64, y: f64) -> bool {
    x >= r.0 && x <= r.0 + r.2 && y >= r.1 && y <= r.1 + r.3
}

fn curve_to_plot(cx: f32, cy: f32) -> (f64, f64) {
    let (px, py, ps) = PLOT;
    (
        px + (f64::from(cx) + 1.0) / 2.0 * ps,
        py + (1.0 - f64::from(cy)) / 2.0 * ps,
    )
}

fn plot_to_curve(x: f64, y: f64) -> (f32, f32) {
    let (px, py, ps) = PLOT;
    (
        (((x - px) / ps) * 2.0 - 1.0) as f32,
        (1.0 - ((y - py) / ps) * 2.0) as f32,
    )
}

impl PedalFace {
    pub fn new(
        telemetry: Arc<Telemetry>,
        sound: ParamSet,
        theme: ThemeKind,
        on_event: impl Fn(FaceEvent) + 'static,
    ) -> Self {
        let area = gtk::DrawingArea::new();
        area.set_hexpand(true);
        area.set_vexpand(true);
        area.set_focusable(true);
        area.set_can_focus(true);
        area.set_accessible_role(gtk::AccessibleRole::Group);
        area.update_property(&[gtk::accessible::Property::Label("Falco Distortion pedal")]);
        let state = Rc::new(RefCell::new(FaceState {
            sound,
            engaged: false,
            preset: String::new(),
            preset_pos: (0, 0),
            modified: false,
            theme,
            status: Status::default(),
            telemetry,
            touched: None,
            message: None,
            drag: None,
            drag_origin: (0.0, 0.0),
            hover: Hit::None,
            foot_down: false,
            scope_in: vec![0.0; 4096],
            scope_out: vec![0.0; 4096],
            in_level: 0.0,
            out_level: 0.0,
            in_clip: None,
            out_clip: None,
            gate_closed: 0.0,
            range: (0.0, 0.0),
            zoom: 1.0,
            rate: 0,
            block: 0,
            latency: 0,
            factor: 0,
            load: 0.0,
            load_shown: 0.0,
            cache: None,
            falcon: crate::theme::falcon_pixbuf(256),
        }));
        let face = Self { area, state };
        let handler: Handler = Rc::new(on_event);
        face.connect(handler);
        let st = face.state.clone();
        face.area.set_draw_func(move |a, cr, w, h| {
            let mut s = st.borrow_mut();
            render(&mut s, cr, f64::from(w), f64::from(h), a.scale_factor());
        });
        face
    }

    pub fn widget(&self) -> &gtk::DrawingArea {
        &self.area
    }

    pub fn state(&self) -> std::cell::RefMut<'_, FaceState> {
        self.state.borrow_mut()
    }

    /// Pull telemetry (call at ~30 Hz) and redraw.
    pub fn tick(&self) {
        self.state.borrow_mut().pull();
        self.area.queue_draw();
    }

    fn geometry(&self) -> Geometry {
        Geometry::new(f64::from(self.area.width()), f64::from(self.area.height()))
    }

    fn connect(&self, handler: Handler) {
        // Drag: knobs and curve points.
        let drag = gtk::GestureDrag::new();
        drag.set_button(1);
        let (f, h) = (self.clone(), handler.clone());
        drag.connect_drag_begin(move |_, x, y| {
            f.area.grab_focus();
            let g = f.geometry();
            let (lx, ly) = g.to_logical(x, y);
            let mut s = f.state.borrow_mut();
            s.drag_origin = (lx, ly);
            s.drag = match hit(&s, lx, ly) {
                Hit::Knob(p) => {
                    s.touch(p);
                    Some(Drag::Knob {
                        p,
                        start: p.to_norm(s.sound.get(p)),
                    })
                }
                Hit::Point(i) => Some(Drag::Point(i)),
                _ => None,
            };
            drop(s);
            let _ = &h;
        });
        let (f, h) = (self.clone(), handler.clone());
        drag.connect_drag_update(move |g, dx, dy| {
            let geo = f.geometry();
            let fine = g
                .current_event_state()
                .contains(gdk::ModifierType::SHIFT_MASK);
            let mut events = vec![];
            {
                let mut s = f.state.borrow_mut();
                let (ox, oy) = s.drag_origin;
                match s.drag {
                    Some(Drag::Knob { p, start }) => {
                        let span = if fine { 1200.0 } else { 260.0 };
                        let n =
                            start - (dy / geo.s / span) as f32 + (dx / geo.s / span / 3.0) as f32;
                        let v = p.from_norm(n);
                        if v != s.sound.get(p) {
                            s.sound.set(p, v);
                            s.touch(p);
                            events.push(FaceEvent::Param(p, v));
                        }
                    }
                    Some(Drag::Point(i)) => {
                        let (cx, cy) = plot_to_curve(ox + dx / geo.s, oy + dy / geo.s);
                        let mut c = s.sound.curve.clone();
                        let ni = c.move_point(i, cx, cy);
                        s.drag = Some(Drag::Point(ni));
                        if c != s.sound.curve {
                            s.sound.curve = c.clone();
                            events.push(FaceEvent::Curve(c));
                        }
                    }
                    None => {}
                }
            }
            for e in events {
                h(e);
            }
            f.area.queue_draw();
        });
        let f = self.clone();
        drag.connect_drag_end(move |_, _, _| {
            f.state.borrow_mut().drag = None;
        });
        self.area.add_controller(drag);

        // Clicks: switches, buttons, display, curve add/remove, resets.
        let click = gtk::GestureClick::new();
        click.set_button(0);
        let (f, h) = (self.clone(), handler.clone());
        click.connect_pressed(move |g, n, x, y| {
            f.area.grab_focus();
            let geo = f.geometry();
            let (lx, ly) = geo.to_logical(x, y);
            let button = g.current_button();
            let mut events = vec![];
            {
                let mut s = f.state.borrow_mut();
                let target = hit(&s, lx, ly);
                match (button, n, target) {
                    (1, 1, Hit::Footswitch) => {
                        s.foot_down = true;
                        events.push(FaceEvent::Footswitch);
                    }
                    (1, 1, Hit::Xover) => {
                        let v = if s.sound.get(Param::Xover) > 0.5 {
                            0.0
                        } else {
                            1.0
                        };
                        s.sound.set(Param::Xover, v);
                        s.touch(Param::Xover);
                        events.push(FaceEvent::Param(Param::Xover, v));
                    }
                    (1, 1, Hit::Os(i)) => {
                        s.sound.set(Param::Oversampling, i as f32);
                        s.touch(Param::Oversampling);
                        events.push(FaceEvent::Param(Param::Oversampling, i as f32));
                    }
                    (1, 1, Hit::PresetPrev) => events.push(FaceEvent::PresetStep(-1)),
                    (1, 1, Hit::PresetNext) => events.push(FaceEvent::PresetStep(1)),
                    (1, 1, Hit::PresetName) => {
                        let (x0, y0) = geo.to_widget(DISPLAY.0 + 40.0, DISPLAY.1 + 40.0);
                        let (x1, y1) =
                            geo.to_widget(DISPLAY.0 + DISPLAY.2 - 40.0, DISPLAY.1 + 92.0);
                        events.push(FaceEvent::PresetMenu(gdk::Rectangle::new(
                            x0 as i32,
                            y0 as i32,
                            (x1 - x0) as i32,
                            (y1 - y0) as i32,
                        )));
                    }
                    (1, 1, Hit::Soft(k)) => events.push(match k {
                        SoftKey::Save => FaceEvent::Save,
                        SoftKey::SaveAs => FaceEvent::SaveAs,
                        SoftKey::Delete => FaceEvent::Delete,
                        SoftKey::Wav => FaceEvent::LoadWav,
                        SoftKey::Play => FaceEvent::PlayWav,
                    }),
                    (1, 1, Hit::ShapeButton(i)) => {
                        let c = if i < SHAPES.len() {
                            Curve::shape(SHAPES[i].0)
                        } else {
                            let mut c = s.sound.curve.clone();
                            c.symmetrize();
                            c
                        };
                        s.sound.curve = c.clone();
                        events.push(FaceEvent::Curve(c));
                    }
                    (1, 2, Hit::Knob(p)) => {
                        let d = p.spec().default;
                        s.sound.set(p, d);
                        s.touch(p);
                        events.push(FaceEvent::Param(p, d));
                    }
                    (1, 2, Hit::Point(i)) | (3, 1, Hit::Point(i)) => {
                        let mut c = s.sound.curve.clone();
                        if c.remove(i) {
                            s.sound.curve = c.clone();
                            events.push(FaceEvent::Curve(c));
                        }
                    }
                    (1, 2, Hit::CurveArea) => {
                        let (cx, cy) = plot_to_curve(lx, ly);
                        let mut c = s.sound.curve.clone();
                        if c.insert(cx, cy).is_some() {
                            s.sound.curve = c.clone();
                            events.push(FaceEvent::Curve(c));
                        }
                    }
                    _ => {}
                }
            }
            for e in events {
                h(e);
            }
            f.area.queue_draw();
        });
        let f = self.clone();
        click.connect_released(move |_, _, _, _| {
            f.state.borrow_mut().foot_down = false;
            f.area.queue_draw();
        });
        self.area.add_controller(click);

        // Scroll on knobs.
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let (f, h) = (self.clone(), handler.clone());
        scroll.connect_scroll(move |c, _dx, dy| {
            let s = f.state.borrow();
            let Hit::Knob(p) = s.hover else {
                return glib::Propagation::Proceed;
            };
            let fine = c
                .current_event_state()
                .contains(gdk::ModifierType::SHIFT_MASK);
            let step = if fine { 0.002 } else { 0.02 };
            let n = p.to_norm(s.sound.get(p)) - dy as f32 * step;
            let v = p.from_norm(n);
            drop(s);
            let mut s = f.state.borrow_mut();
            s.touch(p);
            if v != s.sound.get(p) {
                s.sound.set(p, v);
                drop(s);
                h(FaceEvent::Param(p, v));
            }
            f.area.queue_draw();
            glib::Propagation::Stop
        });
        self.area.add_controller(scroll);

        // Hover.
        let motion = gtk::EventControllerMotion::new();
        let f = self.clone();
        motion.connect_motion(move |_, x, y| {
            let (lx, ly) = f.geometry().to_logical(x, y);
            let mut s = f.state.borrow_mut();
            let hh = hit(&s, lx, ly);
            if hh != s.hover {
                s.hover = hh;
                let name = match hh {
                    Hit::Knob(_) => Some("ns-resize"),
                    Hit::Point(_) => Some("move"),
                    Hit::CurveArea => Some("crosshair"),
                    Hit::None => None,
                    _ => Some("pointer"),
                };
                f.area.set_cursor_from_name(name);
                if let Hit::Knob(p) = hh {
                    let label = format!("{} {}", param_label(p), format_value(p, s.sound.get(p)));
                    f.area.set_tooltip_text(Some(&label));
                } else {
                    f.area.set_tooltip_text(None);
                }
                drop(s);
                f.area.queue_draw();
            }
        });
        self.area.add_controller(motion);

        // Keyboard: Space / B = footswitch (one toggle per press, auto-repeat
        // ignored), ←/→ = previous/next preset.
        let keys = gtk::EventControllerKey::new();
        let (f, h) = (self.clone(), handler.clone());
        keys.connect_key_pressed(move |_, key, _, _| {
            match key {
                gdk::Key::space | gdk::Key::b | gdk::Key::B => {
                    let mut s = f.state.borrow_mut();
                    if !s.foot_down {
                        s.foot_down = true;
                        drop(s);
                        h(FaceEvent::Footswitch);
                    }
                }
                gdk::Key::Left => h(FaceEvent::PresetStep(-1)),
                gdk::Key::Right => h(FaceEvent::PresetStep(1)),
                _ => return glib::Propagation::Proceed,
            }
            f.area.queue_draw();
            glib::Propagation::Stop
        });
        let f = self.clone();
        keys.connect_key_released(move |_, key, _, _| {
            if matches!(key, gdk::Key::space | gdk::Key::b | gdk::Key::B) {
                f.state.borrow_mut().foot_down = false;
                f.area.queue_draw();
            }
        });
        self.area.add_controller(keys);
    }
}

fn hit(s: &FaceState, x: f64, y: f64) -> Hit {
    for k in knob_defs() {
        if (x - k.x).hypot(y - k.y) <= k.r * 1.15 {
            return Hit::Knob(k.p);
        }
    }
    if (x - FOOT.0).hypot(y - FOOT.1) <= FOOT.2 * 1.2 {
        return Hit::Footswitch;
    }
    if (x - XOVER_SW.0).abs() < 32.0 && (y - XOVER_SW.1).abs() < 40.0 {
        return Hit::Xover;
    }
    for i in 0..4 {
        if inside(os_button(i), x, y) {
            return Hit::Os(i);
        }
    }
    let (dx, dy, dw, _) = DISPLAY;
    if y > dy + 40.0 && y < dy + 92.0 {
        if x > dx && x < dx + 40.0 {
            return Hit::PresetPrev;
        }
        if x > dx + dw - 40.0 && x < dx + dw {
            return Hit::PresetNext;
        }
        if x >= dx + 40.0 && x <= dx + dw - 40.0 {
            return Hit::PresetName;
        }
    }
    for (i, k) in SOFT_KEYS.iter().enumerate() {
        if inside(soft_key_rect(i), x, y) {
            return Hit::Soft(*k);
        }
    }
    for i in 0..=SHAPES.len() {
        if inside(shape_button(i), x, y) {
            return Hit::ShapeButton(i);
        }
    }
    let (px, py, ps) = PLOT;
    if x >= px - 10.0 && x <= px + ps + 10.0 && y >= py - 10.0 && y <= py + ps + 10.0 {
        let mut best: Option<(usize, f64)> = None;
        for (i, &(cx, cy)) in s.sound.curve.points().iter().enumerate() {
            let (qx, qy) = curve_to_plot(cx, cy);
            let d = (qx - x).hypot(qy - y);
            if d < 14.0 && best.is_none_or(|b| d < b.1) {
                best = Some((i, d));
            }
        }
        if let Some((i, _)) = best {
            return Hit::Point(i);
        }
        if x >= px && x <= px + ps && y >= py && y <= py + ps {
            return Hit::CurveArea;
        }
    }
    Hit::None
}

impl FaceState {
    /// Read the audio thread's telemetry.
    fn pull(&mut self) {
        let t = self.telemetry.clone();
        let ip = telemetry::take(&t.in_peak);
        let op = telemetry::take(&t.out_peak);
        let now = Instant::now();
        if ip >= 0.999 {
            self.in_clip = Some(now);
        }
        if op >= 0.999 {
            self.out_clip = Some(now);
        }
        // Peak meters: instant attack, ~300 ms fall.
        self.in_level = ip.max(self.in_level * 0.82);
        self.out_level = op.max(self.out_level * 0.82);
        let g = telemetry::take(&t.gate_closed);
        self.gate_closed = g.max(self.gate_closed * 0.8);
        let rp = telemetry::take(&t.shaper_pos);
        let rn = telemetry::take(&t.shaper_neg);
        self.range = (rp.max(self.range.0 * 0.93), rn.max(self.range.1 * 0.93));
        self.rate = t.rate.load(Ordering::Relaxed);
        self.block = t.block.load(Ordering::Relaxed);
        self.latency = t.latency.load(Ordering::Relaxed);
        self.factor = t.factor.load(Ordering::Relaxed);
        self.load_shown = self.load.max(self.load_shown * 0.97);
        let (si, so) = (&mut self.scope_in, &mut self.scope_out);
        t.scope.latest(si, so);
    }
}

// ---------------------------------------------------------------------------
// Rendering.

fn render(s: &mut FaceState, cr: &cairo::Context, w: f64, h: f64, scale: i32) {
    cr.set_source_rgb(0.03, 0.03, 0.035);
    let _ = cr.paint();
    let g = Geometry::new(w, h);
    let p = s.theme.palette();
    let lang = i18n::lang();
    let (pw, ph) = ((w * f64::from(scale)) as i32, (h * f64::from(scale)) as i32);
    let fresh = matches!(&s.cache, Some((a, b, c, t, l, _)) if *a == pw && *b == ph && *c == scale && *t == s.theme && *l == lang);
    if !fresh
        && pw > 0
        && ph > 0
        && let Ok(surf) = cairo::ImageSurface::create(cairo::Format::ARgb32, pw, ph)
    {
        surf.set_device_scale(f64::from(scale), f64::from(scale));
        if let Ok(c2) = cairo::Context::new(&surf) {
            c2.translate(g.ox, g.oy);
            c2.scale(g.s, g.s);
            static_layer(s, &c2, &p);
        }
        s.cache = Some((pw, ph, scale, s.theme, lang, surf));
    }
    if let Some((.., surf)) = &s.cache {
        let _ = cr.set_source_surface(surf, 0.0, 0.0);
        let _ = cr.paint();
    }
    let _ = cr.save();
    cr.translate(g.ox, g.oy);
    cr.scale(g.s, g.s);
    dynamic_layer(s, cr, &p);
    let _ = cr.restore();
}

fn static_layer(s: &FaceState, cr: &cairo::Context, p: &Palette) {
    draw::enclosure(cr, p, 16.0, 16.0, W - 32.0, H - 32.0, 46.0);
    let _ = cr.save();
    draw::rounded(cr, 18.0, 18.0, W - 36.0, H - 36.0, 44.0);
    cr.clip();
    draw::decoration(cr, p, 16.0, 16.0, W - 32.0, H - 32.0);
    let _ = cr.restore();
    let studio = p.kind == ThemeKind::Studio;
    if !studio {
        for (x, y) in [
            (52.0, 52.0),
            (W - 52.0, 52.0),
            (52.0, H - 52.0),
            (W - 52.0, H - 52.0),
        ] {
            draw::screw(cr, x, y, 11.0, x * 0.01 + y * 0.02);
        }
    }
    // Header: falcon logo (Hellfire: in flames), wordmark, model plate.
    if p.kind == ThemeKind::Hellfire {
        draw::flame_badge(cr, 173.0, 92.0, 92.0);
    }
    if let Some(pb) = &s.falcon {
        let size = 96.0;
        let (fx, fy) = (125.0, 48.0);
        let _ = cr.save();
        cr.translate(fx, fy);
        cr.scale(size / f64::from(pb.width()), size / f64::from(pb.width()));
        use gtk::gdk::prelude::GdkCairoContextExt;
        cr.set_source_pixbuf(pb, 0.0, 0.0);
        let _ = cr.paint();
        let _ = cr.restore();
    }
    let wx = 270.0;
    draw::font(cr, 62.0, true);
    draw::engraved(cr, "FALCO", wx, 104.0, Align::Left, 14.0, p.engraving);
    draw::font(cr, 27.0, true);
    draw::engraved(
        cr,
        "DISTORTION",
        wx + 4.0,
        140.0,
        Align::Left,
        13.5,
        p.accent,
    );
    // Model plate.
    let (mx, my, mw, mh) = (1180.0, 48.0, 370.0, 96.0);
    draw::recess(cr, mx, my, mw, mh, 10.0);
    draw::rounded(cr, mx, my, mw, mh, 10.0);
    let gr = cairo::LinearGradient::new(mx, my, mx, my + mh);
    gr.add_color_stop_rgb(0.0, 0.2, 0.205, 0.215);
    gr.add_color_stop_rgb(1.0, 0.07, 0.072, 0.078);
    let _ = cr.set_source(&gr);
    let _ = cr.fill();
    if !studio {
        for (x, y) in [
            (mx + 14.0, my + 14.0),
            (mx + mw - 14.0, my + 14.0),
            (mx + 14.0, my + mh - 14.0),
            (mx + mw - 14.0, my + mh - 14.0),
        ] {
            draw::screw(cr, x, y, 5.0, 0.3);
        }
    }
    let m = &MODELS[0];
    draw::font(cr, 25.0, true);
    draw::engraved(
        cr,
        tr(m.name.0, m.name.1),
        mx + mw / 2.0,
        my + 44.0,
        Align::Center,
        4.0,
        p.engraving,
    );
    draw::font(cr, 13.0, false);
    draw::engraved(
        cr,
        tr(
            "4 TRANSISTORS · 2 DIODE CLIPPING STAGES",
            "4 TRANSISTOR · 2 STADI DI CLIPPING A DIODI",
        ),
        mx + mw / 2.0,
        my + 70.0,
        Align::Center,
        1.0,
        p.engraving_dim,
    );

    // Screens.
    for (x, y, w, h) in [SCOPE, DISPLAY, CURVE] {
        draw::screen(cr, p, x, y, w, h);
    }
    // Knobs: scale, label, body.
    for k in knob_defs() {
        let big = k.r > 40.0;
        draw::knob_scale(cr, p, k.x, k.y, k.r, if big { 10 } else { 8 }, bipolar(k.p));
        draw::font(cr, if big { 17.0 } else { 14.0 }, true);
        draw::engraved(
            cr,
            param_label(k.p),
            k.x,
            k.y - k.r * 1.62,
            Align::Center,
            2.0,
            p.engraving,
        );
        draw::knob_body(cr, p, k.x, k.y, k.r);
    }
    // Section rules.
    rgba(cr, p.engraving_dim, 0.35);
    cr.set_line_width(1.2);
    cr.move_to(60.0, 668.0);
    cr.line_to(W - 60.0, 668.0);
    let _ = cr.stroke();
    // Bottom row labels.
    draw::font(cr, 14.0, true);
    draw::engraved(
        cr,
        tr("X-OVER", "CROSSOVER"),
        XOVER_SW.0,
        852.0,
        Align::Center,
        2.0,
        p.engraving,
    );
    draw::font(cr, 11.0, true);
    draw::engraved(
        cr,
        "ON",
        XOVER_SW.0 + 36.0,
        XOVER_SW.1 - 14.0,
        Align::Left,
        1.0,
        p.engraving_dim,
    );
    draw::engraved(
        cr,
        "OFF",
        XOVER_SW.0 + 36.0,
        XOVER_SW.1 + 26.0,
        Align::Left,
        1.0,
        p.engraving_dim,
    );
    draw::font(cr, 14.0, true);
    let (ox, _, _, _) = os_button(0);
    let (lx, _, lw, _) = os_button(3);
    draw::engraved(
        cr,
        tr("OVERSAMPLING", "SOVRACAMPIONAMENTO"),
        (ox + lx + lw) / 2.0,
        852.0,
        Align::Center,
        2.0,
        p.engraving,
    );
    draw::font(cr, 13.0, true);
    draw::engraved(cr, "IN", 1000.0, 892.0, Align::Right, 1.0, p.engraving);
    draw::engraved(cr, "OUT", 1000.0, 932.0, Align::Right, 1.0, p.engraving);
    draw::font(cr, 11.0, true);
    draw::engraved(
        cr,
        "-48",
        1016.0,
        960.0,
        Align::Center,
        0.0,
        p.engraving_dim,
    );
    draw::engraved(
        cr,
        "-24",
        1016.0 + 470.0 * 0.5,
        960.0,
        Align::Center,
        0.0,
        p.engraving_dim,
    );
    draw::engraved(
        cr,
        "-12",
        1016.0 + 470.0 * 0.75,
        960.0,
        Align::Center,
        0.0,
        p.engraving_dim,
    );
    draw::engraved(
        cr,
        "0 dBFS",
        1486.0,
        960.0,
        Align::Center,
        0.0,
        p.engraving_dim,
    );
    draw::font(cr, 12.0, true);
    draw::engraved(
        cr,
        tr("BYPASS / ON", "BYPASS / ON"),
        FOOT.0 + 74.0,
        LED.1 + 5.0,
        Align::Left,
        1.5,
        p.engraving_dim,
    );
}

fn led_meter(cr: &cairo::Context, x: f64, y: f64, w: f64, level: f32, clip: bool) {
    let n = 30;
    let seg = w / f64::from(n);
    let db = 20.0 * f64::from(level.max(1e-9)).log10();
    let lit = ((db + 48.0) / 48.0 * f64::from(n)).clamp(0.0, f64::from(n));
    for i in 0..n {
        let t = f64::from(i) / f64::from(n);
        let col = if t > 0.9 {
            (1.0, 0.2, 0.15)
        } else if t > 0.75 {
            (1.0, 0.78, 0.2)
        } else {
            (0.25, 1.0, 0.45)
        };
        let on = f64::from(i) < lit || (clip && i == n - 1);
        rgba(cr, col, if on { 0.95 } else { 0.12 });
        draw::rounded(cr, x + f64::from(i) * seg + 1.0, y, seg - 3.0, 14.0, 2.0);
        let _ = cr.fill();
    }
}

fn dynamic_layer(s: &mut FaceState, cr: &cairo::Context, p: &Palette) {
    // Knob pointers and values.
    for k in knob_defs() {
        let v = s.sound.get(k.p);
        let active = matches!(s.hover, Hit::Knob(q) if q == k.p)
            || matches!(s.drag, Some(Drag::Knob { p: q, .. }) if q == k.p);
        draw::knob_pointer(
            cr,
            p,
            k.x,
            k.y,
            k.r,
            f64::from(k.p.to_norm(v)),
            bipolar(k.p),
            active,
        );
        draw::mono(cr, if k.r > 40.0 { 15.0 } else { 13.0 }, true);
        rgba(
            cr,
            if active {
                p.accent_hot
            } else {
                p.engraving_dim
            },
            1.0,
        );
        draw::text(
            cr,
            &format_value(k.p, v),
            k.x,
            k.y + k.r * 1.62 + 6.0,
            Align::Center,
            0.0,
        );
    }
    // Crossover toggle and its state LED.
    let xo = s.sound.get(Param::Xover) > 0.5;
    draw::toggle(cr, XOVER_SW.0, XOVER_SW.1, xo);
    draw::led(
        cr,
        XOVER_SW.0 - 40.0,
        XOVER_SW.1,
        5.0,
        p.led,
        if xo { 1.0 } else { 0.0 },
    );
    // Oversampling selector.
    let os = s.sound.get(Param::Oversampling) as usize;
    for (i, factor) in OVERSAMPLING.iter().enumerate() {
        let (x, y, w, h) = os_button(i);
        let sel = i == os;
        let hov = s.hover == Hit::Os(i);
        draw::rounded(cr, x, y, w, h, 6.0);
        let gr = cairo::LinearGradient::new(x, y, x, y + h);
        gr.add_color_stop_rgb(0.0, 0.22, 0.225, 0.24);
        gr.add_color_stop_rgb(1.0, 0.06, 0.062, 0.07);
        let _ = cr.set_source(&gr);
        let _ = cr.fill_preserve();
        rgba(
            cr,
            if sel {
                p.accent
            } else if hov {
                p.engraving
            } else {
                (0.0, 0.0, 0.0)
            },
            0.9,
        );
        cr.set_line_width(if sel { 2.5 } else { 1.5 });
        let _ = cr.stroke();
        draw::led(
            cr,
            x + 12.0,
            y + h / 2.0,
            3.5,
            p.led,
            if sel { 1.0 } else { 0.0 },
        );
        draw::font(cr, 15.0, true);
        rgb(cr, if sel { p.engraving } else { p.engraving_dim });
        draw::text(
            cr,
            &format!("{factor}×"),
            x + w / 2.0 + 7.0,
            y + h / 2.0 + 5.5,
            Align::Center,
            0.0,
        );
    }
    // Meters (real peaks).
    let now = Instant::now();
    let held = |t: Option<Instant>| t.is_some_and(|t| now.duration_since(t).as_millis() < 1500);
    led_meter(cr, 1016.0, 880.0, 470.0, s.in_level, held(s.in_clip));
    led_meter(cr, 1016.0, 920.0, 470.0, s.out_level, held(s.out_clip));
    // Footswitch and status LED.
    let active = s.telemetry.active.load(Ordering::Relaxed) == 1 || s.engaged;
    draw::led(
        cr,
        LED.0,
        LED.1,
        LED.2,
        p.led,
        if s.engaged { 1.0 } else { 0.0 },
    );
    let _ = active;
    draw::footswitch(
        cr,
        FOOT.0,
        FOOT.1,
        FOOT.2,
        s.foot_down,
        s.hover == Hit::Footswitch,
    );

    scope(s, cr, p);
    display(s, cr, p);
    curve_editor(s, cr, p);
    for (x, y, w, h) in [SCOPE, DISPLAY, CURVE] {
        draw::glass(cr, p, x, y, w, h);
    }
}

fn panel_title(cr: &cairo::Context, p: &Palette, x: f64, y: f64, t: &str) {
    draw::font(cr, 12.0, true);
    rgb(cr, p.screen_dim);
    draw::text(cr, t, x, y, Align::Left, 2.0);
}

fn scope(s: &mut FaceState, cr: &cairo::Context, p: &Palette) {
    let (x, y, w, h) = SCOPE;
    panel_title(
        cr,
        p,
        x + 14.0,
        y + 22.0,
        tr(
            "OSCILLOSCOPE · REAL SIGNAL",
            "OSCILLOSCOPIO · SEGNALE REALE",
        ),
    );
    let (px, py, pw, ph) = (x + 12.0, y + 34.0, w - 24.0, h - 46.0);
    // Grid.
    rgba(cr, p.screen_dim, 0.35);
    cr.set_line_width(1.0);
    for i in 0..=10 {
        let gx = px + pw * f64::from(i) / 10.0;
        cr.move_to(gx, py);
        cr.line_to(gx, py + ph);
    }
    for i in 0..=8 {
        let gy = py + ph * f64::from(i) / 8.0;
        cr.move_to(px, gy);
        cr.line_to(px + pw, gy);
    }
    let _ = cr.stroke();
    rgba(cr, p.screen_dim, 0.7);
    cr.move_to(px, py + ph / 2.0);
    cr.line_to(px + pw, py + ph / 2.0);
    let _ = cr.stroke();

    let rate = if s.rate > 0 { s.rate } else { 48_000 };
    // 25 ms window, triggered on a rising zero crossing of the input.
    let win = ((f64::from(rate) * 0.025) as usize).min(s.scope_in.len() / 2);
    let n = s.scope_in.len();
    let peak_in = s.scope_in.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let peak_out = s.scope_out.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let hyst = peak_in * 0.1;
    let mut start = n - win;
    let mut armed = false;
    for (i, &v) in s.scope_in.iter().enumerate().take(n - win).skip(n / 4) {
        if v < -hyst {
            armed = true;
        } else if armed && v >= 0.0 {
            start = i;
            armed = false;
        }
    }
    // Common auto-zoom (both traces keep their true ratio).
    let peak = peak_in.max(peak_out).max(1e-4);
    let target = (0.9 / peak).clamp(1.0, 64.0);
    s.zoom = if target < s.zoom {
        target
    } else {
        s.zoom + (target - s.zoom) * 0.08
    };
    let zoom = s.zoom;
    let _ = cr.save();
    cr.rectangle(px, py, pw, ph);
    cr.clip();
    for (data, col) in [(&s.scope_in, p.trace_in), (&s.scope_out, p.trace_out)] {
        cr.set_line_width(2.0);
        rgba(cr, col, 0.9);
        for i in 0..win {
            let v = data[start + i] * zoom;
            let xx = px + pw * i as f64 / (win - 1) as f64;
            let yy = py + ph / 2.0 - f64::from(v.clamp(-1.1, 1.1)) * ph / 2.0;
            if i == 0 {
                cr.move_to(xx, yy);
            } else {
                cr.line_to(xx, yy);
            }
        }
        let _ = cr.stroke();
    }
    let _ = cr.restore();
    // Legend and readouts.
    draw::font(cr, 12.0, true);
    let ly = y + 22.0;
    rgb(cr, p.trace_in);
    draw::text(cr, tr("— IN", "— ING"), x + w - 190.0, ly, Align::Left, 0.0);
    rgb(cr, p.trace_out);
    draw::text(
        cr,
        tr("— OUT", "— USC"),
        x + w - 132.0,
        ly,
        Align::Left,
        0.0,
    );
    rgb(cr, p.screen_dim);
    draw::text(
        cr,
        &format!("×{}", i18n::num(f64::from(zoom), 1)),
        x + w - 16.0,
        ly,
        Align::Right,
        0.0,
    );
    draw::mono(cr, 11.0, false);
    draw::text(cr, "25 ms", px + pw - 4.0, py + ph - 6.0, Align::Right, 0.0);
    if peak_in < 1e-4 && peak_out < 1e-4 {
        draw::font(cr, 18.0, true);
        rgba(cr, p.screen_dim, 0.9);
        draw::text(
            cr,
            tr("NO SIGNAL", "NESSUN SEGNALE"),
            px + pw / 2.0,
            py + ph / 2.0 - 12.0,
            Align::Center,
            3.0,
        );
    }
    draw::font(cr, 12.0, true);
    let mut tag_x = px + 6.0;
    let mut tag = |t: &str, on: bool, col| {
        rgba(cr, col, if on { 0.95 } else { 0.25 });
        let w = draw::text(cr, t, tag_x, py + ph - 6.0, Align::Left, 1.0);
        tag_x += w + 14.0;
    };
    tag(
        if s.engaged { "ON" } else { "BYPASS" },
        true,
        if s.engaged {
            p.trace_out
        } else {
            p.screen_text
        },
    );
    tag("GATE", s.gate_closed > 0.5, p.accent_hot);
}

fn display(s: &mut FaceState, cr: &cairo::Context, p: &Palette) {
    let (x, y, w, _) = DISPLAY;
    let now = Instant::now();
    panel_title(cr, p, x + 14.0, y + 22.0, "PRESET");
    draw::mono(cr, 12.0, true);
    rgb(cr, p.screen_dim);
    if s.preset_pos.1 > 0 {
        draw::text(
            cr,
            &format!("{:02}/{:02}", s.preset_pos.0 + 1, s.preset_pos.1),
            x + w - 14.0,
            y + 22.0,
            Align::Right,
            0.0,
        );
    }
    // Arrows and name.
    let hl = |hh: Hit| {
        if s.hover == hh {
            p.screen_text
        } else {
            p.screen_dim
        }
    };
    rgb(cr, hl(Hit::PresetPrev));
    draw::arrow(cr, x + 20.0, y + 68.0, 16.0, -1.0);
    rgb(cr, hl(Hit::PresetNext));
    draw::arrow(cr, x + w - 20.0, y + 68.0, 16.0, 1.0);
    let mut name = s.preset.clone();
    draw::font(cr, 24.0, true);
    while draw::text_width(cr, &name, 0.0) > w - 90.0 && name.chars().count() > 3 {
        name.pop();
    }
    if name.len() < s.preset.len() {
        name.push('…');
    }
    rgb(
        cr,
        if s.hover == Hit::PresetName {
            p.accent_hot
        } else {
            p.screen_text
        },
    );
    draw::text(cr, &name, x + w / 2.0, y + 76.0, Align::Center, 0.0);
    if s.modified {
        draw::font(cr, 11.0, true);
        rgb(cr, p.accent_hot);
        draw::text(
            cr,
            tr("EDITED", "MODIFICATO"),
            x + w / 2.0,
            y + 96.0,
            Align::Center,
            2.0,
        );
    }
    // Centre: message, last touched parameter, or the model.
    let msg = s
        .message
        .as_ref()
        .filter(|(_, t)| now.duration_since(*t).as_secs_f32() < 3.0);
    let touched = s
        .touched
        .filter(|(_, t)| now.duration_since(*t).as_secs_f32() < 4.0);
    if let Some((m, _)) = msg {
        draw::font(cr, 17.0, true);
        rgb(cr, p.accent_hot);
        let mut line = String::new();
        let mut yy = y + 140.0;
        for word in m.split(' ') {
            let try_line = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if draw::text_width(cr, &try_line, 0.0) > w - 30.0 && !line.is_empty() {
                draw::text(cr, &line, x + w / 2.0, yy, Align::Center, 0.0);
                yy += 22.0;
                line = word.to_string();
            } else {
                line = try_line;
            }
        }
        draw::text(cr, &line, x + w / 2.0, yy, Align::Center, 0.0);
    } else if let Some((pp, _)) = touched {
        draw::font(cr, 13.0, true);
        rgb(cr, p.screen_dim);
        draw::text(
            cr,
            param_label(pp),
            x + w / 2.0,
            y + 128.0,
            Align::Center,
            3.0,
        );
        draw::mono(cr, 34.0, true);
        rgb(cr, p.screen_text);
        draw::text(
            cr,
            &format_value(pp, s.sound.get(pp)),
            x + w / 2.0,
            y + 166.0,
            Align::Center,
            0.0,
        );
    } else {
        let m = &MODELS[0];
        draw::font(cr, 13.0, true);
        rgb(cr, p.screen_dim);
        draw::text(
            cr,
            tr("CIRCUIT", "CIRCUITO"),
            x + w / 2.0,
            y + 128.0,
            Align::Center,
            3.0,
        );
        draw::font(cr, 24.0, true);
        rgb(cr, p.screen_text);
        draw::text(
            cr,
            tr(m.name.0, m.name.1),
            x + w / 2.0,
            y + 160.0,
            Align::Center,
            2.0,
        );
    }
    // Status lines (real values).
    draw::mono(cr, 12.0, false);
    let rate = if s.rate > 0 {
        format!("{} kHz", i18n::num(f64::from(s.rate) / 1000.0, 1))
    } else {
        "— kHz".into()
    };
    let ms = |n: u32| {
        if s.rate > 0 {
            f64::from(n) * 1000.0 / f64::from(s.rate)
        } else {
            0.0
        }
    };
    let l1 = format!(
        "{rate} · Q {} · +{} ms · {}×",
        if s.block > 0 {
            s.block.to_string()
        } else {
            "—".into()
        },
        i18n::num(ms(s.latency), 2),
        s.factor.max(1)
    );
    let l2 = format!("DSP {} %", (s.load_shown * 100.0).round());
    let mut yy = y + 196.0;
    for (line, col) in [
        (l1, p.screen_text),
        (
            format!("{} {}", tr("IN ", "ING"), s.status.input),
            p.screen_dim,
        ),
        (
            format!("{} {}", tr("OUT", "USC"), s.status.output),
            p.screen_dim,
        ),
        (format!("{} · {}", s.status.source, l2), p.screen_dim),
    ] {
        rgb(cr, col);
        let mut t = line;
        while draw::text_width(cr, &t, 0.0) > w - 28.0 && t.chars().count() > 4 {
            t.pop();
        }
        draw::text(cr, &t, x + 14.0, yy, Align::Left, 0.0);
        yy += 15.0;
    }
    if let Some(wn) = &s.status.warning {
        draw::font(cr, 11.0, true);
        rgb(cr, p.accent_hot);
        draw::text(cr, wn, x + w / 2.0, y + 110.0, Align::Center, 0.0);
    }
    // Soft keys.
    for (i, k) in SOFT_KEYS.iter().enumerate() {
        let (kx, ky, kw, kh) = soft_key_rect(i);
        let hov = s.hover == Hit::Soft(*k);
        let lit = matches!(k, SoftKey::Play) && s.status.wav_playing;
        let enabled = !matches!(k, SoftKey::Play) || s.status.wav_loaded;
        draw::rounded(cr, kx, ky, kw, kh, 5.0);
        rgba(
            cr,
            if lit { p.screen_text } else { p.screen_dim },
            if lit { 0.35 } else { 0.12 },
        );
        let _ = cr.fill_preserve();
        rgba(
            cr,
            if hov { p.screen_text } else { p.screen_dim },
            if enabled { 0.9 } else { 0.3 },
        );
        cr.set_line_width(1.3);
        let _ = cr.stroke();
        let label = match k {
            SoftKey::Save => tr("SAVE", "SALVA"),
            SoftKey::SaveAs => tr("SAVE AS", "SALVA…"),
            SoftKey::Delete => tr("DELETE", "ELIMINA"),
            SoftKey::Wav => "WAV…",
            SoftKey::Play => {
                if s.status.wav_playing {
                    tr("STOP", "STOP")
                } else {
                    tr("PLAY", "PLAY")
                }
            }
        };
        draw::font(cr, 11.0, true);
        rgba(
            cr,
            if hov { p.screen_text } else { p.screen_dim },
            if enabled { 1.0 } else { 0.35 },
        );
        draw::text(
            cr,
            label,
            kx + kw / 2.0,
            ky + kh / 2.0 + 4.0,
            Align::Center,
            0.5,
        );
    }
}

fn curve_editor(s: &mut FaceState, cr: &cairo::Context, p: &Palette) {
    let (x, y, _, h) = CURVE;
    panel_title(
        cr,
        p,
        x + 14.0,
        y + 22.0,
        tr("SHAPER CURVE", "CURVA DEL SHAPER"),
    );
    let (px, py, ps) = PLOT;
    // Operating range of the real signal (from the audio thread).
    let (rp, rn) = (s.range.0.min(1.0), s.range.1.min(1.0));
    if rp > 0.002 || rn > 0.002 {
        let (x0, _) = curve_to_plot(-rn, 0.0);
        let (x1, _) = curve_to_plot(rp, 0.0);
        rgba(cr, p.trace_in, 0.13);
        cr.rectangle(x0, py, x1 - x0, ps);
        let _ = cr.fill();
        rgba(cr, p.trace_in, 0.7);
        cr.set_line_width(2.0);
        for xx in [x0, x1] {
            cr.move_to(xx, py + ps - 10.0);
            cr.line_to(xx, py + ps);
        }
        let _ = cr.stroke();
    }
    // Grid and identity.
    rgba(cr, p.screen_dim, 0.35);
    cr.set_line_width(1.0);
    for i in 0..=4 {
        let t = f64::from(i) / 4.0;
        cr.move_to(px + ps * t, py);
        cr.line_to(px + ps * t, py + ps);
        cr.move_to(px, py + ps * t);
        cr.line_to(px + ps, py + ps * t);
    }
    let _ = cr.stroke();
    rgba(cr, p.screen_dim, 0.6);
    cr.set_dash(&[5.0, 5.0], 0.0);
    cr.move_to(px, py + ps);
    cr.line_to(px + ps, py);
    let _ = cr.stroke();
    cr.set_dash(&[], 0.0);
    // Curve.
    let c = &s.sound.curve;
    cr.set_line_width(3.0);
    rgb(cr, p.curve);
    for i in 0..=200 {
        let cx = -1.0 + 2.0 * i as f32 / 200.0;
        let (qx, qy) = curve_to_plot(cx, c.eval(cx));
        if i == 0 {
            cr.move_to(qx, qy);
        } else {
            cr.line_to(qx, qy);
        }
    }
    let _ = cr.stroke();
    for (i, &(cx, cy)) in c.points().iter().enumerate() {
        let (qx, qy) = curve_to_plot(cx, cy);
        let hot = s.hover == Hit::Point(i) || matches!(s.drag, Some(Drag::Point(j)) if j == i);
        cr.arc(
            qx,
            qy,
            if hot { 8.0 } else { 6.0 },
            0.0,
            std::f64::consts::TAU,
        );
        rgb(cr, if hot { p.accent_hot } else { p.screen_bg });
        let _ = cr.fill_preserve();
        rgb(cr, p.curve);
        cr.set_line_width(2.0);
        let _ = cr.stroke();
    }
    draw::font(cr, 11.0, true);
    rgb(cr, p.screen_dim);
    draw::text(
        cr,
        tr("IN", "ING"),
        px + ps,
        py + ps + 15.0,
        Align::Right,
        1.0,
    );
    draw::text(cr, tr("OUT", "USC"), px - 6.0, py + 10.0, Align::Right, 1.0);
    draw::font(cr, 10.5, false);
    draw::text(
        cr,
        tr(
            "drag · double-click: add/remove",
            "trascina · doppio clic: aggiungi/togli",
        ),
        x + 14.0,
        y + h - 9.0,
        Align::Left,
        0.0,
    );
    // Shape buttons.
    let current = SHAPES.iter().position(|(sh, ..)| Curve::shape(*sh) == *c);
    for i in 0..=SHAPES.len() {
        let (bx, by, bw, bh) = shape_button(i);
        let label = if let Some((_, en, it)) = SHAPES.get(i) {
            tr(en, it)
        } else {
            tr("MIRROR +/-", "SPECCHIA +/-")
        };
        let sel = current == Some(i);
        let hov = s.hover == Hit::ShapeButton(i);
        draw::rounded(cr, bx, by, bw, bh, 5.0);
        rgba(cr, p.screen_text, if sel { 0.28 } else { 0.07 });
        let _ = cr.fill_preserve();
        rgba(
            cr,
            if hov || sel {
                p.screen_text
            } else {
                p.screen_dim
            },
            0.9,
        );
        cr.set_line_width(1.3);
        let _ = cr.stroke();
        draw::font(cr, 13.0, true);
        rgb(
            cr,
            if hov || sel {
                p.screen_text
            } else {
                p.screen_dim
            },
        );
        draw::text(
            cr,
            label,
            bx + bw / 2.0,
            by + bh / 2.0 + 5.0,
            Align::Center,
            1.5,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_parameter_has_a_control_on_the_face() {
        // Knobs cover every continuous parameter; the X-OVER toggle and the
        // oversampling selector the two discrete ones; Model has one value.
        let mut covered: Vec<Param> = knob_defs().iter().map(|k| k.p).collect();
        covered.extend([Param::Xover, Param::Oversampling, Param::Model]);
        for p in falco_distortion_dsp::params::ALL {
            assert!(covered.contains(&p), "{p:?} has no control");
        }
    }

    #[test]
    fn controls_do_not_overlap() {
        let knobs = knob_defs();
        for (i, a) in knobs.iter().enumerate() {
            for b in &knobs[i + 1..] {
                let d = (a.x - b.x).hypot(a.y - b.y);
                assert!(d > (a.r + b.r) * 1.15 + 20.0, "{:?} vs {:?}", a.p, b.p);
            }
            assert!((a.x - FOOT.0).hypot(a.y - FOOT.1) > a.r + FOOT.2 + 20.0);
        }
        for i in 0..4 {
            let (x, y, w, h) = os_button(i);
            assert!(x + w < FOOT.0 - FOOT.2 && y + h < H - 40.0);
        }
        let (px, py, ps) = PLOT;
        assert!(px + ps < shape_button(0).0);
        assert!(py + ps < CURVE.1 + CURVE.3);
    }

    #[test]
    fn curve_plot_mapping_round_trips() {
        for &(x, y) in &[(-1.0f32, -1.0f32), (0.0, 0.0), (0.5, -0.25), (1.0, 1.0)] {
            let (px, py) = curve_to_plot(x, y);
            let (bx, by) = plot_to_curve(px, py);
            assert!((bx - x).abs() < 1e-5 && (by - y).abs() < 1e-5);
        }
    }

    #[test]
    fn values_are_printed_with_units() {
        assert_eq!(format_value(Param::Oversampling, 2.0), "4×");
        assert!(format_value(Param::MidFreq, 1500.0).ends_with("kHz"));
        assert!(format_value(Param::Volume, 3.0).starts_with('+'));
        assert!(format_value(Param::Blend, 55.0).ends_with('%'));
    }
}
