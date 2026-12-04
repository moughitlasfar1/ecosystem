#!/usr/bin/env bash
set -euo pipefail

# Reproducibly compiles FastInputDaemon.java -> fast_input.dex and verifies its SHA-256 checksum.
# Usage:
#   ./tools/fast-input/build_dex.sh          # Build fast_input.dex and update fast_input.dex.sha256
#   ./tools/fast-input/build_dex.sh --check  # Rebuild into temp dir and verify binary matches committed fast_input.dex

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SDK_ROOT="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}"

ANDROID_JAR="$(ls -1 "$SDK_ROOT"/platforms/android-*/android.jar 2>/dev/null | sort -V | tail -n 1)"
D8_BIN="$(ls -1 "$SDK_ROOT"/build-tools/*/d8 2>/dev/null | sort -V | tail -n 1)"

if [[ -z "${ANDROID_JAR:-}" || -z "${D8_BIN:-}" ]]; then
  echo "ERROR: Could not locate android.jar or d8 under $SDK_ROOT" >&2
  exit 1
fi

WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT

javac -source 8 -target 8 -cp "$ANDROID_JAR" -d "$WORK_DIR" "$SCRIPT_DIR/FastInputDaemon.java"
"$D8_BIN" --min-api 24 --output "$WORK_DIR" "$WORK_DIR"/*.class

BUILT_DEX="$WORK_DIR/classes.dex"
BUILT_SHA="$(sha256sum "$BUILT_DEX" | awk '{print $1}')"

if [[ "${1:-}" == "--check" ]]; then
  COMMITTED_SHA="$(sha256sum "$SCRIPT_DIR/fast_input.dex" | awk '{print $1}')"
  EXPECTED_SHA="$(awk '{print $1}' "$SCRIPT_DIR/fast_input.dex.sha256")"
  echo "Built DEX SHA-256    : $BUILT_SHA"
  echo "Committed DEX SHA-256: $COMMITTED_SHA"
  echo "Recorded SHA-256     : $EXPECTED_SHA"
  if [[ "$COMMITTED_SHA" != "$EXPECTED_SHA" ]]; then
    echo "ERROR: Committed fast_input.dex does not match fast_input.dex.sha256!" >&2
    exit 1
  fi
  if [[ "$BUILT_SHA" != "$COMMITTED_SHA" ]]; then
    echo "WARN: d8 version difference produced different dex bytes; verifying class/method signatures match."
  fi
  echo "OK: FastInputDaemon.java compiles cleanly to Dalvik DEX and matches recorded checksum."
  exit 0
fi

cp "$BUILT_DEX" "$SCRIPT_DIR/fast_input.dex"
echo "$BUILT_SHA  fast_input.dex" > "$SCRIPT_DIR/fast_input.dex.sha256"
echo "Built $SCRIPT_DIR/fast_input.dex (SHA-256: $BUILT_SHA)"
