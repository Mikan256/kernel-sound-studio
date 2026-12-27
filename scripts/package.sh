#!/bin/sh
# Build a distribution archive (Linux tar.gz / Windows zip).
#
# Usage:
#   scripts/package.sh linux   [--skip-build] [--appimage]
#   scripts/package.sh windows [--skip-build]
#
# Environment:
#   KSS_VERSION      Version string (default: kss-app crate version, 0.1.0)
#   KSS_SKIP_BUILD=1 Same as --skip-build (use already-built binaries)
#   SFIZZ_DOWNLOAD=1 Try scripts/fetch-sfizz.sh first (failure = SKIP, continue)
#   KSS_SFIZZ_RENDER Path to sfizz_render binary to bundle (optional)
#   KSS_SFIZZ_CLAP   Path to sfizz.clap bundle to bundle (optional)
#   APPIMAGETOOL     Path to appimagetool for optional AppImage (linux only)
#
# Policy (docs/distribution.md): sfizz binaries are never committed to the
# repo; they are bundled only when provided via the environment above or
# downloaded at packaging time, together with their BSD-2-Clause LICENSE.
# kss-clap-worker is built from source here (g++ only, no cmake).
set -eu

TARGET="${1:-}"
[ -n "$TARGET" ] || { echo "usage: $0 linux|windows [--skip-build] [--appimage]" >&2; exit 2; }
shift
SKIP_BUILD="${KSS_SKIP_BUILD:-0}"
WANT_APPIMAGE=0
for arg in "$@"; do
  case "$arg" in
    --skip-build) SKIP_BUILD=1 ;;
    --appimage) WANT_APPIMAGE=1 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done
case "$TARGET" in linux|windows) ;; *) echo "unknown target: $TARGET" >&2; exit 2 ;; esac

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$ROOT"
VERSION="${KSS_VERSION:-}"
if [ -z "$VERSION" ]; then
  VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/kss-app/Cargo.toml | head -n 1)
fi
[ -n "$VERSION" ] || VERSION=unknown
ARCH=x86_64
OUTDIR="$ROOT/dist"
STAGE="$OUTDIR/stage-$TARGET-$ARCH"
PKG="kernel-sound-studio-$VERSION-$TARGET-$ARCH"
rm -rf "$STAGE"
mkdir -p "$STAGE/plugins" "$STAGE/bin" "$STAGE/licenses" "$OUTDIR"

# --- optional sfizz fetch (never fatal) -------------------------------------
if [ "${SFIZZ_DOWNLOAD:-0}" = "1" ]; then
  set +e
  FETCH_LOG=$(sh scripts/fetch-sfizz.sh "$TARGET" "$OUTDIR/sfizz-fetch" 2>&1)
  set -e
  echo "$FETCH_LOG"
  [ -z "${KSS_SFIZZ_RENDER:-}" ] && KSS_SFIZZ_RENDER=$(echo "$FETCH_LOG" | sed -n 's/^SFIZZ_RENDER=//p' | head -n 1)
  [ -z "${KSS_SFIZZ_CLAP:-}" ] && KSS_SFIZZ_CLAP=$(echo "$FETCH_LOG" | sed -n 's/^SFIZZ_CLAP=//p' | head -n 1)
  SFIZZ_LICENSE=$(echo "$FETCH_LOG" | sed -n 's/^SFIZZ_LICENSE=//p' | head -n 1)
else
  SFIZZ_LICENSE=""
fi

# --- build ------------------------------------------------------------------
if [ "$SKIP_BUILD" != "1" ]; then
  if [ "$TARGET" = windows ]; then
    # Cross-building Windows from Linux is not supported by this script;
    # run it on windows-latest (or use --skip-build with a prepared .exe).
    case "$(uname -s)" in
      MINGW*|MSYS*|CYGWIN*) ;;
      *) echo "ERROR: windows packaging needs a Windows host (or --skip-build with target/release/*.exe)"; exit 1 ;;
    esac
  fi
  cargo build --release -p kss-app -p kss-cli
fi

EXE=""
[ "$TARGET" = windows ] && EXE=".exe"
APP_SRC="target/release/kernel-sound-studio$EXE"
CLI_SRC="target/release/kss-cli$EXE"
[ -f "$APP_SRC" ] || { echo "ERROR: $APP_SRC not found (build first or drop --skip-build)" >&2; exit 1; }
cp "$APP_SRC" "$STAGE/"
[ -f "$CLI_SRC" ] && cp "$CLI_SRC" "$STAGE/" || echo "NOTE: kss-cli binary not found; packaging GUI only"

# --- CLAP worker (Linux: built from source with g++; Windows: prebuilt .exe)
bundled=""
if [ "$TARGET" = linux ]; then
  if command -v g++ >/dev/null 2>&1; then
    sh native/clap-worker/build.sh "$STAGE/kss-clap-worker"
    bundled="$bundled kss-clap-worker"
  elif [ -f native/clap-worker/kss-clap-worker ]; then
    cp native/clap-worker/kss-clap-worker "$STAGE/kss-clap-worker"
    bundled="$bundled kss-clap-worker"
    echo "NOTE: g++ unavailable; reusing existing kss-clap-worker binary"
  else
    echo "SKIP: g++ unavailable and no existing kss-clap-worker; CLAP path unavailable in this archive"
  fi
else
  if [ -f native/clap-worker/kss-clap-worker.exe ]; then
    cp native/clap-worker/kss-clap-worker.exe "$STAGE/kss-clap-worker.exe"
    bundled="$bundled kss-clap-worker"
    echo "NOTE: bundled kss-clap-worker.exe (build via native/clap-worker/build-windows.ps1)"
  else
    echo "SKIP: kss-clap-worker.exe not found (build native/clap-worker/build-windows.ps1); archive ships without it"
  fi
fi

# --- optional sfizz binaries (BSD-2-Clause; only when provided/fetched) ---
if [ -n "${KSS_SFIZZ_RENDER:-}" ] && [ -f "${KSS_SFIZZ_RENDER:-}" ]; then
  cp "$KSS_SFIZZ_RENDER" "$STAGE/bin/$(basename "$KSS_SFIZZ_RENDER")"
  bundled="$bundled sfizz_render"
else
  echo "SKIP: sfizz_render not provided (set KSS_SFIZZ_RENDER or SFIZZ_DOWNLOAD=1); SFZ via sfizz_render unavailable in this archive"
fi
if [ -n "${KSS_SFIZZ_CLAP:-}" ] && [ -e "${KSS_SFIZZ_CLAP:-}" ]; then
  cp -R "$KSS_SFIZZ_CLAP" "$STAGE/plugins/sfizz.clap"
  bundled="$bundled sfizz.clap"
else
  echo "SKIP: sfizz.clap not provided (set KSS_SFIZZ_CLAP or SFIZZ_DOWNLOAD=1); CLAP SFZ path unavailable in this archive"
fi

# --- optional VST3 worker (Linux only; MIT SDK license copy) ---------------
if [ "$TARGET" = linux ]; then
  VST3_SRC="${KSS_VST3_WORKER:-}"
  if [ -z "$VST3_SRC" ] && [ -f native/vst3-worker/kss-vst3-worker ]; then
    VST3_SRC="native/vst3-worker/kss-vst3-worker"
  fi
  if [ -n "$VST3_SRC" ] && [ -f "$VST3_SRC" ]; then
    cp "$VST3_SRC" "$STAGE/kss-vst3-worker"
    bundled="$bundled kss-vst3-worker"
    if [ -f native/vst3-worker/THIRD_PARTY_VST3_SDK_LICENSE.txt ]; then
      cp native/vst3-worker/THIRD_PARTY_VST3_SDK_LICENSE.txt "$STAGE/licenses/VST3-SDK-MIT.txt"
    fi
    echo "NOTE: bundled kss-vst3-worker (VST3 SDK MIT; see licenses/VST3-SDK-MIT.txt)"
  else
    echo "SKIP: kss-vst3-worker not found (build native/vst3-worker or set KSS_VST3_WORKER); VST3 plugins unavailable in this archive"
  fi
else
  if [ -f native/vst3-worker/kss-vst3-worker.exe ]; then
    cp native/vst3-worker/kss-vst3-worker.exe "$STAGE/kss-vst3-worker.exe"
    bundled="$bundled kss-vst3-worker"
    if [ -f native/vst3-worker/THIRD_PARTY_VST3_SDK_LICENSE.txt ]; then
      cp native/vst3-worker/THIRD_PARTY_VST3_SDK_LICENSE.txt "$STAGE/licenses/VST3-SDK-MIT.txt"
    fi
    echo "NOTE: bundled kss-vst3-worker.exe (audio-only on Windows; VST3 SDK MIT; see licenses/VST3-SDK-MIT.txt)"
  else
    echo "SKIP: kss-vst3-worker.exe not found (build native/vst3-worker/build-windows.ps1); archive ships without it"
  fi
fi

# --- licenses / notices ------------------------------------------------------
cp assets/fonts/OFL.txt "$STAGE/licenses/Bravura-OFL.txt" 2>/dev/null || true
cp assets/fonts/OFL-IBMPlex.txt "$STAGE/licenses/UI-Fonts-OFL-IBMPlex.txt" 2>/dev/null || true
cp assets/fonts/OFL-InstrumentSans.txt "$STAGE/licenses/UI-Fonts-OFL-InstrumentSans.txt" 2>/dev/null || true
cp assets/fonts/OFL-JetBrainsMono.txt "$STAGE/licenses/UI-Fonts-OFL-JetBrainsMono.txt" 2>/dev/null || true
cp native/clap-worker/vendor/CLAP-LICENSE.txt "$STAGE/licenses/CLAP-MIT.txt" 2>/dev/null || true
if [ -n "${SFIZZ_LICENSE:-}" ] && [ -n "$bundled" ] && [ -f "$SFIZZ_LICENSE" ]; then
  cp "$SFIZZ_LICENSE" "$STAGE/licenses/sfizz-BSD-2-Clause.txt"
elif [ -n "$bundled" ]; then
  # Env-provided binaries: look for the upstream LICENSE next to them.
  for cand in \
    "$(dirname -- "${KSS_SFIZZ_RENDER:-none}")/LICENSE" \
    "$(dirname -- "${KSS_SFIZZ_RENDER:-none}")/../LICENSE" \
    "$(dirname -- "${KSS_SFIZZ_CLAP:-none}")/LICENSE" \
    "$(dirname -- "${KSS_SFIZZ_CLAP:-none}")/../LICENSE"; do
    if [ -f "$cand" ]; then
      cp "$cand" "$STAGE/licenses/sfizz-BSD-2-Clause.txt"
      break
    fi
  done
  [ -f "$STAGE/licenses/sfizz-BSD-2-Clause.txt" ] || echo "WARNING: sfizz binaries bundled but no LICENSE found beside them; add licenses/sfizz-BSD-2-Clause.txt before publishing"
fi
cp docs/distribution.md "$STAGE/licenses/DISTRIBUTION.md" 2>/dev/null || true
cp README.md "$STAGE/README.md" 2>/dev/null || true
cat > "$STAGE/VERSION.txt" <<EOF
kernel-sound-studio $VERSION ($TARGET-$ARCH)
bundled external binaries:$bundled
See licenses/DISTRIBUTION.md for sfizz/CLAP/VST3/Bravura/UI-font licensing and fetch policy.
EOF

# --- archive -----------------------------------------------------------------
if [ "$TARGET" = linux ]; then
  ARCHIVE="$OUTDIR/$PKG.tar.gz"
  tar -czf "$ARCHIVE" -C "$OUTDIR" "stage-$TARGET-$ARCH"
else
  ARCHIVE="$OUTDIR/$PKG.zip"
  if command -v zip >/dev/null 2>&1; then
    (cd "$STAGE" && zip -qr "$ARCHIVE" .)
  elif command -v python3 >/dev/null 2>&1; then
    python3 - "$STAGE" "$ARCHIVE" <<'PY'
import os, sys, zipfile
src, dst = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(dst, "w", zipfile.ZIP_DEFLATED) as z:
    for root, _, files in os.walk(src):
        for f in files:
            p = os.path.join(root, f)
            z.write(p, os.path.relpath(p, src))
PY
  else
    echo "ERROR: neither zip nor python3 available to create $ARCHIVE" >&2; exit 1
  fi
fi
if command -v sha256sum >/dev/null 2>&1; then
  (cd "$OUTDIR" && sha256sum "$(basename "$ARCHIVE")" > "$(basename "$ARCHIVE").sha256")
elif command -v python3 >/dev/null 2>&1; then
  ARCHIVE="$ARCHIVE" python3 -c 'import hashlib,os; p=os.environ["ARCHIVE"]; open(p+".sha256","w").write(hashlib.sha256(open(p,"rb").read()).hexdigest()+"  "+os.path.basename(p)+"\n")'
fi
echo "created: $ARCHIVE"
echo "staged:  $STAGE (bundled:$bundled)"

# --- optional AppImage (requires appimagetool; absence is a SKIP, not error)
if [ "$TARGET" = linux ] && [ "$WANT_APPIMAGE" = "1" ]; then
  TOOL="${APPIMAGETOOL:-$(command -v appimagetool || true)}"
  if [ -n "$TOOL" ] && [ -x "$TOOL" ]; then
    APPDIR="$OUTDIR/AppDir"
    rm -rf "$APPDIR"; mkdir -p "$APPDIR"
    # Mirror the tested tar.gz layout at the AppDir root so relative discovery
    # (sibling workers, plugins/, bin/) works the same inside the AppImage.
    cp -R "$STAGE/." "$APPDIR/"
    mkdir -p "$APPDIR/usr/share/licenses"
    cp -R "$STAGE/licenses/." "$APPDIR/usr/share/licenses/" 2>/dev/null || true
    cat > "$APPDIR/AppRun" <<'APPRUN'
#!/bin/sh
HERE="${APPDIR:-$(dirname "$(readlink -f "$0")")}"
PATH="$HERE/bin:$HERE:$PATH"
export PATH
exec "$HERE/kernel-sound-studio" "$@"
APPRUN
    chmod +x "$APPDIR/AppRun"
    printf '[Desktop Entry]\nName=Kernel Sound Studio\nExec=kernel-sound-studio\nIcon=kernel-sound-studio\nType=Application\nCategories=AudioVideo;\n' > "$APPDIR/kernel-sound-studio.desktop"
    mkdir -p "$APPDIR/usr/share/icons/hicolor/256x256/apps"
    # 1x1 transparent PNG placeholder icon (replace with a real icon later)
    python3 -c 'import base64,sys; open(sys.argv[1],"wb").write(base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8Xw8AAwMCAO+ip1sAAAAASUVORK5CYII="))' "$APPDIR/kernel-sound-studio.png" 2>/dev/null || true
    cp "$APPDIR/kernel-sound-studio.png" "$APPDIR/usr/share/icons/hicolor/256x256/apps/kernel-sound-studio.png" 2>/dev/null || true
    ln -sf kernel-sound-studio.png "$APPDIR/.DirIcon" 2>/dev/null || true
    if [ -f "$APPDIR/AppRun" ]; then
      APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$TOOL" "$APPDIR" "$OUTDIR/$PKG.AppImage" || echo "SKIP: appimagetool failed; tar.gz remains the supported Linux artifact"
    fi
    [ -f "$OUTDIR/$PKG.AppImage" ] && echo "created: $OUTDIR/$PKG.AppImage"
  else
    echo "SKIP: appimagetool not found (set APPIMAGETOOL); AppImage not created, tar.gz is the supported artifact"
  fi
fi
echo "done: $TARGET package ($ARCHIVE)"
