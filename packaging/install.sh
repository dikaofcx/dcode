#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

# Termux adds its prefix bin directory to PATH by default; ~/.local/bin is
# not generally on PATH there. TERMUX__PREFIX is the current variable, while
# PREFIX remains available in older installations. TERMUX_VERSION avoids
# relying on either prefix variable alone in other environments.
if [[ -n "${TERMUX_VERSION:-}" ]]; then
    termux_prefix="${TERMUX__PREFIX:-${PREFIX:-}}"
    # One Rust compiler process is the safer default on memory-constrained phones.
    termux_build_jobs="${DCODE_BUILD_JOBS:-1}"
    if [[ ! "$termux_build_jobs" =~ ^([1-9]|[1-5][0-9]|6[0-4])$ ]]; then
        printf 'Invalid DCODE_BUILD_JOBS value: %s. Use an integer from 1 to 64.\n' \
            "$termux_build_jobs" >&2
        exit 2
    fi
    if command -v dpkg-query >/dev/null 2>&1 && command -v rustc >/dev/null 2>&1; then
        rustc_version="$(rustc --version | awk '{print $2}')"
        host_target="$(rustc -vV | sed -n 's/^host: //p')"
        std_package="rust-std-${host_target}"
        std_package_version="$(dpkg-query -W -f='${Version}' "$std_package" 2>/dev/null || true)"
        normalized_std_version="${std_package_version%%-*}"
        if [[ -n "$normalized_std_version" && "$rustc_version" != "$normalized_std_version" ]]; then
            printf 'Termux Rust toolchain mismatch: rustc %s, %s package %s.\n' \
                "$rustc_version" "$std_package" "$std_package_version" >&2
            printf 'No packages were changed. Inspect pending updates, then use `pkg upgrade` to align installed Termux packages and rerun this installer.\n' >&2
            exit 1
        fi
    fi
    printf 'Building Termux release with %s Cargo job(s)...\n' "$termux_build_jobs"
fi

if [[ -n "${termux_build_jobs:-}" ]]; then
    cargo build --locked --release --workspace --jobs "$termux_build_jobs"
else
    cargo build --locked --release --workspace
fi

if [[ -n "${termux_prefix:-}" ]]; then
    install_dir="$termux_prefix/bin"
else
    install_dir="$HOME/.local/bin"
fi

mkdir -p "$install_dir"
install -m 755 target/release/dcode "$install_dir/dcode"
install -m 755 target/release/dcode-daemon "$install_dir/dcode-daemon"
echo "installed dcode and dcode-daemon to $install_dir"
case ":${PATH:-}:" in
    *":$install_dir:"*) ;;
    *) echo "Warning: $install_dir is not on PATH. Add it to PATH in your shell to run dcode." >&2 ;;
esac
