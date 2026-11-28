#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release --workspace
install -Dm755 target/release/dcode "$HOME/.local/bin/dcode"
install -Dm755 target/release/dcode-daemon "$HOME/.local/bin/dcode-daemon"
echo "installed dcode and dcode-daemon to $HOME/.local/bin"
