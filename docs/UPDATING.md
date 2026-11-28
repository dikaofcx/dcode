# Updating

```bash
dcode update --check        # current vs latest, no download
dcode update --check --json # machine-readable
dcode update                # install latest release
dcode update --force        # reinstall current release
dcode update --tag v0.2.15   # pin a release
```

The updater:

1. reads the GitHub release metadata;
2. downloads the archive for the current platform;
3. verifies the published SHA-256;
4. extracts to a temporary directory;
5. runs the downloaded binary with `--version`;
6. atomically renames it over the current binary and updates `dcode-daemon`
   alongside it.

No update is installed when the checksum or version does not match. A failed
download never leaves a half-written binary.
