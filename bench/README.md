# Benchmarks

```bash
python3 bench/compare.py
DCODE_BENCH_EXTRA='other=other --version' python3 bench/compare.py
```

Requires POSIX Python (the script imports `resource`). Measures fresh-process
`--version` startup time and peak child-process RSS for dcode, Claude Code, and
Codex CLI; OS cache state is not controlled. Add extras through
`DCODE_BENCH_EXTRA` as semicolon-separated `name=command` entries. Each command
starts with an executable on `PATH` and is split on whitespace: shell syntax and
quoted arguments are not interpreted. Missing binaries are skipped. Startup
only, not agent quality.
