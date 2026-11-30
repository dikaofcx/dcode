#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
target="x86_64-unknown-linux-gnu"
stage="dist/dcode-${version}-${target}"
rm -rf "$stage"
mkdir -p "$stage"
cargo build --release --workspace
cp target/release/dcode target/release/dcode-daemon "$stage/"
cp README.md LICENSE changelog/CHANGELOG.md "$stage/"
cp -r docs "$stage/"
tar -C dist -czf "${stage}.tar.gz" "dcode-${version}-${target}"
archive="$(basename "${stage}.tar.gz")"
(cd dist && sha256sum "$archive" > "$archive.sha256")
echo "release: ${stage}.tar.gz"
