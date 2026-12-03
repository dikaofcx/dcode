# Releasing

The version in the root and workspace crate manifests describes the source on
`main`. It may be ahead of the latest published release; see the release badge
and GitHub Releases for available downloads.

1. Prepare matching versions in the root `Cargo.toml`, each workspace crate's
   `Cargo.toml`, and `Cargo.lock`. If an independent workspace consumes the
   shared crates (for example, `android/rust-bridge`), update its lockfile too;
   CI builds that bridge with `--locked`. Keep the proposed changes under
   **Unreleased** in `changelog/CHANGELOG.md` until the version and release notes
   are approved.
2. Run `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --locked --workspace`, and `cargo build --locked --release --workspace`.
3. Run `bash tests/install.sh`, `python3 scripts/check_site.py`, and
   `./target/release/dcode harness --file examples/cases.json --jobs 4`.
4. Check the relevant GitHub CI jobs and review the platform limitations in
   `docs/PLATFORMS.md`; mocked installer tests and compile checks do not prove
   success on a real device. Run the benchmark or installer on suitable test
   systems when available.
5. Show the exact version and release notes to the owner and obtain approval
   before creating a public tag or release. Then place the approved notes under
   the version heading in the changelog, commit them, and tag the matching commit
   as `v<version>`.

The Android CI job creates a short-lived, locally debug-signed APK artifact; it
is not uploaded by the release workflow. An explicitly approved review copy may
also be committed to the `beta` branch, but that is not a production build or a
GitHub Release. Public Android distribution needs a separate release decision
and production signing setup. Do not imply that a tag creates an Android app
release.

A `v*` tag starts the release workflow. It verifies the tag against the root
package version and is configured to build archives and SHA-256 checksums for
Linux, macOS and Windows on x86_64 and ARM64. Publication depends on every build
job succeeding. This new matrix and non-Linux runtime paths must be verified;
see `docs/PLATFORMS.md` for the current public release and limitations.

The manual `prepare-release-assets` workflow builds the same six-target archives
and checksums as temporary Actions run artifacts for review. It does not create
a tag or publish a GitHub Release; the tagged release workflow remains the only
publisher of public desktop download assets.

When creating a new release, the workflow extracts notes only from the unique,
non-empty `## <version>` section matching the tag (without its leading `v`).
Missing, duplicate, or empty sections stop that creation path; keep approved
notes under that exact heading. For an existing release, the workflow uploads
or replaces assets without re-extracting release notes.
Unix archives use `sha256sum` where available and fall back to `shasum -a 256`
on macOS.
