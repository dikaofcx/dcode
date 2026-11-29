#!/usr/bin/env python3
"""Extract exactly one non-empty `## <version>` changelog section."""

from __future__ import annotations

import argparse
from pathlib import Path
import sys


def extract_release_notes(changelog: str, version: str) -> str:
    """Return the body of the unique matching heading, or fail closed."""
    heading = f"## {version}"
    lines = changelog.splitlines()
    matches = [index for index, line in enumerate(lines) if line == heading]
    if len(matches) != 1:
        raise ValueError(
            f"expected exactly one {heading!r} heading; found {len(matches)}"
        )

    start = matches[0] + 1
    end = next(
        (index for index in range(start, len(lines)) if lines[index].startswith("## ")),
        len(lines),
    )
    body = "\n".join(lines[start:end]).strip()
    if not body:
        raise ValueError(f"release notes section {heading!r} is empty")
    return body + "\n"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version", help="version without the leading v")
    parser.add_argument("changelog", type=Path)
    args = parser.parse_args()
    try:
        notes = extract_release_notes(args.changelog.read_text(encoding="utf-8"), args.version)
    except (OSError, ValueError) as error:
        print(f"release notes error: {error}", file=sys.stderr)
        return 1
    sys.stdout.write(notes)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
