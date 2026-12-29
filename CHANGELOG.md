# Changelog

## 0.1.0 Alpha 1 — 2026-12-29

First version.

- DSP engine `falco-distortion-dsp` (no external dependencies): silicon fuzz
  circuit model (Big Muff Pi family) with two diode-clipping stages solved
  per sample, editable shaper curve, input gain, gain, tone, attack, blend
  (latency-aligned), volume, bass, mid + mid frequency, treble, presence,
  noise gate, LR4 bass crossover, 1/2/4/8× oversampling, true bypass,
  real-time-safe parameter changes.
- 11 factory presets; user presets and settings in `~/.config/falcodistortion/`.
- PipeWire filter node with input/output selection, per-node latency request
  (128/256 or none), links created and removed by the app only.
- Pedal GUI (GTK4 + Cairo), resizable, real-signal oscilloscope and meters,
  curve editor, preset display; English and Italian.
- CLI: `--list`, `--headless`, `--render`, `--snapshot`.
- Tests: objective DSP measurements, real-time checks, live test and
  snapshots on a private PipeWire server. RPM packaging.
- Themes: Falco Studio (default, the look of Falco Mixer, Tuner and
  Recorder), Space Pirate, Hellfire.
- Falco Mixer coexistence: the input selector shows which programs already
  read each channel; the pedal asks before taking one and never proposes one
  on first start; no latency request by default.
