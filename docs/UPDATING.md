# Updating

```bash
dcode update --check        # release status, or Termux source-update guidance
dcode update --check --json # machine-readable status / source-update mode
dcode update                # install a newer published release, or rebuild on Termux
dcode update --force        # reinstall selected release, even if older
dcode update --tag v0.2.16   # select a release (desktop platforms only)
```

## Linux, macOS, and Windows

The updater:

1. reads the GitHub release metadata;
2. locates and downloads a matching archive for the current platform;
3. verifies the published SHA-256;
4. extracts to a temporary directory;
5. runs the downloaded binary with `--version`;
6. stages replacement of the current binary and, when present, `dcode-daemon`;
   each same-directory rename is atomic, but the pair is not one atomic operation.
   On failure, rollback is attempted and can itself fail.

“Latest” means the latest published GitHub Release, not the source on `main`.
Check [GitHub Releases](https://github.com/dikaofcx/dcode/releases) for the
latest published version and its assets; `--force` can install an older selected
release. The current public desktop CLI release is `v0.3.4`; source `0.3.5` is a
candidate and will not be discovered until its tag is approved and published.
Desktop updates discover GitHub Releases directly, not a separate JSON feed;
`artifacts/android/latest.json` serves the Android APK updater. The source selects
Linux, macOS and Windows x86_64/ARM64 assets when
`v0.3.4` publishes six target archives (Linux, macOS and Windows on x86_64 and
ARM64), each with a matching checksum. The older `v0.2.18` release contains
only Linux x86_64. Non-Linux-x86_64 automatic update paths have not been
verified end-to-end; in particular, replacement of a running Windows
executable may fail.

A checksum mismatch prevents installation. The downloaded `dcode --version`
output must match the release version. A failed download does not replace the
installed binary; replacement and rollback limitations are described above.

## Android / Termux

There is no Android CLI release binary. Termux uses a source update route and
never selects a Linux GNU asset. `dcode update --check` explains this route; on
Android, `--check --json` returns `update_mode: "source_rebuild"` and does not
query GitHub for release assets. `--tag` is not supported for source updates:
the updater follows the source checkout's configured branch and upstream, which
may differ from the latest published release.

For a clean Termux install, the public installer command also bootstraps this
source checkout and builds the CLI without selecting a Linux GNU binary:

```bash
curl -fsSL https://dikaofcx.github.io/dcode/install.sh | sh
```

By default it keeps the checkout at `~/.local/share/dcode`; set
`DCODE_SOURCE_DIR` to choose another path. It reuses a valid checkout with the
expected GitHub origin without pulling, resetting, or cleaning it. If the path
already contains unrelated files, it stops and preserves them; choose an unused
`DCODE_SOURCE_DIR` or inspect and move those files yourself. The installer will
not delete or overwrite them. On a new checkout, `DCODE_VERSION` can select a
Git branch or tag. Git, Rust, and Cargo must already be installed in Termux.
Builds default to one Cargo job to reduce peak memory use; `DCODE_BUILD_JOBS`
accepts an integer from 1 to 64 as an override.

Running `dcode update` fast-forwards the source checkout with `git pull
--ff-only`, then runs the supported `./packaging/install.sh` installer. Before
pulling, it requires the Dcode repository root, the expected GitHub `origin`, a
clean working tree (including untracked files), and a configured upstream. If
the checkout has moved since the CLI was built, set `DCODE_SOURCE_DIR` to its
path. The installer builds and installs `dcode` and `dcode-daemon` in the
Termux prefix. It does not install an Android or Linux release binary.

The first CLI that adds this source-update behavior cannot update itself. If an
older installed binary prints `unsupported platform: aarch64-android` and its
checkout still exists, bootstrap it from that checkout:

```bash
cd /path/to/dcode
git pull --ff-only
./packaging/install.sh
```

Future updates can then use `dcode update`. A failed pull or build reports the
error and does not claim that a new version was installed. If the public source
build fails, its checkout is retained and not cleaned; rerun the same installer
command to retry without recloning or resetting. Cargo can reuse completed
artifacts when available. This path is covered by unit tests but has not been
verified on a physical Termux device. The Android APK is built from the same Rust
SDK/core source but has its own JNI runtime; this installer and `dcode update`
update the Termux CLI, not the APK.

## Install location and permissions

The updater replaces the current executable in its existing install location;
that location must be writable by the current user. It does not request or use
`sudo` to elevate permissions. If replacement is denied by filesystem
permissions, the update fails and the existing installed binary is left in
place. Run the updater as the owner of the installation or install a writable
copy in a user-owned location.
