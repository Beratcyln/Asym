#!/usr/bin/env bash
# Build native29 shared library on Linux (x86-64-v3 / universal x86-64-v2)
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ARCH="${ASYM_MARCH:-x86-64-v3}"
CXX="${CXX:-g++}"
echo "Building libnative29.so with $CXX (-march=$ARCH)..."
"$CXX" -O3 -std=c++17 -fPIC -shared -march="$ARCH" \
  -DAS6_POLICY=4 -DAS7_PROFILE=20 -DAS6_TUNE=6 -DAS8_RAW=0 -DAS7_SAMPLE=16384 \
  "$SCRIPT_DIR/native29.cpp" -o "$SCRIPT_DIR/libnative29.so"
echo "Built: $SCRIPT_DIR/libnative29.so ($(du -h "$SCRIPT_DIR/libnative29.so" | cut -f1))"
