#!/bin/sh
# Build the KSS CLAP worker (no cmake required).
# Usage: native/clap-worker/build.sh [output-path]
set -eu
cd "$(dirname "$0")"
OUT="${1:-./kss-clap-worker}"
CXX="${CXX:-g++}"
"$CXX" -std=c++17 -O2 -Wall -Wextra -Ivendor \
  src/kss_clap_worker.cpp -o "$OUT" -ldl -lm -pthread
echo "built: $OUT"
