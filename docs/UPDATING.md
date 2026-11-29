# Updating

```bash
dcode update --check        # current vs latest, no download
dcode update --check --json # machine-readable
dcode update                # install latest release
dcode update --force        # reinstall current release
dcode update --tag v0.2.16   # pin a release
```

The updater:

1. reads the GitHub release metadata;
2. downloads the archive for the current platform (currently published only for
   Linux x86_64);
3. verifies the published SHA-256;
4. extracts to a temporary directory;
5. runs the downloaded binary with `--version`;
6. atomically renames it over the current binary and updates `dcode-daemon`
   alongside it.

The self-updater currently supports Linux x86_64 only. `dcode update --check`
and `dcode update` are not supported on Windows, macOS, Linux ARM64, or
Android/Termux. Those platforms have no published release asset yet; use the
source-install instructions in [`PLATFORMS.md`](PLATFORMS.md) instead.

No update is installed when the checksum or version does not match. A failed
download never leaves a half-written binary.

The updater replaces the current executable in its existing install location;
that location must be writable by the current user. It does not request or use
`sudo` to elevate permissions. If replacement is denied by filesystem
permissions, the update fails and the existing installed binary is left in
place. Run the updater as the owner of the installation or install a writable
copy in a user-owned location.
