# Benchmarks

```bash
python3 bench/compare.py
DCODE_BENCH_EXTRA='other=other --version' python3 bench/compare.py
```

Measures cold `--version` time and peak RSS for dcode, Claude Code, Codex CLI,
plus any extra agent supplied through `DCODE_BENCH_EXTRA` as `name=command`
separated by `;`. Missing binaries are skipped. Startup only, not agent quality.
