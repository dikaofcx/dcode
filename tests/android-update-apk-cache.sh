#!/usr/bin/env bash
set -euo pipefail
repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT
mkdir -p "$tmp_dir/classes"
javac -d "$tmp_dir/classes" \
  "$repo_root/android/app/src/main/java/com/dikaofcx/dcode/UpdateApkCache.java" \
  "$repo_root/tests/android-update-apk-cache/UpdateApkCacheTest.java"
java -ea -cp "$tmp_dir/classes" com.dikaofcx.dcode.UpdateApkCacheTest "$tmp_dir/root"
