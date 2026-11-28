#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo test --workspace
cargo build --release
./target/release/dcode harness --file examples/cases.json --jobs 4
./target/release/dcode bench --sessions 3 --runs 5
