#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# End-to-end test on a PRIVATE PipeWire server: no access to devices or to
# the session's PipeWire, nothing changes in the user's graph or settings.
#
#   pw-cat (110 Hz tone) → Tone-test (null source) → falco-distortion
#   (--headless, links made by the app itself) → Speaker-test (null sink)
#   → monitor → pw-record → WAV → measured (level, THD).
#
# Run 1: bypass → output must be the input (THD < 1 %, same level).
# Run 2: pedal on, "Classic Muff" → strong distortion (THD > 10 %).
# Run 3: pedal on, WAV test mode (no live input linked) → distorted output.
set -eu
cd "$(dirname "$0")/.."
cargo build --offline --release -q
bin="$PWD/target/release/falcodistortion"
mkdir -p target
runtime=$(mktemp -d "$PWD/target/fd-test.XXXXXXXX")
export PIPEWIRE_RUNTIME_DIR="$runtime" XDG_RUNTIME_DIR="$runtime" PIPEWIRE_REMOTE=falcodistortion-test
export XDG_CONFIG_HOME="$runtime/config"   # never read or write the user's settings
pids=()
cleanup() { kill "${pids[@]}" 2>/dev/null || true; wait 2>/dev/null || true; rm -rf "$runtime"; }
trap cleanup EXIT
pipewire -c "$PWD/tests/pipewire.conf" &
pids+=($!)
for _ in {1..100}; do [[ -S "$runtime/falcodistortion-test" ]] && break; sleep 0.02; done
test -S "$runtime/falcodistortion-test"

python3 - "$runtime/tone.wav" <<'PY'
import math, struct, sys, wave
rate, secs = 48000, 60
with wave.open(sys.argv[1], "wb") as w:
    w.setnchannels(2); w.setsampwidth(2); w.setframerate(rate)
    fr = bytearray()
    for i in range(rate * secs):
        v = int(0.1 * math.sin(2 * math.pi * 110.0 * i / rate) * 32767)
        fr += struct.pack("<hh", v, v)
    w.writeframes(bytes(fr))
PY
pw-cat --playback -P '{ adapter.auto-port-config = { mode = dsp position = preserve } }' "$runtime/tone.wav" &
pids+=($!)
(
    while true; do
        pw-link pw-cat:output_FL Tone-test:playback_FL 2>/dev/null || true
        pw-link pw-cat:output_FR Tone-test:playback_FR 2>/dev/null || true
        pw-link Speaker-test:monitor_FL pw-record:input_FL 2>/dev/null || true
        pw-link Speaker-test:monitor_FR pw-record:input_FR 2>/dev/null || true
        sleep 0.05
    done
) &
pids+=($!)
sleep 0.5

measure() { # $1 wav → prints "rms_dbfs thd_percent"
python3 - "$1" <<'PY'
import math, struct, sys, wave
w = wave.open(sys.argv[1]); n = w.getnframes(); ch = w.getnchannels()
raw = w.readframes(n)
x = [struct.unpack_from("<h", raw, 2 * ch * i)[0] / 32768 for i in range(n)]
x = x[len(x) // 3:]                     # skip start-up
def amp(f):
    N = len(x); c = 2 * math.cos(2 * math.pi * f / 48000); s1 = s2 = 0.0; ws = 0.0
    for i, v in enumerate(x):
        win = 0.5 - 0.5 * math.cos(2 * math.pi * i / N); ws += win
        s1, s2 = v * win + c * s1 - s2, s1
    return 2 * math.sqrt(max(s1 * s1 + s2 * s2 - c * s1 * s2, 0)) / ws
h = [amp(110 * k) for k in range(1, 11)]
rms = math.sqrt(sum(v * v for v in x) / len(x))
thd = math.sqrt(sum(a * a for a in h[1:])) / max(h[0], 1e-12)
print(f"{20 * math.log10(max(rms, 1e-12)):.1f} {100 * thd:.2f}")
PY
}

run() { # $1 name, rest: app args
    local name=$1; shift
    pw-record --format s16 --channels 2 -P '{ adapter.auto-port-config = { mode = dsp position = preserve } }' "$runtime/$name.wav" &
    local rec=$!
    "$bin" --headless --input Tone-test#FL --output Speaker-test --seconds 3 "$@" > "$runtime/$name.log" 2>&1 || { cat "$runtime/$name.log"; return 1; }
    kill $rec; wait $rec 2>/dev/null || true
    sed "s/^/  [$name] /" "$runtime/$name.log" >&2
    measure "$runtime/$name.wav"
}

fail=0
read -r in_db _ < <(echo "-23.0 0")     # 0.1 sine = -23.0 dBFS RMS
read -r b_db b_thd < <(run bypass)
echo "bypass : output ${b_db} dBFS RMS, THD ${b_thd} %  (input ${in_db} dBFS)"
awk -v d="$b_db" -v t="$b_thd" 'BEGIN { exit !(d > -24 && d < -22 && t < 1) }' || { echo "FAIL bypass"; fail=1; }
read -r e_db e_thd < <(run engaged --engage --preset "Classic Muff")
echo "engaged: output ${e_db} dBFS RMS, THD ${e_thd} %"
awk -v t="$e_thd" 'BEGIN { exit !(t > 10) }' || { echo "FAIL engaged"; fail=1; }
read -r w_db w_thd < <(run wav --engage --preset "Classic Muff" --wav "$runtime/tone.wav")
echo "wav    : output ${w_db} dBFS RMS, THD ${w_thd} %"
awk -v t="$w_thd" 'BEGIN { exit !(t > 10) }' || { echo "FAIL wav mode"; fail=1; }
# Nothing left behind: the node and its links vanish with the process.
if pw-link -l | grep -q falco-distortion; then echo "FAIL links left in the graph"; fail=1; fi
[[ $fail == 0 ]] && echo "live test: OK"
exit $fail
