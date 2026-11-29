#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUTPUT_DIR="${1:-$ROOT/android/app/src/main/jniLibs}"
NDK_VERSION="28.2.13676358"
SDK_ROOT="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-}}"

if [[ -z "${ANDROID_NDK_HOME:-}" && -n "$SDK_ROOT" && -d "$SDK_ROOT/ndk/$NDK_VERSION" ]]; then
    export ANDROID_NDK_HOME="$SDK_ROOT/ndk/$NDK_VERSION"
fi
if [[ -z "${ANDROID_NDK_HOME:-}" && -n "${ANDROID_NDK_ROOT:-}" ]]; then
    export ANDROID_NDK_HOME="$ANDROID_NDK_ROOT"
fi
if [[ -z "${ANDROID_NDK_HOME:-}" || ! -d "$ANDROID_NDK_HOME" ]]; then
    echo "Android NDK $NDK_VERSION was not found. Set ANDROID_NDK_HOME or install it in ANDROID_SDK_ROOT/ndk/$NDK_VERSION." >&2
    exit 2
fi

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target/android}"
mkdir -p "$OUTPUT_DIR"
cargo ndk \
    -t arm64-v8a \
    -t armeabi-v7a \
    -t x86_64 \
    -t x86 \
    -P 26 \
    --manifest-path "$ROOT/android/rust-bridge/Cargo.toml" \
    -o "$OUTPUT_DIR" \
    build --release --locked
