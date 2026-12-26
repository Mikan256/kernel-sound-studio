#!/bin/sh
# Fetch sfizz binaries (sfizz_render / sfizz.clap) for *packaging only*.
# Binaries are never committed to this repository (see docs/distribution.md).
#
# Usage:
#   scripts/fetch-sfizz.sh [linux|windows] [output-dir]
# Defaults: target = host OS (linux|windows), output-dir = dist/sfizz-fetch
#
# Download URLs default to the upstream nightly release assets
# (sfztools/sfizz and sfztools/sfizz-ui, both BSD-2-Clause) and can be
# overridden with SFIZZ_PROGRAMS_URL / SFIZZ_UI_URL. If downloading or
# extracting fails (offline environment, missing curl/unzip, Windows
# installer-only UI asset), this script prints "SKIP: ..." and exits 0 so
# that packaging can continue without sfizz (the app then reports an
# explicit error only when SFZ playback is requested).
set -u

TARGET="${1:-}"
OUT="${2:-dist/sfizz-fetch}"
if [ -z "$TARGET" ]; then
  case "$(uname -s 2>/dev/null)" in
    Linux*) TARGET=linux ;;
    MINGW*|MSYS*|CYGWIN*) TARGET=windows ;;
    *) TARGET=linux ;;
  esac
fi

SFIZZ_PROGRAMS_URL="${SFIZZ_PROGRAMS_URL:-}"
SFIZZ_UI_URL="${SFIZZ_UI_URL:-}"
case "$TARGET" in
  linux)
    [ -n "$SFIZZ_PROGRAMS_URL" ] || SFIZZ_PROGRAMS_URL="https://github.com/sfztools/sfizz/releases/download/nightly/sfizz-programs-nightly-linux.tar.gz"
    [ -n "$SFIZZ_UI_URL" ] || SFIZZ_UI_URL="https://github.com/sfztools/sfizz-ui/releases/download/nightly/sfizz-nightly-linux.tar.gz"
    ;;
  windows)
    [ -n "$SFIZZ_PROGRAMS_URL" ] || SFIZZ_PROGRAMS_URL="https://github.com/sfztools/sfizz/releases/download/nightly/sfizz-programs-nightly-win64.zip"
    # Upstream ships sfizz.clap for Windows only inside an .exe installer,
    # which cannot be extracted reliably here; leave unset unless provided.
    ;;
  *) echo "SKIP: unknown target '$TARGET' (expected linux|windows)"; exit 0 ;;
esac

command -v curl >/dev/null 2>&1 || command -v wget >/dev/null 2>&1 || {
  echo "SKIP: neither curl nor wget available; sfizz binaries not fetched"
  exit 0
}
mkdir -p "$OUT" || { echo "SKIP: cannot create $OUT"; exit 0; }

download() { # url dest
  if command -v curl >/dev/null 2>&1; then
    curl -fL --retry 2 --connect-timeout 15 -o "$2" "$1"
  else
    wget -O "$2" "$1"
  fi
}

extract_into() { # archive dir
  case "$1" in
    *.tar.gz|*.tgz) tar -xzf "$1" -C "$2" ;;
    *.zip)
      if command -v unzip >/dev/null 2>&1; then unzip -q -o "$1" -d "$2"
      elif command -v python3 >/dev/null 2>&1; then
        python3 -c 'import sys,zipfile; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])' "$1" "$2"
      else return 1; fi ;;
    *) return 1 ;;
  esac
}

found=0
fetch_one() { # url kind(label)
  url="$1"; label="$2"
  [ -n "$url" ] || { echo "SKIP: no URL for $label; not fetched"; return 0; }
  base=$(basename "$url")
  dest="$OUT/$base"
  echo "fetch: $label <- $url"
  if ! download "$url" "$dest"; then
    echo "SKIP: download failed for $label ($url); continuing without it"
    rm -f "$dest"
    return 0
  fi
  mkdir -p "$OUT/extracted-$label"
  if ! extract_into "$dest" "$OUT/extracted-$label"; then
    echo "SKIP: extraction failed/unsupported for $label ($base); continuing without it"
    return 0
  fi
  found=1
}

fetch_one "$SFIZZ_PROGRAMS_URL" programs
fetch_one "$SFIZZ_UI_URL" ui

# Report what was obtained in a machine-readable way for package.sh.
render=$(find "$OUT" -name 'sfizz_render' -o -name 'sfizz_render.exe' 2>/dev/null | head -n 1)
clap=$(find "$OUT" -name 'sfizz.clap' 2>/dev/null | head -n 1)
lic=$(find "$OUT" -maxdepth 4 -iname 'LICENSE*' 2>/dev/null | head -n 1)
[ -n "$render" ] && echo "SFIZZ_RENDER=$render"
[ -n "$clap" ] && echo "SFIZZ_CLAP=$clap"
[ -n "$lic" ] && echo "SFIZZ_LICENSE=$lic"
if [ "$found" = 0 ] && [ -z "$render" ] && [ -z "$clap" ]; then
  echo "SKIP: no sfizz binaries obtained (offline or unsupported asset); packaging continues without them"
fi
exit 0
