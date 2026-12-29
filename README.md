# Falco Distortion

Distortion pedal for guitar and bass, part of the **Falco Studio** suite for
Linux (with Falco Mixer, Falco Recorder and Falco Tuner). It runs as a
standalone app on PipeWire, and its DSP engine is a reusable library ready
for the future **Falco Effects** pedalboard.

Status: **0.1.0 Alpha 1** · License: **AGPL-3.0-or-later** ·
[Italiano](README.it.md) ·
[Architecture and decisions (it)](ARCHITECTURE.md) ·
[Roadmap (it)](ROADMAP.md) · [Changelog](CHANGELOG.md) ·
[Third-party notices](THIRD_PARTY_NOTICES.md)

![Falco Studio theme, 1920×1080, real signal from the private test server](docs/falco-studio.png)

![Space Pirate theme](docs/space-pirate.png)

![Hellfire theme, 1366×768](docs/hellfire-1366x768.png)

## What it does

- **Circuit model, not a waveshaper preset**: the silicon-transistor fuzz of
  the Big Muff Pi family. Input coupling, Attack pre-emphasis, input booster
  with asymmetric rails, Sustain pot, **two diode-feedback clipping stages
  solved per sample** (trapezoidal rule + Newton–Raphson on the 1N914 Shockley
  equation, with the stage's feedback capacitor and coupling capacitors),
  passive tone stack (low-pass/high-pass blend), recovery stage. This is the
  only circuit implemented today; germanium, tube, op-amp and MOSFET are on
  the [roadmap](ROADMAP.md) and are not selectable.
- **Shaper curve** editable with the mouse (drag points, double-click to add
  or remove, right-click to remove, five starting shapes and a symmetrise
  key). It sits between the booster and the clipping stages, so it changes
  how the circuit clips; the live operating range of the real signal is
  shown on the curve.
- Controls, all connected to the DSP: **Input** gain, **Gain** (sustain),
  **Tone**, **Attack**, **Blend** (dry/wet, latency-aligned), **Volume**,
  **Bass**, **Mid** with **Mid Freq** (150 Hz–3 kHz), **Treble**,
  **Presence**, **Gate** (noise gate with hysteresis and hold), **X-Over**
  (LR4 crossover: clean lows below 40–500 Hz, distortion above; for bass),
  **Oversampling** 1×/2×/4×/8× (polyphase half-band, ≈80 dB stop band).
- **True bypass**: when off, the output is a bit-exact copy of the input and
  the circuit does not run; on/off is a 10 ms crossfade.
- **Presets**: 11 factory presets, user presets saved as text in
  `~/.config/falcodistortion/presets/`. The current sound, routing and theme
  are restored at the next start.
- **Real-signal views**: oscilloscope (triggered, input and output overlaid,
  common auto-zoom), peak meters with clip hold, gate indicator, DSP load,
  rate/quantum/latency read from the running graph. No artificial signal is
  ever shown.
- **WAV test mode**: a WAV file played *through the engine* to the selected
  output (loop), when no instrument is at hand.
- Three themes: **Falco Studio** (default, the look of Falco Mixer, Tuner and
  Recorder), **Space Pirate** and **Hellfire**. English and
  Italian (follows Falco Mixer's language setting).

## PipeWire

The pedal is a PipeWire **filter node** (`falco-distortion`,
`Audio/Filter`) with one mono input and a stereo output (same signal on both
channels). You choose the **input channel** (e.g. the instrument input of
your USB interface) and the **output device** in the title bar; the app
creates only the two links it needs and removes them on exit or when you
change the selection. "Manual routing" leaves linking to you (pw-link,
qpwgraph, Falco Mixer).

By default the node makes **no latency request** and follows the graph
("graph"), e.g. the quantum Falco Mixer sets. In the ☰ menu it can request a
quantum of 128 or 256 samples at 48 kHz through `node.latency`: a per-node
request, like any low-latency client, that disappears with the node. Note
that PipeWire applies the lowest request to every node sharing the same
driver, so the other apps on that interface run at that quantum too, and a
device that cannot sustain it (seen with a laptop's SOF microphone) produces
xruns. Global PipeWire settings (quantum, rate, default devices, volumes)
are never changed.

Latency added by the pedal: 0 / 21 / 27 / 29 samples at 1× / 2× / 4× / 8×
oversampling (0 / 0.44 / 0.56 / 0.60 ms at 48 kHz), on top of the PipeWire
quantum and the interface's own buffers.

## With Falco Mixer

Falco Mixer gives up a hardware channel that another (non-recording)
program also reads. So the pedal shows who uses each input ("used by
FalcoMixer"), asks before taking such a channel, and never proposes one
on first start. The intended setup is an insert: in the pedal choose only
the INPUT and leave OUTPUT on manual; in Falco Mixer choose Falco
Distortion as the channel source (needs a Mixer version that supports
Falco pedals), so the Mixer keeps volume, mute and master for that channel.
The pedal makes no latency request by default and follows the quantum the
Mixer sets.

## Build and run (Fedora)

```sh
sudo dnf install rust cargo gtk4-devel pipewire-devel clang-libs pkgconf-pkg-config
cargo build --release
./target/release/falcodistortion            # the pedal
./target/release/falcodistortion --list     # capture channels and outputs
```

Command line:

```
falcodistortion [--lang en|it] [--theme falco-studio|space-pirate|hellfire] [--size WxH] [--preset NAME] [--engage]
falcodistortion --list
falcodistortion --headless --input KEY --output NAME [--preset NAME] [--engage] [--seconds N] [--wav FILE]
falcodistortion --render IN.wav OUT.wav [--preset NAME]
```

`--render` processes a WAV offline with the same engine (32-bit float output)
and prints level and THD: useful to compare presets without hardware.

Keyboard on the pedal: **Space** or **B** = footswitch, **←/→** = previous /
next preset; on a knob: drag vertically (Shift = fine), wheel, double-click
= default value.

## Install (RPM, Fedora 45)

Download the RPM from the
[releases page](https://github.com/markhawks/FalcoDistortion/releases) and:

```sh
sudo dnf install ./falcodistortion-0.1.0-0.1.alpha1.fc45.x86_64.rpm
```

Then start **Falco Distortion** from the desktop, or `falcodistortion` from a
terminal. Falco Mixer, Tuner and Recorder are not required.

To build the RPM yourself:

```sh
sudo dnf install rpm-build
packaging/build-rpm.sh          # offline, from Cargo.lock; installs nothing
sudo dnf install target/rpmbuild/RPMS/x86_64/falcodistortion-*.rpm
```

## Tests

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --release   # DSP measurements, real-time checks, UI, CLI
bash tests/live.sh                 # private PipeWire server, real links, recorded output
bash tests/snapshot.sh OUTDIR      # PNG of the three themes at 1366×768 and 1920×1080
```

`tests/live.sh` and `tests/snapshot.sh` start their **own** PipeWire server
in a temporary directory, with null devices: they never touch your session,
your devices or your configuration.

What the automatic tests measure (see `crates/falco-distortion-dsp/tests/`):
gain/tone/EQ/mid-frequency responses, crossover (41 Hz stays clean while
1 kHz distorts), gate attenuation, blend alignment (blend 0 = delayed input,
error < 1e-7), aliasing per oversampling factor (inharmonic/harmonic energy
−28 / −47 / −65 / −109 dB at 1×/2×/4×/8× for a 2489 Hz tone at full gain), effect of every
curve shape, bit-exact bypass, no allocation in the audio callback, CPU time
per 128-sample block.

### Manual test with an instrument (not automated)

The automatic tests use files and a private PipeWire server. The test with a
real instrument and interface must be done by hand:

1. Plug the bass or guitar into the interface's instrument input (Hi-Z),
   headphones or monitors into its output; set the interface's input gain so
   that its clip LED does not light on hard picking.
2. Start `falcodistortion`. In the title bar choose **INPUT** = the
   interface channel with the instrument (e.g. `… · FL` for input 1) and
   **OUTPUT** = the interface (or your headphones). Both badges must turn
   green **LINKED**.
3. Pedal off (LED off): you must hear the clean instrument; the **IN** meter
   and the input trace move when you play.
4. Click the footswitch (or Space): LED on, the output trace distorts, you hear
   the fuzz. Turn **GAIN**, **TONE**, **VOLUME**: the sound changes while
   you play, without clicks.
5. Choose presets with ◀ ▶: *Doom Bass* and *Bass Blend Growl* for bass
   (lows stay clean with X-OVER on / BLEND below 100 %).
6. Set **GATE** to about −50 dB: the hiss between notes stops, the GATE tag
   lights on the scope.
7. Close the app: the node and its links disappear from `pw-link -l`.

If a step fails, note the input/output names and the message in the status
line at the bottom of the window.

## License

Falco Distortion is free software under the **GNU Affero General Public
License v3.0 or later** (see [COPYING](COPYING)). Dependencies and copied
assets are listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
"Big Muff Pi" is a trademark of Electro-Harmonix; it is named only to
describe the circuit family that is modelled. Falco Distortion is not
affiliated with Electro-Harmonix, and no trademark, logo or artwork of
theirs is used.
