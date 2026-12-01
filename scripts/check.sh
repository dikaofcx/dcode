#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo test --workspace
cargo build --release
./target/release/dcode harness --file examples/cases.json --jobs 4
./target/release/dcode bench --sessions 3 --runs 5
bash tests/release-checksum.sh
bash tests/platform-installer-routing.sh
bash tests/arch-package-check.sh
bash tests/linux-deb-package-check.sh
bash tests/android-markdown-image-policy.sh
bash tests/android-update-apk-cache.sh
