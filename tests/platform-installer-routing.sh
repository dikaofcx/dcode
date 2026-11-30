#!/usr/bin/env bash
set -euo pipefail
repo_root="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mock_bin="$tmp/bin"
mkdir -p "$mock_bin"
cat > "$mock_bin/uname" <<'MOCK_UNAME'
#!/usr/bin/env sh
case "$1" in
  -s) printf '%s\n' "${MOCK_UNAME_S:?}" ;;
  -m) printf '%s\n' "${MOCK_UNAME_M:-x86_64}" ;;
  *) exit 2 ;;
esac
MOCK_UNAME
cat > "$mock_bin/curl" <<'MOCK_CURL'
#!/usr/bin/env bash
set -euo pipefail
url="${@: -1}"
printf '%s\n' "$url" >> "${MOCK_URL_LOG:?}"
case "$url" in
  https://api.github.com/*) printf '{"tag_name":"v0.3.4"}\n' ;;
  *) exit 22 ;;
esac
MOCK_CURL
cat > "$mock_bin/git" <<'MOCK_GIT'
#!/usr/bin/env sh
if [ "$1" = "-C" ]; then
  checkout="$2"
  case "$3 $4" in
    "rev-parse --show-toplevel") printf '%s\n' "$checkout" ;;
    "remote get-url") printf '%s\n' 'https://github.com/dikaofcx/dcode.git' ;;
    *) exit 2 ;;
  esac
else
  echo "unexpected git invocation: $*" >&2
  exit 2
fi
MOCK_GIT
for command_name in cargo rustc; do
  printf '#!/usr/bin/env sh\nexit 0\n' > "$mock_bin/$command_name"
done
chmod +x "$mock_bin/uname" "$mock_bin/curl" "$mock_bin/git" "$mock_bin/cargo" "$mock_bin/rustc"

expect_asset_route() {
  local platform="$1" expected="$2" wrong="$3"
  local log="$tmp/$platform.urls"
  if env HOME="$tmp/$platform-home" PATH="$mock_bin:$PATH" \
      MOCK_UNAME_S="$platform" MOCK_URL_LOG="$log" DCODE_VERSION=v0.3.4 \
      sh "$repo_root/docs/install.sh" >"$tmp/$platform.out" 2>"$tmp/$platform.err"; then
    echo "expected mocked $platform asset download to stop before install" >&2
    exit 1
  fi
  grep -F "$expected" "$log" >/dev/null
  if grep -F "$wrong" "$log" >/dev/null; then
    echo "$platform installer attempted a wrong-platform asset: $wrong" >&2
    exit 1
  fi
}

expect_asset_route Linux unknown-linux-gnu apple-darwin
expect_asset_route Darwin apple-darwin unknown-linux-gnu

android_log="$tmp/android.urls"
if env HOME="$tmp/android-home" PATH="$mock_bin:$PATH" MOCK_UNAME_S=Linux \
    MOCK_URL_LOG="$android_log" ANDROID_ROOT=/system DCODE_VERSION=v0.3.4 \
    sh "$repo_root/docs/install.sh" >"$tmp/android.out" 2>"$tmp/android.err"; then
  echo 'Android without Termux must not install a Linux binary' >&2
  exit 1
fi
grep -F 'Android without Termux cannot use a GNU/Linux release binary' "$tmp/android.err" >/dev/null
test ! -s "$android_log"

termux_source="$tmp/termux-source"
mkdir -p "$termux_source/packaging"
printf '[package]\nname = "fixture"\n' > "$termux_source/Cargo.toml"
cat > "$termux_source/packaging/install.sh" <<'MOCK_INSTALL'
#!/usr/bin/env sh
test "${TERMUX_VERSION:-}" = termux
test "${TERMUX__PREFIX:-}" = /data/data/com.termux/files/usr
printf 'termux source build invoked\n' > "${TERMUX_TEST_RESULT:?}"
MOCK_INSTALL
chmod +x "$termux_source/packaging/install.sh"
termux_log="$tmp/termux.urls"
env HOME="$tmp/termux-home" PATH="$mock_bin:$PATH" \
  TERMUX_VERSION=termux TERMUX__PREFIX=/data/data/com.termux/files/usr \
  PREFIX=/data/data/com.termux/files/usr DCODE_SOURCE_DIR="$termux_source" \
  TERMUX_TEST_RESULT="$tmp/termux-result" MOCK_URL_LOG="$termux_log" \
  DCODE_VERSION=v0.3.4 sh "$repo_root/docs/install.sh" >"$tmp/termux.out" 2>"$tmp/termux.err"
grep -F 'termux source build invoked' "$tmp/termux-result" >/dev/null
test ! -s "$termux_log"
printf 'platform routing passed: Linux=GNU/Linux only, macOS=Darwin only, Termux=source build only, Android non-Termux=refused before network\n'
