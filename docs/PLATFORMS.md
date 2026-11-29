# Platform support

The release pipeline and source-build checks are different things. A successful
compile check does not prove that the TUI, shell tools, installer, updater, or
all runtime integrations work on that operating system.

| Platform | Source install | CI coverage configured here | Published release / self-update |
|---|---|---|---|
| Linux x86_64 | `packaging/install.sh` | Full test, Clippy, release build, and harness job | Linux x86_64 tarball; SHA-256-verified updater |
| Linux ARM64 | `packaging/install.sh` | Native `cargo check` only | No release asset; updater unsupported |
| macOS Intel and ARM64 | `packaging/install.sh` | Native `cargo check` only | No release asset; updater unsupported |
| Windows x86_64 | `packaging/install.ps1` | Native `.exe` release build, PowerShell syntax check, and shell-selection test | No Windows release asset; updater unsupported |
| Android/Termux | `packaging/install.sh` on-device | Not included in CI; not verified on a real Termux device | No Android release asset; updater unsupported |

The GitHub-hosted runner labels in the workflow are documented by GitHub for
public repositories: [runner reference](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)
and [runner selection](https://docs.github.com/actions/using-jobs/choosing-the-runner-for-a-job).
The native ARM/macOS checks and Windows build are compile-oriented; they are
not full runtime test suites. Treat a platform as verified only to the extent
the corresponding workflow has passed and the table says it covers.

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
does not claim that a real Termux build has passed. To reduce peak memory use,
the installer limits Termux builds to two Cargo jobs by default; set
`DCODE_BUILD_JOBS` to an integer from 1 to 64 to override it. This limit does not
change Linux or macOS builds. CI uses mocked installer tests, so a successful
test is not evidence of a successful build on a physical Android device.
