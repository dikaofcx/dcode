#!/usr/bin/env bash
set -euo pipefail
repo_root="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
fixture="$tmp/repo"
mkdir -p "$fixture/packaging" "$fixture/bin" "$fixture/changelog" "$fixture/docs"
cp "$repo_root/packaging/release.sh" "$fixture/packaging/release.sh"
printf 'version = "9.8.7"\n' > "$fixture/Cargo.toml"
printf 'readme\n' > "$fixture/README.md"
printf 'license\n' > "$fixture/LICENSE"
printf 'changelog\n' > "$fixture/changelog/CHANGELOG.md"
printf 'docs\n' > "$fixture/docs/README.md"
cat > "$fixture/bin/cargo" <<'MOCK_CARGO'
#!/usr/bin/env bash
set -euo pipefail
mkdir -p target/release
printf 'dcode fixture\n' > target/release/dcode
printf 'daemon fixture\n' > target/release/dcode-daemon
MOCK_CARGO
chmod +x "$fixture/bin/cargo"
PATH="$fixture/bin:$PATH" bash "$fixture/packaging/release.sh" > "$tmp/build.log"
archive="dcode-9.8.7-x86_64-unknown-linux-gnu.tar.gz"
test -s "$fixture/dist/$archive"
test -s "$fixture/dist/$archive.sha256"
expected_line="$(sha256sum "$fixture/dist/$archive" | awk '{print $1 "  " "'"$archive"'"}')"
actual_line="$(cat "$fixture/dist/$archive.sha256")"
test "$actual_line" = "$expected_line"
(cd "$fixture/dist" && sha256sum -c "$archive.sha256")
printf 'release checksum sidecar basename and download-directory verification passed\n'
