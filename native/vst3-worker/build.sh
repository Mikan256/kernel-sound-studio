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

"$CXX" -std=c++17 -O2 -Wall -Wextra \
  -I"$SDK_DIR" -I"$SDK_DIR/base" -I"$SDK_DIR/public.sdk" -I"$SDK_DIR/pluginterfaces" \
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
  -o "$OUT" -ldl -lpthread -lm

echo "built: $OUT"
