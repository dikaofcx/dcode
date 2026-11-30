# Dcode architecture

This page maps the current source, not generated module guesses. The diagrams are editable Mermaid sources; the PNGs are rendered views.

## Whole-system map

![Dcode runtime architecture](architecture-overview.png)

[Mermaid source](architecture-overview.mmd) · [Android detail diagram](architecture-android.png) · [Android detail source](architecture-android.mmd)

## Android boundary details

![Android workspace, JNI, voice, server and updater architecture](architecture-android.png)

The Android app process uses Java Views and a Rust JNI bridge. Android and the CLI build against shared Rust crates, including `dcode-sdk` and `dcode-core`, but they do not share a process or live session runtime. The Linux GTK desktop and CLI are separate binaries that use the same Rust SDK/session builder and user-level config when run with the same environment. The CLI entrypoint is the repository-root `src/main.rs`; `dcode-tui` is a UI library used by that entrypoint, not a second Agent or SDK entrypoint.

For a selected Android folder, `LocalProjectPathResolver.resolveWithAccessCheck` accepts supported external-storage SAF trees, resolves them to a local filesystem directory, checks access, and passes that exact path to the Rust session and tools. It rejects unsupported/cloud providers and protected `Android/data` or `Android/obb` paths. A ZIP merge is a separate explicit workflow; choosing a supported folder directly does not stage it into an app-private copy. The app-private workspace remains the default when no Project folder is selected. These paths depend on Android storage permissions and have not been verified on a physical device in this task.

## Corrections to the supplied GitDiagram image

- The Android Rust bridge has `updater.rs`, `server.rs`, `server_auth.rs`, and `voice_call.rs`, but no Rust `preview.rs`. Photo previews and inline image sizing are Java-side UI/bitmap work.
- `voice_call.rs` is a Rust call-state/retry controller, not a speech engine or a separate Agent session. `LocalVoiceChat.java` uses Android's on-device recognizer and an installed non-network-required TextToSpeech voice; only the recognized transcript and model response text pass through the existing configured model session. Model requests may still use the network.
- The daemon's newline-delimited JSON request/event protocol is implemented in `crates/dcode-daemon/src/main.rs`; it uses `dcode-sdk` and is not JSON-RPC. The Python client launches that daemon over stdin/stdout. Separately, `dcode-tools/integrations.rs` uses `dcode-rpc` to communicate with configured MCP/LSP child processes using JSON-RPC framing. The root `dcode-mcp-server` binary is a separate MCP JSON-RPC stdio server with only `workspace_info`, bounded `list_files`, and bounded `read_file`; it does not write files or execute commands.
- The CLI executable is the root package's `src/main.rs`, and it drives `dcode-agent` directly. `crates/dcode-tui/src/lib.rs` supplies terminal rendering/input and approval UI; it is not itself the CLI entrypoint and does not depend on `dcode-agent` or `dcode-sdk`.
- The Android beta APK updater and CLI self-updater are separate. Android checks/downloads through JNI and the Rust bridge, then hands the APK to Android `PackageInstaller`; the CLI uses `dcode-update` for desktop release assets or an Android/Termux source rebuild.
- Workspace tools operate on the active runtime's `Config.workspace` path. On Android, a supported selected local folder is resolved to that direct filesystem path; the Termux bridge also receives the selected Project path and rejects working directories outside it. Android and Termux may share `<project>/.dcode/sessions` only when they use the same accessible project path. Provider credentials remain separate: Android encrypts its key with Android Keystore, while Linux/Termux use their own user config or environment. Android offers explicit export/import of only model, base URL, protocol, and vision model through `.dcode/provider.json`; CLI, GTK desktop, and Termux merge those fields when using that project path. The strict file parser rejects credentials and unknown fields. Review a project's endpoint before use because it controls where prompts are sent. No credential is written to this shared file.

## Source areas

- Android UI/JNI/storage: [`MainActivity.java`](../android/app/src/main/java/com/dikaofcx/dcode/MainActivity.java), [`DcodeBridge.java`](../android/app/src/main/java/com/dikaofcx/dcode/DcodeBridge.java), [`ProjectWorkspaceManager.java`](../android/app/src/main/java/com/dikaofcx/dcode/ProjectWorkspaceManager.java), [`android/rust-bridge/src/lib.rs`](../android/rust-bridge/src/lib.rs).
- CLI/TUI/desktop/MCP: [`src/main.rs`](../src/main.rs), [`crates/dcode-tui/src/lib.rs`](../crates/dcode-tui/src/lib.rs), [`crates/dcode-desktop`](../crates/dcode-desktop/src/main.rs), and [`src/mcp_server.rs`](../src/mcp_server.rs).
- Agent/provider/tools: [`dcode-agent`](../crates/dcode-agent/src/lib.rs), [`dcode-client`](../crates/dcode-client/src/lib.rs), [`dcode-tools`](../crates/dcode-tools/src/lib.rs), [`dcode-core`](../crates/dcode-core/src/lib.rs), [`shared_provider.rs`](../crates/dcode-core/src/shared_provider.rs), and [`dcode-sdk`](../crates/dcode-sdk/src/lib.rs).
- Daemon and transports: [`dcode-daemon`](../crates/dcode-daemon/src/main.rs), [`Python client`](../sdk/python/dcode_sdk.py), [`dcode-rpc`](../crates/dcode-rpc/src/lib.rs), [`integrations`](../crates/dcode-tools/src/integrations.rs).
- Android voice/update/server: [`LocalVoiceChat.java`](../android/app/src/main/java/com/dikaofcx/dcode/LocalVoiceChat.java), [`voice_call.rs`](../android/rust-bridge/src/voice_call.rs), [`updater.rs`](../android/rust-bridge/src/updater.rs), [`server.rs`](../android/rust-bridge/src/server.rs), [`server_auth.rs`](../android/rust-bridge/src/server_auth.rs).

## Verification limits

The `dcode-core` suite passes 36 tests, including shared-provider export/import, strict-field rejection, symlink rejection, loopback-only Ollama HTTP, and proof that local API keys survive without entering the project file. The Android Rust bridge compiles on the host and the Android Java source compiles against the installed SDK. The Ollama transport and `json_validate` tool pass their package tests; the GTK desktop's 12 unit tests pass and its real window was smoke-tested under Xvfb. The standalone MCP server has six unit tests plus a live stdio handshake/tool-call smoke test. No physical Android device or emulator was available, so the Settings import/export UI at runtime, SAF permissions/path behavior, actual cross-app storage access, Termux process startup, local speech services, and PackageInstaller confirmation remain unverified. Live provider responses also require external configuration. None of these local source changes have been committed or published.
