# Dcode architecture

This page maps the current source, not generated module guesses. The diagrams are editable Mermaid sources; the PNGs are rendered views.

## Whole-system map

![Dcode runtime architecture](architecture-overview.png)

[Mermaid source](architecture-overview.mmd) · [Android detail diagram](architecture-android.png) · [Android detail source](architecture-android.mmd)

## Android boundary details

![Android workspace, JNI, voice, server and updater architecture](architecture-android.png)

The Android app process uses Java Views and a Rust JNI bridge. Android and the CLI build against shared Rust crates, including `dcode-sdk` and `dcode-core`, but they do not share a process, session runtime, or workspace. The CLI entrypoint is the repository-root `src/main.rs`; `dcode-tui` is a UI library used by that entrypoint, not a second Agent or SDK entrypoint.

The selected Android SAF folder is an import source and copy-back destination. `ProjectWorkspaceManager.importTree` stages files into the app-private workspace, and the Rust session receives that ordinary private filesystem path. `syncBack` copies changed/new files out after a completed reply, app startup, or manual retry; an outside-change hash conflict stops writes, and the flow does not delete destination files. This is not a SAF-backed filesystem or live bidirectional sync. The Rust engine and tools do not directly operate on SAF document URIs. A full VFS would require filesystem abstraction through the engine and tooling, shell, Git, configuration, index, sessions, rewind, and path validation. Provider-specific behavior and actual Android device writes are not verified because no Android device was available.

## Corrections to the supplied GitDiagram image

- The Android Rust bridge has `updater.rs`, `server.rs`, `server_auth.rs`, and `voice_call.rs`, but no Rust `preview.rs`. Photo previews and inline image sizing are Java-side UI/bitmap work.
- `voice_call.rs` is a Rust call-state/retry controller, not a speech engine or a separate Agent session. `LocalVoiceChat.java` uses Android's on-device recognizer and an installed non-network-required TextToSpeech voice; only the recognized transcript and model response text pass through the existing configured model session. Model requests may still use the network.
- The daemon's newline-delimited JSON request/event protocol is implemented in `crates/dcode-daemon/src/main.rs`; it uses `dcode-sdk` and is not JSON-RPC. The Python client launches that daemon over stdin/stdout. Separately, `dcode-tools/integrations.rs` uses `dcode-rpc` to communicate with configured MCP/LSP child processes using JSON-RPC framing.
- The CLI executable is the root package's `src/main.rs`, and it drives `dcode-agent` directly. `crates/dcode-tui/src/lib.rs` supplies terminal rendering/input and approval UI; it is not itself the CLI entrypoint and does not depend on `dcode-agent` or `dcode-sdk`.
- The Android beta APK updater and CLI self-updater are separate. Android checks/downloads through JNI and the Rust bridge, then hands the APK to Android `PackageInstaller`; the CLI uses `dcode-update` for desktop release assets or an Android/Termux source rebuild.
- Workspace tools operate on the `Config.workspace` path for the active runtime. Android's selected SAF folder is not that path; the app-private imported copy is.

## Source areas

- Android UI/JNI/storage: [`MainActivity.java`](../android/app/src/main/java/com/dikaofcx/dcode/MainActivity.java), [`DcodeBridge.java`](../android/app/src/main/java/com/dikaofcx/dcode/DcodeBridge.java), [`ProjectWorkspaceManager.java`](../android/app/src/main/java/com/dikaofcx/dcode/ProjectWorkspaceManager.java), [`android/rust-bridge/src/lib.rs`](../android/rust-bridge/src/lib.rs).
- CLI/TUI: [`src/main.rs`](../src/main.rs), [`crates/dcode-tui/src/lib.rs`](../crates/dcode-tui/src/lib.rs).
- Agent/provider/tools: [`dcode-agent`](../crates/dcode-agent/src/lib.rs), [`dcode-client`](../crates/dcode-client/src/lib.rs), [`dcode-tools`](../crates/dcode-tools/src/lib.rs), [`dcode-core`](../crates/dcode-core/src/lib.rs), and [`dcode-sdk`](../crates/dcode-sdk/src/lib.rs).
- Daemon and transports: [`dcode-daemon`](../crates/dcode-daemon/src/main.rs), [`Python client`](../sdk/python/dcode_sdk.py), [`dcode-rpc`](../crates/dcode-rpc/src/lib.rs), [`integrations`](../crates/dcode-tools/src/integrations.rs).
- Android voice/update/server: [`LocalVoiceChat.java`](../android/app/src/main/java/com/dikaofcx/dcode/LocalVoiceChat.java), [`voice_call.rs`](../android/rust-bridge/src/voice_call.rs), [`updater.rs`](../android/rust-bridge/src/updater.rs), [`server.rs`](../android/rust-bridge/src/server.rs), [`server_auth.rs`](../android/rust-bridge/src/server_auth.rs).

## Verification limits

The diagrams were checked against the repository source. The beta.14 APK cross-compiled for four ABIs and the Rust/installer/helper tests passed, but no physical Android device or emulator was connected. This does not verify Android UI/JNI integration, SAF provider behavior, local speech-service availability, or PackageInstaller confirmation on a device. MCP/LSP server interoperability and live provider behavior also depend on external configuration and were not verified by the diagram audit.
