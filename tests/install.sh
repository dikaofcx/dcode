#!/usr/bin/env bash
set -euo pipefail
repo_root="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

make_fixture() {
    local root="$1"
    mkdir -p "$root/packaging" "$root/bin"
    cp "$repo_root/packaging/install.sh" "$root/packaging/install.sh"
    cat > "$root/bin/cargo" <<'MOCK_CARGO'
#!/usr/bin/env bash
set -euo pipefail
mkdir -p target/release
printf '#!/usr/bin/env bash\nprintf \"dcode binary\\n\"\n' > target/release/dcode
printf '#!/usr/bin/env bash\nprintf \"daemon binary\\n\"\n' > target/release/dcode-daemon
MOCK_CARGO
    chmod +x "$root/bin/cargo"
}

run_case() {
    local name="$1" home="$2" expected="$3"
    local root="$tmp/$name"
    make_fixture "$root"
    mkdir -p "$home"
    env HOME="$home" PATH="$root/bin:$PATH" "${case_env[@]}" \
        "$root/packaging/install.sh" > "$tmp/$name.log" 2> "$tmp/$name.err"
    test -x "$expected/dcode"
    test -x "$expected/dcode-daemon"
    grep -F "installed dcode and dcode-daemon to $expected" "$tmp/$name.log" >/dev/null
}

case_env=(TERMUX_VERSION=0.119 TERMUX__PREFIX="$tmp/modern-prefix" PREFIX="$tmp/legacy-prefix")
PATH="$tmp/modern-prefix/bin:$PATH" run_case termux-modern "$tmp/modern-home" "$tmp/modern-prefix/bin"
test ! -s "$tmp/termux-modern.err"
PATH="$tmp/modern-prefix/bin:$PATH" bash -c 'command -v dcode >/dev/null && dcode' | grep -F "dcode binary" >/dev/null
test ! -e "$tmp/legacy-prefix/bin/dcode"
case_env=(TERMUX_VERSION=0.118 TERMUX__PREFIX= PREFIX="$tmp/legacy-prefix")
run_case termux-legacy "$tmp/legacy-home" "$tmp/legacy-prefix/bin"
grep -F "Warning: $tmp/legacy-prefix/bin is not on PATH." "$tmp/termux-legacy.err" >/dev/null
case_env=(TERMUX_VERSION= TERMUX__PREFIX="$tmp/not-termux" PREFIX="$tmp/not-termux-legacy")
run_case linux "$tmp/linux-home" "$tmp/linux-home/.local/bin"
grep -F "Warning: $tmp/linux-home/.local/bin is not on PATH." "$tmp/linux.err" >/dev/null
test ! -e "$tmp/not-termux/bin/dcode"
test ! -e "$tmp/not-termux-legacy/bin/dcode"
case_env=(TERMUX_VERSION=0.119 TERMUX__PREFIX= PREFIX=)
run_case termux-no-prefix "$tmp/fallback-home" "$tmp/fallback-home/.local/bin"
grep -F "Warning: $tmp/fallback-home/.local/bin is not on PATH." "$tmp/termux-no-prefix.err" >/dev/null

root="$tmp/termux-preflight"
make_fixture "$root"
cat > "$root/bin/rustc" <<'MOCK_RUSTC'
#!/usr/bin/env bash
case "$1" in
    --version) printf 'rustc 1.100.0 (mock)\n' ;;
    -vV) printf 'host: aarch64-linux-android\n' ;;
    *) exit 1 ;;
esac
MOCK_RUSTC
cat > "$root/bin/dpkg-query" <<'MOCK_DPKG'
#!/usr/bin/env bash
test "$3" = rust-std-aarch64-linux-android
if [[ -n "${MOCK_STD_VERSION:-}" ]]; then printf '%s' "$MOCK_STD_VERSION"; else exit 1; fi
MOCK_DPKG
chmod +x "$root/bin/rustc" "$root/bin/dpkg-query"
preflight() {
    env HOME="$tmp/preflight-home" PATH="$root/bin:$PATH" TERMUX_VERSION=0.119 \
        TERMUX__PREFIX="$tmp/preflight-prefix" MOCK_STD_VERSION="$1" \
        "$root/packaging/install.sh" > "$tmp/preflight.log" 2> "$tmp/preflight.err"
}
preflight 1.100.0-1
test -x "$tmp/preflight-prefix/bin/dcode"
rm -rf "$root/target" "$tmp/preflight-prefix"
if preflight 1.99.0-1; then
    echo 'Expected Termux mismatched toolchain to fail before building' >&2
    exit 1
fi
grep -F 'Termux Rust toolchain mismatch: rustc 1.100.0, rust-std-aarch64-linux-android package 1.99.0-1.' "$tmp/preflight.err" >/dev/null
test ! -e "$root/target" && test ! -e "$tmp/preflight-prefix"
preflight ''
test -x "$tmp/preflight-prefix/bin/dcode"
printf 'installer destination and Termux preflight mock tests passed\n'
