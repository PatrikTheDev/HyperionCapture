#!/bin/bash
# Builds capgrab, the C++ reference client used to reverse-engineer the MediaTek
# capture HAL. It exposes every CaptureInfo field on the command line, which makes
# it the quickest way to experiment with HAL settings. The production backend is
# crates/mtk-capture.
set -euo pipefail
cd "$(dirname "$0")"
ndk="${ANDROID_NDK_HOME:-$HOME/Library/Android/sdk/ndk/28.2.13676358}"
prebuilt="$(find "$ndk/toolchains/llvm/prebuilt" -mindepth 1 -maxdepth 1 -type d | head -n 1)"
mkdir -p out
"$prebuilt/bin/armv7a-linux-androideabi34-clang++" -std=c++17 -O2 -Wall -Wextra \
  -static-libstdc++ capgrab.cpp -lbinder_ndk -ldl -o out/capgrab
echo "built tools/mediatek-tv/out/capgrab"
