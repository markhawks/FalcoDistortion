// SPDX-License-Identifier: AGPL-3.0-or-later
//! The two pedal finishes and the GTK styling around the pedal.
//!
//! - **Falco Studio**: the look of Falco Mixer, Tuner and Recorder:
//!   charcoal panel, thin borders, cyan accents, green-on-teal display.
//! - **Space Pirate**: black gunmetal, bone-white engraving, crimson
//!   details, starfield and a teal "space" glass display.
//! - **Hellfire**: black steel with stylised flames, red-orange engraving
//!   and an amber display.
//!
//! The window chrome uses FalcoMixer's Studio Dark stylesheet, copied
//! unchanged in `assets/falcomixer/`.
use gtk4::{self as gtk, gdk, glib, prelude::*};

pub const MIXER_CSS: &str = include_str!("../assets/falcomixer/style.css");
pub const FALCON_SVG: &[u8] = include_bytes!("../assets/falcomixer/falcon.svg");

pub type Rgb = (f64, f64, f64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeKind {
    Studio,
    SpacePirate,
    Hellfire,
}

impl ThemeKind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Studio => "falco-studio",
            Self::SpacePirate => "space-pirate",
            Self::Hellfire => "hellfire",
        }
    }

    /// In selector order.
    pub const ALL: [ThemeKind; 3] = [Self::Studio, Self::SpacePirate, Self::Hellfire];

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "falco-studio" => Some(Self::Studio),
            "space-pirate" => Some(Self::SpacePirate),
            "hellfire" => Some(Self::Hellfire),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Studio => "Falco Studio",
            Self::SpacePirate => "Space Pirate",
            Self::Hellfire => "Hellfire",
        }
    }

    pub fn palette(self) -> Palette {
        match self {
            // Colours of Falco Mixer's Studio Dark and Falco Tuner's display.
            Self::Studio => Palette {
                kind: self,
                metal_top: (0.170, 0.184, 0.204),
                metal_bottom: (0.105, 0.115, 0.130),
                bevel: (0.29, 0.314, 0.337),
                engraving: (0.91, 0.925, 0.933),
                engraving_dim: (0.667, 0.741, 0.757),
                accent: (0.13, 0.88, 0.90),
                accent_hot: (0.28, 1.0, 0.46),
                pointer: (0.13, 0.88, 0.90),
                knob_cap: (0.105, 0.115, 0.130),
                knob_rim: (0.55, 0.58, 0.62),
                screen_bg: (0.031, 0.055, 0.063),
                screen_text: (0.28, 1.0, 0.46),
                screen_dim: (0.40, 0.56, 0.56),
                trace_in: (0.13, 0.88, 0.90),
                trace_out: (0.28, 1.0, 0.46),
                curve: (0.28, 1.0, 0.46),
                led: (1.0, 0.16, 0.14),
            },
            Self::SpacePirate => Palette {
                kind: self,
                metal_top: (0.125, 0.13, 0.142),
                metal_bottom: (0.035, 0.037, 0.043),
                bevel: (0.42, 0.45, 0.5),
                engraving: (0.90, 0.88, 0.80),
                engraving_dim: (0.58, 0.60, 0.60),
                accent: (0.80, 0.10, 0.16),
                accent_hot: (1.0, 0.32, 0.36),
                pointer: (0.93, 0.91, 0.84),
                knob_cap: (0.07, 0.075, 0.085),
                knob_rim: (0.62, 0.64, 0.68),
                screen_bg: (0.010, 0.040, 0.045),
                screen_text: (0.55, 1.0, 0.88),
                screen_dim: (0.20, 0.45, 0.42),
                trace_in: (0.35, 0.80, 1.0),
                trace_out: (1.0, 0.30, 0.36),
                curve: (0.55, 1.0, 0.88),
                led: (1.0, 0.18, 0.20),
            },
            Self::Hellfire => Palette {
                kind: self,
                metal_top: (0.13, 0.105, 0.10),
                metal_bottom: (0.035, 0.026, 0.026),
                bevel: (0.55, 0.35, 0.25),
                engraving: (1.0, 0.78, 0.52),
                engraving_dim: (0.72, 0.48, 0.34),
                accent: (1.0, 0.40, 0.08),
                accent_hot: (1.0, 0.75, 0.25),
                pointer: (1.0, 0.52, 0.14),
                knob_cap: (0.075, 0.06, 0.058),
                knob_rim: (0.66, 0.56, 0.50),
                screen_bg: (0.060, 0.016, 0.008),
                screen_text: (1.0, 0.66, 0.24),
                screen_dim: (0.50, 0.26, 0.10),
                trace_in: (1.0, 0.88, 0.50),
                trace_out: (1.0, 0.26, 0.06),
                curve: (1.0, 0.62, 0.20),
                led: (1.0, 0.30, 0.04),
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub kind: ThemeKind,
    pub metal_top: Rgb,
    pub metal_bottom: Rgb,
    pub bevel: Rgb,
    pub engraving: Rgb,
    pub engraving_dim: Rgb,
    pub accent: Rgb,
    pub accent_hot: Rgb,
    pub pointer: Rgb,
    pub knob_cap: Rgb,
    pub knob_rim: Rgb,
    pub screen_bg: Rgb,
    pub screen_text: Rgb,
    pub screen_dim: Rgb,
    pub trace_in: Rgb,
    pub trace_out: Rgb,
    pub curve: Rgb,
    pub led: Rgb,
}

const CSS: &str = r#"
.pedal-window {background:#08090a;}
.top .legend {font:bold 11px sans-serif;letter-spacing:1px;color:#aabdc1;}
.top dropdown button {min-height:26px;padding-top:1px;padding-bottom:1px;}
.top .route {min-width:150px;}
.top .route-state {font:bold 10px sans-serif;letter-spacing:1px;padding:2px 6px;border-radius:5px;}
.top .route-state.ok {color:#08120a;background:#47ff76;}
.top .route-state.wait {color:#1a1406;background:#ffca42;}
.top .route-state.off {color:#aabdc1;background:#24282d;}
.top .route-state.bad {color:white;background:#b3261e;}
.top button.wav:checked {background:linear-gradient(#312513,#503b16);color:#ffdc76;border-color:#c39c50;}
.top windowcontrols button {min-width:26px;min-height:26px;padding:2px;border-radius:13px;background:#24282d;border:1px solid #4a5056;color:#e8ecee;}
.top windowcontrols button:hover {background:#424850;}
.top windowcontrols button.close:hover {background:#7a2a2c;border-color:#ff8569;}
.preset-list row {padding:4px 10px;}
.preset-list row label.factory {color:#aabdc1;font-size:10px;}
.statusline {font-size:12px;color:#aabdc1;padding:3px 14px 5px 14px;background:#111316;border-top:1px solid #000;}
.statusline .warn {color:#ffca42;}
"#;

pub fn install() {
    let display = gdk::Display::default().expect("no GTK display");
    for css in [MIXER_CSS, CSS] {
        let p = gtk::CssProvider::new();
        p.load_from_data(css);
        gtk::style_context_add_provider_for_display(
            &display,
            &p,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

/// The Falco falcon (FalcoMixer's logo) rasterised at `size` px.
pub fn falcon_pixbuf(size: i32) -> Option<gtk::gdk_pixbuf::Pixbuf> {
    let stream = gtk::gio::MemoryInputStream::from_bytes(&glib::Bytes::from_static(FALCON_SVG));
    gtk::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        size,
        size,
        true,
        gtk::gio::Cancellable::NONE,
    )
    .ok()
}

pub fn falcon_texture() -> Option<gdk::Texture> {
    gdk::Texture::from_bytes(&glib::Bytes::from_static(FALCON_SVG)).ok()
}

/// Render a window offscreen to PNG (screen capture by other programs is
/// not allowed on GNOME/Wayland). Same approach as Falco Tuner.
pub fn save_png(win: &gtk::ApplicationWindow, path: &std::path::Path) -> Result<(), String> {
    let (w, h) = (f64::from(win.width()), f64::from(win.height()));
    if !win.is_mapped() || w < 1. || h < 1. {
        return Err("window not drawn yet".into());
    }
    let paintable = gtk::WidgetPaintable::new(Some(win));
    let snap = gtk::Snapshot::new();
    paintable.snapshot(&snap, w, h);
    let node = snap.to_node().ok_or("empty window")?;
    let renderer = win.renderer().ok_or("no renderer")?;
    let texture = renderer.render_texture(
        &node,
        Some(&gtk::graphene::Rect::new(0., 0., w as f32, h as f32)),
    );
    texture.save_to_png(path).map_err(|e| e.to_string())
}
