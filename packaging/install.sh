#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release --workspace

# Termux adds its prefix bin directory to PATH by default; ~/.local/bin is
# not generally on PATH there. TERMUX__PREFIX is the current variable, while
# PREFIX remains available in older installations. TERMUX_VERSION avoids
# relying on either prefix variable alone in other environments.
if [[ -n "${TERMUX_VERSION:-}" ]]; then
    termux_prefix="${TERMUX__PREFIX:-${PREFIX:-}}"
fi
if [[ -n "${termux_prefix:-}" ]]; then
    install_dir="$termux_prefix/bin"
else
    install_dir="$HOME/.local/bin"
fi

install -Dm755 target/release/dcode "$install_dir/dcode"
install -Dm755 target/release/dcode-daemon "$install_dir/dcode-daemon"
echo "installed dcode and dcode-daemon to $install_dir"
case ":${PATH:-}:" in
    *":$install_dir:"*) ;;
    *) echo "Warning: $install_dir is not on PATH. Add it to PATH in your shell to run dcode." >&2 ;;
esac
