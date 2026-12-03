#!/bin/sh
# dcode installer — Linux, macOS, WSL, and source-built Android/Termux.
#
#   curl -fsSL https://dikaofcx.github.io/dcode/install.sh | sh
#
# Env:
#   DCODE_VERSION=v0.3.7   pin a desktop release or Termux source tag
#   DCODE_DIR=~/.local/bin  desktop install destination
#   DCODE_REPO=owner/name   override repo (default dikaofcx/dcode)
#   DCODE_SOURCE_DIR=path   Termux source checkout (default ~/.local/share/dcode)
set -eu

REPO="${DCODE_REPO:-dikaofcx/dcode}"
BIN_DIR="${DCODE_DIR:-}"
API="https://api.github.com/repos/$REPO/releases"

say() { printf '%s\n' "$*"; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }
need() { command -v "$1" >/dev/null 2>&1 || die "missing required command: $1"; }

# Termux has no GNU/Linux release target. Always build its CLI from the Rust
# source tree, and never fall through to the Linux release-asset selector.
is_termux=0
if [ -n "${TERMUX_VERSION:-}" ] || [ -n "${TERMUX__PREFIX:-}" ]; then
    is_termux=1
elif [ -n "${PREFIX:-}" ] && [ "${PREFIX%/com.termux/files/usr}" != "$PREFIX" ]; then
    is_termux=1
fi

if [ "$is_termux" -eq 1 ]; then
    need git
    need cargo
    need rustc

    termux_prefix="${TERMUX__PREFIX:-${PREFIX:-}}"
    [ -n "$termux_prefix" ] || die "Termux prefix is not set; start the installer from Termux with PREFIX configured"
    source_dir="${DCODE_SOURCE_DIR:-$HOME/.local/share/dcode}"
    case "$source_dir" in
        /*) ;;
        *) source_dir="$PWD/$source_dir" ;;
    esac
    repo_url="https://github.com/$REPO.git"

    source_is_empty_dir() {
        [ -d "$1" ] || return 1
        for entry in "$1"/.[!.]* "$1"/..?* "$1"/*; do
            [ -e "$entry" ] || [ -L "$entry" ] || continue
            return 1
        done
        return 0
    }

    if [ -e "$source_dir" ] || [ -L "$source_dir" ]; then
        if source_is_empty_dir "$source_dir"; then
            say "dcode: using empty source directory $source_dir"
        else
            [ -d "$source_dir" ] || die "source path exists but is not a directory: $source_dir (preserved unchanged; choose an unused DCODE_SOURCE_DIR or inspect and move it yourself)"
            [ -f "$source_dir/Cargo.toml" ] && [ -f "$source_dir/packaging/install.sh" ] \
                || die "source path already exists but is not a Dcode checkout: $source_dir (preserved unchanged; for example, export DCODE_SOURCE_DIR=\"\$HOME/.local/share/dcode-alt\" before rerunning; inspect/back up and move the old files yourself if you want to reuse this path; the installer will not delete or overwrite them)"
            git_root=$(git -C "$source_dir" rev-parse --show-toplevel 2>/dev/null) \
                || die "source path is not a Git checkout: $source_dir (nothing was changed)"
            actual_source=$(CDPATH= cd -P "$source_dir" && pwd) \
                || die "cannot resolve source path: $source_dir"
            actual_git_root=$(CDPATH= cd -P "$git_root" && pwd) \
                || die "cannot resolve Git root for source path: $source_dir"
            [ "$actual_source" = "$actual_git_root" ] \
                || die "source path must be the root of the Dcode Git checkout: $source_dir"
            origin=$(git -C "$source_dir" remote get-url origin 2>/dev/null) \
                || die "source checkout has no origin remote: $source_dir"
            normalized_origin=$(printf '%s' "$origin" | tr '[:upper:]' '[:lower:]' | sed 's/\.git$//')
            normalized_repo=$(printf '%s' "$REPO" | tr '[:upper:]' '[:lower:]')
            case "$normalized_origin" in
                "https://github.com/$normalized_repo"|"git@github.com:$normalized_repo"|"ssh://git@github.com/$normalized_repo") ;;
                *) die "source checkout origin does not match $REPO: $origin (no files were changed)" ;;
            esac
            say "dcode: reusing $source_dir without pulling, resetting, or cleaning it"
        fi
    else
        parent_dir=$(dirname "$source_dir")
        mkdir -p "$parent_dir" || die "cannot create source parent directory: $parent_dir"
        say "dcode: cloning the Android-compatible Rust source to $source_dir"
    fi

    if [ ! -f "$source_dir/packaging/install.sh" ]; then
        if [ -n "${DCODE_VERSION:-}" ]; then
            git clone --depth 1 --branch "$DCODE_VERSION" "$repo_url" "$source_dir" \
                || die "source clone failed; any partial checkout was kept at $source_dir"
        else
            git clone --depth 1 "$repo_url" "$source_dir" \
                || die "source clone failed; any partial checkout was kept at $source_dir"
        fi
    fi

    [ -f "$source_dir/Cargo.toml" ] && [ -x "$source_dir/packaging/install.sh" ] \
        || die "source checkout is incomplete or packaging/install.sh is not executable: $source_dir"
    say "dcode: building the Termux CLI from the source checkout"
    (
        cd "$source_dir"
        TERMUX_VERSION="${TERMUX_VERSION:-termux}" \
        TERMUX__PREFIX="$termux_prefix" \
        PREFIX="${PREFIX:-$termux_prefix}" \
            ./packaging/install.sh
    ) || die "Termux source build failed; the checkout remains at $source_dir and was not cleaned. Rerun this installer to retry without recloning, resetting, or cleaning it; Cargo can reuse any completed artifacts."
    say "dcode: Termux CLI installed from $source_dir"
    say "dcode: APK and CLI use the shared Rust core/SDK source, but install and update separately"
    exit 0
fi

if [ "${ANDROID_ROOT:-}" = /system ] || { [ -x /system/bin/getprop ] && [ -x /system/bin/app_process ]; }; then
    die "Android without Termux cannot use a GNU/Linux release binary; install the Android APK or run this from Termux to build the compatible CLI"
fi

need uname
need tar
if command -v curl >/dev/null 2>&1; then
    fetch() { curl -fsSL "$1"; }
    download() { curl -fsSL -o "$2" "$1"; }
elif command -v wget >/dev/null 2>&1; then
    fetch() { wget -qO- "$1"; }
    download() { wget -qO "$2" "$1"; }
else
    die "need curl or wget"
fi

os=$(uname -s)
arch=$(uname -m)
case "$os" in
    Linux)  os_part=unknown-linux-gnu ;;
    Darwin) os_part=apple-darwin ;;
    *) die "unsupported OS: $os (Windows users: run install.ps1 in PowerShell)" ;;
esac
case "$arch" in
    x86_64|amd64) arch_part=x86_64 ;;
    aarch64|arm64) arch_part=aarch64 ;;
    *) die "unsupported architecture: $arch" ;;
esac
triple="$arch_part-$os_part"

if [ -z "$BIN_DIR" ]; then
    BIN_DIR="$HOME/.local/bin"
fi

if [ -n "${DCODE_VERSION:-}" ]; then
    release_url="$API/tags/$DCODE_VERSION"
else
    release_url="$API/latest"
fi

say "dcode: resolving release for $triple"
json=$(fetch "$release_url") || die "cannot reach GitHub releases API"
tag=$(printf '%s' "$json" | tr ',' '\n' | grep -m1 '"tag_name"' | cut -d'"' -f4)
[ -n "$tag" ] || die "no release found (set DCODE_VERSION if the repo has no published release yet)"
version=${tag#v}

if command -v sha256sum >/dev/null 2>&1; then
    check_sum() { sha256sum -c "$2" >/dev/null 2>&1; }
else
    check_sum() {
        expected=$(cut -d' ' -f1 "$2")
        actual=$(shasum -a 256 "$1" | cut -d' ' -f1)
        [ "$expected" = "$actual" ]
    }
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM
asset="dcode-$version-$triple.tar.gz"
base="https://github.com/$REPO/releases/download/$tag"

say "dcode: downloading $asset"
download "$base/$asset" "$tmp/$asset" || die "download failed: $base/$asset"
download "$base/$asset.sha256" "$tmp/$asset.sha256" || die "checksum download failed"
# Checksum files are produced by sha256sum in the release dir; fix the path prefix.
sed "s| .*/| |" "$tmp/$asset.sha256" > "$tmp/fixed.sha256"
(cd "$tmp" && check_sum "$asset" fixed.sha256) || die "checksum mismatch — refusing to install"

mkdir -p "$tmp/out"
tar -xzf "$tmp/$asset" -C "$tmp/out"
bin=$(find "$tmp/out" -type f -name dcode -perm -u+x | head -n1)
[ -n "$bin" ] || bin=$(find "$tmp/out" -type f -name dcode | head -n1)
[ -n "$bin" ] || die "dcode binary not found in archive"

mkdir -p "$BIN_DIR"
install -m 755 "$bin" "$BIN_DIR/dcode"
daemon=$(find "$tmp/out" -type f -name dcode-daemon | head -n1)
if [ -n "$daemon" ]; then
    install -m 755 "$daemon" "$BIN_DIR/dcode-daemon"
fi

say "dcode: installed $tag to $BIN_DIR"
case ":${PATH:-}:" in
    *":$BIN_DIR:"*) ;;
    *)
        say ""
        say "Add dcode to PATH:"
        say "  echo 'export PATH=\"$BIN_DIR:\$PATH\"' >> ~/.profile && . ~/.profile"
        ;;
esac
"$BIN_DIR/dcode" --version >/dev/null 2>&1 && say "dcode: $("$BIN_DIR/dcode" --version)"
say "next: cd into a project and run  dcode"
