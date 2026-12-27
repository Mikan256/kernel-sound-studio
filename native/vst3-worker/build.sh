#!/bin/sh
# Build the KSS VST3 worker.
#
# The VST3 SDK is NOT vendored into this repository. This script fetches the
# pinned upstream SDK commit (and the three needed submodules) into
# native/vst3-worker/.sdk/vst3sdk (git-ignored), or reuses KSS_VST3_SDK_DIR.
#
# Requirements: g++ (C++17), git, network on first run. No cmake needed.
# Usage: native/vst3-worker/build.sh [output-path]
set -eu
ROOT="$(CDPATH= cd -- "$(dirname "$0")" && pwd)"
OUT="${1:-$ROOT/kss-vst3-worker}"
CXX="${CXX:-g++}"
SDK_REPO="https://github.com/steinbergmedia/vst3sdk.git"
SDK_COMMIT="3cdf9ca5d1f5b1b21e0a86832aa4abe55607bd96"
BASE_COMMIT="fcf9da0bd27a16f7f03773a3a39822f28f5c8477"
PLUG_COMMIT="4f547e8e102b47de4a8b8aaf343c73b700786372"
PUBSDK_COMMIT="586dc5e6c8012c3e4b01c79389375cbe96bdb1da"
SDK_DIR="${KSS_VST3_SDK_DIR:-$ROOT/.sdk/vst3sdk}"

fetch_sdk() {
    if [ -f "$SDK_DIR/pluginterfaces/vst/ivstcomponent.h" ] && \
       [ -f "$SDK_DIR/public.sdk/source/vst/hosting/module_linux.cpp" ]; then
        return 0
    fi
    mkdir -p "$SDK_DIR"
    if [ ! -d "$SDK_DIR/.git" ]; then
        git clone "$SDK_REPO" "$SDK_DIR"
    fi
    git -C "$SDK_DIR" checkout --detach "$SDK_COMMIT"
    git -C "$SDK_DIR" submodule update --init --depth 1 base pluginterfaces public.sdk
    got_base="$(git -C "$SDK_DIR/base" rev-parse HEAD)"
    got_plug="$(git -C "$SDK_DIR/pluginterfaces" rev-parse HEAD)"
    got_pub="$(git -C "$SDK_DIR/public.sdk" rev-parse HEAD)"
    if [ "$got_base" != "$BASE_COMMIT" ] || [ "$got_plug" != "$PLUG_COMMIT" ] || \
       [ "$got_pub" != "$PUBSDK_COMMIT" ]; then
        echo "VST3 SDK submodule commit mismatch:" >&2
        echo " base=$got_base (want $BASE_COMMIT)" >&2
        echo " pluginterfaces=$got_plug (want $PLUG_COMMIT)" >&2
        echo " public.sdk=$got_pub (want $PUBSDK_COMMIT)" >&2
        exit 1
    fi
}

fetch_sdk

# X11 headers/libraries (for IPlugView editor embedding). Package: libx11-dev.
X11_INC="${KSS_X11_INCLUDE_DIR:-}"
if [ -z "$X11_INC" ]; then
    for d in /usr/include /usr/local/include; do
        if [ -f "$d/X11/Xlib.h" ]; then X11_INC="$d"; break; fi
    done
fi
if [ -z "$X11_INC" ] || [ ! -f "$X11_INC/X11/Xlib.h" ]; then
    echo "X11 headers not found (X11/Xlib.h). Install libx11-dev (and x11proto-dev)" >&2
    echo "or set KSS_X11_INCLUDE_DIR=/path/to/include." >&2
    exit 1
fi
X11_LIB="${KSS_X11_LIB_DIR:-}"
probe="$(g++ -print-file-name=libX11.so 2>/dev/null || true)"
probe6="$(g++ -print-file-name=libX11.so.6 2>/dev/null || true)"
X11_LINK=""
if [ -n "$X11_LIB" ]; then
    if [ -e "$X11_LIB/libX11.so" ]; then
        X11_LINK="-L$X11_LIB -lX11"
    elif [ -e "$X11_LIB/libX11.so.6" ]; then
        X11_LINK="$X11_LIB/libX11.so.6"
    elif [ -n "$probe6" ] && [ -f "$probe6" ]; then
        # Dev package may contain a dangling .so symlink while the runtime
        # libX11.so.6 is installed system-wide; link the runtime directly.
        X11_LINK="$probe6"
    else
        echo "libX11 not found in KSS_X11_LIB_DIR=$X11_LIB (and no system libX11.so.6)" >&2
        exit 1
    fi
else
    if [ -n "$probe" ] && [ -f "$probe" ]; then
        X11_LINK="-lX11"
    elif [ -n "$probe6" ] && [ -f "$probe6" ]; then
        X11_LINK="$probe6"
    else
        echo "libX11 not found. Install libx11-dev or set KSS_X11_LIB_DIR=/path/to/libdir." >&2
        exit 1
    fi
fi

"$CXX" -std=c++17 -O2 -Wall -Wextra \
  -I"$SDK_DIR" -I"$SDK_DIR/base" -I"$SDK_DIR/public.sdk" -I"$SDK_DIR/pluginterfaces" \
  -I"$X11_INC" \
  -DSMTG_OS_LINUX=1 -DRELEASE=1 -DNDEBUG \
  "$ROOT/src/kss_vst3_worker.cpp" \
  "$SDK_DIR/base/source/fobject.cpp" \
  "$SDK_DIR/base/source/fstring.cpp" \
  "$SDK_DIR/base/source/baseiids.cpp" \
  "$SDK_DIR/base/source/fdebug.cpp" \
  "$SDK_DIR/base/source/fbuffer.cpp" \
  "$SDK_DIR/base/source/updatehandler.cpp" \
  "$SDK_DIR/base/thread/source/flock.cpp" \
  "$SDK_DIR/pluginterfaces/base/funknown.cpp" \
  "$SDK_DIR/pluginterfaces/base/coreiids.cpp" \
  "$SDK_DIR/pluginterfaces/base/ustring.cpp" \
  "$SDK_DIR/pluginterfaces/base/conststringtable.cpp" \
  "$SDK_DIR/public.sdk/source/vst/hosting/module.cpp" \
  "$SDK_DIR/public.sdk/source/vst/hosting/module_linux.cpp" \
  "$SDK_DIR/public.sdk/source/vst/hosting/plugprovider.cpp" \
  "$SDK_DIR/public.sdk/source/vst/hosting/hostclasses.cpp" \
  "$SDK_DIR/public.sdk/source/vst/hosting/connectionproxy.cpp" \
  "$SDK_DIR/public.sdk/source/vst/hosting/eventlist.cpp" \
  "$SDK_DIR/public.sdk/source/vst/hosting/parameterchanges.cpp" \
  "$SDK_DIR/public.sdk/source/vst/hosting/pluginterfacesupport.cpp" \
  "$SDK_DIR/public.sdk/source/common/commonstringconvert.cpp" \
  "$SDK_DIR/public.sdk/source/common/threadchecker_linux.cpp" \
  "$SDK_DIR/public.sdk/source/vst/utility/stringconvert.cpp" \
  "$SDK_DIR/public.sdk/source/vst/vstinitiids.cpp" \
  "$SDK_DIR/public.sdk/source/common/commoniids.cpp" \
  -o "$OUT" $X11_LINK -ldl -lpthread -lm

echo "built: $OUT"
