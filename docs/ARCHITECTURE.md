# Architecture

dcode is one binary plus small libraries. No daemon or telemetry service is required.

```text
main / TUI
   │
   ├── dcode-agent      loop, tools, approvals, plan, compaction
   │      ├── dcode-client   OpenAI / Anthropic / Google transport
   │      ├── dcode-tools    44 tools + MCP/LSP/web/browser
   │      │      └── dcode-rpc  JSON-RPC stdio (newline + LSP framing)
   │      └── dcode-core     config, settings, events, permissions
   ├── dcode-harness    scripted transport + eval runner
   └── dcode-tui        ratatui renderer
```

## Layers

- `dcode-core`: data types only. No network, no TUI.
- `dcode-rpc`: process transport. MCP uses newline JSON; LSP uses `Content-Length`.
- `dcode-tools`: every side effect, path guard, permission check and hook.
- `dcode-client`: protocol adaptation, SSE parsing, retry.
- `dcode-agent`: orchestration. The only layer that talks to both transport and tools.
- `dcode-harness`: deterministic eval without keys or network.
- `dcode-sdk`: embeddable `SessionBuilder`.
- `dcode-daemon`: headless JSONL integration surface.
- `dcode-telemetry`: local-only aggregation of `.dcode/sessions`. No network.
- `dcode-doctor`: read-only environment diagnostics.
- `dcode-update`: GitHub release download, SHA-256 verification, atomic replacement.
- `dcode-index`: incremental workspace term index used by search.
- `dcode-tui`: presentation only.
