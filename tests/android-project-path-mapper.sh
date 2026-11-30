#!/usr/bin/env bash
set -euo pipefail
repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT
javac -d "$tmp_dir" \
  "$repo_root/android/app/src/main/java/com/dikaofcx/dcode/LocalProjectPathMapper.java" \
  "$repo_root/tests/android-project-path-mapper/LocalProjectPathMapperTest.java"
java -ea -cp "$tmp_dir" com.dikaofcx.dcode.LocalProjectPathMapperTest
