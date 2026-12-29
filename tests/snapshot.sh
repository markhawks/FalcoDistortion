#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Offscreen PNG snapshots of the window, on a PRIVATE PipeWire server and a
# temporary configuration: the user's graph, devices and settings are never
# touched. Usage: bash tests/snapshot.sh OUTDIR [extra app args...]
set -eu
cd "$(dirname "$0")/.."
out=${1:?output dir}; shift
mkdir -p "$out" target
cargo build --offline --release -q
bin="$PWD/target/release/falcodistortion"
runtime=$(mktemp -d "$PWD/target/fd-snap.XXXXXXXX")
export PIPEWIRE_RUNTIME_DIR="$runtime" PIPEWIRE_REMOTE=falcodistortion-test XDG_CONFIG_HOME="$runtime/config"
pids=()
cleanup() { kill "${pids[@]}" 2>/dev/null || true; wait 2>/dev/null || true; rm -rf "$runtime"; }
trap cleanup EXIT
pipewire -c "$PWD/tests/pipewire.conf" &
pids+=($!)
for _ in {1..100}; do [[ -S "$runtime/falcodistortion-test" ]] && break; sleep 0.02; done
# A tone on the test source so scope and meters show a real signal.
python3 - "$runtime/tone.wav" <<'PY'
import math, struct, sys, wave
with wave.open(sys.argv[1], "wb") as w:
    w.setnchannels(2); w.setsampwidth(2); w.setframerate(48000)
    fr = bytearray()
    for i in range(48000 * 30):
        t = i / 48000; env = math.exp(-(t % 2) * 1.2)
        v = int(0.25 * env * math.sin(2 * math.pi * 82.41 * t) * 32767)
        fr += struct.pack("<hh", v, v)
    w.writeframes(bytes(fr))
PY
pw-cat --playback -P '{ adapter.auto-port-config = { mode = dsp position = preserve } }' "$runtime/tone.wav" &
pids+=($!)
( while true; do pw-link pw-cat:output_FL Tone-test:playback_FL 2>/dev/null || true; pw-link pw-cat:output_FR Tone-test:playback_FR 2>/dev/null || true; sleep 0.1; done ) &
pids+=($!)
mkdir -p "$runtime/config/falcodistortion"
printf 'input = Tone-test#FL\noutput = Speaker-test\n' > "$runtime/config/falcodistortion/settings"
for size in 1366x768 1920x1080; do
  for theme in falco-studio space-pirate hellfire; do
    FALCO_SNAPSHOT_MS=2500 "$bin" --size "$size" --theme "$theme" --engage --snapshot "$out/$theme-$size.png" "$@" 2>&1 | grep -v "^$" || true
  done
done
