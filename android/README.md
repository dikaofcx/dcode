# dcode for Android (beta preview)

This is a standalone Android app shell around the existing Rust `dcode-sdk`. Beta APK `0.4.0-beta.1` is available on the `beta` branch; it is not a production release or a replacement for the Termux CLI.

## Build an arm64 APK

Requirements: JDK 21, Rust stable, Android SDK Platform 36 and Build Tools 36.0.0, Android NDK 28.2.13676358, and `cargo-ndk` 4.1.2.

```sh
cargo install cargo-ndk --version 4.1.2 --locked
export ANDROID_SDK_ROOT="$HOME/Android/Sdk"
export ANDROID_HOME="$ANDROID_SDK_ROOT"
export ANDROID_NDK_HOME="$ANDROID_SDK_ROOT/ndk/28.2.13676358"
cd android
./gradlew --no-daemon assembleDebug
```

The debug APK is written to `app/build/outputs/apk/debug/app-debug.apk`. Version `0.4.0-beta.1` has version code 4, targets Android API 36, requires Android 8.0 (API 26) or newer, and contains only the `arm64-v8a` native library. It is debug-signed for sideload/testing, not with a production signing key.

## Beta APK

The `beta` branch stores the review APK at [`../artifacts/android/dcode-0.4.0-beta.1-arm64-debug.apk`](../artifacts/android/dcode-0.4.0-beta.1-arm64-debug.apk). Its updater manifest is [`../artifacts/android/latest.json`](../artifacts/android/latest.json), and the standalone checksum is [`../artifacts/android/dcode-0.4.0-beta.1-arm64-debug.apk.sha256`](../artifacts/android/dcode-0.4.0-beta.1-arm64-debug.apk.sha256).

SHA-256: `9ef2d5967411a33a3cba1fed0a955d04c9f4db8840cd64b1d7f5455c8466d2c8`.

This APK is signed with a newly generated debug certificate whose SHA-256 fingerprint is `4d8c659864932145b69c440dcf701ea2f0cd9ed9582a6726bfd03a926e79ca48`. It is not signed for production or published as a GitHub Release asset.

### Required migration from the previous beta

The previous `0.3.0` APK has a different signing certificate, so Android cannot install this build over it. Before switching, export the project workspace as a ZIP, uninstall the old app, and then install `0.4.0-beta.1`. Uninstalling deletes app-private data; any project or other local data that was not exported may be lost.

## Use

Open **Settings** to configure a model, HTTPS API base URL, API key, and protocol (`openai`, `anthropic`, or `google`). The key is encrypted with Android Keystore and stored in app-private preferences. Import a project as a ZIP; dcode works in the app's private workspace. Export the edited workspace as a ZIP when you want to move it elsewhere. Import replaces the current workspace only after explicit confirmation. ZIP imports are limited to 10,000 entries and 256 MiB unpacked.

Images up to 4 MiB can be analyzed by a vision-capable primary model or an optional vision adapter configured for the same endpoint, protocol, and API key. Selected content is sent only when you submit a prompt. On-device speech recognition is available only when the device provides Android's on-device recognizer (API 31+); it starts only after you tap **Listen**. Prompts and relevant project content are sent to the configured model endpoint. The app does not bundle a provider key.

The beta updater checks the manifest at `https://raw.githubusercontent.com/dikaofcx/dcode/beta/artifacts/android/latest.json`, downloads only a newer compatible version, verifies the declared APK size and SHA-256, and asks Android to show its package-installer flow. Installation is not silent and may require user confirmation.

Actions that need dcode approval ask in the app and are approved once at a time. Keep approvals narrow: Android's app sandbox is not Bubblewrap, and approval does not make arbitrary shell commands safe.

## Preview limits

- The beta artifact is arm64-only and debug-signed, not a production APK or GitHub Release.
- The app uses an app-private workspace and ZIP import/export; it does not directly edit arbitrary folders selected through Android's Storage Access Framework.
- Android does not include the general developer toolchain expected by desktop dcode. Git, language servers, MCP servers, compilers, test runners, and many shell utilities are not bundled; commands that depend on them may fail. The app does not claim feature parity with Termux.
- The APK has not been exercised on a physical device or emulator. Local packaging and tests confirm compilation and APK assembly, not complete runtime behavior on every Android device.
- No persistent production signing key is configured for this debug workflow. The signer for later builds is not guaranteed to match this APK, so a future beta update could require another export/uninstall/fresh-install migration.
- This app build does not create a CLI Android release binary. The Termux source installation remains separate, and `dcode update` updates the CLI rather than this Android app.
