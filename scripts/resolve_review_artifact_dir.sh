#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 2 ]]; then
  echo "Usage: $0 <download-root> <artifact-name>" >&2
  exit 2
fi

download_root=$1
artifact_name=$2
if [[ -z "$artifact_name" || "$artifact_name" == */* || "$artifact_name" == "." || "$artifact_name" == ".." ]]; then
  echo "Artifact name must be a single directory name" >&2
  exit 2
fi
if [[ ! -d "$download_root" ]]; then
  echo "Artifact download root does not exist: $download_root" >&2
  exit 1
fi

# download-artifact@v4 with merge-multiple:false extracts a single artifact under
# <path>/<artifact-name>/, e.g. dist/review/dcode-0.3.9-all-targets-review/.
artifact_dir="${download_root%/}/$artifact_name"
if [[ ! -d "$artifact_dir" ]]; then
  echo "Expected nested download-artifact directory: $artifact_dir" >&2
  exit 1
fi
unexpected="$(find "$download_root" -mindepth 1 -maxdepth 1 ! -name "$artifact_name" -print -quit)"
if [[ -n "$unexpected" ]]; then
  echo "Unexpected entry beside downloaded artifact: $unexpected" >&2
  exit 1
fi
if [[ ! -f "$artifact_dir/SHA256SUMS" ]]; then
  echo "Downloaded artifact is missing SHA256SUMS: $artifact_dir" >&2
  exit 1
fi

printf '%s\n' "$artifact_dir"
