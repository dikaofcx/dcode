#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
ARCH="$(dpkg --print-architecture)"
if [[ "$ARCH" != "amd64" ]]; then
  echo "This initial package recipe targets amd64; current architecture is $ARCH." >&2
  exit 2
fi
BINARY="$ROOT/target/release/dcode-desktop"
if [[ ! -x "$BINARY" ]]; then
  echo "Missing $BINARY; build with: cargo build --release -p dcode-desktop --features native-gui" >&2
  exit 1
fi
if ! HELP_OUTPUT="$("$BINARY" --help 2>&1)"; then
  echo "Invalid $BINARY; its --help command failed. Rebuild with: cargo build --release -p dcode-desktop --features native-gui" >&2
  exit 1
fi
if [[ "$HELP_OUTPUT" != *"Dcode native Linux desktop client"* ]]; then
  echo "Invalid $BINARY; native GUI help signature not found. Rebuild with: cargo build --release -p dcode-desktop --features native-gui" >&2
  exit 1
fi

VERSION="$(awk -F '"' '/^version = / { print $2; exit }' "$ROOT/crates/dcode-desktop/Cargo.toml")"
STAGE="$ROOT/target/linux-deb-stage"
OUT="$ROOT/artifacts/linux"
PKG="$STAGE/dcode-desktop"
rm -rf "$STAGE"
mkdir -p "$PKG/DEBIAN" "$PKG/usr/bin" "$PKG/usr/share/applications" "$PKG/usr/share/icons/hicolor/scalable/apps" "$OUT"
install -m 0755 "$BINARY" "$PKG/usr/bin/dcode-desktop"
install -m 0644 "$ROOT/packaging/linux/dcode-desktop.desktop" "$PKG/usr/share/applications/dcode-desktop.desktop"
install -m 0644 "$ROOT/packaging/linux/dcode-desktop.svg" "$PKG/usr/share/icons/hicolor/scalable/apps/dcode-desktop.svg"
cat > "$PKG/DEBIAN/control" <<CONTROL
Package: dcode-desktop
Version: ${VERSION}-1
Section: devel
Priority: optional
Architecture: ${ARCH}
Depends: libc6, libgtk-4-1 (>= 4.8)
Maintainer: Dcode maintainers
Description: Native Linux desktop client for Dcode
 A GTK4 desktop interface for the Dcode coding agent.
CONTROL

mkdir -p "$OUT"
cd "$OUT"
DEB="dcode-desktop_${VERSION}_amd64.deb"
dpkg-deb --build --root-owner-group "$PKG" "$DEB"
sha256sum "$DEB" > "$DEB.sha256"
printf 'Built package: %s\n' "$DEB"
printf 'Checksum: %s\n' "$DEB.sha256"
