# Changelog

## Unreleased

### Candidate: Android 0.4.0-beta.27 (version code 30)
- Beta.27/code30 was clean-built for arm64-v8a, armeabi-v7a, x86_64, and x86. The APK is 50,576,481 bytes with SHA-256 `8f94142d0606f3cd435f3fc2e7e93a21a58a394c7fa5d33c7b675cfa06bc6651`; zipalign and APK v2 signature verification passed, and the signer fingerprint `4d8c659864932145b69c440dcf701ea2f0cd9ed9582a6726bfd03a926e79ca48` matches beta.26. Version code 30 exceeds beta.26's 29. No Android device or emulator was attached, so runtime or in-place installation was not tested.

## 0.3.9

- Fixed `dcode goal TEXT --clear` being accepted; the conflicting request is now rejected without changing the goal.
- Fixed doctor workspace probes failing when a generated probe name collides with a stale path; probes now retry with a bound.
- Fixed history summarization leaving serialized assistant history above the configured character limit.
- Fixed Git integrations treating nonzero command exits as successful output instead of surfacing diagnostics.
- Fixed `search` returning no matches when its path directly names a matching regular file, while preserving symlink checks.
- Fixed failed LSP connections remaining cached and breaking the next request; stale connections are discarded before reconnecting.
- Fixed `lsp_symbols` without an explicit path failing before the configured server is initialized.
- Fixed cancellation during approval or tool execution being reported as a successful tool result.
- Fixed killing a local RPC stdio process leaving its descendant processes running.
- Fixed RPC framing losing partial header bytes when a notification poll is canceled.
- Each of the ten fixes has a regression test that failed before the change and passed afterward. This is a review candidate; no release tag or public release assets have been created.

### Android remote-image security hardening (beta.26 candidate)
- Remote Markdown image fetches resolve each HTTPS hop once, reject non-public or special-use DNS answers, and pin the direct socket to a vetted IP while retaining the original TLS hostname and HTTPS endpoint identification. Redirects remain bounded and independently resolved. Host Java regressions cover mixed/private DNS responses, address classification, pinning, timeouts, and TLS hostname propagation; Android runtime/TLS behavior remains untested. This hardening is included in the beta.26 candidate; beta.25 remains preserved as the previous APK.

### Candidate: CLI/Termux 0.3.5; Android 0.4.0-beta.26 (version code 29)
- Fixed eleven distinct bugs reproduced since beta.25: remote Markdown-image rendering; blocking literal private/loopback image targets; DNS-rebinding image fetches; symlink overwrites through `dcode goal`; GUI-less stub packaging as `.deb`; false-positive GTK smoke tests; option injection through `dcode review --base`; checkpoint writes through `.dcode/batches` symlinks; Send remaining disabled after a failed Project switch; desktop transcripts failing to follow the end while streaming; and non-atomic Windows report/checkpoint replacement.
- Retains beta.21’s ten independently reproduced fixes: release checksum basename handling; workspace search escaping through symlinks; atomic writes colliding with predicted temporary filenames; child processes surviving `process_kill`; JSON-RPC failing to answer LSP server requests; stale failed MCP connections; context compaction separating tool results from their calls; SSE parsing of lone-CR delimiters; `/export` following an outside-workspace parent symlink; and `/resume` opening symlinked session files.
- Added explicit sharing of non-secret provider metadata through `.dcode/provider.json`; API keys stay in private user configuration or Android Keystore. Added a read-only MCP workspace server with bounded listings and symlink-safe Unix traversal, GTK Linux workspace redesign, configuration validation, and an Ollama CLI endpoint default.
- Traced the chat failure to session persistence taking `File::try_lock()` directly, outside the existing Android fallback; project-index locking also bypassed that fallback. Both workspace locks now use the shared `dcode-core` helper while keeping `.dcode/sessions` and `.dcode/index.json` in the selected Project. The fallback is process-local only when the filesystem reports unsupported locking; it does not coordinate separate app processes on such a filesystem.
- Beta.23 remains the previous four-ABI debug review APK: 50,546,641 bytes, SHA-256 `c26960232212cdb68dce4b4e86ef8f896ea66296b79eb448649147a6eb265449`. `apksigner` verifies APK v2 and its signer fingerprint matches beta.22. It compiles against API 37 (Android 17) and targets API 36. The beta branch and updater manifest published beta.23 as the previous review build; no public tag, Telegram post, or GitHub Release was created.
- Android beta.24 resolves supported external-storage SAF trees to their actual local filesystem folder as the Project workspace instead of copying files into app-private storage. The mapper rejects malformed/traversal paths, symlinks, and `Android/data` or `Android/obb`; unsupported/cloud providers remain unsupported. Termux receives the selected Project path as its process working directory. Host Java and broker tests cover mapping restrictions and the child `cwd`; they do not verify Android SAF, permissions, volume discovery, or Termux runtime on a phone.
- Beta.24 used version code 27, above beta.23's code 26. Its clean-built four-ABI APK was 50,546,769 bytes with SHA-256 `c08362908dd728b42c47a0e3e1457af2b9e78f12b2e0f711215ee0b7e8e881ba`; its APK v2 signer fingerprint `4d8c659864932145b69c440dcf701ea2f0cd9ed9582a6726bfd03a926e79ca48` matches beta.23. The feed was expected to offer an in-place update, but installation remains untested on a physical device or emulator.
- Removed the personal photo from visible site content, social metadata, JSON-LD, and the sitemap; added desktop and mobile Downloads navigation to the Android, Linux, Windows, and macOS options.
- Beta.24 regression/release checks: the session-lock test injects `ENOSYS`/errno 38, checks duplicate rejection, and verifies release/reacquisition. Formatting, the full locked Rust workspace test suite, strict Clippy, 32 Android bridge tests, Gradle four-ABI APK assembly, APK metadata, checksum, and signer checks passed. No Android device/emulator runtime test was available, so the HOT 60i result remains unconfirmed; the fallback is host-tested, not device-proven.
- Android beta.25 adds opt-in HTTPS Markdown image previews: a user must tap to fetch; redirects remain HTTPS; only PNG/JPEG/GIF/WebP are accepted; response size is capped at 4,000,000 bytes; oversized images are decoded at a bounded sample size. Java policy tests and attachment tests passed.
- Beta.25/code28 was clean-built for arm64-v8a, armeabi-v7a, x86_64, and x86. The APK is 50,546,805 bytes, SHA-256 `c935843ad782abe1e18760737c8b6f82794dfd6d425a53c6b6486aa04fe9bc95`; apksigner verified APK v2 and signer fingerprint `4d8c659864932145b69c440dcf701ea2f0cd9ed9582a6726bfd03a926e79ca48` matches beta.24. Host Cargo check and APK assembly passed; no device/emulator runtime or in-place install test was available.
- Beta.26/code29 was clean-built for arm64-v8a, armeabi-v7a, x86_64, and x86. The APK is 50,546,617 bytes, SHA-256 `125da1e959088fe0d2ed3794448712b570d70e19367ca7b314616a3069f02aa9`; apksigner verifies APK v2 and its signer fingerprint `4d8c659864932145b69c440dcf701ea2f0cd9ed9582a6726bfd03a926e79ca48` matches beta.25. Code 29 exceeds beta.25/code 28. No Android device or emulator was attached, so runtime or in-place installation was not tested.

## 0.3.8

- Fixed shared-provider routing precedence so project endpoint/protocol settings override the selected provider route without replacing the user's local API key.
- Fixed rewind checkpoint storage on Unix by making checkpoint directories private and before-image files owner-only.
- Fixed TUI Markdown links to display destinations containing backslash-escaped punctuation.
- Fixed over-limit `dcode goal` input reporting success; oversized goals now fail without writing.
- Fixed CLI goal-length validation to count Unicode characters rather than UTF-8 bytes.
- Fixed agent `/goal` length validation to count Unicode characters rather than UTF-8 bytes.
- Fixed cancellation during a `user_prompt` hook so the run returns promptly and terminates the hook process.
- Fixed the agent loop guard leaving unmatched pending tool calls in session history when it aborts.
- Fixed unbounded background-process logs by capping them at 1 MiB, keeping recent output, and reporting truncation.
- Fixed child processes blocking on full stdout/stderr pipes after an on-disk log write fails; output pipes continue to drain and the failure is reported.
- Fixed Unix background-process log privacy with mode-0700 directories and mode-0600 files.

## 0.3.7

- Fixed config migration creating an empty canonical config when reading a legacy config failed; failed writes also clean up the incomplete target.
- Fixed HTTP transport retrying permanent 4xx responses; 408, 429, and transient failures still use bounded retries.
- Fixed `/fork` and `/rename` fallback selection to choose the most recently modified valid session.
- Fixed GTK cancellation reporting false positives when an unrelated error message contained “cancel”; classification now uses explicit cancellation state.
- Fixed the eval harness leaking its temporary case workspace when seed preparation failed.
- Fixed telemetry traversing symlinked session directories or reading symlinked session files.
- Fixed the updater leaving a staged binary behind when permission changes or final replacement failed.
- Fixed index refresh following a symlinked `.dcode` directory and writing its lock or index outside the workspace.
- Fixed background-process logging following symlinked `.dcode` or `processes` directories.
- Fixed background log creation truncating an existing log on ID collision; creation is exclusive and retries collisions.
- Every fix has a regression test that reproduced the defect before the fix. The locked workspace test run passed (342 tests total, including `dcode-desktop` with `native-gui`); formatting and diff-whitespace checks passed. Android APKs are not part of this desktop CLI release; Android device/emulator runtime testing was not performed.

## 0.3.6

- Fixed MCP accepting `notifications/initialized` before `initialize`; the server now enforces handshake state and returns the protocol error for an invalid transition.
- Fixed forked sessions retaining the source session ID in their saved record; the child record now uses its own ID.
- Fixed SSE responses hanging after `[DONE]` when a server kept the connection open; the client now ends the stream at the sentinel.
- Fixed workspace indexing corrupting Unix filenames with invalid UTF-8 through lossy conversion; paths are reversibly percent-escaped and the index schema is version 3.
- Fixed updater backup-name collisions that could replace an existing file; backups now use an unused destination.
- Fixed automatic history compaction omitting the summary request's token/call usage; compaction now accounts for and emits updated usage.
- Fixed arbitrary valid JSON being treated as a saved session; session record fields are validated when selecting, listing, and resuming records.
- Fixed cancellation of parallel tools leaving unmatched assistant tool calls in history; pending calls are repaired before cancellation returns.
- Fixed LSP `file://` URIs breaking on spaces and delimiters; URIs are now constructed with URL encoding.
- Fixed updater accepting a matching `--version` string from an unsuccessful binary; the version probe must now exit successfully.
- Added regression tests for all ten defects; each new test reproduced the failure before its fix.

## 0.3.5

- Added explicit sharing of non-secret provider metadata through `.dcode/provider.json`; API keys remain in private user configuration.
- Added a read-only MCP workspace server with bounded listings and symlink-safe Unix traversal.
- Improved provider configuration validation and defaulted Ollama to its local endpoint unless one is configured.
- Fixed `dcode goal` overwriting targets through symlinks and prevented writes through symlinked `.dcode/batches` checkpoint state.
- Rejected option-like revision values passed to `dcode review --base` to prevent option injection.
- Made Windows report and checkpoint replacement atomic.
- Fixed macOS `openat` mode-argument handling in MCP workspace file traversal.

## 0.4.0-beta.20
- Fixed whole-turn history compaction, `process_wait` deadline handling when descendants hold pipes open, updater archive/checksum compatibility checks, and the doctor check for the fixed `/usr/bin/bwrap` path.
- Fixed `/model` switching to update the live provider endpoint, credentials, and protocol; separated Termux background stdout/stderr while preserving raw full-duplex stdio; and correlated Google function responses to the original tool-call ID/name.
- Fixed Unix backslash filenames remaining searchable; MCP `tools/list` cursor pagination; and malformed MCP tool-list responses being silently reported as zero tools. Added regression tests for all ten distinct fixes.
- Passed host-side Rust tests (agent 42, client 18, doctor 5, index 14, RPC 10, tools 64), CLI model-switch tests (3), Termux Python tests (4), Android Rust bridge tests (32), formatting, and `git diff --check`. No Android device or owner-PC runtime test was performed.
- Prepared Android `0.4.0-beta.20` (version code 23) and CLI/Termux `0.3.4`; the universal APK is a debug-signed review build, not production-signed. It is 50,016,541 bytes, SHA-256 `5a99624f73199e6c08f092aa1fdec227a27c4d364cd2302a0b6092214651df67`, and retains beta.19's signing certificate.

## 0.3.4
- Updated the shared Rust CLI, crates, and Termux source-build version to `0.3.4` with the ten regression-tested fixes above.

## 0.4.0-beta.18
- Fixed Python SDK daemon responses stalling when stderr filled, and made `close()` kill a daemon that ignores SIGTERM.
- Fixed Android attachment filename collisions; ZIP imports now skip reserved Dcode/Git paths, unreadable export folders fail visibly instead of vanishing from archives, and atomic ZIP replacement preserves POSIX modes.
- Fixed Chat transcripts remaining attached to an old native session and prevented late saved-session resume callbacks from replacing a newer conversation.
- Fixed Termux process-group cleanup leaving descendants alive after the group leader exits. Nested worktree paths now route to the selected Project's process backend, and the broker accepts only canonical directories within that Project.
- Investigated the reported Nekogram `Function not implemented (os error 38)` failure: isolated-delegate Git operations now use the configured workspace process backend instead of Android's direct process launch path. The exact error was not reproduced on a device.
- Added regression coverage for each fix. Rust formatting, strict Clippy, workspace tests, Python SDK tests, Termux broker tests, three host-side Java harnesses, and the universal four-ABI APK build passed. No Android device or emulator runtime test was available; this beta remains a debug review build, not production-signed.
- Prepared Android `0.4.0-beta.18` (version code 21; 49,901,501 bytes) and CLI/Termux `0.3.3`; the APK retains beta.17's debug signing identity. SHA-256: `7883fa74d624d403d32c89452f299e34919d7fd723997321c34d73ccd5507a1b`.

## 0.3.3
- Routed isolated-delegate Git operations through the workspace process backend and fixed nested project directories selecting the wrong process backend; added Rust regression tests.
- Updated the Termux source installer and CLI package version to `0.3.3`. Termux runtime behavior still requires on-device verification.

## 0.4.0-beta.17
- Fixed Android prompts that contained user-authored `@attachments/...` text being stripped as though it were an internal image marker.
- Fixed stale Android replies appearing in a newly started chat; reset now invalidates old callbacks and restores composer availability.
- Fixed plan-mode transport failures not reaching the UI and MCP tool responses marked `isError` being treated as successful.
- Fixed TUI Markdown links hiding their destination, project indexing dropping terms beyond 2,000 unique terms per file, and startup ignoring the configured theme.
- Fixed rewind path aliases that could create duplicate checkpoint entries and symlinked-parent paths that could be marked restorable; atomic writes now preserve existing Unix permission modes.
- Added regression coverage for each corrected path.
- Prepared Android `0.4.0-beta.17` (version code 20; 49,494,533 bytes) and CLI/Termux `0.3.2`. The universal debug APK matches beta.16's signing certificate; SHA-256: `85142fbb727f3c638b80dfc29926ef9490279debd530e7832a3718a64625b868`.
- Passed Rust formatting, strict Clippy, workspace tests/release build, installer and site checks, the 11/11 example harness, host-side Java regressions, and four-ABI APK assembly. Gradle's Android unit-test task had no test source (`NO-SOURCE`); no physical-device or emulator runtime testing was performed.

## 0.4.0-beta.16
- Added a bounded incremental Rust Project index that honors root and nested `.gitignore` rules, prunes ignored subtrees, refreshes changed files using robust change tokens, searches filenames and contents, and performs Unicode-aware case-insensitive matching.
- Added a native Project search dialog with debounced queries, stale-result suppression, a dedicated worker, bounded result previews, and direct opening of hits in the existing Project editor. Activity teardown cancels pending work.
- Bumped the universal Android review APK to version code 19 while preserving beta.15's debug signer, so beta.15 can update in place. The older `0.3.0` beta still requires exporting its workspace and uninstalling first.
- Kept the CLI and Termux source installer at version `0.3.1`; shared Rust indexing improvements do not change their package version.
- Rust formatting, full workspace tests, strict Clippy, the release-mode workspace build, and the 11/11 example harness passed. Installer regression tests, JNI bridge compilation, Android unit tests and the four-ABI APK build, website checks, and release-note extraction also passed. No Android device or emulator was used; Project folder permissions and runtime search/editor behavior remain unverified on-device.

## 0.4.0-beta.15
- Bumped the universal Android review build to version code 18, preserving beta.14's debug signing certificate so beta.14 can update in place.
- Added direct Project access for supported local shared-storage folders, an in-app Project file browser/editor, ZIP merge support, Termux command/process integration, and saved-session controls. These Android/Termux behaviors remain unverified on a physical device.
- Polished the Call page with an elapsed/on-device status chip, color-coded live Listening/Thinking/Speaking state, adaptive orb, microphone-level meter, and responsive Mute/End controls; action buttons wrap on narrow layouts and retain accessible tap targets. UI behavior is build-validated only, not device-tested.
- Fixed 14 Rust issues across context-token overflow, text/image handling, saved-session IDs, rewind pruning, RPC/process handling, TUI behavior, and installer retries/job limits; added regression coverage.
- Updated the Android updater manifest, download metadata, and public site copy for the new build. The APK is a debug-signed review artifact, not production-signed.
- Host-side Rust, installer, site, and Android APK build validation passed; no Android device/emulator, Termux, direct Project-folder, LSP/MCP, or process-lifecycle runtime test was performed.

## 0.3.1
- Fixed 14 Rust issues in shared CLI/Termux and Android engine modules, including bounded context-token accounting, Unicode-safe text/image handling, saved-session identifiers, deterministic rewind pruning, RPC framing/process handling, TUI feedback, and resumable installer behavior.
- Added regression tests for the corrected paths and aligned the source package version with the Termux build.

## 0.4.0-beta.14

- Fixed public-tunnel password gating to read the active server authentication state after Save; the 12-Unicode-scalar minimum remains enforced, with tests for 11/12 emoji and changed-password state.
- Added Java-side attachment previews and responsive inline image rendering, kept image markers out of displayed/copied prompts, and mapped real Rust Agent events to fixed in-chat status labels. The Chat `+` remains an in-place sheet; Call remains beside the compose control.
- Hardened updater download attempts with unique temporary paths and exact size/SHA-256 verification; progress polling now follows the active version/process-specific part file, with manifest, HTTP error, timeout, version, SDK, URL allowlist and progress-file tests.
- Corrected and rendered source-checked whole-system and Android architecture diagrams, including the separate daemon JSONL/MCP-LSP JSON-RPC paths and the private-copy SAF limitation.
- Built universal Android `0.4.0-beta.14` (version code 17) for `arm64-v8a`, `armeabi-v7a`, `x86_64`, and `x86`; it retains beta.13's debug signer. The APK is a review build, not production-signed. No physical Android device/emulator or SAF provider runtime test was performed.
- Fixed Android Markdown image rendering in headings, quotes, and list items so attached images are no longer lost in those contexts.
- Fixed updater download retries using colliding temporary paths; each attempt now gets a unique temporary file.
- Fixed the agent loop guard carrying tool-call history across separate prompts and falsely flagging a legitimate repeated call.
- Fixed rewind restoring file contents without restoring the original permission mode; safety rewinds now retain the current mode too.
- Fixed the daemon ignoring saved provider/protocol settings and protocol overrides while preserving the OpenCode fallback when settings are empty.
- Fixed indexed snippet reads trusting tampered paths; indexed paths are checked to remain within the workspace.
- Fixed background process IDs colliding when multiple processes start in the same millisecond.
- Fixed TUI Markdown emphasis parsing consuming unmatched `**` as italic markers and dropping literal characters.
- Fixed the doctor writable-workspace probe testing the wrong directory and risking deterministic probe-name collisions.
- Fixed offline TTS selection continuing with a default voice after `setVoice` failed; Dcode now keeps the reply as text rather than falling back to an online voice.
- Fixed Android provider settings that could report success without confirming durable persistence: model IDs (including slash-qualified IDs), endpoint, protocol, and vision adapter are synchronously committed and read back before success is reported. Session startup failures are distinguished from settings persistence; a blank API-key field still leaves the Keystore-encrypted key unchanged.
- Refined the Android voice-call screen with an elapsed timer, a microphone waveform driven by on-device RMS input, clearer status, accessible mute/end controls, and haptic feedback. The composer `+` now opens an in-place sheet for supported image and text-file attachments only; unsupported camera, plugin, and deep-reasoning actions are not shown.
- Prepared the universal Android `0.4.0-beta.11` (version code 14) debug-signed review APK for four ABIs and updated its updater manifest and public download metadata. It retains beta.10's signing certificate; no Android device or emulator runtime test was performed.
- Fixed Android selected-folder output remaining only in the app-private workspace: Dcode now auto-syncs changed/new files after each completed reply and on startup, names the actual SAF destination in the UI, and pauses before writes when outside changes are detected. The Rust engine still edits a private copy because a SAF URI is not a normal filesystem path; no Android device/emulator was available to verify a real provider write.
- Prepared the universal Android `0.4.0-beta.12` (version code 15) debug-signed review APK to deliver the selected-folder auto-sync fix. The build remains a beta review artifact, not a production release.
- Moved the response-wait indicator from the header into a stateful animated Dcode orb in the chat stream, without exposing internal reasoning. The same orb responds to listening microphone level and voice stages. Page, message, and popup transitions use full-motion frame animation independent of Android's Animator Duration Scale or reduced-motion setting. Live token streaming and a Compose migration remain out of this beta.
- Verified Android chat uses one persistent Rust agent session per active conversation; typed turns and on-device voice transcripts share its retained history and tool loop, and a new SDK regression test checks that prior user/assistant turns reach the next model request. Long histories may be compacted. Clarified that SAF providers can fail mid-sync after partial writes, so users should inspect the selected folder before retrying.
- Bumped the universal Android review build to `0.4.0-beta.13` (version code 16) so devices already on beta.12 can install the provider-settings persistence fix in place. Beta.13 retains beta.12's debug signing certificate; it remains a review APK, not a production release.

- Published the universal standalone Android beta APK as `0.4.0-beta.2` (version code 5), packaging `arm64-v8a`, `armeabi-v7a`, `x86_64`, and `x86`. The build uses Android 17 API 37.0 with AGP 9.5.0/Gradle 9.6.0 while targeting API 36 to avoid requiring the not-yet-implemented Android 17 local-network permission flow. Provider protocol settings, image attachments and optional vision-model support, on-device speech recognition where available, and the updater's APK size/SHA-256 checks are included. Host-side Rust tests exercise loopback server health/auth/status; Android UI/JNI and public-tunnel runtime remain untested, and no Android device/emulator test was run. The debug signer differs from the previous `0.3.0` beta; see `android/README.md` for the required export/uninstall/install migration and data-loss warning.

## 0.3.0

- Added an opt-in `vision_model` adapter that summarizes attached images for a non-vision primary model, uses a separately resolved provider/protocol, does not pass tools to the vision model, and requires an explicit endpoint and isolates credentials for a different provider.
- Added agent-accessible `list_skills` and `read_skill` tools for bounded, read-only Markdown workflows in `.dcode/skills/`.
- Refreshed the TUI around a compact five-line D mark with animated activity in the header, chat and composer; setting `DCODE_REDUCE_MOTION` to any value disables status animation, and the total draft/paste input is capped at 1 MiB.
- Added native Windows source installation and CMD shell selection, plus native Windows build and cross-platform compile checks in CI.
- Configured a six-target Linux, macOS and Windows release pipeline, added checksum-verifying release installers, and extended updater target and Windows asset-name selection. These changes are not yet published as a release; Windows self-replacement and other non-Linux-x86_64 runtime paths remain unverified. Termux uses the source installer, not the Linux release binary; see `docs/PLATFORMS.md`.
- Made requested command sandboxing fail closed when Linux bubblewrap is unavailable or the current platform does not support it; added Termux Rust/compiler versus host-std version preflight to the source installer.
- Defaulted Termux source builds to one Cargo job to reduce peak memory use; `DCODE_BUILD_JOBS` accepts an override from 1 to 64. A failed bootstrap build can be retried from its retained checkout, and non-checkout paths remain untouched with clearer alternate-path guidance. Mocked installer tests do not verify a real Android device build.
- Improved `dcode update` on Android/Termux to explain the source rebuild path before making a release request; GitHub HTTP errors now report available response and rate-limit details without assuming why a request failed. Android release binaries are not available.
- Made the updater require an exact downloaded binary version match instead of accepting a version substring.
- Made Unix release checksum generation compatible with macOS, and sourced notes for newly created releases from the exact version's changelog section; the six-target release workflow remains unverified end-to-end.
- Added a repository-tracked `examples/dcode.json` starter config used by `dcode init`, with clearer README guidance for config path overrides, project settings, and environment-based API keys.
- Extended `read_file` with optional numbered line ranges so the agent can inspect focused sections of a workspace file.
- Extended `git_diff` with bounded unified output and staged or unstaged scope, while retaining the default unstaged summary.

## 0.2.18

- `dcode goal <text>` / `dcode goal` / `dcode goal --clear` expose the persistent goal headlessly, reading and writing the same `.dcode/goal.md` used by `/goal`.

## 0.2.17

- Rewind: every turn now persists a before-image of each mutated file under `.dcode/rewind/`, independent of the process. `dcode rewind` / `/rewind` lists turns; `dcode rewind latest|<id>` restores one, saving a safety checkpoint first so the rewind is itself reversible. Paths outside the workspace are refused, `.dcode/` internals are ignored, and oversized or partial turns are marked incomplete and never partially restored.
- `/goal <text>` persists an objective in `.dcode/goal.md` and injects it into the system prompt for every turn and resumed session; `/goal` shows it and `/goal clear` removes it.
- `undo` now distinguishes a file that did not exist (delete it) from a file too large to snapshot (refuse and keep the checkpoint), instead of deleting it by mistake.

## 0.2.16

- Added `process_wait` for bounded background-process completion waits, with a configurable log tail (20 KB default, 50 KB maximum); timeout and cancellation leave the process running.
- A failed automatic project check now prompts one focused repair attempt and, after workspace changes, one policy-controlled recheck; recovery remains bounded and never bypasses approvals or hooks.
- Reviewed isolated delegate diffs can now be adopted as staged parent changes; adoption validates the managed worktree and unchanged clean base, and never commits automatically.
- Shared batch runs now persist a prompt cursor and results; `--resume-batch` continues safely, while interrupted prompts require explicit `--retry-interrupted`.
- `dcode run --session` can share context and persist checkpoints across batch prompts, or resume a saved session with `--session latest` / `--session <id>`; isolated batches remain the default.
- The JSONL daemon can stream live agent events, accept request-scoped interactive approvals, and cooperatively cancel a running prompt while preserving one-prompt-at-a-time history safety; Python SDK helpers expose the flow.
- TUI notices no longer clear the active-run state; cancellation signals also reset reliably between prompts.
- Configured MCP tools are exposed directly with validated input schemas and remain subject to `mcp_call` policy, hooks and approval.
- Independent local read-only tool calls can run concurrently in batches of eight; writes, shell, network, MCP, and hook-configured calls retain serial policy handling.
- Added `/verify` (also `/test`) with a hard limit of three `check`/`run_tests` calls and eight model steps.
- Sessions are checkpointed atomically as prompts and tool results arrive; resume marks unfinished calls as unknown instead of replaying them. The headless daemon respects `save_sessions` and returns its session ID.
- Isolated delegates no longer bypass approvals or clear hooks, and inherited deny rules are never removed when worktree writes are enabled.

## 0.2.15

- `delegate isolate=true`: write-capable child agent in its own git worktree and branch.
- Child agents now deny the new write, shell, HTTP and memory tools by default.

## 0.2.14

- Added `remember`: agent writes durable project facts to `.dcode/memory.md`.
- Added `http_request`: GET/POST/PUT/PATCH/DELETE/HEAD with headers, JSON or raw body.
- Added `check`: auto-detect and run format, lint and test steps with per-step pass/fail.

## 0.2.13

- Added `git_worktree`: add, list and remove isolated worktrees for parallel agent work.

## 0.2.12

- Added `apply_patch`: apply unified diffs with `git apply --check` first.
- Added `run_tests`: auto-detect Cargo, npm, Go, pytest or Make and return pass/fail plus output.

## 0.2.11

- Added `lsp_apply_code_action` and `dcode fix <path> <line> <character> [--title]`: apply a preferred or title-matched code action.

## 0.2.10

- Added `lsp_formatting` and `dcode fmt <path>`: request LSP formatting and apply edits with workspace path guards.

## 0.2.9

- Added `dcode rename <path> <line> <character> <new_name>`: LSP rename plus applied workspace edit.
- Added `lsp_code_actions` and `dcode actions`: list code actions using pushed `publishDiagnostics` (or explicit diagnostics).
- Fixed Rust rename by waiting for the LSP workspace to load and opening the document before requesting.
- LSP `languageId` now maps `rs` to `rust`, `ts` to `typescript`, and other common extensions.

## 0.2.8

- Added `apply_workspace_edit`: apply LSP `WorkspaceEdit` changes with path guards and atomic writes.
- LSP documents are opened once per session, avoiding duplicate `didOpen` notifications.
- Workspace symbol search warms up with a single retry.

## 0.2.7

- Added `lsp_workspace_symbols` and `dcode symbols <query>`.
- Workspace symbol search initializes the configured LSP server and retries once while the index warms up.
- Added `--server` to target a specific LSP server.

## 0.2.6

- Added `dcode-index` and `dcode index`: incremental term index in `.dcode/index.json`.
- `semantic_search` and `/search` now use the index and reuse unchanged files.
- Indexed files are re-read only when size or mtime changes.

## 0.2.5

- Added `run_background`, `process_output`, `process_list` and `process_kill`.
- Background logs live in `.dcode/processes/`; approval and sandbox still apply.
- Added a runtime test that starts a background command and reads its output.

## 0.2.4

- Added `dcode run` for non-interactive batch prompts with a JSON report.
- Added `dcode review` to send the current Git diff to the agent for review.
- Added `docs/AUTOMATION.md`.

## 0.2.3

- Added `multi_edit` for atomic multi-hunk edits.
- Added `/diff`, `/status`, `/search`, `/review` and `/test`.
- Added workspace text search for slash commands.
- Reworked the project site around evidence, keyboard access and reduced motion.

## 0.2.2

- Added the `todo` tool and `/todos`: read or replace a persistent workspace todo list.
- Todo statuses: `pending`, `in_progress`, `completed`.

## 0.2.1

- Added `dcode update` with GitHub release discovery, SHA-256 verification and atomic binary replacement.
- Added `dcode init` workspace bootstrap and shell completions.
- Added release automation workflow and Dependabot.
- Formatting and clippy are now CI gates.

## 0.2.0

- Split JSON-RPC stdio transport into `dcode-rpc` (newline + LSP `Content-Length`).
- Added `dcode-sdk` for embedding sessions and `dcode-daemon` JSONL server.
- Added skills (`.dcode/skills/*.md`), project memory (`.dcode/memory.md`).
- Added browser, parallel subagents, local plugins, image input, bubblewrap sandbox.
- Verified MCP against the Python MCP SDK and LSP against real `rust-analyzer`.
- Added `dcode-telemetry` local-only usage summary (`dcode telemetry`), no network.
- Added Python SDK client for `dcode-daemon` (`sdk/python/`).
- Added `dcode update` (GitHub releases, SHA-256 verified, atomic replace), `dcode init`, and shell completions.
- Added `dcode doctor` environment diagnostics and `bench/compare.py`.
- Added release tarball + sha256 script, CLI integration tests, CI workflow, packaging and docs.

## 0.1.0

- Initial Rust workspace: core, client, tools, agent, harness, TUI.
- Rust formatting, full workspace tests, strict Clippy, the release-mode workspace build, and the 11/11 example harness passed. Installer regression tests, JNI bridge compilation, Android unit tests and the four-ABI APK build, website checks, and release-note extraction also passed. No Android device or emulator was used; Project folder permissions and runtime search/editor behavior remain unverified on-device.
