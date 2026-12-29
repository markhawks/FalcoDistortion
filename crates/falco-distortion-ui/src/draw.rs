// SPDX-License-Identifier: AGPL-3.0-or-later
//! Cairo drawing of the pedal hardware: enclosure, screws, knobs,
//! footswitch, LED, toggles, engraved text, and the theme artwork
//! (stylised flames, a starfield and planet). Everything is
//! vector-drawn here: no third-party artwork.
use crate::theme::{Palette, Rgb, ThemeKind};
use gtk4::cairo::{self, Context, LinearGradient, RadialGradient};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

pub fn rgb(cr: &Context, c: Rgb) {
    cr.set_source_rgb(c.0, c.1, c.2);
}

pub fn rgba(cr: &Context, c: Rgb, a: f64) {
    cr.set_source_rgba(c.0, c.1, c.2, a);
}

pub fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    (
        a.0 + (b.0 - a.0) * t,
        a.1 + (b.1 - a.1) * t,
        a.2 + (b.2 - a.2) * t,
    )
}

pub fn rounded(cr: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}

/// Deterministic pseudo-random sequence (artwork must not flicker).
pub struct Lcg(u32);

impl Lcg {
    pub fn new(seed: u32) -> Self {
        Self(seed)
    }
    pub fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f64::from(self.0 >> 8) / f64::from(1u32 << 24)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub fn font(cr: &Context, size: f64, bold: bool) {
    cr.select_font_face(
        "Sans",
        cairo::FontSlant::Normal,
        if bold {
            cairo::FontWeight::Bold
        } else {
            cairo::FontWeight::Normal
        },
    );
    cr.set_font_size(size);
}

pub fn mono(cr: &Context, size: f64, bold: bool) {
    cr.select_font_face(
        "Monospace",
        cairo::FontSlant::Normal,
        if bold {
            cairo::FontWeight::Bold
        } else {
            cairo::FontWeight::Normal
        },
    );
    cr.set_font_size(size);
}

/// Text with optional letter spacing; `y` is the baseline.
pub fn text(cr: &Context, s: &str, x: f64, y: f64, align: Align, spacing: f64) -> f64 {
    let width = text_width(cr, s, spacing);
    let x0 = match align {
        Align::Left => x,
        Align::Center => x - width / 2.0,
        Align::Right => x - width,
    };
    if spacing == 0.0 {
        cr.move_to(x0, y);
        let _ = cr.show_text(s);
    } else {
        let mut cx = x0;
        let mut buf = [0u8; 4];
        for ch in s.chars() {
            let g = ch.encode_utf8(&mut buf);
            cr.move_to(cx, y);
            let _ = cr.show_text(g);
            cx += cr.text_extents(g).map(|e| e.x_advance()).unwrap_or(0.0) + spacing;
        }
    }
    width
}

pub fn text_width(cr: &Context, s: &str, spacing: f64) -> f64 {
    if spacing == 0.0 {
        return cr.text_extents(s).map(|e| e.x_advance()).unwrap_or(0.0);
    }
    let mut w = 0.0;
    let mut buf = [0u8; 4];
    let n = s.chars().count();
    for ch in s.chars() {
        w += cr
            .text_extents(ch.encode_utf8(&mut buf))
            .map(|e| e.x_advance())
            .unwrap_or(0.0);
    }
    w + spacing * n.saturating_sub(1) as f64
}

/// Engraved / screen-printed label: dark shadow under a light print.
pub fn engraved(cr: &Context, s: &str, x: f64, y: f64, align: Align, spacing: f64, color: Rgb) {
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.75);
    text(cr, s, x + 1.2, y + 1.6, align, spacing);
    rgb(cr, color);
    text(cr, s, x, y, align, spacing);
}

/// Brushed black metal enclosure with bevel.
pub fn enclosure(cr: &Context, p: &Palette, x: f64, y: f64, w: f64, h: f64, r: f64) {
    // Drop shadow.
    for i in 0..8 {
        let o = f64::from(i) * 2.0;
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.08);
        rounded(cr, x - o * 0.3, y + o, w + o * 0.6, h, r + o);
        let _ = cr.fill();
    }
    let g = LinearGradient::new(x, y, x + w * 0.2, y + h);
    g.add_color_stop_rgb(0.0, p.metal_top.0, p.metal_top.1, p.metal_top.2);
    g.add_color_stop_rgb(1.0, p.metal_bottom.0, p.metal_bottom.1, p.metal_bottom.2);
    rounded(cr, x, y, w, h, r);
    let _ = cr.set_source(&g);
    let _ = cr.fill_preserve();
    if p.kind == ThemeKind::Studio {
        // Studio panel: flat, a thin light border like Falco Mixer's cards.
        cr.new_path();
        rounded(cr, x + 1.5, y + 1.5, w - 3.0, h - 3.0, r - 1.5);
        rgb(cr, p.bevel);
        cr.set_line_width(3.0);
        let _ = cr.stroke();
        rounded(cr, x, y, w, h, r);
        cr.set_source_rgb(0.0, 0.0, 0.0);
        cr.set_line_width(2.0);
        let _ = cr.stroke();
        return;
    }
    let _ = cr.save();
    cr.clip();
    // Brushing: thin horizontal streaks.
    let mut rng = Lcg::new(7);
    let mut yy = y;
    while yy < y + h {
        let a = 0.015 + rng.unit() * 0.045;
        let light = rng.unit() > 0.5;
        if light {
            cr.set_source_rgba(1.0, 1.0, 1.0, a * 0.6);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, a);
        }
        cr.set_line_width(0.6 + rng.unit());
        let x0 = x + rng.unit() * w * 0.3;
        cr.move_to(x0, yy);
        cr.line_to(x0 + w * (0.4 + rng.unit() * 0.7), yy);
        let _ = cr.stroke();
        yy += 1.3 + rng.unit() * 1.8;
    }
    // Sheen.
    let s = LinearGradient::new(x, y, x + w, y + h * 0.6);
    s.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.0);
    s.add_color_stop_rgba(0.45, 1.0, 1.0, 1.0, 0.05);
    s.add_color_stop_rgba(0.55, 1.0, 1.0, 1.0, 0.0);
    let _ = cr.set_source(&s);
    let _ = cr.paint();
    let _ = cr.restore();
    // Bevel.
    rounded(cr, x + 2.0, y + 2.0, w - 4.0, h - 4.0, r - 2.0);
    cr.set_line_width(3.0);
    let b = LinearGradient::new(x, y, x, y + h);
    b.add_color_stop_rgba(0.0, p.bevel.0, p.bevel.1, p.bevel.2, 0.65);
    b.add_color_stop_rgba(0.5, p.bevel.0, p.bevel.1, p.bevel.2, 0.08);
    b.add_color_stop_rgba(1.0, 0.0, 0.0, 0.0, 0.7);
    let _ = cr.set_source(&b);
    let _ = cr.stroke();
    rounded(cr, x, y, w, h, r);
    cr.set_line_width(2.0);
    cr.set_source_rgb(0.0, 0.0, 0.0);
    let _ = cr.stroke();
}

pub fn screw(cr: &Context, cx: f64, cy: f64, r: f64, angle: f64) {
    let g = RadialGradient::new(cx - r * 0.3, cy - r * 0.3, r * 0.1, cx, cy, r);
    g.add_color_stop_rgb(0.0, 0.85, 0.86, 0.88);
    g.add_color_stop_rgb(0.6, 0.45, 0.46, 0.5);
    g.add_color_stop_rgb(1.0, 0.15, 0.15, 0.17);
    cr.arc(cx, cy, r, 0.0, TAU);
    let _ = cr.set_source(&g);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.8);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
    // Hex socket.
    cr.set_source_rgba(0.05, 0.05, 0.06, 0.9);
    for i in 0..6 {
        let a = angle + f64::from(i) * TAU / 6.0;
        let (px, py) = (cx + a.cos() * r * 0.45, cy + a.sin() * r * 0.45);
        if i == 0 {
            cr.move_to(px, py);
        } else {
            cr.line_to(px, py);
        }
    }
    cr.close_path();
    let _ = cr.fill();
}

/// Recessed panel (screens, sections).
pub fn recess(cr: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    rounded(cr, x - 3.0, y - 3.0, w + 6.0, h + 6.0, r + 3.0);
    let g = LinearGradient::new(x, y - 3.0, x, y + h + 3.0);
    g.add_color_stop_rgba(0.0, 0.0, 0.0, 0.0, 0.85);
    g.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.12);
    let _ = cr.set_source(&g);
    let _ = cr.fill();
}

/// Glass screen with a faint glow and scanlines.
pub fn screen(cr: &Context, p: &Palette, x: f64, y: f64, w: f64, h: f64) {
    if p.kind == ThemeKind::Studio {
        // Falco Tuner's display: dark teal glass, teal border, no scanlines.
        rounded(cr, x, y, w, h, 12.0);
        let g = LinearGradient::new(x, y, x, y + h);
        g.add_color_stop_rgb(0.0, 0.031, 0.055, 0.063);
        g.add_color_stop_rgb(1.0, 0.067, 0.129, 0.141);
        let _ = cr.set_source(&g);
        let _ = cr.fill();
        return;
    }
    recess(cr, x, y, w, h, 10.0);
    rounded(cr, x, y, w, h, 10.0);
    let g = RadialGradient::new(
        x + w / 2.0,
        y + h / 2.0,
        10.0,
        x + w / 2.0,
        y + h / 2.0,
        w.max(h) * 0.7,
    );
    let c = p.screen_bg;
    g.add_color_stop_rgb(0.0, c.0 * 1.8 + 0.01, c.1 * 1.8 + 0.01, c.2 * 1.8 + 0.01);
    g.add_color_stop_rgb(1.0, c.0, c.1, c.2);
    let _ = cr.set_source(&g);
    let _ = cr.fill();
    let _ = cr.save();
    rounded(cr, x, y, w, h, 10.0);
    cr.clip();
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.18);
    let mut yy = y;
    while yy < y + h {
        cr.rectangle(x, yy, w, 1.0);
        yy += 3.0;
    }
    let _ = cr.fill();
    let _ = cr.restore();
}

/// Glass reflection drawn over the screen content.
pub fn glass(cr: &Context, p: &Palette, x: f64, y: f64, w: f64, h: f64) {
    if p.kind == ThemeKind::Studio {
        rounded(cr, x, y, w, h, 12.0);
        cr.set_source_rgb(0.282, 0.392, 0.392);
        cr.set_line_width(2.0);
        let _ = cr.stroke();
        return;
    }
    let _ = cr.save();
    rounded(cr, x, y, w, h, 10.0);
    cr.clip();
    let g = LinearGradient::new(x, y, x + w * 0.3, y + h);
    g.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.07);
    g.add_color_stop_rgba(0.35, 1.0, 1.0, 1.0, 0.0);
    let _ = cr.set_source(&g);
    let _ = cr.paint();
    let _ = cr.restore();
    rounded(cr, x, y, w, h, 10.0);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.9);
    cr.set_line_width(2.0);
    let _ = cr.stroke();
}

/// Knob sweep: 300° from 7 o'clock to 5 o'clock.
pub const KNOB_START: f64 = PI * 2.0 / 3.0;
pub const KNOB_SWEEP: f64 = PI * 5.0 / 3.0;

/// Printed scale around a knob (static layer).
pub fn knob_scale(
    cr: &Context,
    p: &Palette,
    cx: f64,
    cy: f64,
    r: f64,
    ticks: usize,
    center_mark: bool,
) {
    let ro = r * 1.32;
    for i in 0..=ticks {
        let t = i as f64 / ticks as f64;
        let a = KNOB_START + t * KNOB_SWEEP;
        let major = i == 0 || i == ticks || (center_mark && i * 2 == ticks);
        let l = if major { r * 0.2 } else { r * 0.11 };
        rgba(cr, p.engraving_dim, if major { 0.95 } else { 0.7 });
        cr.set_line_width(if major { 2.2 } else { 1.4 });
        cr.move_to(cx + a.cos() * ro, cy + a.sin() * ro);
        cr.line_to(cx + a.cos() * (ro + l), cy + a.sin() * (ro + l));
        let _ = cr.stroke();
    }
}

/// Knob body: shadow, knurled skirt, metal cap (static, rotation-free).
pub fn knob_body(cr: &Context, p: &Palette, cx: f64, cy: f64, r: f64) {
    for i in 0..6 {
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.11);
        cr.arc(
            cx + 1.0,
            cy + 3.0 + f64::from(i) * 0.9,
            r * 1.06 + f64::from(i) * 0.8,
            0.0,
            TAU,
        );
        let _ = cr.fill();
    }
    // Skirt with knurling.
    let g = LinearGradient::new(cx - r, cy - r, cx + r, cy + r);
    g.add_color_stop_rgb(0.0, 0.32, 0.33, 0.36);
    g.add_color_stop_rgb(0.5, 0.08, 0.085, 0.09);
    g.add_color_stop_rgb(1.0, 0.02, 0.02, 0.025);
    cr.arc(cx, cy, r, 0.0, TAU);
    let _ = cr.set_source(&g);
    let _ = cr.fill();
    let n = (r * 1.6) as i32;
    cr.set_line_width(1.0);
    for i in 0..n {
        let a = f64::from(i) * TAU / f64::from(n);
        let light = (a - 3.9).cos() * 0.5 + 0.5;
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.05 + 0.22 * light);
        cr.move_to(cx + a.cos() * r * 0.8, cy + a.sin() * r * 0.8);
        cr.line_to(cx + a.cos() * r * 0.99, cy + a.sin() * r * 0.99);
        let _ = cr.stroke();
    }
    // Cap.
    let rc = r * 0.74;
    let g = RadialGradient::new(cx - rc * 0.35, cy - rc * 0.45, rc * 0.05, cx, cy, rc);
    let c = p.knob_cap;
    g.add_color_stop_rgb(0.0, c.0 + 0.36, c.1 + 0.36, c.2 + 0.38);
    g.add_color_stop_rgb(0.35, c.0 + 0.1, c.1 + 0.1, c.2 + 0.11);
    g.add_color_stop_rgb(1.0, c.0, c.1, c.2);
    cr.arc(cx, cy, rc, 0.0, TAU);
    let _ = cr.set_source(&g);
    let _ = cr.fill_preserve();
    rgba(cr, p.knob_rim, 0.55);
    cr.set_line_width(1.4);
    let _ = cr.stroke();
    // Concentric machining rings.
    for k in 1..5 {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.025);
        cr.arc(cx, cy, rc * f64::from(k) / 5.0, 0.0, TAU);
        let _ = cr.stroke();
    }
}

/// Pointer line on the cap and the value arc on the scale ring.
#[allow(clippy::too_many_arguments)]
pub fn knob_pointer(
    cr: &Context,
    p: &Palette,
    cx: f64,
    cy: f64,
    r: f64,
    norm: f64,
    bipolar: bool,
    active: bool,
) {
    cr.new_path();
    let a = KNOB_START + norm.clamp(0.0, 1.0) * KNOB_SWEEP;
    // Value arc.
    let ra = r * 1.18;
    let from = if bipolar {
        KNOB_START + 0.5 * KNOB_SWEEP
    } else {
        KNOB_START
    };
    let (a0, a1) = if a >= from { (from, a) } else { (a, from) };
    if a1 - a0 > 1e-3 {
        rgba(cr, p.accent, if active { 0.95 } else { 0.7 });
        cr.set_line_width(r * 0.07);
        cr.set_line_cap(cairo::LineCap::Round);
        cr.arc(cx, cy, ra, a0, a1);
        let _ = cr.stroke();
        cr.set_line_cap(cairo::LineCap::Butt);
    }
    // Pointer.
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.6);
    cr.set_line_width(r * 0.13);
    cr.move_to(cx + a.cos() * r * 0.2 + 1.0, cy + a.sin() * r * 0.2 + 1.5);
    cr.line_to(cx + a.cos() * r * 0.7 + 1.0, cy + a.sin() * r * 0.7 + 1.5);
    let _ = cr.stroke();
    rgb(cr, p.pointer);
    cr.set_line_width(r * 0.085);
    cr.move_to(cx + a.cos() * r * 0.2, cy + a.sin() * r * 0.2);
    cr.line_to(cx + a.cos() * r * 0.7, cy + a.sin() * r * 0.7);
    let _ = cr.stroke();
    // Dot on the skirt.
    cr.arc(
        cx + a.cos() * r * 0.89,
        cy + a.sin() * r * 0.89,
        r * 0.055,
        0.0,
        TAU,
    );
    let _ = cr.fill();
    cr.set_line_cap(cairo::LineCap::Butt);
    if active {
        rgba(cr, p.accent_hot, 0.35);
        cr.set_line_width(2.0);
        cr.arc(cx, cy, r * 1.02, 0.0, TAU);
        let _ = cr.stroke();
    }
}

pub fn led(cr: &Context, cx: f64, cy: f64, r: f64, color: Rgb, on: f64) {
    cr.new_path();
    // Bezel.
    let g = LinearGradient::new(cx, cy - r * 1.5, cx, cy + r * 1.5);
    g.add_color_stop_rgb(0.0, 0.55, 0.56, 0.6);
    g.add_color_stop_rgb(1.0, 0.08, 0.08, 0.09);
    cr.arc(cx, cy, r * 1.45, 0.0, TAU);
    let _ = cr.set_source(&g);
    let _ = cr.fill();
    let off = mix((0.12, 0.03, 0.03), color, 0.18);
    let body = mix(off, color, on);
    let g = RadialGradient::new(cx - r * 0.3, cy - r * 0.35, r * 0.1, cx, cy, r);
    g.add_color_stop_rgb(0.0, 0.6 + 0.4 * on, 0.5 + 0.4 * on, 0.5 + 0.3 * on);
    g.add_color_stop_rgb(0.45, body.0, body.1, body.2);
    g.add_color_stop_rgb(1.0, body.0 * 0.45, body.1 * 0.45, body.2 * 0.45);
    cr.arc(cx, cy, r, 0.0, TAU);
    let _ = cr.set_source(&g);
    let _ = cr.fill();
    if on > 0.02 {
        let h = RadialGradient::new(cx, cy, r * 0.6, cx, cy, r * 4.5);
        h.add_color_stop_rgba(0.0, color.0, color.1, color.2, 0.55 * on);
        h.add_color_stop_rgba(1.0, color.0, color.1, color.2, 0.0);
        cr.arc(cx, cy, r * 4.5, 0.0, TAU);
        let _ = cr.set_source(&h);
        let _ = cr.fill();
    }
}

/// Chrome footswitch seen from above; `pressed` sinks it.
pub fn footswitch(cr: &Context, cx: f64, cy: f64, r: f64, pressed: bool, hover: bool) {
    cr.new_path();
    // Hex nut.
    let g = LinearGradient::new(cx, cy - r * 1.3, cx, cy + r * 1.3);
    g.add_color_stop_rgb(0.0, 0.75, 0.76, 0.8);
    g.add_color_stop_rgb(0.5, 0.3, 0.31, 0.34);
    g.add_color_stop_rgb(1.0, 0.1, 0.1, 0.11);
    for i in 0..6 {
        let a = f64::from(i) * TAU / 6.0 + PI / 6.0;
        let (x, y) = (cx + a.cos() * r * 1.28, cy + a.sin() * r * 1.28);
        if i == 0 {
            cr.move_to(x, y);
        } else {
            cr.line_to(x, y);
        }
    }
    cr.close_path();
    let _ = cr.set_source(&g);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.8);
    cr.set_line_width(1.5);
    let _ = cr.stroke();
    let d = if pressed { 2.0 } else { 0.0 };
    for i in 0..5 {
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.15);
        cr.arc(
            cx + 1.0,
            cy + 3.0 - d + f64::from(i),
            r + f64::from(i),
            0.0,
            TAU,
        );
        let _ = cr.fill();
    }
    let g = RadialGradient::new(cx - r * 0.35, cy - r * 0.4 + d, r * 0.05, cx, cy + d, r);
    let k = if pressed { 0.8 } else { 1.0 };
    g.add_color_stop_rgb(0.0, 1.0 * k, 1.0 * k, 1.0 * k);
    g.add_color_stop_rgb(0.3, 0.80 * k, 0.82 * k, 0.86 * k);
    g.add_color_stop_rgb(0.7, 0.42 * k, 0.44 * k, 0.48 * k);
    g.add_color_stop_rgb(1.0, 0.15, 0.16, 0.18);
    cr.arc(cx, cy + d, r, 0.0, TAU);
    let _ = cr.set_source(&g);
    let _ = cr.fill_preserve();
    if hover {
        cr.set_source_rgba(1.0, 0.86, 0.46, 0.9);
    } else {
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.9);
    }
    cr.set_line_width(2.0);
    let _ = cr.stroke();
    for k in 1..4 {
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.12);
        cr.arc(cx, cy + d, r * f64::from(k) / 4.0, 0.0, TAU);
        let _ = cr.stroke();
    }
}

/// Small bat-handle toggle switch.
pub fn toggle(cr: &Context, cx: f64, cy: f64, on: bool) {
    let g = RadialGradient::new(cx - 4.0, cy - 4.0, 1.0, cx, cy, 16.0);
    g.add_color_stop_rgb(0.0, 0.85, 0.86, 0.9);
    g.add_color_stop_rgb(1.0, 0.2, 0.2, 0.22);
    cr.arc(cx, cy, 15.0, 0.0, TAU);
    let _ = cr.set_source(&g);
    let _ = cr.fill();
    cr.set_source_rgb(0.05, 0.05, 0.06);
    cr.arc(cx, cy, 7.0, 0.0, TAU);
    let _ = cr.fill();
    let dir = if on { -1.0 } else { 1.0 };
    let (tx, ty) = (cx, cy + dir * 26.0);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.5);
    cr.set_line_width(9.0);
    cr.move_to(cx + 2.0, cy + 2.0);
    cr.line_to(tx + 2.0, ty + 2.0);
    let _ = cr.stroke();
    let g = LinearGradient::new(cx - 5.0, 0.0, cx + 5.0, 0.0);
    g.add_color_stop_rgb(0.0, 0.5, 0.52, 0.55);
    g.add_color_stop_rgb(0.4, 0.97, 0.97, 0.98);
    g.add_color_stop_rgb(1.0, 0.35, 0.36, 0.4);
    let _ = cr.set_source(&g);
    cr.set_line_width(8.0);
    cr.move_to(cx, cy);
    cr.line_to(tx, ty);
    let _ = cr.stroke();
    cr.arc(tx, ty, 6.0, 0.0, TAU);
    let _ = cr.fill();
    cr.set_line_cap(cairo::LineCap::Butt);
}

/// One stylised flame tongue rising from (x, base) with height `h`.
pub fn flame(cr: &Context, x: f64, base: f64, w: f64, h: f64, lean: f64) {
    cr.move_to(x - w / 2.0, base);
    cr.curve_to(
        x - w * 0.6,
        base - h * 0.45,
        x + lean * 0.3 - w * 0.1,
        base - h * 0.6,
        x + lean,
        base - h,
    );
    cr.curve_to(
        x + lean * 0.4 + w * 0.15,
        base - h * 0.55,
        x + w * 0.65,
        base - h * 0.4,
        x + w / 2.0,
        base,
    );
    cr.close_path();
}

/// Row of flames along the bottom of the enclosure (Hellfire).
pub fn flames(cr: &Context, x: f64, base: f64, w: f64, h: f64, seed: u32) {
    let mut rng = Lcg::new(seed);
    for layer in 0..3 {
        let (c0, c1, alpha) = match layer {
            0 => ((0.55, 0.04, 0.02), (0.9, 0.18, 0.03), 0.55),
            1 => ((0.85, 0.18, 0.02), (1.0, 0.45, 0.05), 0.55),
            _ => ((1.0, 0.55, 0.08), (1.0, 0.85, 0.35), 0.5),
        };
        let scale = 1.0 - f64::from(layer) * 0.28;
        let mut xx = x + rng.unit() * 20.0;
        while xx < x + w {
            let fw = 26.0 + rng.unit() * 34.0;
            let fh = h * scale * (0.45 + rng.unit() * 0.55);
            let lean = (rng.unit() - 0.5) * fw * 1.2;
            let g = LinearGradient::new(0.0, base, 0.0, base - fh);
            g.add_color_stop_rgba(0.0, c0.0, c0.1, c0.2, alpha);
            g.add_color_stop_rgba(1.0, c1.0, c1.1, c1.2, 0.0);
            flame(cr, xx, base, fw, fh, lean);
            let _ = cr.set_source(&g);
            let _ = cr.fill();
            xx += fw * (0.55 + rng.unit() * 0.3);
        }
    }
}

/// Sparse starfield with a ringed planet arc (Space Pirate).
pub fn starfield(cr: &Context, x: f64, y: f64, w: f64, h: f64) {
    let mut rng = Lcg::new(42);
    for _ in 0..260 {
        let (sx, sy) = (x + rng.unit() * w, y + rng.unit() * h);
        let r = 0.4 + rng.unit() * rng.unit() * 1.8;
        let a = 0.08 + rng.unit() * 0.25;
        cr.set_source_rgba(0.85, 0.95, 1.0, a);
        cr.arc(sx, sy, r, 0.0, TAU);
        let _ = cr.fill();
    }
}

pub fn planet(cr: &Context, cx: f64, cy: f64, r: f64, tint: Rgb) {
    let g = RadialGradient::new(cx - r * 0.4, cy - r * 0.4, r * 0.1, cx, cy, r);
    g.add_color_stop_rgba(0.0, tint.0, tint.1, tint.2, 0.16);
    g.add_color_stop_rgba(1.0, tint.0 * 0.2, tint.1 * 0.2, tint.2 * 0.2, 0.06);
    cr.arc(cx, cy, r, 0.0, TAU);
    let _ = cr.set_source(&g);
    let _ = cr.fill();
    let _ = cr.save();
    cr.translate(cx, cy);
    cr.rotate(-0.35);
    cr.scale(1.0, 0.22);
    rgba(cr, tint, 0.10);
    cr.set_line_width(4.0);
    cr.arc(0.0, 0.0, r * 1.7, 0.0, TAU);
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// Palette-dependent decoration of the enclosure (static layer).
pub fn decoration(cr: &Context, p: &Palette, x: f64, y: f64, w: f64, h: f64) {
    match p.kind {
        ThemeKind::Studio => {}
        ThemeKind::SpacePirate => {
            starfield(cr, x, y, w, h);
            planet(cr, x + w * 0.93, y + h * 0.80, 90.0, p.screen_text);
            // Crimson pinstripe.
            rgba(cr, p.accent, 0.55);
            cr.set_line_width(2.0);
            rounded(cr, x + 14.0, y + 14.0, w - 28.0, h - 28.0, 34.0);
            let _ = cr.stroke();
        }
        ThemeKind::Hellfire => {
            flames(cr, x, y + h - 4.0, w, 150.0, 3);
            // Flames licking down from the top edge, subtler.
            let _ = cr.save();
            cr.translate(0.0, 2.0 * y + 4.0);
            cr.scale(1.0, -1.0);
            cr.push_group();
            flames(cr, x, y + 4.0, w, 60.0, 9);
            let _ = cr.pop_group_to_source();
            let _ = cr.paint_with_alpha(0.45);
            let _ = cr.restore();
            rgba(cr, p.accent, 0.6);
            cr.set_line_width(2.0);
            rounded(cr, x + 14.0, y + 14.0, w - 28.0, h - 28.0, 34.0);
            let _ = cr.stroke();
        }
    }
}

/// Filled triangle pointing left (`dir` = −1) or right (+1).
pub fn arrow(cr: &Context, cx: f64, cy: f64, size: f64, dir: f64) {
    cr.new_path();
    cr.move_to(cx + dir * size * 0.6, cy);
    cr.line_to(cx - dir * size * 0.5, cy - size * 0.65);
    cr.line_to(cx - dir * size * 0.5, cy + size * 0.65);
    cr.close_path();
    let _ = cr.fill();
}

/// Flames behind a badge, faded out towards the edges (no hard box).
pub fn flame_badge(cr: &Context, cx: f64, cy: f64, r: f64) {
    cr.push_group();
    flames(cr, cx - r, cy + r * 0.55, 2.0 * r, r * 1.6, 21);
    let src = cr.pop_group().ok();
    if let Some(src) = src {
        let m = RadialGradient::new(cx, cy, r * 0.2, cx, cy, r);
        m.add_color_stop_rgba(0.0, 0.0, 0.0, 0.0, 1.0);
        m.add_color_stop_rgba(0.7, 0.0, 0.0, 0.0, 0.8);
        m.add_color_stop_rgba(1.0, 0.0, 0.0, 0.0, 0.0);
        let _ = cr.set_source(&src);
        let _ = cr.mask(&m);
    }
}
