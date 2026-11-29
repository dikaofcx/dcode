# Architecture

dcode ships two binaries (`dcode` and `dcode-daemon`) plus libraries. The daemon and telemetry are local components; no hosted dcode service is required.

```text
main / TUI
   │
   ├── dcode-agent      loop, tools, approvals, plan, compaction
   │      ├── dcode-client   OpenAI / Anthropic / Google transport
   │      ├── dcode-tools    57 built-in tools + configured MCP/LSP/web integrations
   │      │      └── dcode-rpc  JSON-RPC stdio (newline + LSP framing)
   │      └── dcode-core     config, settings, events, permissions
   ├── dcode-harness    scripted transport + eval runner
   ├── dcode-tui        ratatui renderer
   ├── dcode-sdk        embeddable session API
   ├── dcode-daemon     headless JSONL server
   ├── dcode-doctor     local environment diagnostics
   ├── dcode-telemetry  local session aggregation
   ├── dcode-update     release updater
   └── dcode-index      incremental workspace term index
```

## Layers

- `dcode-core`: shared data types, settings, and permission-policy representation. It does not execute tools or render the TUI.
- `dcode-rpc`: process transport. MCP uses newline JSON; LSP uses `Content-Length`.
- `dcode-tools`: tool execution and workspace path guards; the agent dispatch path handles applicable permission rules, approvals and configured hooks.
- `dcode-client`: provider protocol adaptation, SSE parsing, and transport retry.
- `dcode-agent`: orchestration, approvals, planning, and compaction; it calls the client and tools.
- `dcode-harness`: deterministic eval without keys or network.
- `dcode-sdk`: embeddable `SessionBuilder`.
- `dcode-daemon`: headless JSONL integration surface.
- `dcode-telemetry`: local-only aggregation of `.dcode/sessions`. No network.
- `dcode-doctor`: local environment diagnostics, including a transient write probe.
- `dcode-update`: GitHub release download, SHA-256 verification, and staged replacement with attempted rollback.
- `dcode-index`: incremental workspace term index used by search.
- `dcode-tui`: terminal rendering, input/event handling, and approval interaction.

The daemon is an optional headless integration surface, not a required service. The
harness uses scripted model responses; it evaluates deterministic cases, not live
provider quality. Retry responsibilities are split: the client retries transport
requests, while the agent owns task-loop orchestration.
