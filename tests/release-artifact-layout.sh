#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# Mirror actions/download-artifact@v4 with merge-multiple:false: the artifact's
# 13 files are nested under the artifact name, rather than directly under path.
download_root="$tmp/dist/review"
artifact_name=dcode-0.3.8-all-targets-review
artifact_dir="$download_root/$artifact_name"
mkdir -p "$artifact_dir"
targets=(
  aarch64-apple-darwin
  aarch64-pc-windows-msvc
  aarch64-unknown-linux-gnu
  x86_64-apple-darwin
  x86_64-pc-windows-msvc
  x86_64-unknown-linux-gnu
)
for target in "${targets[@]}"; do
  archive="dcode-0.3.8-${target}.tar.gz"
  printf 'fixture archive %s\n' "$target" > "$artifact_dir/$archive"
  printf 'fixture hash  %s\n' "$archive" > "$artifact_dir/${archive}.sha256"
done
printf 'fixture manifest\n' > "$artifact_dir/SHA256SUMS"

resolved="$(bash "$repo_root/scripts/resolve_review_artifact_dir.sh" "$download_root" "$artifact_name")"
test "$resolved" = "$artifact_dir"
test "$(find "$resolved" -mindepth 1 -maxdepth 1 -type f | wc -l)" -eq 13

workflow="$repo_root/.github/workflows/release.yml"
required_workflow_lines=(
  'merge-multiple: false'
  'review_dir="$(bash scripts/resolve_review_artifact_dir.sh dist/review "$REVIEW_ARTIFACT_NAME")"'
  'REVIEW_DIR: ${{ steps.artifact_dir.outputs.path }}'
  "jq -j '.body // \"\"' <<< \"\$draft_json\" > dist/draft-notes.md"
)
for expected_line in "${required_workflow_lines[@]}"; do
  if ! grep -Fq -- "$expected_line" "$workflow"; then
    printf 'Publisher workflow is missing expected integration line: %s\n' "$expected_line" >&2
    exit 1
  fi
done

# A flat layout is not silently accepted; it is not the default download-artifact
# layout used by this workflow and would hide a future output-shape regression.
flat_root="$tmp/flat-review"
mkdir -p "$flat_root"
cp "$artifact_dir"/* "$flat_root/"
if bash "$repo_root/scripts/resolve_review_artifact_dir.sh" "$flat_root" "$artifact_name" > /dev/null 2>&1; then
  echo 'Expected resolver to reject the flat artifact layout' >&2
  exit 1
fi

# Raw jq output must preserve the exact release body bytes; jq -r adds a record
# newline that can make a correct body fail a byte-for-byte comparison.
notes="$tmp/RELEASE_NOTES.md"
printf '%s\n' '- first approved note' '- second approved note' > "$notes"
jq -Rs '{body: .}' "$notes" > "$tmp/release.json"
jq -j '.body // ""' "$tmp/release.json" > "$tmp/draft-notes-raw.md"
cmp "$notes" "$tmp/draft-notes-raw.md"
jq -r '.body // ""' "$tmp/release.json" > "$tmp/draft-notes-with-record-newline.md"
if cmp -s "$notes" "$tmp/draft-notes-with-record-newline.md"; then
  echo 'Expected jq -r output to differ by its record newline' >&2
  exit 1
fi

printf 'nested review artifact layout and exact release-body regression checks passed\n'
