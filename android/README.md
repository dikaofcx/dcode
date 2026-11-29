# dcode for Android (preview)

This is a standalone Android app shell around the existing Rust `dcode-sdk`. It is a preview build, not a published release or a replacement for the Termux CLI.

## Build an arm64 APK

Requirements: JDK 17 or newer, Rust stable, Android SDK Platform 36 and Build Tools 36.0.0, Android NDK 28.2.13676358, and `cargo-ndk` 4.1.2.

```sh
cargo install cargo-ndk --version 4.1.2 --locked
export ANDROID_SDK_ROOT="$HOME/Android/Sdk"
export ANDROID_HOME="$ANDROID_SDK_ROOT"
export ANDROID_NDK_HOME="$ANDROID_SDK_ROOT/ndk/28.2.13676358"
cd android
./gradlew assembleDebug
```

The debug APK is written to `app/build/outputs/apk/debug/app-debug.apk`. It targets Android API 36, requires Android 8.0 (API 26) or newer, and contains only the `arm64-v8a` native library. The debug variant is signed with Gradle's local debug key for sideload/testing; it is not a production signing key and has not been published as a GitHub release asset.

## Beta review APK

The `beta` branch stores a review copy at
[`../artifacts/android/dcode-0.3.0-arm64-debug.apk`](../artifacts/android/dcode-0.3.0-arm64-debug.apk).
SHA-256: `0542e25ab190799ab65177cf4a96356aa5c75dfccf9d247588c40d484758143c`.
It is signed with Gradle's debug key for review/sideloading only, not for
production use or as a GitHub Release asset.

## Use

Open **Settings** to set an OpenAI-compatible model, HTTPS API base URL, and API key. The key is encrypted with Android Keystore (AES-GCM) and stored in app-private preferences. Import a project as a ZIP; dcode works in the app's private workspace. Export the edited workspace as a ZIP when you want to move it elsewhere. Import replaces the current workspace only after an explicit confirmation. ZIP imports are limited to 10,000 entries and 256 MiB unpacked.

Prompts and relevant project content are sent to the configured model endpoint. The app does not bundle a provider key. Actions that need dcode approval ask in the app and are approved once at a time. Keep approvals narrow: Android's app sandbox is not Bubblewrap, and approval does not make arbitrary shell commands safe.

## Preview limits

- The beta artifact is arm64-only and is a review build, not a production APK or published GitHub release.
- The app uses an app-private workspace and ZIP import/export; it does not directly edit arbitrary folders selected through Android's Storage Access Framework.
- Android does not include the general developer toolchain expected by desktop dcode. Git, language servers, MCP servers, compilers, test runners, and many shell utilities are not bundled; commands that depend on them may fail. The app does not claim feature parity with Termux.
- The initial settings screen supports HTTPS OpenAI-compatible endpoints. The broader Rust project retains its existing provider support.
- The Android app has not yet been exercised on a physical device. CI/local APK packaging confirms compilation and APK assembly, not complete runtime behavior on every Android device.
- This app build does not change `dcode update` or create a CLI Android release binary. The Termux source installation remains separate.
