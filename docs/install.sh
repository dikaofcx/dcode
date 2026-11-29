#!/bin/sh
# dcode installer — Linux, macOS, Termux, WSL. Windows: use install.ps1.
#
#   curl -fsSL https://dikaofcx.github.io/dcode/install.sh | sh
#
# Env:
#   DCODE_VERSION=v0.2.19   pin a release tag
#   DCODE_DIR=~/.local/bin  install destination
#   DCODE_REPO=owner/name   override repo (default dikaofcx/dcode)
set -eu

REPO="${DCODE_REPO:-dikaofcx/dcode}"
BIN_DIR="${DCODE_DIR:-}"
API="https://api.github.com/repos/$REPO/releases"

say() { printf '%s\n' "$*"; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }

need() { command -v "$1" >/dev/null 2>&1 || die "missing required command: $1"; }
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

# Termux ships its own prefix/bin on PATH; ~/.local/bin usually is not.
if [ -z "$BIN_DIR" ]; then
    if [ -n "${TERMUX_VERSION:-}" ]; then
        BIN_DIR="${TERMUX__PREFIX:-${PREFIX:-/data/data/com.termux/files/usr}}/bin"
    else
        BIN_DIR="$HOME/.local/bin"
    fi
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
