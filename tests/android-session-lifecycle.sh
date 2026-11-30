#!/usr/bin/env bash
set -euo pipefail
repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT
javac -d "$tmp_dir" \
  "$repo_root/android/app/src/main/java/com/dikaofcx/dcode/TranscriptSessionPolicy.java" \
  "$repo_root/tests/android-session-lifecycle/TranscriptSessionPolicyTest.java"
java -ea -cp "$tmp_dir" com.dikaofcx.dcode.TranscriptSessionPolicyTest
