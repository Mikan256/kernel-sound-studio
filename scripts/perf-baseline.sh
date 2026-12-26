#!/bin/sh
# Performance baseline: run the headless smoke for each profile N times and
# report median startup+smoke elapsed, peak RSS (Linux VmHWM) and the DAW
# plugin latency reported by the smoke. See docs/performance.md.
#
# Usage:
#   scripts/perf-baseline.sh [--runs N] [--profiles "daw score retro"]
#                            [--baseline FILE] [--mode report|check]
#                            [--out DIR] [--bin PATH]
# Environment: KSS_PERF_RUNS, KSS_PERF_PROFILES, KSS_PERF_BASELINE,
#   KSS_PERF_MODE (report|check, default report), KSS_PERF_OUT,
#   KSS_APP_BIN, KSS_AUDIO_OUTPUT (default null),
#   KSS_PERF_ELAPSED_RATIO / KSS_PERF_RSS_RATIO (default 1.5, loose on
#   purpose: shared CI runners vary a lot).
#
# Baseline file format: a previous report.json written by this script.
set -u

RUNS="${KSS_PERF_RUNS:-3}"
PROFILES="${KSS_PERF_PROFILES:-daw score retro}"
BASELINE="${KSS_PERF_BASELINE:-}"
MODE="${KSS_PERF_MODE:-report}"
OUT="${KSS_PERF_OUT:-dist/perf}"
APP_BIN="${KSS_APP_BIN:-}"
while [ $# -gt 0 ]; do
  case "$1" in
    --runs) RUNS="$2"; shift ;;
    --profiles) PROFILES="$2"; shift ;;
    --baseline) BASELINE="$2"; shift ;;
    --mode) MODE="$2"; shift ;;
    --out) OUT="$2"; shift ;;
    --bin) APP_BIN="$2"; shift ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done
export KSS_AUDIO_OUTPUT="${KSS_AUDIO_OUTPUT:-null}"

if [ -z "$APP_BIN" ]; then
  for cand in target/release/kernel-sound-studio target/debug/kernel-sound-studio; do
    [ -x "$cand" ] && APP_BIN="$cand" && break
  done
fi
mkdir -p "$OUT/raw" || exit 1
echo "perf-baseline: runs=$RUNS profiles='$PROFILES' mode=$MODE bin=${APP_BIN:-cargo-run} audio=$KSS_AUDIO_OUTPUT"

FAILED=0
for profile in $PROFILES; do
  n=1
  while [ "$n" -le "$RUNS" ]; do
    log="$OUT/raw/$profile-$n.log"
    echo "run: profile=$profile #$n"
    if [ -n "$APP_BIN" ]; then
      "$APP_BIN" --smoke --profile "$profile" >"$log" 2>&1
    else
      cargo run -q -p kss-app -- --smoke --profile "$profile" >"$log" 2>&1
    fi
    rc=$?
    if [ $rc -ne 0 ]; then
      echo "FAIL: smoke profile=$profile run=$n exited $rc; see $log"; cat "$log"; FAILED=1
    fi
    n=$((n + 1))
  done
done
[ "$FAILED" = 0 ] || { echo "ERROR: one or more smoke runs failed" >&2; exit 1; }

command -v python3 >/dev/null 2>&1 || { echo "ERROR: python3 is required to build the perf report" >&2; exit 1; }

OUT="$OUT" RUNS="$RUNS" PROFILES="$PROFILES" BASELINE="$BASELINE" MODE="$MODE" \
ELAPSED_RATIO="${KSS_PERF_ELAPSED_RATIO:-1.5}" RSS_RATIO="${KSS_PERF_RSS_RATIO:-1.5}" \
python3 - <<'PY'
import json, os, re, statistics, sys
from pathlib import Path

out = Path(os.environ["OUT"])
runs = int(os.environ["RUNS"])
profiles = os.environ["PROFILES"].split()
baseline_path = os.environ.get("BASELINE") or ""
mode = os.environ.get("MODE", "report")
eratio = float(os.environ.get("ELAPSED_RATIO", "1.5"))
rratio = float(os.environ.get("RSS_RATIO", "1.5"))
UNIT = {"ns": 1e-9, "µs": 1e-6, "μs": 1e-6, "ms": 1e-3, "s": 1.0}

def parse_log(path):
    text = path.read_text(errors="replace")
    m = re.search(r"startup\+smoke elapsed=([0-9.]+)(ns|µs|μs|ms|s)", text)
    elapsed = float(m.group(1)) * UNIT[m.group(2)] if m else None
    m = re.search(r"peak_rss=(\d+)", text)
    rss = int(m.group(1)) if m else None
    lat = re.findall(r"latency=(\d+)", text)
    return {"elapsed_sec": elapsed, "peak_rss_kib": rss,
            "latency_samples": int(lat[-1]) if lat else None}

report = {"runs_per_profile": runs, "profiles": {}}
problems = []
for p in profiles:
    samples = [parse_log(out / "raw" / f"{p}-{i}.log") for i in range(1, runs + 1)]
    def med(key):
        vals = [s[key] for s in samples if s[key] is not None]
        return statistics.median(vals) if vals else None
    report["profiles"][p] = {
        "median_elapsed_sec": med("elapsed_sec"),
        "median_peak_rss_kib": med("peak_rss_kib"),
        "latency_samples": next((s["latency_samples"] for s in reversed(samples)
                                 if s["latency_samples"] is not None), None),
        "samples": samples,
    }

if baseline_path:
    base = json.loads(Path(baseline_path).read_text())
    for p, cur in report["profiles"].items():
        ref = (base.get("profiles") or {}).get(p)
        if not ref:
            print(f"NOTE: no baseline entry for profile {p}")
            continue
        for key, ratio_key, ratio in [
            ("median_elapsed_sec", "elapsed", eratio),
            ("median_peak_rss_kib", "rss", rratio),
        ]:
            a, b = cur.get(key), ref.get(key)
            if a is not None and b:
                r = a / b
                flag = "REGRESSION" if r > ratio else "ok"
                print(f"{flag}: {p} {key} {a} vs baseline {b} ({r:.2f}x, limit {ratio}x)")
                if r > ratio:
                    problems.append(f"{p}/{ratio_key}: {r:.2f}x > {ratio}x")
else:
    print("NOTE: no baseline given (KSS_PERF_BASELINE); report only, no regression check")

(out / "report.json").write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n")
lines = ["# Performance baseline report", "",
         f"- runs per profile: {runs}",
         f"- mode: {mode}" + (f" (baseline: {baseline_path})" if baseline_path else " (no baseline)"), "",
         "| profile | median elapsed (s) | median peak RSS (KiB) | latency (samples) |",
         "|---|---|---|---|"]
for p, v in report["profiles"].items():
    e = v["median_elapsed_sec"]; r = v["median_peak_rss_kib"]; l = v["latency_samples"]
    lines.append(f"| {p} | {'n/a' if e is None else format(e, '.3f')} | "
                 f"{'n/a' if r is None else r} | {'n/a' if l is None else l} |")
if problems:
    lines += ["", "## Regressions"] + [f"- {x}" for x in problems]
(out / "report.md").write_text("\n".join(lines) + "\n")
print(f"wrote {out}/report.json and {out}/report.md")
if problems and mode == "check":
    print("FAIL: performance regression over threshold: " + "; ".join(problems))
    sys.exit(1)
if problems:
    print("REGRESSION (report mode, not failing): " + "; ".join(problems))
PY
