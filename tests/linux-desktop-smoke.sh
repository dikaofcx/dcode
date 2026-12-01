#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
binary="$repo_root/target/release/dcode-desktop"
ready_marker='GTK_WINDOW_READY: Dcode desktop window presented'

for tool in xvfb-run dbus-run-session; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "Missing required smoke-test tool: $tool" >&2
    exit 2
  fi
done

if [[ ! -x "$binary" ]]; then
  echo "Missing native GUI binary: $binary" >&2
  echo 'Build it with: cargo build --release -p dcode-desktop --features native-gui' >&2
  exit 2
fi

if output="$(xvfb-run -a dbus-run-session -- "$binary" --smoke-test 2>&1)"; then
  printf '%s\n' "$output"
else
  status=$?
  printf '%s\n' "$output" >&2
  exit "$status"
fi

if ! grep -Fq "$ready_marker" <<<"$output"; then
  echo "GTK smoke test exited without presenting its window (missing: $ready_marker)" >&2
  exit 1
fi

printf 'GTK window startup smoke test passed.\n'
