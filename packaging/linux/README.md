# Dcode Desktop for Ubuntu/Debian

This package is a native GTK4 desktop front end. It reuses the Dcode SDK and reads the same user/project settings as the CLI. Build it from the repository root with:

```sh
cargo build --release -p dcode-desktop --features native-gui
./packaging/linux/build-deb.sh
```

The resulting `artifacts/linux/dcode-desktop_0.1.0_amd64.deb` targets 64-bit Ubuntu/Debian systems with GTK 4.8 or newer. Install it with `sudo apt install ./artifacts/linux/dcode-desktop_0.1.0_amd64.deb`. It adds a `Dcode` application launcher and the `dcode-desktop` command. The package does not bundle GTK; APT resolves its runtime dependency.

Use `dcode-desktop --help` or `dcode-desktop --version` in a terminal. The app starts in the current directory (or `DCODE_WORKSPACE` when set); use **Open project** to choose another folder. Provider, model and project instructions come from the regular Dcode configuration. Tool calls require explicit approval unless a permission rule already covers them.

For a virtual-display smoke test during development, run `xvfb-run -a dcode-desktop --smoke-test`. This only tests the GTK window startup path; it does not exercise model credentials or an external-provider request.
