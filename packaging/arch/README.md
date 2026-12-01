# Dcode Desktop — Arch Linux source package

This bundle packages the separate native GTK4/Rust desktop app `dcode-desktop` 0.1.0 (Arch `pkgrel=2`) against the Dcode CLI/SDK source candidate 0.3.6. It does not replace the `dcode` CLI, the Android APK, or the existing Debian package.

## Build and install on Arch

Keep `PKGBUILD`, `dcode-desktop-0.1.0.tar.gz`, and its `.sha256` sidecar in this directory. Verify the source archive, then build and install:

```sh
sha256sum -c dcode-desktop-0.1.0.tar.gz.sha256
makepkg -si
```

The source archive contains the locked Rust workspace, the GTK crate and vendored Cargo dependencies. It excludes `.git`, build outputs, APK/release artifacts, and the approved profile photo used only by the Dcode website. `PKGBUILD` builds offline and installs `/usr/bin/dcode-desktop`, a desktop-menu entry, an SVG icon, and the MIT license. Runtime dependencies are GTK4 and the Vulkan loader, as seen in the sandbox-built binary's dynamic links.

Launch `dcode-desktop` from the menu or terminal. The GUI and CLI remain separate launchables; the GUI reads the same Dcode global/project settings and uses the same Rust SDK.

## Validation and limits

For this candidate, the GTK/Rust release build succeeded in the Ubuntu sandbox, all 5 GTK-crate tests passed, `desktop-file-validate` passed, and `xvfb-run -a target/release/dcode-desktop --smoke-test` exited successfully.

This environment does not have `makepkg` or `pacman`, so no native Arch package build or Arch installation is claimed. The bundle is a source recipe for an Arch system, not an Arch-built package. Android runtime behavior and Termux integration are separate and still require a device test.
