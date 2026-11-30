#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

package_dir=packaging/arch
archive="$package_dir/dcode-desktop-0.1.0.tar.gz"
sidecar="$archive.sha256"
(cd "$package_dir" && sha256sum -c "$(basename "$sidecar")")
actual=$(sha256sum "$archive" | awk '{print $1}')
expected=$(sed -n "s/^sha256sums=('\([^']*\)')$/\1/p" "$package_dir/PKGBUILD")
[[ -n "$expected" && "$actual" == "$expected" ]] || {
  echo 'PKGBUILD source checksum does not match the Arch source archive' >&2
  exit 1
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
tar -tzf "$archive" > "$tmp/files"
if grep -Eq '^dcode-desktop-0\.1\.0/(\.git|target|artifacts|\.gradle)(/|$)|\.apk$|dikaofc-profile-photo\.jpg$' "$tmp/files"; then
  echo 'Arch source archive contains a forbidden generated artifact or profile photo' >&2
  exit 1
fi

grep -qx 'dcode-desktop-0.1.0/Cargo.lock' "$tmp/files"
grep -qx 'dcode-desktop-0.1.0/crates/dcode-desktop/src/main.rs' "$tmp/files"
grep -qx 'dcode-desktop-0.1.0/.cargo/config.toml' "$tmp/files"
grep -q 'directory = "vendor"' <(tar -xOzf "$archive" dcode-desktop-0.1.0/.cargo/config.toml)
grep -q 'dcode-desktop-0.1.0/vendor/' "$tmp/files"
printf 'Arch source package metadata and exclusions: PASS\n'
