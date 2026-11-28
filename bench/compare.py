#!/usr/bin/env python3
"""Compare cold `--version` startup across installed coding agents.

Each measurement runs in its own child process so `ru_maxrss` is not polluted
by earlier commands. No agent is required; missing binaries are skipped.
"""

from __future__ import annotations

import json
import os
import resource
import subprocess
import sys
import time

COMMANDS = [
    ("dcode", "dcode --version"),
    ("claude", "claude --version"),
    ("codex", "codex --version"),
]
for item in os.environ.get("DCODE_BENCH_EXTRA", "").split(";"):
    if "=" in item:
        name, command = item.split("=", 1)
        COMMANDS.append((name.strip(), command.strip()))


def one(command: str) -> dict[str, object]:
    start = time.perf_counter()
    try:
        proc = subprocess.run(command.split(), capture_output=True, text=True, timeout=20)
        code = proc.returncode
        text = (proc.stdout or proc.stderr).strip().splitlines()
        version = text[0] if text else ""
    except Exception as error:  # noqa: BLE001
        code = -1
        version = repr(error)
    elapsed = (time.perf_counter() - start) * 1000
    rss = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    return {"command": command, "exit": code, "ms": round(elapsed, 1), "rss_kb": rss, "version": version[:80]}


def main() -> None:
    if len(sys.argv) == 3 and sys.argv[1] == "--one":
        print(json.dumps(one(sys.argv[2])))
        return
    rows = []
    for name, command in COMMANDS:
        if not any(os.access(os.path.join(p, command.split()[0]), os.X_OK) for p in os.environ.get("PATH", "").split(os.pathsep) if p):
            continue
        out = subprocess.check_output([sys.executable, __file__, "--one", command], text=True)
        row = json.loads(out)
        row["name"] = name
        rows.append(row)
    rows.sort(key=lambda row: row["ms"])
    print(f"{'agent':10} {'ms':>8} {'rss_mb':>8}  version")
    for row in rows:
        print(f"{row['name']:10} {row['ms']:8.1f} {row['rss_kb']/1024:8.1f}  {row['version']}")


if __name__ == "__main__":
    main()
