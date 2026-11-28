# Releasing

1. Bump the version in `Cargo.toml` and `changelog/CHANGELOG.md`.
2. `cargo test --workspace`
3. `cargo build --release --workspace`
4. `./target/release/dcode harness --file examples/cases.json --jobs 4`
5. `./target/release/dcode bench --sessions 5 --runs 10`
6. `./packaging/install.sh`
7. Tag and publish the two binaries: `dcode` and `dcode-daemon`.
