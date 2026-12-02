<div align="center">

<img src="assets/dcode-logo.svg" alt="dcode" width="640">

# dcode

**A fast, local-first coding agent written from scratch in Rust.**

TUI · native GTK4 Linux GUI · universal Android beta preview · 58 built-in tools · schema-aware MCP · LSP · OpenAI / Anthropic / Google / Ollama · vision adapter · SDK · daemon · eval harness

[![CI](https://github.com/dikaofcx/dcode/actions/workflows/ci.yml/badge.svg)](https://github.com/dikaofcx/dcode/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-2ea44f.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-stable-dea584.svg)](rust-toolchain.toml)
[![Release](https://img.shields.io/github/v/release/dikaofcx/dcode?color=39d353)](https://github.com/dikaofcx/dcode/releases)

[Install](#install) · [Quick start](#quick-start) · [Providers](#providers) · [Tools](#tools) · [Automation](#automation) · [Harness](#harness) · [Security](#security) · [SDK](#sdk-and-daemon) · [Architecture](#architecture) · [Platforms](docs/PLATFORMS.md) · [Configuration](docs/CONFIGURATION.md)

</div>

By **DikaOfc** (DikaCode): [author profile](https://github.com/dikaofcx) · [DikaCode](https://dikacode.biz.id/) · related project: [Kill AI Slop](https://github.com/dikaofcx/kill-ai-slop) · [ObitoGlory](https://github.com/obitoGlory).

The version in [`Cargo.toml`](Cargo.toml) identifies the current source on
`main` and can be ahead of the latest published release. The release badge and
[Releases](https://github.com/dikaofcx/dcode/releases) refer to published
downloads, not necessarily the features on `main`; see the
[changelog](changelog/CHANGELOG.md) for unreleased changes.
The current CLI/Termux source candidate on `main` is `0.3.7`; the latest
published desktop CLI release remains [`v0.3.6`](https://github.com/dikaofcx/dcode/releases/tag/v0.3.6).
It provides six Linux, macOS, and Windows archives with SHA-256 checksums. Android
`0.4.0-beta.27` (version code 30) is a debug-signed review candidate; its signer
matches beta.26, but device runtime and in-place update remain untested. It is
not production-signed or a GitHub Release asset.

---

## Why dcode

Most coding agents are wrappers around a huge runtime. dcode is a small native
binary with the agent loop, tools, protocols, policy and UI in one place.

- **Local-first.** Prompts, attached content and tool results used in a session
  are sent to the configured LLM provider. Dcode has no telemetry service or
  background upload; its optional usage summary reads local session files in
  `.dcode/sessions/`.
- **Provider-native.** OpenAI-compatible, Anthropic Messages and Google
  `streamGenerateContent` are implemented directly, including tool calls;
  Ollama's local `/api/chat` protocol is also supported.
- **Real integrations.** MCP over stdio, LSP over stdio with correct
  `Content-Length` framing, Git, web fetch/search. Browser execution is disabled.
- **Controlled side effects.** Workspace path guard, read-before-edit, atomic
  writes, undo snapshots, permission rules, approval prompts and bubblewrap
  sandbox.
- **Embeddable.** Use the Rust SDK or the JSONL daemon from an editor, script or
  another language.

dcode is an independent Rust implementation, not a fork of OpenCode. For
compatibility, it can read provider/model details (including endpoint and API
key settings) from `~/.config/opencode/opencode.json`; this is a settings input,
not a dependency on or execution of OpenCode. Dcode's own configuration is
`~/.config/dcode/dcode.json` (with project overrides in `.dcode/config.json`).
For explicit cross-runtime sharing, `.dcode/provider.json` can hold only model,
endpoint, protocol, and optional vision-model metadata. Android offers import and
export for its supported protocols; Rust CLI, GTK, and Termux can read the file
when they use the same local project path. API keys stay local and are never
written to the shared file;
see [configuration details](docs/CONFIGURATION.md#explicit-project-provider-sharing).

## Workspace

Fourteen listed workspace member crates plus the root `dcode` package, four
binaries (`dcode`, `dcode-daemon`, optional-feature `dcode-desktop`, and
`dcode-mcp-server`), and a Python SDK client:

- `dcode-core` — config, events, usage, shared types
- `dcode-client` — streaming HTTP transport + scripted transport
- `dcode-rpc` — JSON-RPC stdio, newline + LSP `Content-Length`
- `dcode-tools` — 58 built-in tools
- `dcode-agent` — agent loop, policy, compaction, session persistence
- `dcode-harness` — scripted eval cases and reports
- `dcode-tui` — ratatui full-screen interface
- `dcode-sdk` — embeddable `SessionBuilder` for Rust programs
- `dcode-daemon` — headless JSONL server for editors and scripts
- `dcode-telemetry` — local-only session usage summary
- `dcode-doctor` — environment and integration diagnostics
- `dcode-update` — GitHub release self-update with SHA-256 verification, plus a guarded Termux source rebuild
- `dcode-index` — incremental workspace text index for search
- `dcode-desktop` — optional native GTK4 Linux GUI (`native-gui` feature)

`dcode-mcp-server` is a separate read-only MCP binary exposing workspace
metadata, file listing, and bounded file reads; see [its limits](docs/TOOLS.md#standalone-read-only-mcp-workspace-server).

## Features

| Area | What you get |
|---|---|
| Agent loop | streaming, retry with backoff, loop detection, cooperative cancellation propagated to child agents |
| Context | model summarization, tool-output trimming, `/compact`, `/context` |
| Planning | `--plan` and `/plan <task>` before execution |
| Subagents | `delegate` and concurrent `parallel`; isolated writes stay in a git worktree, inherit policy, approvals and hooks, and can be reviewed then adopted as staged changes (added to the parent Git index) |
| Files | read, read-many, write, append, edit, copy, move, delete, dirs, search, info, `apply_patch` |
| Verify | `run_tests` auto-detects Cargo, npm, Go, pytest and Make; changed work gets a policy-controlled `check`, one focused repair attempt on failure, and a recheck after repair; unsupported or failed checks stay explicit, and `/verify` keeps its 3-call, 8-step cap |
| Sessions | atomic local checkpoints after prompts and tool results; interrupted calls are marked unknown on resume rather than replayed; `/undo` snapshots files changed by file-write tools, not arbitrary shell effects |
| Git | status, diff, log, branch, show, stage, unstage, commit, worktree management and guarded delegate adoption |
| Web | `web_fetch`, `http_request` and `web_search` use explicit host policy; `browser_open` is disabled until browser egress can be isolated |
| MCP | `initialize`, `tools/list`, `tools/call` over stdio |
| LSP | workspace symbols, definition, references, hover, completion, diagnostics, code actions, fixes, formatting, rename |
| Policy | permission rules, approval `y/n/a`, deny list, hooks, opt-in Linux Bubblewrap sandbox (fails closed when unavailable) |
| Input | image attachments via `@path.png` across the four Rust provider protocols, subject to model support |
| Extensibility | local plugin manifests, skills, project memory in `.dcode/memory.md` |
| Maintenance | `dcode update`, `dcode init`, shell completions |
| Automation | `dcode run` batch prompts, `dcode review` a Git diff |
| Search | incremental `.dcode/index.json`, term counts, snippets |
| Quality | Rust workspace tests, scripted eval harness, cross-platform CI |

## Install

### One command

**Linux / macOS (when a matching release asset exists):**

```sh
curl -fsSL https://dikaofcx.github.io/dcode/install.sh | sh
```

**Windows 10/11 (PowerShell):**

```powershell
irm https://dikaofcx.github.io/dcode/install.ps1 | iex
```

These scripts resolve a GitHub release for your architecture and verify its
SHA-256 before installing. Release assets vary by version; check [GitHub
Releases](https://github.com/dikaofcx/dcode/releases) for a matching archive
and checksum. The older `v0.2.18` release only provides Linux x86_64. Windows
adds the destination to the user PATH; on POSIX the script prints PATH
instructions if needed. In Termux, the same command detects Android and uses
the source-build route instead of selecting a Linux GNU binary. On a clean
install it clones the Rust workspace to `~/.local/share/dcode` and runs
`./packaging/install.sh`; set `DCODE_SOURCE_DIR` to choose another checkout
location. A valid existing Dcode checkout is reused without pulling, resetting,
or cleaning it. An occupied non-checkout path is preserved unchanged and
rejected; choose an unused `DCODE_SOURCE_DIR` or inspect and move the existing
files yourself. The installer never deletes or overwrites them.
In Termux, `DCODE_VERSION` can select a source tag for a new checkout; on desktop
it pins an available release. Windows uses `$env:DCODE_VERSION = "v0.3.6"` and
POSIX uses `DCODE_VERSION=v0.3.6` before running the script.

### From source

```bash
git clone https://github.com/dikaofcx/dcode.git
cd dcode
# Linux, macOS, or Android/Termux
./packaging/install.sh
```

`packaging/install.sh` builds the workspace and installs `dcode` and
`dcode-daemon` into `~/.local/bin` on Linux and macOS. The one-command installer
bootstraps this source checkout on a clean Termux install; it then runs this same
script. On Termux (when
`TERMUX_VERSION` is set), it installs them into `$TERMUX__PREFIX/bin` (or the
legacy `$PREFIX/bin` when needed), which Termux normally includes on `PATH`;
this makes `dcode` available in the existing shell without changing shell
startup files. Before building on Termux, it compares the Rust compiler and
host standard-library package versions. If they differ, it stops and advises
checking pending package updates; `pkg upgrade` updates all installed Termux
packages, so review `pkg list-upgradable` first. On Linux/macOS, ensure
`~/.local/bin` is on `PATH` (a running shell's `PATH` cannot be changed by the
installer; open a new shell or update it in the current shell if needed).

To reduce peak memory use while compiling on Termux, the installer defaults to
one Cargo build job. Override this with `DCODE_BUILD_JOBS` (an integer from 1 to
64) before running the installer. If a source build fails, the checkout is kept
and not cleaned; rerun the same installer to retry, and Cargo can reuse any
completed artifacts. This setting is only applied on Termux; Linux and macOS
keep Cargo's normal parallelism. The installer tests use mock builds and do not
establish that a real-device Termux build succeeds.

After installing a CLI version that includes the source updater, Termux can use
`dcode update` to fast-forward the clean Dcode checkout configured for that
binary and rebuild with `packaging/install.sh`. The updater checks the GitHub
origin, clean working tree, and branch upstream, and never selects a Linux
release binary for Android. For the first update to a CLI that predates this
route, update the checkout once with `git pull --ff-only` and rerun
`./packaging/install.sh`. See [UPDATING.md](docs/UPDATING.md) for details. This
updates the Termux CLI, not the Android app.

### Linux desktop GUI

An optional native GTK4 front end lives in `crates/dcode-desktop`; it uses the
same Rust SDK and project settings as the CLI. Build it with
`cargo build --release -p dcode-desktop --features native-gui`. The existing
Debian recipe remains at `packaging/linux/build-deb.sh`; a separate Arch source
bundle, `PKGBUILD`, checksum, and instructions are in
[`packaging/arch`](packaging/arch/README.md). The GUI binary and CLI
remain separate applications. The GTK build and Xvfb smoke test run in the
Ubuntu sandbox; native Arch `makepkg`/installation has not been tested here.

### Android app (universal beta preview)

The universal debug review APK `0.4.0-beta.27` (version code 30) is prepared as
the beta-branch and updater candidate at
[`dcode-0.4.0-beta.27-universal-debug.apk`](https://raw.githubusercontent.com/dikaofcx/dcode/beta/artifacts/android/dcode-0.4.0-beta.27-universal-debug.apk).
The [in-app updater manifest](https://raw.githubusercontent.com/dikaofcx/dcode/beta/artifacts/android/latest.json)
and [standalone checksum](https://raw.githubusercontent.com/dikaofcx/dcode/beta/artifacts/android/dcode-0.4.0-beta.27-universal-debug.apk.sha256)
are updated for this candidate. It compiles against Android API 37 (Android 17),
targets API 36, requires API 26 or newer, and packages `arm64-v8a`,
`armeabi-v7a`, `x86_64`, and `x86`. The clean-built debug APK is 50,576,481 bytes
(SHA-256 `8f94142d0606f3cd435f3fc2e7e93a21a58a394c7fa5d33c7b675cfa06bc6651`).
Its APK v2 signer fingerprint
`4d8c659864932145b69c440dcf701ea2f0cd9ed9582a6726bfd03a926e79ca48` matches
beta.26. Version code 30 is higher than beta.26's 29, so an in-place update is
expected to be eligible; no device installation test was performed. Beta.27 is
not production-signed or a GitHub Release asset. Previous APKs, including
beta.26, remain preserved.

The 0.3.7 CLI/Termux source candidate fixes ten newly reproduced defects, each
with a regression test; the full list and host-test limits are in the
[changelog](changelog/CHANGELOG.md). The latest published desktop CLI release
remains v0.3.6. The beta.27 APK linked from the beta branch is still built from
the earlier source and does not include this candidate; no Android
device/emulator test was performed.

The 0.3.6 CLI/Termux source release fixed ten newly reproduced defects, each
with a regression test: invalid MCP handshake state; forked-session IDs; SSE
`[DONE]` handling; invalid UTF-8 index paths; updater backup collisions; missing
usage accounting during compaction; invalid saved-session records; dangling
parallel tool calls after cancellation; LSP file-URI encoding; and updater
version probes that ignored a failing exit status. Seven shared agent, client,
index, and tools fixes are included in the rebuilt Android SDK; the MCP-server
and two CLI-updater fixes apply to the source CLI only. Formatting, strict
Clippy, locked workspace tests and release build, installer/site/package checks,
and the 11/11 harness passed. APK alignment, v2 signature and four-ABI checks
also passed. No Android device/emulator runtime or in-place update test was
available; see the changelog for details and limitations.

Beta.26, the previous candidate, added eleven fixes since beta.25, including
remote Markdown-image rendering and protections against literal private/loopback
image addresses and DNS rebinding. It also fixed symlink and option-injection
paths, Android Send recovery after failed project switches, desktop transcript
following during streaming, and Windows report/checkpoint replacement.

Beta.21 introduced ten independently reproduced, regression-tested fixes
retained in this candidate: release checksums use the correct basename;
workspace search cannot escape through a symlink; atomic writes handle a
predicted temporary-name collision; `process_kill` removes child processes; RPC
answers LSP server requests; failed MCP connections can reconnect; context
compaction keeps tool results with their calls; SSE parsing handles lone CR
delimiters; `/export` refuses an outside symlink parent; and `/resume` refuses
symlinked session files. Beta.22 also adds explicit, user-triggered import and
export of non-secret provider metadata through `.dcode/provider.json`; API keys
remain in Android Keystore or private CLI/GUI configuration and are not shared.
See the [changelog](changelog/CHANGELOG.md) for the candidate record.

The reported error 38 was traced to agent session and project-index locks using
OS file-lock calls directly, bypassing Dcode's existing Android fallback. Both
now use the shared `dcode-core` lock helper; selected Project files remain the
working destination. When the OS lock is unsupported, the fallback only
coordinates within the app process, not across separate processes. A regression
test injects errno 38 and verifies the lock lifecycle. Full host Rust tests,
strict Clippy, 32 Android bridge tests, and four-ABI APK assembly passed. No
Android device or emulator runtime test was available, so the error's resolution
on the Infinix HOT 60i and direct selected-Project behavior are still unverified.
The owner’s Linux PC was not tested. Call and Android UI details and limitations are documented in
[`android/README.md`](android/README.md).
CLI/Termux source version `0.3.7` is the current source candidate; the latest
published desktop release remains [`v0.3.6`](https://github.com/dikaofcx/dcode/releases/tag/v0.3.6).
Termux uses a source build rather than a prebuilt Android CLI binary.

On Windows, run the source installer from PowerShell in the cloned repository:

```powershell
.\packaging\install.ps1
```

It builds native `dcode.exe` and `dcode-daemon.exe` and installs them under
`%LOCALAPPDATA%\Programs\dcode`, adding that user-owned directory to the current
user's `PATH`. See [platform notes](docs/PLATFORMS.md) for CI coverage and
limitations.

### Prebuilt release

The published [`v0.3.6` release](https://github.com/dikaofcx/dcode/releases/tag/v0.3.6)
includes six target archives for Linux, macOS, and Windows (x86_64 and aarch64),
each with a matching `.sha256` file and a combined
[`SHA256SUMS`](https://github.com/dikaofcx/dcode/releases/download/v0.3.6/SHA256SUMS).
For a manual Linux x86_64 install, download the [archive](https://github.com/dikaofcx/dcode/releases/download/v0.3.6/dcode-0.3.6-x86_64-unknown-linux-gnu.tar.gz)
and its [checksum](https://github.com/dikaofcx/dcode/releases/download/v0.3.6/dcode-0.3.6-x86_64-unknown-linux-gnu.tar.gz.sha256), verify it, and put both binaries on your `PATH`.
Updater asset selection is implemented; automatic update and replacement
limitations are described in the [platform notes](docs/PLATFORMS.md).

```bash
sha256sum -c dcode-0.3.6-x86_64-unknown-linux-gnu.tar.gz.sha256
tar -xzf dcode-0.3.6-x86_64-unknown-linux-gnu.tar.gz
install -Dm755 dcode-*/dcode ~/.local/bin/dcode
install -Dm755 dcode-*/dcode-daemon ~/.local/bin/dcode-daemon
```

The Windows target archives contain `dcode.exe` and `dcode-daemon.exe` for
manual extraction; replacing a running executable through the updater remains
unverified and may fail.

### Requirements

- Rust stable (edition 2021) — only for building from source
- Source installers exist for Linux, macOS, Windows and Termux; platform
  verification and limitations are described in [platform notes](docs/PLATFORMS.md)
- Optional: `bwrap`, Chrome/Chromium, `rust-analyzer`, `python3`, MCP servers.
  Linux `bwrap` is required only when command sandboxing is requested; DCode
  refuses those commands if the requested sandbox is unavailable. Chrome is
  checked by `dcode doctor`, but browser execution is disabled.

Run `dcode doctor` to see what is available.

## Quick start

```bash
# Create dcode's own ~/.config/dcode/dcode.json and local project scaffolding.
dcode init

# The default config refers to OPENAI_API_KEY; keep the actual secret in env.
export OPENAI_API_KEY="..."
dcode "summarize this repository"

# Full-screen TUI (default when no prompt is given).
dcode

# Line REPL.
dcode --repl
```

`dcode init` creates the user config if it is missing, preserves an existing
`dcode.json`, and migrates a legacy user `config.json` when needed. On Linux and
macOS, the default is `~/.config/dcode/dcode.json`. The active config directory
is selected in this order: `DCODE_HOME` (used as the directory itself),
`$XDG_CONFIG_HOME/dcode`, then `$HOME/.config/dcode`. On Windows, `USERPROFILE`
is used when `HOME` is not set. The project-level override is `.dcode/config.json`.
Optional scalar settings there override user defaults; list settings are appended.
The separate `.dcode/provider.json` sidecar supports explicit sharing of model,
endpoint, protocol, and vision model only; it never contains API keys.

This is a valid starter `dcode.json` using the same template as `dcode init`
([open the file](examples/dcode.json)):

```json
{
  "model": "openai/gpt-4o-mini",
  "default_provider": "openai",
  "providers": {
    "openai": {
      "base_url": "https://api.openai.com/v1",
      "api_key_env": "OPENAI_API_KEY",
      "protocol": "openai",
      "models": ["gpt-4o-mini"]
    }
  }
}
```

The API key stays outside the JSON file. Set the environment variable named by
`api_key_env`, then start DCode:

```bash
export OPENAI_API_KEY="..."
dcode "explain src/main.rs"
```

Provider/model settings use DCode's JSON schema, not a standalone `models.json`;
the separate OpenCode compatibility input is documented above. Explicit CLI
options and supported `DCODE_*` environment variables can override saved defaults.

## Providers

```bash
dcode --protocol openai    "hi"   # default, OpenAI-compatible
dcode --protocol anthropic "hi"   # Anthropic Messages API
dcode --protocol google    "hi"   # Google streamGenerateContent
# after setting model to one installed in Ollama:
dcode --protocol ollama    "hi"   # default endpoint: http://localhost:11434
```

Environment equivalents: `DCODE_PROTOCOL`, `DCODE_MODEL`, `DCODE_BASE_URL`,
`DCODE_API_KEY`. Provider and model entries, including the optional
`vision_model`, use the JSON schema described in
[`docs/CONFIGURATION.md`](docs/CONFIGURATION.md). A separately configured vision
model can summarize attached images for a primary model that does not accept
images; it is opt-in and only processes images when `vision_model` is set.
Standalone `models.json` discovery is not supported.

## Tools

58 built-in tools:

- **Files (14):** `read_file`, `read_many`, `write_file`, `append_file`,
  `edit_file`, `multi_edit`, `apply_workspace_edit`, `create_dir`, `delete_file`,
  `copy_file`, `move_file`, `list_files`, `search`, `file_info`
- **Patch (1):** `apply_patch`
- **Shell (1):** `run_command`
- **Verify (3):** `run_tests`, `check`, `json_validate`
- **Background (5):** `run_background`, `process_output`, `process_wait`, `process_list`, `process_kill`
- **Git (9):** `git_status`, `git_diff`, `git_log`, `git_branch`, `git_show`,
  `git_stage`, `git_unstage`, `git_commit`, `git_worktree`
- **Environment (1):** `env_info`
- **Web (4):** `web_fetch`, `http_request`, `web_search`, `browser_open` (disabled)
- **MCP (2):** `mcp_tools`, `mcp_call`
- **LSP (11):** `lsp_definition`, `lsp_references`, `lsp_symbols`, `lsp_workspace_symbols`,
  `lsp_hover`, `lsp_completion`, `lsp_diagnostics`, `lsp_code_actions`, `lsp_formatting`,
  `lsp_apply_code_action`, `lsp_rename`
- **Search (1):** `semantic_search`
- **Agent (4):** `delegate`, `parallel`, `todo`, `remember`
- **Skills (2):** `list_skills`, `read_skill`

For focused inspection, `read_file` can return numbered line ranges, and
`git_diff` can show a bounded unified diff for staged or unstaged changes
instead of its default summary. See [tool options](docs/TOOLS.md).

File-tool paths reject traversal and symlink escapes, but path-based checks are
not a defense against all concurrent filesystem races. Shell commands are not
confined by those file-tool checks and are unsandboxed unless requested.
Destructive and shell tools ask for approval unless `--yes` or a permission rule
allows them. Block any tool with `--deny <name>`.

## MCP and LSP

```json
{
  "mcp_servers": [
    {
      "name": "fs",
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-filesystem", "."]
    }
  ],
  "lsp_servers": [
    {
      "name": "rust",
      "command": "rust-analyzer",
      "args": [],
      "extensions": [".rs"]
    }
  ]
}
```

MCP uses newline-delimited JSON-RPC. LSP uses `Content-Length` framing. Both are
implemented in `dcode-rpc` and verified against real servers.

`lsp_rename` returns a `WorkspaceEdit`; `apply_workspace_edit` validates paths
and attempts rollback on ordinary failures. Multi-file changes are not
crash-atomic, and path-based validation is subject to filesystem races.
`lsp_formatting` asks the server for formatting edits and applies them the same way.

## TUI

Compact five-line D mark, animated activity in the header, chat and composer,
live context meter, hidden-by-default session sidebar, slash-command overlay and
markdown rendering. Set `DCODE_REDUCE_MOTION=1` to disable status animation;
any value set for this variable enables reduced motion. The total draft input,
including pasted text, is limited to 1 MiB.

| Key | Action |
|---|---|
| Enter | send / reload |
| `y` / `n` / `a` | approve once · decline · always allow prefix |
| ↑ ↓ | scroll transcript |
| Tab | toggle session sidebar |
| F1 | command overlay |
| Ctrl+L | clear transcript |
| Esc / Ctrl+C | cancel request, otherwise quit |

Themes: `/theme dark`, `/theme mint`, `/theme rose`.

## Slash commands

`/help`, `/model`, `/models`, `/sessions`, `/resume <id|latest>`, `/rename`, `/fork`,
`/rmsession`, `/tools`, `/config`, `/clear`, `/compact`, `/yes`, `/deny`,
`/allow`, `/undo`, `/rewind [id|latest]`, `/goal [text|clear]`, `/export`, `/stats`, `/context`, `/cancel`, `/diff`, `/status`, `/search`, `/review`, `/test`, `/verify`, `/saveprompt`,
`/prompt`, `/retry`, `/harness`, `/theme`, `/plan`, `/mcp`, `/lsp`, `/web`,
`/permissions`, `/hooks`, `/protocol`, `/plugins`, `/todos`, `/skills`, `/skill`,
`/memory`, `/image`, `/quit`.

### Goals

`/goal <text>` stores a persistent objective in `.dcode/goal.md` and injects it
into the system prompt on every turn and every resumed session, so long-running
work survives restarts. `/goal` shows the active objective and `/goal clear`
removes it. The same state is available headlessly with `dcode goal <text>`,
`dcode goal`, and `dcode goal --clear`. The file is local, git-ignored, and
capped at 4 KB.

### Rewind

Every turn records the before-image of files it mutates under `.dcode/rewind/`.
`dcode rewind` lists checkpoints, `dcode rewind latest` restores the newest one,
and `dcode rewind <id>` restores a specific turn. A restore first saves a safety
checkpoint of the current state, so it is itself reversible. Same commands are
available in the REPL as `/rewind`, `/rewind latest`, and `/rewind <id>`.
Checkpoints ignore `.dcode/` internals, refuse paths outside the workspace, and
cap each file at 2 MB (larger mutations are marked incomplete and never
partially restored).

## SDK and daemon

Rust:

```rust
use dcode_core::Config;
use dcode_sdk::SessionBuilder;

let mut session = SessionBuilder::new(Config::default()).open()?;
let answer = session.prompt("summarize this repo").await?;
```

Daemon:

```bash
printf '%s\n' \
  '{"id":"1","ping":true}' \
  '{"id":"2","prompt":"hi"}' | dcode-daemon
```

Newline-delimited JSON on stdin/stdout: `ping`, `slash`, `prompt`. Add
`"stream":true` for live agent events; opt in per prompt with
`"interactive_approval":true` to answer risky-action approvals, or send
`{"cancel":"<prompt-id>"}` during a streamed or interactive prompt to request
cooperative cancellation. Approvals are denied by default; set
`DCODE_AUTO_APPROVE=1` only for trusted integrations.
The Python SDK exposes these through `prompt_events()`, `respond_approval()`, and
`cancel()`; existing `prompt()` remains final-text-only.

Python client: [`sdk/python`](sdk/python/). Details: [`docs/DAEMON.md`](docs/DAEMON.md).

## Update, init and completions

```bash
dcode update --check   # check GitHub releases, no download
dcode update           # install latest release (SHA-256 verified)
dcode update --force   # reinstall selected release, even if older
dcode init             # create user dcode.json and scaffold project settings, memory, skills, AGENTS.md
dcode completions bash # bash | zsh | fish | powershell
```

The source updater can select Linux, macOS and Windows targets when matching
release assets exist. The newer non-Linux-x86_64 paths are not verified
end-to-end and Windows self-replacement may fail. Termux uses a source install. See [`docs/UPDATING.md`](docs/UPDATING.md) and the
[platform matrix](docs/PLATFORMS.md).

## Local telemetry and diagnostics

```bash
dcode telemetry   # sessions, tokens, calls, models
dcode doctor      # git, bwrap, Chrome, rust-analyzer, python, tools, sessions
```

The `telemetry` command itself makes no network requests or uploads: it reads
session JSON under `.dcode/sessions/` and summarizes locally. This is separate
from normal agent requests, which send prompt/context and tool results to the
configured provider. See [`docs/TELEMETRY.md`](docs/TELEMETRY.md) and
[`docs/DOCTOR.md`](docs/DOCTOR.md).

## Search index

```bash
dcode index          # build or refresh .dcode/index.json
dcode index --json   # files, updated, reused, removed, terms
```

`semantic_search` and `/search` use the shared Rust index, honor root and nested
`.gitignore` rules, and prune ignored directories before walking their files.
The index reuses entries when size, modified time, and a platform change token
match (Unix inode/change-time metadata; a content fingerprint on other targets).
`dcode index --json` reports the number of files scanned after ignore rules.
The index is workspace-local and git-ignored.

Symbol search uses the configured LSP server:

```bash
dcode symbols helper
dcode symbols --server rust helper
dcode actions src/main.rs 12 8
dcode fix src/main.rs 12 8 --title quickfix
dcode fmt src/main.rs
dcode rename src/main.rs 12 8 better_name
```

`dcode fix` applies the preferred code action, or the first action whose title
contains `--title`. `dcode fmt` applies LSP formatting edits. `dcode rename` asks the LSP server for
a `WorkspaceEdit`, then applies it with the same path guards as
`apply_workspace_edit`.

## Automation

```bash
dcode run prompts.txt                 # one prompt per line
dcode run prompts.txt --out report.json
dcode run prompts.txt --stop-on-error --yes
dcode run prompts.txt --session       # one persistent session for the batch
dcode run followup.txt --session latest
dcode run prompts.txt --resume-batch <batch_id>
dcode run prompts.txt --resume-batch latest
dcode run prompts.txt --resume-batch <batch_id> --retry-interrupted
dcode review                          # review git diff HEAD
dcode review --base main              # review against a branch
```

By default, each batch prompt gets a fresh agent and session persistence is off.
Use `--session` to share context and checkpoint one session after each prompt;
resume a saved conversation with `--session latest` or `--session <id>`. Its JSON
report includes `session_id` and `batch_id` (printed as soon as the batch starts).
Use `--resume-batch <batch_id>` or `--resume-batch latest` to continue a batch from
its saved prompt cursor; this checks that the original prompt file is unchanged. An interrupted active prompt is not replayed unless you pass
`--retry-interrupted`, since its side effects may already have happened. See
[`docs/AUTOMATION.md`](docs/AUTOMATION.md).

The normal agent loop may run eligible independent local read-only tool calls
from one model response concurrently, in batches of up to eight. This is
separate from concurrent child agents (`parallel`); writes, shell/check,
network, MCP and calls with before/after-tool hooks stay on the serial tool path.

For changed work, the agent can run the detected `check` through the ordinary
policy, approval and hook path. A failed automatic check gets one focused repair
attempt and, if workspace changes, one recheck; `/verify` instead has its own
three-check/eight-step limit. A `before_tool` hook runs before dispatch, so it
can block a tool before the dispatch path applies permissions and any required
approval; `after_tool` runs after dispatch. See [`docs/TOOLS.md`](docs/TOOLS.md)
for details.

## Harness

```bash
dcode harness --file examples/cases.json --jobs 4
dcode harness --file examples/cases.json --filter read --only-failed --out report.json
dcode harness --file examples/cases.json --baseline old-report.json
```

Cases support `script`, `seed_files`, `expect_text_contains`, `expect_tools`,
`expect_no_tools`, `expect_files` and `expect_error`. The harness uses a scripted
transport: no API key and no network.

## Benchmark

```bash
dcode bench --sessions 5 --runs 10
python3 bench/compare.py
```

Example development-machine result for fresh-process `--version` (OS cache state not controlled):

| Agent | Time | Peak RSS |
|---|---:|---:|
| dcode | 3.9 ms | 14.2 MB |
| Claude Code 2.1.318 | 62.9 ms | 20.1 MB |
| Codex CLI 0.166.0 | 70.7 ms | 58.9 MB |

Startup only, not agent quality. `bench/compare.py` requires POSIX Python and can
include another executable on `PATH` with `DCODE_BENCH_EXTRA='name=command'`;
arguments are split on whitespace, not parsed by a shell.

## Security

- CLI config output redacts secret values. Avoid passing secrets in shell commands
  or exposing provider responses, tool output, or process arguments.
- File-tool paths reject `..` and symlink escapes; concurrent filesystem races
  remain a limitation. Shell commands require sandboxing for isolation.
- `write_file` and `edit_file` replace one file via temp file + rename; append is
  in-place, and multi-file edits are a best-effort transaction with rollback.
- `--sandbox` opts `run_command` into Linux Bubblewrap: no network, workspace-only
  writes. If Bubblewrap is unavailable or the host is unsupported, the command
  is refused rather than run unsandboxed; commands are not sandboxed by default.
  `run_background` is also covered, but `check`, `run_tests`, hooks, MCP/LSP
  servers and other subprocesses are not covered by this option.
- Permission rules are evaluated before approval.
- `dcode-daemon` denies approval-required actions by default; interactive client
  approval and automatic approval are separate opt-ins.

See [SECURITY.md](SECURITY.md).

## Architecture

```text
dcode / dcode-daemon / TUI / dcode-desktop
        │
        ├── dcode-agent      loop, tools, policy, plan, compaction
        │     ├── dcode-client   OpenAI / Anthropic / Google / Ollama
        │     ├── dcode-tools    58 tools + MCP/LSP/web/browser
        │     │     └── dcode-rpc  JSON-RPC stdio
        │     └── dcode-core     config, settings, events
        ├── dcode-harness    scripted transport + eval runner
        ├── dcode-tui        ratatui renderer
        ├── dcode-sdk        embeddable SessionBuilder
        ├── dcode-daemon     JSONL integration surface
        ├── dcode-telemetry  local-only session metrics
        ├── dcode-doctor     environment diagnostics
        ├── dcode-update     GitHub release self-update
        └── dcode-index      incremental workspace term index
```

The separate `dcode-mcp-server` binary provides read-only workspace inspection;
it is not an agent entry point and cannot modify files.

More: [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) · [`docs/CONFIGURATION.md`](docs/CONFIGURATION.md) · [`docs/PLATFORMS.md`](docs/PLATFORMS.md) · [`docs/TOOLS.md`](docs/TOOLS.md) · [`docs/DAEMON.md`](docs/DAEMON.md) · [`docs/AUTOMATION.md`](docs/AUTOMATION.md) · [`docs/UPDATING.md`](docs/UPDATING.md) · [`docs/TELEMETRY.md`](docs/TELEMETRY.md) · [`docs/DOCTOR.md`](docs/DOCTOR.md) · [`changelog/CHANGELOG.md`](changelog/CHANGELOG.md) · [`docs/`](docs/)

## Roadmap

- richer code index and symbol-aware search
- more provider auth flows
- editor integrations built on `dcode-daemon`
- broader MCP/LSP compatibility matrix
- more harness cases and fuzzing

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md), [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) and [AGENTS.md](AGENTS.md). Run:

```bash
./scripts/check.sh
```

## License

MIT © [dikaofcx](https://github.com/dikaofcx)

---

<div align="center">

**dcode** — small binary, serious agent.

[GitHub](https://github.com/dikaofcx/dcode) · [Website](https://dikaofcx.github.io/dcode/) · [Telegram](https://t.me/dikaacode)

</div>
