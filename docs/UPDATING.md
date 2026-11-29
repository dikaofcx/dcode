# Updating

```bash
dcode update --check        # current vs latest, no download
dcode update --check --json # machine-readable
dcode update                # install latest published release if newer
dcode update --force        # reinstall selected release, even if older
dcode update --tag v0.2.16   # select a release (add --force if not newer)
```

The updater:

1. reads the GitHub release metadata;
2. locates and downloads a matching archive for the current platform;
3. verifies the published SHA-256;
4. extracts to a temporary directory;
5. runs the downloaded binary with `--version`;
6. stages replacement of the current binary and, when present, `dcode-daemon`;
   each same-directory rename is atomic, but the pair is not one atomic operation.
   On failure, rollback is attempted and can itself fail.

“Latest” means the latest published GitHub Release, not the source on `main`.
The source version is currently `0.3.0` (unreleased), while the latest public
release is `v0.2.18`; `--force` can therefore install an older published build.

The source now selects Linux, macOS and Windows x86_64/ARM64 assets when they
exist, but the latest public release currently contains only Linux x86_64.
The new non-Linux-x86_64 update paths have not been verified end-to-end;
in particular, replacement of a running Windows executable may fail. Termux
uses a source build and has no Android release asset. See
[`PLATFORMS.md`](PLATFORMS.md) for the current limits.

A checksum mismatch prevents installation. The downloaded `dcode --version`
output must match the release version. A failed download does not replace the
installed binary; replacement and rollback limitations are described above.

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
