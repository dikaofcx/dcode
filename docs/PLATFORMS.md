# Platform support

The release pipeline and source-build checks are different things. A successful
compile check does not prove that the TUI, shell tools, installer, updater, or
all runtime integrations work on that operating system.

The current CLI/Termux source candidate on `main` is `0.3.8`; the latest
published desktop CLI release remains
[`v0.3.7`](https://github.com/dikaofcx/dcode/releases/tag/v0.3.7). That release
provides six Linux, macOS, and Windows archives (x86_64 and ARM64), with
individual SHA-256 checksums and a combined `SHA256SUMS`. Android
`0.4.0-beta.27` (version code 30) is a debug-signed review APK prepared for the
beta branch and updater feed, not a production-signed Android release. Its APK
v2 signer matches beta.26; device installation and in-place update remain
untested. The beta branch and updater still link to this version, which does not
include the 0.3.7 source-release changes or the 0.3.8 candidate fixes; no new APK version or updater manifest was
published and no device/emulator runtime test was performed.

| Platform | Source install | CI coverage configured here | Public release and updater status |
|---|---|---|---|
| Linux x86_64 | `packaging/install.sh` | Full test, Clippy, release build, and harness job | [v0.3.7 archive](https://github.com/dikaofcx/dcode/releases/download/v0.3.7/dcode-0.3.7-x86_64-unknown-linux-gnu.tar.gz) and [SHA-256](https://github.com/dikaofcx/dcode/releases/download/v0.3.7/dcode-0.3.7-x86_64-unknown-linux-gnu.tar.gz.sha256) published; updater selects it |
| Linux ARM64 | `packaging/install.sh` | Native `cargo check` only | [v0.3.7 archive](https://github.com/dikaofcx/dcode/releases/download/v0.3.7/dcode-0.3.7-aarch64-unknown-linux-gnu.tar.gz) and [SHA-256](https://github.com/dikaofcx/dcode/releases/download/v0.3.7/dcode-0.3.7-aarch64-unknown-linux-gnu.tar.gz.sha256) published; automatic updater path is not verified end-to-end |
| macOS Intel and ARM64 | `packaging/install.sh` | Native `cargo check` only | [Intel archive](https://github.com/dikaofcx/dcode/releases/download/v0.3.7/dcode-0.3.7-x86_64-apple-darwin.tar.gz) / [checksum](https://github.com/dikaofcx/dcode/releases/download/v0.3.7/dcode-0.3.7-x86_64-apple-darwin.tar.gz.sha256) and [ARM64 archive](https://github.com/dikaofcx/dcode/releases/download/v0.3.7/dcode-0.3.7-aarch64-apple-darwin.tar.gz) / [checksum](https://github.com/dikaofcx/dcode/releases/download/v0.3.7/dcode-0.3.7-aarch64-apple-darwin.tar.gz.sha256) published; automatic updater path is not verified end-to-end |
| Windows x86_64 | `packaging/install.ps1` | Native `.exe` release build, PowerShell syntax check, and shell-selection test | [v0.3.7 archive](https://github.com/dikaofcx/dcode/releases/download/v0.3.7/dcode-0.3.7-x86_64-pc-windows-msvc.tar.gz) and [SHA-256](https://github.com/dikaofcx/dcode/releases/download/v0.3.7/dcode-0.3.7-x86_64-pc-windows-msvc.tar.gz.sha256) published; replacing the running executable through the updater is unverified and may fail |
| Windows ARM64 | `packaging/install.ps1` | No routine runtime coverage | [v0.3.7 archive](https://github.com/dikaofcx/dcode/releases/download/v0.3.7/dcode-0.3.7-aarch64-pc-windows-msvc.tar.gz) and [SHA-256](https://github.com/dikaofcx/dcode/releases/download/v0.3.7/dcode-0.3.7-aarch64-pc-windows-msvc.tar.gz.sha256) published; update installation is unverified |
| Android app, universal | `android/` Gradle project; standalone APK | CI and local builds assemble four ABIs; no physical-device test | Beta.27 (version code 30) is the current debug-signed review APK candidate; signer matches beta.26; not production-signed or a GitHub Release asset |
| Android/Termux CLI | `packaging/install.sh` on-device | Installer routing/preflight mocks and Termux broker host tests pass; no device build or runtime test | No Android CLI release binary; source candidate is `0.3.8`; real-device compilation and runtime remain unverified |
| Linux desktop GUI | `crates/dcode-desktop` with `native-gui`; Debian and Arch source packaging | Ubuntu GTK build, desktop-entry validation, and Xvfb smoke-test job configured; native Arch build is separate | GTK4 app source candidate `0.1.1`; the currently vendored Arch archive remains `0.1.0`; `makepkg`/`pacman` are unavailable here |

The [published `v0.3.7` release](https://github.com/dikaofcx/dcode/releases/tag/v0.3.7)
includes six target archives (Linux, macOS, and Windows on x86_64 and ARM64), each
with an individual `.sha256` file and the combined
[`SHA256SUMS`](https://github.com/dikaofcx/dcode/releases/download/v0.3.7/SHA256SUMS).
The older `v0.2.18` release had only Linux x86_64. Build success does not verify
runtime behavior or automatic updater replacement.
The public [`install.sh` bootstrap](install.sh) detects Termux and builds its CLI
from source instead of selecting a GNU/Linux release binary. By default it uses
`~/.local/share/dcode` for the checkout, then runs `packaging/install.sh`; set
`DCODE_SOURCE_DIR` to choose another checkout path. The source installer needs
Rust and Cargo in Termux. It defaults to one Cargo build job, and a failed build
can be retried from the retained checkout without recloning or cleaning it.
Mocked tests cover clean bootstrap, safe checkout reuse, failure/retry, and
preservation of occupied non-checkout paths; this code has not passed a complete
physical-device Termux build.

The GitHub-hosted runner labels in the workflow are documented by GitHub for
public repositories: [runner reference](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)
and [runner selection](https://docs.github.com/actions/using-jobs/choosing-the-runner-for-a-job).
The native ARM/macOS checks and Windows build are compile-oriented; they are
not full runtime test suites. The Android job confirms cross-compilation and APK
assembly only. Treat a platform as verified only to the extent the corresponding
workflow has passed and the table says it covers.

## Android APK preview

The standalone app links the Rust `dcode-sdk` into an Android JNI library. It
compiles against Android 17 API 37.0 with Android Gradle Plugin 9.5.0 and Gradle
9.6.0, deliberately targets API 36, requires Android 8.0 (API 26) or newer, and
packages `arm64-v8a`, `armeabi-v7a`, `x86_64`, and `x86`. The target remains 36
because Dcode supports custom model endpoints that may use a LAN host; targeting
API 37 requires an `ACCESS_LOCAL_NETWORK` runtime permission flow that is not
implemented yet. See Google's [Android 17 SDK setup](https://developer.android.com/about/versions/17/setup-sdk)
and [migration guidance](https://developer.android.com/about/versions/17/migration).
Build steps and requirements are in [`android/README.md`](../android/README.md).
The locally debug-signed APK is for review only, not production-signed or a
GitHub Release asset.

The beta APK candidate is [`dcode-0.4.0-beta.27-universal-debug.apk`](https://raw.githubusercontent.com/dikaofcx/dcode/beta/artifacts/android/dcode-0.4.0-beta.27-universal-debug.apk), version code 30. The [updater manifest](https://raw.githubusercontent.com/dikaofcx/dcode/beta/artifacts/android/latest.json) and [SHA-256 checksum](https://raw.githubusercontent.com/dikaofcx/dcode/beta/artifacts/android/dcode-0.4.0-beta.27-universal-debug.apk.sha256) are prepared for the `beta` branch; earlier beta.26 and beta.25 APKs remain preserved. The APK is 50,576,481 bytes with SHA-256 `8f94142d0606f3cd435f3fc2e7e93a21a58a394c7fa5d33c7b675cfa06bc6651`; `apksigner` verifies APK v2 and the signer fingerprint `4d8c659864932145b69c440dcf701ea2f0cd9ed9582a6726bfd03a926e79ca48` matches beta.26. Zip alignment, package name/version, and all four ABI libraries were verified. The app verifies the declared size and SHA-256 before handing installation to Android. It compiles against API 37.0, targets API 36, requires Android 8.0 (API 26) or newer, and contains `arm64-v8a`, `armeabi-v7a`, `x86_64`, and `x86`. No physical Android device was available to test an in-place update; code 30 is expected to be eligible over beta.26/code 29. It remains a review APK, not production-signed or a GitHub Release asset. The static UI mockup [`dcode-0.4.0-beta.10-home-preview.png`](../artifacts/android/dcode-0.4.0-beta.10-home-preview.png) is an older concept image, not a captured device screenshot.

Project search uses a bounded incremental Rust index for filename and text matches. It respects root and nested `.gitignore` rules, prunes ignored trees, detects file changes, and matches Unicode text case-insensitively. The native dialog debounces queries, discards stale results, and opens hits in the Project editor. Host-side tests and APK compilation passed; no Android device or emulator runtime test was performed.

The Android implementation resolves supported SAF URIs to local shared-storage

paths and is designed to route Rust file tools and the Project browser/editor to
that path rather than an imported app-private copy; this direct route has not been
verified on a physical device. This is ordinary filesystem access, not a
provider-backed VFS: cloud document providers and protected `Android/data` or
`Android/obb` locations are unsupported. Recent Android versions require Dcode's
all-files access permission; Android 8–10 use legacy storage permission. The app
code is intended to block work when the selected path or permissions are
unavailable instead of silently falling back. ZIP import/export code is present
with imports capped at 256 MiB unpacked. Direct path resolution, permission
restoration, ZIP behavior, and Termux/process/LSP/MCP integration remain
unverified on a physical device. Settings expose `openai`, `anthropic`, and
`google` protocol choices with an HTTPS API endpoint; an optional vision model
can process image attachments.

A separate icon-only phone button beside the note-and-pencil action in the
upper-right of the Chat header starts a voice call independently from Send. It
is not in the message composer. The microphone is used only after Call and
permission; recognition uses Android's
on-device service when supported (API 31+), and speech output uses installed
non-network voices. There is no cloud-voice fallback; when local speech is
unavailable, replies remain text while model requests still use the configured
endpoint. The Call page shows elapsed/on-device status, color-coded live state,
an adaptive orb and a microphone-level meter; Mute and End call are its only
active controls. Primary actions keep 48dp targets and wrap labels, but these UI
changes are compile-validated only, not tested on a physical device. Chat renders
Markdown and copyable code, opens HTTP(S) links only when
tapped, and previews PNG, JPEG, GIF, and WebP attachments up to 4 MiB. HTTPS
Markdown image URLs can be loaded only after an explicit tap; downloads are
limited to 4 MiB and decoded responsively. The app does not bundle
Git, language servers, compilers, test runners, MCP servers, or a general Linux
environment. Android's app sandbox is not Bubblewrap; shell/deletion actions
still require explicit per-action approval, but that approval is not a
substitute for OS-level command isolation.

Beta.23 retains beta.22's debug signer and raises the version code to 26. An update from beta.22 is expected to be eligible, but no in-place installation was tested on a device. The older `0.3.0` beta uses a different signer; export its workspace ZIP and uninstall that older app before installing beta.23, or its private app data may be lost. This remains a debug-signed review build, not production signing; a later build that changes signer would require a fresh-install migration.

Rust tests exercise the local server over loopback, including health (200), an
unauthenticated protected route (401), and running/stopped status. The Android
server/tunnel path was traced from the menu through Java bridge and JNI into Rust,
but this does not prove Android UI/JNI runtime behavior or tunnel-provider
operation; no public tunnel was started. The APK has not been run on a physical
Android device or emulator. API 37 compilation and CI assembly do not establish
complete Android 17 runtime compatibility.

The app preview is separate from Termux. The source installer below builds the
CLI inside Termux, not the APK. `dcode update` updates only that CLI checkout and
does not update the Android app.

## Source installers

On Linux, macOS, and Termux, clone the repository and run
`./packaging/install.sh`. It builds the workspace and installs the two CLI
binaries into `~/.local/bin`, or into the Termux prefix's `bin` directory when
running in Termux. macOS uses the same source-build script, but a native runtime
installation is not covered by the Linux test job.

On Windows, clone the repository and run `packaging/install.ps1` from
PowerShell. It builds `dcode.exe` and `dcode-daemon.exe`, installs them into the
current user's `%LOCALAPPDATA%\Programs\dcode`, and adds that directory to the
user `PATH`; it does not require administrator access. This is a source
installer, not a signed MSI or an installer for release downloads.

## Windows command behavior

Command tools, project checks, tests, background commands, and shell hooks use
`cmd.exe /C` on Windows, so their command text must use Windows CMD syntax, not
Bash syntax. Configured MCP and LSP commands are launched as executables rather
than through this shell helper. The Bubblewrap sandbox is Linux-only and covers
`run_command` and `run_background`; if `sandbox_commands` is requested on
another platform, or Bubblewrap is missing, DCode refuses those tool calls
instead of silently running them unsandboxed. Checks, tests, hooks, MCP/LSP
servers and other subprocesses are not protected by this option.

## Termux toolchain check

The source installer compares `rustc`'s version with the installed
`rust-std-<host-target>` package version before compiling. If they differ, it
stops without changing packages and suggests reviewing pending updates. The
non-destructive package-manager repair path is `pkg upgrade`, which updates all
installed Termux packages; check `pkg list-upgradable` first. This preflight
is covered by mocked tests, not broad device testing. One user reported a
successful Termux source build and install from commit `0828268`; the device
and other configurations have not been independently verified. To reduce peak
memory use, the installer limits Termux builds to one Cargo job by default; set
`DCODE_BUILD_JOBS` to an integer from 1 to 64 to override it. This limit does not
change Linux or macOS builds. CI uses mocked installer tests, so a successful
test alone is not evidence of a successful build on a physical Android device.
