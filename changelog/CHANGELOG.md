# Changelog

## 0.2.0

- Split JSON-RPC stdio transport into `dcode-rpc` (newline + LSP `Content-Length`).
- Added `dcode-sdk` for embedding sessions and `dcode-daemon` JSONL server.
- Added skills (`.dcode/skills/*.md`), project memory (`.dcode/memory.md`).
- Added browser, parallel subagents, local plugins, image input, bubblewrap sandbox.
- Verified MCP against the Python MCP SDK and LSP against real `rust-analyzer`.
- Added `dcode-telemetry` local-only usage summary (`dcode telemetry`), no network.
- Added Python SDK client for `dcode-daemon` (`sdk/python/`).
- Added `dcode doctor` environment diagnostics and `bench/compare.py`.
- Added release tarball + sha256 script, CLI integration tests, CI workflow, packaging and docs.

## 0.1.0

- Initial Rust workspace: core, client, tools, agent, harness, TUI.
