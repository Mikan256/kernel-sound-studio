#!/bin/sh
# Headless Wayland screenshot regression check (Linux only).
#
# Starts weston with the headless backend, launches the app against it,
# waits for the first window, captures the output with grim, then stops
# everything. Optionally compares against a baseline PNG when ImageMagick
# `compare` is available.
#
# Usage:
#   scripts/screenshot-wayland.sh [--require] [--profile daw|score|retro]
#                                 [--out DIR] [--baseline PNG] [--app BIN]
#
# Environment overrides: KSS_APP_BIN, KSS_SCREENSHOT_OUT,
#   KSS_SCREENSHOT_BASELINE, KSS_SCREENSHOT_WAIT_SEC (default 6),
#   KSS_SCREENSHOT_MAX_DIFF_PCT (default 5, only with compare).
#
# If weston/grim (or the app binary) is unavailable the script prints
# "SKIP: <reason>" and exits 0; with --require it exits 1 instead. This
# keeps the check usable in environments without Wayland tools while
# never silently pretending a screenshot was taken.
set -u

REQUIRE=0
PROFILE=daw
OUT="${KSS_SCREENSHOT_OUT:-dist/screenshot}"
BASELINE="${KSS_SCREENSHOT_BASELINE:-}"
APP_BIN="${KSS_APP_BIN:-}"
WAIT_SEC="${KSS_SCREENSHOT_WAIT_SEC:-6}"
MAX_DIFF_PCT="${KSS_SCREENSHOT_MAX_DIFF_PCT:-5}"
while [ $# -gt 0 ]; do
  case "$1" in
    --require) REQUIRE=1 ;;
    --profile) PROFILE="$2"; shift ;;
    --out) OUT="$2"; shift ;;
    --baseline) BASELINE="$2"; shift ;;
    --app) APP_BIN="$2"; shift ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

skip() {
  echo "SKIP: $1"
  [ "$REQUIRE" = 1 ] && exit 1
  exit 0
}

[ "$(uname -s)" = "Linux" ] || skip "headless Wayland screenshot is Linux-only (host: $(uname -s))"
command -v weston >/dev/null 2>&1 || skip "weston not found in PATH (install weston to run this check)"
command -v grim >/dev/null 2>&1 || skip "grim not found in PATH (install grim to run this check)"
if [ -z "$APP_BIN" ]; then
  for cand in target/release/kernel-sound-studio target/debug/kernel-sound-studio; do
    [ -x "$cand" ] && APP_BIN="$cand" && break
  done
fi
[ -n "$APP_BIN" ] && [ -x "$APP_BIN" ] || skip "app binary not found (build with 'cargo build -p kss-app' or pass --app)"

mkdir -p "$OUT"
PNG="$OUT/kss-$PROFILE.png"
SOCKET="kss-shot-$$"
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/tmp/opencode/kss-xdg-runtime}"
mkdir -p "$XDG_RUNTIME_DIR"; chmod 700 "$XDG_RUNTIME_DIR" 2>/dev/null || true
export WAYLAND_DISPLAY="$SOCKET"
export WLR_BACKENDS=headless
export LIBGL_ALWAYS_SOFTWARE=1
export KSS_AUDIO_OUTPUT=null

cleanup() {
  [ -n "${APP_PID:-}" ] && kill "$APP_PID" 2>/dev/null || true
  [ -n "${WESTON_PID:-}" ] && kill "$WESTON_PID" 2>/dev/null || true
}
trap cleanup EXIT INT TERM

weston --backend=headless-backend.so --socket="$SOCKET" --width=1280 --height=800 \
  >"$OUT/weston.log" 2>&1 &
WESTON_PID=$!
i=0
while [ ! -S "$XDG_RUNTIME_DIR/$SOCKET" ] && [ $i -lt 50 ]; do
  kill -0 "$WESTON_PID" 2>/dev/null || { echo "ERROR: weston exited early; see $OUT/weston.log"; cat "$OUT/weston.log"; exit 1; }
  sleep 0.2; i=$((i + 1))
done
[ -S "$XDG_RUNTIME_DIR/$SOCKET" ] || { echo "ERROR: weston socket $SOCKET did not appear"; exit 1; }

"$APP_BIN" --profile "$PROFILE" >"$OUT/app.log" 2>&1 &
APP_PID=$!
sleep "$WAIT_SEC"
if ! kill -0 "$APP_PID" 2>/dev/null; then
  echo "ERROR: app exited before screenshot; see $OUT/app.log"; cat "$OUT/app.log"; exit 1
fi
if ! grim "$PNG" 2>"$OUT/grim.log"; then
  echo "ERROR: grim failed; see $OUT/grim.log"; cat "$OUT/grim.log"; exit 1
fi
[ -s "$PNG" ] || { echo "ERROR: screenshot $PNG is empty"; exit 1; }
echo "screenshot: $PNG ($(wc -c < "$PNG") bytes, profile=$PROFILE)"

if [ -n "$BASELINE" ]; then
  [ -f "$BASELINE" ] || { echo "ERROR: baseline PNG not found: $BASELINE"; exit 1; }
  if command -v compare >/dev/null 2>&1; then
    set +e
    METRIC=$(compare -metric AE "$BASELINE" "$PNG" null: 2>&1)
    RC=$?
    set -e 2>/dev/null || true
    # compare exits 0/1/2 depending on difference; the metric is the AE count.
    echo "compare AE (differing pixels)=$METRIC baseline=$BASELINE"
    TOTAL=$(python3 - "$PNG" <<'PY' 2>/dev/null || echo ""
import struct, sys
with open(sys.argv[1], "rb") as f:
    d = f.read(33)
    if len(d) >= 29 and d[:8] == b"\x89PNG\r\n\x1a\n":
        w, h = struct.unpack(">II", d[16:24])
        print(w * h)
PY
)
    if [ -n "$TOTAL" ] && [ "$TOTAL" != "0" ]; then
      python3 - "$METRIC" "$TOTAL" "$MAX_DIFF_PCT" <<'PY' || { echo "ERROR: screenshot diff exceeds ${MAX_DIFF_PCT}% of pixels"; exit 1; }
import sys
ae = float(sys.argv[1].split()[-1]); total = float(sys.argv[2]); limit = float(sys.argv[3])
sys.exit(0 if ae * 100.0 <= limit * total else 1)
PY
    fi
    echo "compare: within ${MAX_DIFF_PCT}% differing pixels"
  else
    echo "NOTE: baseline given but ImageMagick 'compare' not found; pixel comparison skipped (existence/dimension check only)"
    if command -v python3 >/dev/null 2>&1; then
      python3 - "$BASELINE" "$PNG" <<'PY' || { echo "ERROR: screenshot dimensions differ from baseline"; exit 1; }
import struct, sys
def dims(p):
    with open(p, "rb") as f:
        d = f.read(33)
    return struct.unpack(">II", d[16:24])
assert dims(sys.argv[1]) == dims(sys.argv[2]), (dims(sys.argv[1]), dims(sys.argv[2]))
print(f"dimensions match baseline: {dims(sys.argv[2])}")
PY
    fi
  fi
else
  echo "NOTE: no baseline PNG given (KSS_SCREENSHOT_BASELINE); captured PNG kept as regression artifact without pixel comparison"
fi
echo "OK: headless Wayland screenshot captured"
exit 0
