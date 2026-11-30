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
printf '%s\n' "$@" > cargo-args.log
mkdir -p target/release
printf '#!/usr/bin/env bash\nprintf "dcode binary\\n"\n' > target/release/dcode
printf '#!/usr/bin/env bash\nprintf "daemon binary\\n"\n' > target/release/dcode-daemon
MOCK_CARGO
    # Keep destination tests independent of the host's Rustup HOME and packages.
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
exit 1
MOCK_DPKG
    chmod +x "$root/bin/cargo" "$root/bin/rustc" "$root/bin/dpkg-query"
}

run_case() {
    local name="$1" home="$2" expected="$3" expected_jobs="$4"
    local root="$tmp/$name"
    make_fixture "$root"
    mkdir -p "$home"
    env HOME="$home" PATH="$root/bin:$PATH" "${case_env[@]}" \
        "$root/packaging/install.sh" > "$tmp/$name.log" 2> "$tmp/$name.err"
    test -x "$expected/dcode"
    test -x "$expected/dcode-daemon"
    grep -F "installed dcode and dcode-daemon to $expected" "$tmp/$name.log" >/dev/null
    if [[ "$expected_jobs" == none ]]; then
        printf '%s\n' build --locked --release --workspace > "$tmp/expected-args"
    else
        printf '%s\n' build --locked --release --workspace --jobs "$expected_jobs" > "$tmp/expected-args"
    fi
    cmp "$tmp/expected-args" "$root/cargo-args.log"
}

case_env=(TERMUX_VERSION=0.119 TERMUX__PREFIX="$tmp/modern-prefix" PREFIX="$tmp/legacy-prefix" DCODE_BUILD_JOBS=)
PATH="$tmp/modern-prefix/bin:$PATH" run_case termux-modern "$tmp/modern-home" "$tmp/modern-prefix/bin" 1
test ! -s "$tmp/termux-modern.err"
PATH="$tmp/modern-prefix/bin:$PATH" bash -c 'command -v dcode >/dev/null && dcode' | grep -F 'dcode binary' >/dev/null
test ! -e "$tmp/legacy-prefix/bin/dcode"
case_env=(TERMUX_VERSION=0.118 TERMUX__PREFIX= PREFIX="$tmp/legacy-prefix" DCODE_BUILD_JOBS=)
run_case termux-legacy "$tmp/legacy-home" "$tmp/legacy-prefix/bin" 1
grep -F "Warning: $tmp/legacy-prefix/bin is not on PATH." "$tmp/termux-legacy.err" >/dev/null
case_env=(TERMUX_VERSION= TERMUX__PREFIX="$tmp/not-termux" PREFIX="$tmp/not-termux-legacy" DCODE_BUILD_JOBS=1)
run_case linux "$tmp/linux-home" "$tmp/linux-home/.local/bin" none
grep -F "Warning: $tmp/linux-home/.local/bin is not on PATH." "$tmp/linux.err" >/dev/null
test ! -e "$tmp/not-termux/bin/dcode"
test ! -e "$tmp/not-termux-legacy/bin/dcode"
case_env=(TERMUX_VERSION=0.119 TERMUX__PREFIX= PREFIX= DCODE_BUILD_JOBS=)
run_case termux-no-prefix "$tmp/fallback-home" "$tmp/fallback-home/.local/bin" 1
grep -F "Warning: $tmp/fallback-home/.local/bin is not on PATH." "$tmp/termux-no-prefix.err" >/dev/null
case_env=(TERMUX_VERSION=0.119 TERMUX__PREFIX="$tmp/override-prefix" PREFIX= DCODE_BUILD_JOBS=4)
run_case termux-jobs-override "$tmp/override-home" "$tmp/override-prefix/bin" 4

root="$tmp/termux-invalid-jobs"
make_fixture "$root"
for invalid in 0 65 -1 1.5 nope 01; do
    if env HOME="$tmp/invalid-jobs-home" PATH="$root/bin:$PATH" TERMUX_VERSION=0.119 \
        TERMUX__PREFIX="$tmp/invalid-jobs-prefix" DCODE_BUILD_JOBS="$invalid" \
        "$root/packaging/install.sh" > "$tmp/invalid-jobs.log" 2> "$tmp/invalid-jobs.err"; then
        echo 'Expected invalid DCODE_BUILD_JOBS to fail before building' >&2
        exit 1
    fi
    grep -F "Invalid DCODE_BUILD_JOBS value: $invalid. Use an integer from 1 to 64." "$tmp/invalid-jobs.err" >/dev/null
    test ! -e "$root/cargo-args.log" && test ! -e "$root/target" && test ! -e "$tmp/invalid-jobs-prefix"
done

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
    env HOME="$tmp/preflight-home" PATH="$root/bin:$PATH" TERMUX_VERSION=0.119 DCODE_BUILD_JOBS= \
        TERMUX__PREFIX="$tmp/preflight-prefix" MOCK_STD_VERSION="$1" \
        "$root/packaging/install.sh" > "$tmp/preflight.log" 2> "$tmp/preflight.err"
}
preflight 1.100.0-1
test -x "$tmp/preflight-prefix/bin/dcode"
grep -Fx -- '1' "$root/cargo-args.log" >/dev/null
rm -rf "$root/target" "$tmp/preflight-prefix"
if preflight 1.99.0-1; then
    echo 'Expected Termux mismatched toolchain to fail before building' >&2
    exit 1
fi
grep -F 'Termux Rust toolchain mismatch: rustc 1.100.0, rust-std-aarch64-linux-android package 1.99.0-1.' "$tmp/preflight.err" >/dev/null
test ! -e "$root/target" && test ! -e "$tmp/preflight-prefix"
preflight ''
test -x "$tmp/preflight-prefix/bin/dcode"

bootstrap_bin="$tmp/bootstrap-bin"
mkdir -p "$bootstrap_bin"
cp "$tmp/termux-modern/bin/cargo" "$tmp/termux-modern/bin/rustc" \
    "$tmp/termux-modern/bin/dpkg-query" "$bootstrap_bin/"
cat > "$bootstrap_bin/cargo" <<'MOCK_BOOTSTRAP_CARGO'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$@" > cargo-args.log
if [[ -n "${BOOTSTRAP_FAIL_ONCE_FILE:-}" && ! -e "$BOOTSTRAP_FAIL_ONCE_FILE" ]]; then
    mkdir -p target
    printf 'retained mock Cargo artifact\n' > target/.resume-sentinel
    : > "$BOOTSTRAP_FAIL_ONCE_FILE"
    echo 'simulated constrained-memory build interruption' >&2
    exit 42
fi
mkdir -p target/release
printf '#!/usr/bin/env bash\nprintf "dcode binary\\n"\n' > target/release/dcode
printf '#!/usr/bin/env bash\nprintf "daemon binary\\n"\n' > target/release/dcode-daemon
MOCK_BOOTSTRAP_CARGO
cat > "$bootstrap_bin/git" <<'MOCK_GIT'
#!/usr/bin/env bash
set -euo pipefail
if [[ "$1" == clone ]]; then
    printf 'clone %s\n' "$*" >> "$BOOTSTRAP_GIT_LOG"
    target="${@: -1}"
    mkdir -p "$target/.git" "$target/packaging"
    cp "$TEST_REPO_ROOT/packaging/install.sh" "$target/packaging/install.sh"
    printf '[package]\nname = "mock-dcode"\n' > "$target/Cargo.toml"
elif [[ "$1" == -C && "$3" == rev-parse && "$4" == --show-toplevel ]]; then
    cd "$2"
    pwd -P
elif [[ "$1" == -C && "$3" == remote && "$4" == get-url && "$5" == origin ]]; then
    printf 'https://github.com/dikaofcx/dcode.git\n'
else
    echo "unexpected mock git command: $*" >&2
    exit 1
fi
MOCK_GIT
cat > "$bootstrap_bin/curl" <<'MOCK_CURL'
#!/usr/bin/env bash
printf 'curl must not be used by the Termux installer\n' >> "$RELEASE_FETCH_MARKER"
exit 88
MOCK_CURL
chmod +x "$bootstrap_bin/cargo" "$bootstrap_bin/git" "$bootstrap_bin/curl"

bootstrap_source="$tmp/clean-termux-source"
bootstrap_prefix="$tmp/clean-termux-prefix"
bootstrap_git_log="$tmp/bootstrap-git.log"
release_fetch_marker="$tmp/release-fetch-called"
run_bootstrap() {
    local name="$1"
    env HOME="$tmp/bootstrap-home" PATH="$bootstrap_bin:$PATH" \
        TERMUX_VERSION= TERMUX__PREFIX="$bootstrap_prefix" PREFIX="$bootstrap_prefix" \
        DCODE_SOURCE_DIR="$bootstrap_source" DCODE_BUILD_JOBS=2 \
        TEST_REPO_ROOT="$repo_root" BOOTSTRAP_GIT_LOG="$bootstrap_git_log" \
        RELEASE_FETCH_MARKER="$release_fetch_marker" \
        sh "$repo_root/docs/install.sh" > "$tmp/$name.log" 2> "$tmp/$name.err"
}

run_bootstrap clean-termux
test -x "$bootstrap_prefix/bin/dcode"
test -x "$bootstrap_prefix/bin/dcode-daemon"
test -x "$bootstrap_source/packaging/install.sh"
grep -F 'cloning the Android-compatible Rust source' "$tmp/clean-termux.log" >/dev/null
grep -F 'installed dcode and dcode-daemon to '"$bootstrap_prefix"'/bin' "$tmp/clean-termux.log" >/dev/null
printf '%s\n' build --locked --release --workspace --jobs 2 > "$tmp/expected-bootstrap-args"
cmp "$tmp/expected-bootstrap-args" "$bootstrap_source/cargo-args.log"
test "$(grep -c '^clone ' "$bootstrap_git_log")" -eq 1
test ! -e "$release_fetch_marker"

printf 'keep this user file\n' > "$bootstrap_source/user-notes.txt"
run_bootstrap reused-termux
grep -F 'reusing '"$bootstrap_source"' without pulling, resetting, or cleaning it' "$tmp/reused-termux.log" >/dev/null
grep -Fx 'keep this user file' "$bootstrap_source/user-notes.txt" >/dev/null
test "$(grep -c '^clone ' "$bootstrap_git_log")" -eq 1
test ! -e "$release_fetch_marker"

resumable_source="$tmp/resumable-termux-source"
resumable_prefix="$tmp/resumable-termux-prefix"
resumable_git_log="$tmp/resumable-bootstrap-git.log"
resumable_failure_marker="$tmp/resumable-cargo-failed-once"
run_resumable_bootstrap() {
    local name="$1"
    env HOME="$tmp/resumable-home" PATH="$bootstrap_bin:$PATH" \
        TERMUX_VERSION= TERMUX__PREFIX="$resumable_prefix" PREFIX="$resumable_prefix" \
        DCODE_SOURCE_DIR="$resumable_source" DCODE_BUILD_JOBS= \
        TEST_REPO_ROOT="$repo_root" BOOTSTRAP_GIT_LOG="$resumable_git_log" \
        RELEASE_FETCH_MARKER="$release_fetch_marker" BOOTSTRAP_FAIL_ONCE_FILE="$resumable_failure_marker" \
        sh "$repo_root/docs/install.sh" > "$tmp/$name.log" 2> "$tmp/$name.err"
}
if run_resumable_bootstrap first-build-fails; then
    echo 'Expected the simulated first Termux build to fail' >&2
    exit 1
fi
grep -F 'Termux source build failed; the checkout remains at ' "$tmp/first-build-fails.err" >/dev/null
grep -F 'Building Termux release with 1 Cargo job(s)' "$tmp/first-build-fails.log" >/dev/null
test -f "$resumable_source/Cargo.toml" && test -e "$resumable_failure_marker"
grep -Fx 'retained mock Cargo artifact' "$resumable_source/target/.resume-sentinel" >/dev/null
printf 'keep after build failure\n' > "$resumable_source/user-notes.txt"
run_resumable_bootstrap retry-build
grep -F 'reusing '"$resumable_source"' without pulling, resetting, or cleaning it' "$tmp/retry-build.log" >/dev/null
grep -F 'installed dcode and dcode-daemon to '"$resumable_prefix"'/bin' "$tmp/retry-build.log" >/dev/null
grep -Fx 'keep after build failure' "$resumable_source/user-notes.txt" >/dev/null
grep -Fx 'retained mock Cargo artifact' "$resumable_source/target/.resume-sentinel" >/dev/null
printf '%s\n' build --locked --release --workspace --jobs 1 > "$tmp/expected-resumable-args"
cmp "$tmp/expected-resumable-args" "$resumable_source/cargo-args.log"
test "$(grep -c '^clone ' "$resumable_git_log")" -eq 1
test ! -e "$release_fetch_marker"

nonrepo_source="$tmp/preexisting-nonrepo"
mkdir -p "$nonrepo_source"
printf 'preserve this data\n' > "$nonrepo_source/user-data.txt"
if env HOME="$tmp/bootstrap-home" PATH="$bootstrap_bin:$PATH" \
    TERMUX_VERSION=0.119 TERMUX__PREFIX="$bootstrap_prefix" PREFIX="$bootstrap_prefix" \
    DCODE_SOURCE_DIR="$nonrepo_source" TEST_REPO_ROOT="$repo_root" \
    BOOTSTRAP_GIT_LOG="$bootstrap_git_log" RELEASE_FETCH_MARKER="$release_fetch_marker" \
    sh "$repo_root/docs/install.sh" > "$tmp/nonrepo-termux.log" 2> "$tmp/nonrepo-termux.err"; then
    echo 'Expected a pre-existing non-checkout path to be rejected without deletion' >&2
    exit 1
fi
grep -F 'preserved unchanged' "$tmp/nonrepo-termux.err" >/dev/null
grep -F 'will not delete or overwrite them' "$tmp/nonrepo-termux.err" >/dev/null
grep -F 'DCODE_SOURCE_DIR' "$tmp/nonrepo-termux.err" >/dev/null
grep -Fx 'preserve this data' "$nonrepo_source/user-data.txt" >/dev/null
test ! -e "$release_fetch_marker"
printf 'installer destination, Termux preflight, source bootstrap/reuse safety, GNU-asset guard, and Cargo job-limit mock tests passed\n'
