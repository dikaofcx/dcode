# Launch kit

Short description:

> dcode is a fast, local-first Rust coding agent with a CLI/TUI, an optional
> native GTK4 Linux GUI, 58 registered built-in tools, MCP/LSP, four provider
> protocols, a read-only workspace MCP server, a daemon, SDK and eval harness.

## Show HN

Title: `Show HN: dcode – a local-first coding agent in Rust`

Body:

I built dcode because most coding agents ship a large runtime for what is
fundamentally a loop plus tools. The dcode Rust workspace provides a CLI/TUI,
an optional native GTK4 Linux GUI, 58 registered built-in tools, MCP and LSP
over stdio, four provider protocols, permissions and opt-in Linux command
sandboxing, a scripted eval harness, an embeddable SDK and a separate headless
JSONL daemon. A separate read-only MCP server exposes bounded workspace
inspection without write or command tools.

No dcode account, telemetry service, or background upload is required; normal
agent requests still send prompts and context to the configured model provider.
The current source can be ahead of the latest published release; consult the
README and release page for availability and platform limitations.

Repo: https://github.com/dikaofcx/dcode

I would especially appreciate feedback on the tool policy model, LSP framing and
the daemon protocol.

## Short post

dcode is a fast, local-first coding agent in Rust.

- TUI + REPL + one-shot; optional native GTK4 Linux GUI
- 58 registered built-in tools, MCP, LSP, web search (browser execution is disabled)
- OpenAI / Anthropic / Google / Ollama
- permissions, approvals, hooks, and opt-in Linux Bubblewrap isolation for
  `run_command` and `run_background` (not all subprocesses)
- Rust SDK + JSONL daemon; a separate read-only MCP workspace server
- local-only telemetry and diagnostics

https://github.com/dikaofcx/dcode

## One-liners

- Small binary, serious agent.
- A coding agent you can read, audit and embed.
- Local-first by default, fast by construction.
