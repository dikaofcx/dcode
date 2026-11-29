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
2. locates and downloads a matching archive for the current platform;
3. verifies the published SHA-256;
4. extracts to a temporary directory;
5. runs the downloaded binary with `--version`;
6. atomically renames it over the current binary and updates `dcode-daemon`
   alongside it.

The source now selects Linux, macOS and Windows x86_64/ARM64 assets when they
exist, but the latest public release currently contains only Linux x86_64.
The new non-Linux-x86_64 update paths have not been verified end-to-end;
in particular, replacement of a running Windows executable may fail. Termux
uses a source build and has no Android release asset. See
[`PLATFORMS.md`](PLATFORMS.md) for the current limits.

No update is installed when the checksum or version does not match. A failed
download never leaves a half-written binary.

Termux/Android installs are built from source; `dcode update` does not select or
install an Android release binary. Update the checkout used for your source
install (`git pull --ff-only`) and rerun `./packaging/install.sh`. On a GitHub
HTTP error, the CLI reports the status plus any response text and rate-limit
headers GitHub supplied. These observations may help diagnose a request, but a
403 alone does not establish its cause.

The updater replaces the current executable in its existing install location;
that location must be writable by the current user. It does not request or use
`sudo` to elevate permissions. If replacement is denied by filesystem
permissions, the update fails and the existing installed binary is left in
place. Run the updater as the owner of the installation or install a writable
copy in a user-owned location.
