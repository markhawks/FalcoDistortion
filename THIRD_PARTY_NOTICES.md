# Third-party notices

Falco Distortion is licensed under **AGPL-3.0-or-later** (see `COPYING`).
It contains no proprietary component. Everything below is compatible with
the AGPL; the list was produced from `cargo metadata` on `Cargo.lock`
(95 crates) and must be updated when dependencies change. No library was
added beyond those already used by Falco Mixer, Falco Recorder and Falco
Tuner.

## Direct dependencies

| Crate | Version | License | Use |
|---|---|---|---|
| gtk4 (gtk4-rs) | 0.11.5 | MIT | GUI (window, widgets, Cairo drawing area) |
| pipewire (pipewire-rs) | 0.10.1 | MIT | PipeWire client (filter node, registry, links) |

Pulled in by them: cairo-rs, gdk4, gdk-pixbuf, gio, glib, glib-macros,
graphene-rs, gsk4, pango and their `-sys` crates, libspa, libspa-sys,
pipewire-sys (MIT); bindgen (BSD-3-Clause), clang-sys (Apache-2.0),
libloading (ISC), target-lexicon (Apache-2.0 WITH LLVM-exception),
unicode-ident ((MIT OR Apache-2.0) AND Unicode-3.0), memchr and aho-corasick
(Unlicense OR MIT, used under MIT), and other crates under MIT OR
Apache-2.0 (futures, regex, syn, quote, proc-macro2, toml, system-deps,
bitflags, libc, smallvec, hashbrown, indexmap, …). Full list:
`cargo metadata --format-version 1`.

## System libraries (dynamically linked, not distributed)

| Library | License |
|---|---|
| GTK 4, GLib, Pango, gdk-pixbuf, Graphene | LGPL-2.1-or-later |
| Cairo | LGPL-2.1 or MPL-1.1 |
| libpipewire | MIT |

## Code and assets copied from other Falco projects (same author, AGPL-3.0-or-later)

| Path | Origin | Notes |
|---|---|---|
| `crates/falco-pedal/` | Falco Tuner `crates/falco-pedal/` | unchanged copy (sha256 identical) |
| `crates/falco-distortion-ui/assets/falcomixer/style.css` | Falco Mixer `themes/studio-dark/style.css` | unchanged copy |
| `crates/falco-distortion-ui/assets/falcomixer/falcon.svg` | Falco Mixer falcon logo | unchanged copy |
| `crates/falco-distortion-ui/src/i18n.rs` | Falco Tuner `i18n.rs` | adapted (paths) |
| `packaging/build-rpm.sh`, `falcodistortion.spec` | Falco Tuner packaging | adapted |

## Original artwork

The Space Pirate starfield and planet, the Hellfire flames, the knobs,
enclosure, footswitch and the application icon
(`packaging/io.github.markhawks.FalcoDistortion.svg`) are original, drawn in
code (`crates/falco-distortion-ui/src/draw.rs`) or SVG for this project, and
are covered by the project license. No third-party logo, trademark or
artwork is used.

## Trademarks

"Big Muff Pi" is a trademark of Electro-Harmonix, named only to describe the
circuit family that is modelled. "Captain Harlock" was only a stylistic
inspiration for the Space Pirate theme; no element of it is reproduced.
Falco Distortion is not affiliated with either rights holder.
