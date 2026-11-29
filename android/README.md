# dcode for Android (beta preview)

This is a standalone Android app shell around the Rust `dcode-sdk`, separate from the Termux CLI. The universal debug preview `0.4.0-beta.13` (version code 16) places Call as an icon-only handset immediately beside the note-and-pencil action at the upper-right of the Chat header. Call stays separate from Send. Its screen shows elapsed time and a live microphone-level waveform sourced from on-device recognition; the only call controls are Mute and End call. The composer `+` opens an in-place sheet with supported photo/image and text-file actions. Markdown image syntax can render app-local attachments without fetching remote images automatically. The updater closes APK streams before committing its Android package-install session. Speech remains on-device only, with no cloud-voice fallback. It also retains bounded voice recovery, staged streamed folder imports with storage checks/progress/cancellation, automatic SAF sync to the selected project folder, the beta.3 startup fix, and the previous feature set. Provider settings are synchronously committed and read back before save success; slash-qualified model IDs are accepted, and leaving the API-key field blank preserves the Keystore-protected key. Chat and on-device voice turns reuse the same retained Rust session and conversation history.

## Build a universal APK

Requirements: JDK 21, Rust stable, `cargo-ndk` 4.1.2, Android SDK Platform 37.0 (API 37 / Android 17), Build Tools 37.0.0, and Android NDK 28.2.13676358. The project uses Android Gradle Plugin 9.5.0 with Gradle 9.6.0. Install these Rust targets:

```sh
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android i686-linux-android
cargo install cargo-ndk --version 4.1.2 --locked
export ANDROID_SDK_ROOT="$HOME/Android/Sdk"
export ANDROID_HOME="$ANDROID_SDK_ROOT"
export ANDROID_NDK_HOME="$ANDROID_SDK_ROOT/ndk/28.2.13676358"
cd android
./gradlew --no-daemon :app:assembleDebug
```

The debug APK is written to `app/build/outputs/apk/debug/app-debug.apk`. Version `0.4.0-beta.13` uses version code 16. It compiles against API 37.0, targets API 36, requires Android 8.0 (API 26) or newer, and packages `arm64-v8a`, `armeabi-v7a`, `x86_64`, and `x86`. It is debug-signed for review and sideloading, not signed with a production key.

Dcode accepts custom model API endpoints, which may be on a local network. Android 17 requires the `ACCESS_LOCAL_NETWORK` runtime permission when targeting API 37; this app does not yet have that permission flow, so it deliberately keeps `targetSdk` at 36 while compiling against API 37. See the [Android 17 SDK setup](https://developer.android.com/about/versions/17/setup-sdk) and [migration guidance](https://developer.android.com/about/versions/17/migration).

## Beta APK

The `beta` branch stores the review APK at [`dcode-0.4.0-beta.13-universal-debug.apk`](https://raw.githubusercontent.com/dikaofcx/dcode/beta/artifacts/android/dcode-0.4.0-beta.13-universal-debug.apk). Its updater manifest is [`latest.json`](https://raw.githubusercontent.com/dikaofcx/dcode/beta/artifacts/android/latest.json), and its standalone SHA-256 checksum is [`dcode-0.4.0-beta.13-universal-debug.apk.sha256`](https://raw.githubusercontent.com/dikaofcx/dcode/beta/artifacts/android/dcode-0.4.0-beta.13-universal-debug.apk.sha256). The static home-screen preview at [`dcode-0.4.0-beta.10-home-preview.png`](https://raw.githubusercontent.com/dikaofcx/dcode/beta/artifacts/android/dcode-0.4.0-beta.10-home-preview.png) is a prior rendered mockup, not a beta.13 device capture.

The in-app beta updater checks `https://raw.githubusercontent.com/dikaofcx/dcode/beta/artifacts/android/latest.json`, downloads only a newer compatible version, verifies the declared APK size and SHA-256, and asks Android to show its package-installer flow. Installation is not silent and may require user confirmation.

### Required migration from the previous beta

The old `0.3.0` beta has a different signing certificate, so export the project ZIP before uninstalling it and installing this APK; unexported app-private data may be lost. Beta.13 retains beta.12's debug certificate and raises the version code to 16, allowing an in-place update from beta.11 or beta.12. Keep that signing key when rebuilding; Android rejects updates signed with a different key.

## Use

Open **Settings** to configure a model, HTTPS API base URL, API key, and protocol (`openai`, `anthropic`, or `google`). The key is encrypted with Android Keystore and stored in app-private preferences. In **Project**, choose a folder through Android's Storage Access Framework; Dcode imports it into the app-private Rust working copy and restores the read/write URI grant after restart when Android retains it. Rust edits that private copy because SAF providers expose a document URI, not a normal filesystem path. After each completed reply and on app startup, Dcode automatically copies changed/new files to the visibly named selected folder. Before writing, it checks for outside changes; if any are detected it pauses instead of overwriting them. It never deletes files from the selected folder. Folder imports stream files one at a time, show progress, can be cancelled, and have no fixed byte ceiling; they are limited by available app storage and the selected SAF provider, with a 10,000-entry cap. The existing project remains active until a complete import is ready. ZIP import/export is also available, and replacing the working copy requires confirmation. ZIP imports are limited to 10,000 entries and 256 MiB unpacked.

Images up to 4 MiB (PNG, JPEG, GIF, or WebP) can be previewed inline and analyzed by a vision-capable primary model or an optional vision adapter configured for the same endpoint, protocol, and API key. Selected content is sent only when you submit a prompt. Tap the icon-only handset immediately beside the note-and-pencil control at the upper-right of the Chat header to start a separate voice call; it is not in the composer, and microphone permission and listening start only after that tap. The call screen shows a timer and live audio level only during on-device listening. Recognition uses Android's on-device recognizer when available (API 31+); missed speech gets at most three timed retries before the **Listen again** control appears. Mute and End call stop recognition and local TTS. Speech output uses installed non-network voices; if local speech is unavailable, replies remain on screen and the app never switches to cloud voice. Model replies still use the configured endpoint. The composer `+` offers only supported image and text-file attachment actions; it does not expose camera, plugin, or reasoning controls that are not implemented in this Android flow. Chat renders Markdown and copyable code, and external HTTP(S) links open only when tapped. The app does not bundle a provider key.

The Model field accepts the provider's exact model ID, including a namespace slash such as `museai/muse`. **Save settings** now commits and reads the provider values back before confirming success; a model/session startup error is reported separately from whether the settings were saved. Leaving the API-key field blank keeps the existing key encrypted with Android Keystore.

Actions that need dcode approval ask in the app and are approved once at a time. Keep approvals narrow: Android's app sandbox is not Bubblewrap, and approval does not make arbitrary shell commands safe.

## Agent sessions and context

Android runs the Rust Dcode agent, not a stateless chatbot call. One native `Session` and runtime are kept for an active conversation; each message uses that same session and its agent tool loop, and the model receives prior conversation history on later turns. On-device voice transcripts go through the same message path and session as typed chat. The **New chat** action intentionally starts a fresh session; saved sessions can be resumed. Very long histories may be compacted to fit the configured context budget, so this does not promise every old message will remain verbatim forever. Agent actions that require access still use the in-app approval flow.

SAF auto-sync checks for outside edits before writing and never deletes destination files. A document provider can still fail partway through a multi-file sync after some files were written; the app warns to inspect the selected folder before retrying, while the private workspace copy remains available for export.

## Chat motion

While a response is pending, an animated Dcode AI orb appears in the conversation instead of a thinking label in the header; it does not expose internal reasoning text. The orb has idle and processing motion in chat, and voice mode maps the same orb to connecting, listening, processing, speaking, and muted states; listening reacts to the on-device microphone level. Page, message, and popup transitions run at full speed even when Android's reduced-motion or Animator Duration Scale settings would normally reduce or disable them. There is no in-app switch to turn these animations off.

This preview continues to use Android Java Views with Rust/JNI. It does not yet provide live token streaming, a Jetpack Compose rewrite, shared-element morphs, or additional Audio/More/Tools controls. The existing voice flow keeps the configured model session and shows only the supported Mute and End call actions.

## Preview limits

- The APK is a beta/debug build, not a production-signed APK or a GitHub Release asset. No physical Android device or emulator runtime test has been performed; an API 37 build does not by itself prove Android 17 device compatibility.
- The Android server/tunnel flow was traced from the `MainActivity` menu through `DcodeBridge` and Rust JNI into the Rust server implementation. A host-side loopback test exercises the local health route (200), an unauthenticated protected route (401), and running/stopped status. It does not test Android UI/JNI behavior or a public tunnel provider, and no public tunnel was started.
- A selected SAF folder is imported into a private Rust working copy; it is not edited through a raw filesystem path. Changed/new files auto-sync to the selected folder after each reply and on startup, with outside-change checks; ZIP import/export remains available.
- Android does not include the general developer toolchain expected by desktop dcode. Git, language servers, MCP servers, compilers, test runners, and many shell utilities are not bundled; commands that depend on them may fail. The app does not claim feature parity with Termux.
- The in-app progress dialog covers the Android beta APK check/download/verification; Android still owns the final install confirmation. This app build does not create a CLI Android release binary. The Termux source installation remains separate, and `dcode update` updates the CLI rather than this Android app.
