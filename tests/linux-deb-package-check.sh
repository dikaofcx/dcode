#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
FIXTURE="$TMP/repo"
FAKEBIN="$TMP/fake-bin"
BINARY="$FIXTURE/target/release/dcode-desktop"

mkdir -p "$FIXTURE/packaging/linux" "$FIXTURE/crates/dcode-desktop" "$FIXTURE/target/release" "$FAKEBIN"
cp "$ROOT/packaging/linux/build-deb.sh" "$FIXTURE/packaging/linux/build-deb.sh"
cp "$ROOT/packaging/linux/dcode-desktop.desktop" "$FIXTURE/packaging/linux/dcode-desktop.desktop"
cp "$ROOT/packaging/linux/dcode-desktop.svg" "$FIXTURE/packaging/linux/dcode-desktop.svg"
printf '[package]\nversion = "0.1.1"\n' > "$FIXTURE/crates/dcode-desktop/Cargo.toml"

cat > "$FAKEBIN/dpkg" <<'FAKE_DPKG'
#!/usr/bin/env bash
set -euo pipefail
[[ "${1:-}" == "--print-architecture" ]] || exit 99
printf 'amd64\n'
FAKE_DPKG
cat > "$FAKEBIN/dpkg-deb" <<'FAKE_DPKG_DEB'
#!/usr/bin/env bash
set -euo pipefail
[[ "${1:-}" == "--build" ]] || exit 99
OUTPUT="${@: -1}"
mkdir -p "$(dirname "$OUTPUT")"
printf 'fake deb package\n' > "$OUTPUT"
: > "$DEB_BUILD_MARKER"
FAKE_DPKG_DEB
chmod +x "$FAKEBIN/dpkg" "$FAKEBIN/dpkg-deb"

# Match the real no-feature stub: it prints a build instruction and exits 2.
cat > "$BINARY" <<'STUB'
#!/usr/bin/env bash
printf 'dcode-desktop requires the native-gui feature\n' >&2
exit 2
STUB
chmod +x "$BINARY"
if PATH="$FAKEBIN:$PATH" DEB_BUILD_MARKER="$TMP/deb-built" bash "$FIXTURE/packaging/linux/build-deb.sh" > "$TMP/stub.log" 2>&1; then
  echo 'Debian packaging unexpectedly accepted the no-feature desktop stub.' >&2
  cat "$TMP/stub.log" >&2
  exit 1
fi
grep -q 'native-gui' "$TMP/stub.log"
[[ ! -e "$TMP/deb-built" ]]

# A successful --help alone is insufficient; require the native GUI signature.
cat > "$BINARY" <<'NOT_GUI'
#!/usr/bin/env bash
printf 'not a native GUI binary\n'
exit 0
NOT_GUI
chmod +x "$BINARY"
if PATH="$FAKEBIN:$PATH" DEB_BUILD_MARKER="$TMP/deb-built" bash "$FIXTURE/packaging/linux/build-deb.sh" > "$TMP/wrong-signature.log" 2>&1; then
  echo 'Debian packaging unexpectedly accepted a binary without the native GUI signature.' >&2
  cat "$TMP/wrong-signature.log" >&2
  exit 1
fi
grep -q 'native GUI help signature not found' "$TMP/wrong-signature.log"
[[ ! -e "$TMP/deb-built" ]]

# The native desktop binary reports this text from its successful --help path.
cat > "$BINARY" <<'NATIVE_GUI'
#!/usr/bin/env bash
[[ "${1:-}" == "--help" ]] || exit 1
printf 'Dcode native Linux desktop client\n'
NATIVE_GUI
chmod +x "$BINARY"
PATH="$FAKEBIN:$PATH" DEB_BUILD_MARKER="$TMP/deb-built" bash "$FIXTURE/packaging/linux/build-deb.sh" > "$TMP/native.log" 2>&1
[[ -e "$TMP/deb-built" ]]
CHECKSUM_FILE="$FIXTURE/artifacts/linux/dcode-desktop_0.1.1_amd64.deb.sha256"
if grep -Fq "$FIXTURE" "$CHECKSUM_FILE"; then
  echo 'Debian checksum unexpectedly contains a build-machine path.' >&2
  exit 1
fi
(
  cd "$FIXTURE/artifacts/linux"
  sha256sum -c "$(basename "$CHECKSUM_FILE")"
)
[[ -f "$FIXTURE/artifacts/linux/dcode-desktop_0.1.1_amd64.deb" ]]
[[ -f "$FIXTURE/artifacts/linux/dcode-desktop_0.1.1_amd64.deb.sha256" ]]
grep -q 'Built package:' "$TMP/native.log"
printf 'Debian package rejects non-GUI binaries and accepts native GUI output: PASS\n'
