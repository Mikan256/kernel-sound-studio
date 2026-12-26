#!/bin/sh
# Headless Wayland screenshot regression check (Linux only).
#
# Starts Xvfb, runs weston on its x11 backend against it (the x11 backend
# provides wl_seat, which GPUI requires at startup; weston's headless
# backend does not provide wl_seat and the app panics), launches the app
# against weston's Wayland socket, waits for the first window, then
# captures weston's X11 window on the Xvfb root window (weston does not
# implement wlr-screencopy, so grim cannot be used) with ImageMagick
# `import -window root`, falling back to `xwd` + `convert`. Optionally
# compares against a baseline PNG when ImageMagick `compare` is available.
#
# Usage:
#   scripts/screenshot-wayland.sh [--require] [--profile daw|score|retro]
#                                 [--out DIR] [--baseline PNG] [--app BIN]
#
# Environment overrides: KSS_APP_BIN, KSS_SCREENSHOT_OUT,
#   KSS_SCREENSHOT_BASELINE, KSS_SCREENSHOT_WAIT_SEC (default 6),
#   KSS_SCREENSHOT_MAX_DIFF_PCT (default 5, only with compare).
#
# If weston, a capture tool (import / xwd+convert), or the app binary is
# unavailable the script prints "SKIP: <reason>" and exits 0; with
# --require it exits 1 instead. This keeps the check usable in
# environments without the tools while never silently pretending a
# screenshot was taken.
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
# Capture tool: the screenshot is taken from the X11 root window, because
# weston does not implement wlr-screencopy (grim fails with
# "compositor doesn't support wlr-screencopy-unstable-v1"). grim remains
# only as a last-resort fallback for compositors that do support it.
if command -v import >/dev/null 2>&1; then
  CAPTURE_TOOL=import
elif command -v xwd >/dev/null 2>&1 && command -v convert >/dev/null 2>&1; then
  CAPTURE_TOOL=xwd
elif command -v grim >/dev/null 2>&1; then
  CAPTURE_TOOL=grim
else
  skip "no X11 screenshot tool found (install imagemagick for 'import', or x11-apps 'xwd' + imagemagick 'convert'; grim cannot capture from weston)"
fi
# weston's x11 backend needs an X display; provide one via Xvfb unless
# DISPLAY is already set. Without either, weston cannot create a seat.
if command -v Xvfb >/dev/null 2>&1; then
  HAVE_XVFB=1
elif [ -n "${DISPLAY:-}" ]; then
  HAVE_XVFB=0
else
  skip "neither Xvfb nor DISPLAY available (install xvfb to run this check; weston x11 backend needs an X display to provide wl_seat)"
fi
if [ -z "$APP_BIN" ]; then
  for cand in target/release/kernel-sound-studio target/debug/kernel-sound-studio; do
    [ -x "$cand" ] && APP_BIN="$cand" && break
  done
fi
[ -n "$APP_BIN" ] && [ -x "$APP_BIN" ] || skip "app binary not found (build with 'cargo build -p kss-app' or pass --app)"

mkdir -p "$OUT"
PNG="$OUT/kss-$PROFILE.png"
SOCKET="kss-shot-$$"
if [ -z "${XDG_RUNTIME_DIR:-}" ]; then
  export XDG_RUNTIME_DIR="${TMPDIR:-/tmp}/kss-xdg-runtime-$$"
fi
mkdir -p "$XDG_RUNTIME_DIR"; chmod 700 "$XDG_RUNTIME_DIR" 2>/dev/null || true
export WAYLAND_DISPLAY="$SOCKET"
export LIBGL_ALWAYS_SOFTWARE=1
export KSS_AUDIO_OUTPUT=null

cleanup() {
  [ -n "${APP_PID:-}" ] && kill "$APP_PID" 2>/dev/null || true
  [ -n "${WESTON_PID:-}" ] && kill "$WESTON_PID" 2>/dev/null || true
  [ -n "${XVFB_PID:-}" ] && kill "$XVFB_PID" 2>/dev/null || true
}
trap cleanup EXIT INT TERM

# X display for weston's x11 backend (provides wl_seat; the headless
# backend does not, and GPUI panics on startup without wl_seat).
XVFB_PID=""
if [ "$HAVE_XVFB" = 1 ]; then
  XVFB_DISPLAY=":$((99 + $$ % 400))"
  Xvfb "$XVFB_DISPLAY" -screen 0 1280x800x24 >"$OUT/xvfb.log" 2>&1 &
  XVFB_PID=$!
  i=0
  while [ ! -e "/tmp/.X11-unix/X${XVFB_DISPLAY#:}" ] && [ $i -lt 50 ]; do
    kill -0 "$XVFB_PID" 2>/dev/null || { echo "ERROR: Xvfb exited early; see $OUT/xvfb.log"; cat "$OUT/xvfb.log"; exit 1; }
    sleep 0.2; i=$((i + 1))
  done
  export DISPLAY="$XVFB_DISPLAY"
fi
# Remember the X display for the capture step; DISPLAY itself is unset
# below so the app stays a pure Wayland client.
X_DISPLAY="$DISPLAY"

weston --backend=x11-backend.so --socket="$SOCKET" --width=1280 --height=800 \
  >"$OUT/weston.log" 2>&1 &
WESTON_PID=$!
i=0
while [ ! -S "$XDG_RUNTIME_DIR/$SOCKET" ] && [ $i -lt 50 ]; do
  kill -0 "$WESTON_PID" 2>/dev/null || { echo "ERROR: weston exited early; see $OUT/weston.log"; cat "$OUT/weston.log"; exit 1; }
  sleep 0.2; i=$((i + 1))
done
[ -S "$XDG_RUNTIME_DIR/$SOCKET" ] || { echo "ERROR: weston socket $SOCKET did not appear"; exit 1; }

# The app is a pure Wayland client here; drop DISPLAY so the X display
# used only by weston's x11 backend cannot confuse it. The capture step
# below addresses the X display explicitly via $X_DISPLAY.
unset DISPLAY
"$APP_BIN" --profile "$PROFILE" >"$OUT/app.log" 2>&1 &
APP_PID=$!
sleep "$WAIT_SEC"
if ! kill -0 "$APP_PID" 2>/dev/null; then
  echo "ERROR: app exited before screenshot; see $OUT/app.log"; cat "$OUT/app.log"; exit 1
fi
# Capture weston's X11 window (1280x800) from the X root window.
case "$CAPTURE_TOOL" in
  import)
    import -display "$X_DISPLAY" -window root "$PNG" 2>"$OUT/capture.log" ;;
  xwd)
    xwd -display "$X_DISPLAY" -root -silent 2>"$OUT/capture.log" \
      | convert xwd:- png:"$PNG" 2>>"$OUT/capture.log" ;;
  grim)
    grim "$PNG" 2>"$OUT/capture.log" ;;
esac
if [ $? -ne 0 ]; then
  echo "ERROR: screenshot capture ($CAPTURE_TOOL) failed; see $OUT/capture.log"; cat "$OUT/capture.log"; exit 1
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
