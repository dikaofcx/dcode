# Launch kit

Short description:

> dcode is a fast, local-first Rust coding agent with a CLI/TUI, 57 registered
> built-in tools, MCP/LSP, three provider protocols, a daemon, SDK and eval harness.

## Show HN

Title: `Show HN: dcode – a local-first coding agent in Rust`

Body:

I built dcode because most coding agents ship a large runtime for what is
fundamentally a loop plus tools. The dcode Rust workspace provides a CLI/TUI, 57
registered built-in tools, MCP and LSP over stdio, three provider protocols,
permissions and opt-in Linux command sandboxing, a scripted eval harness, an
embeddable SDK and a separate headless JSONL daemon.

No dcode account, telemetry service, or background upload is required; normal
agent requests still send prompts and context to the configured model provider.
The current source can be ahead of the latest published release; consult the
README and release page for availability and platform limitations.

Repo: https://github.com/dikaofcx/dcode

I would especially appreciate feedback on the tool policy model, LSP framing and
the daemon protocol.

## Short post

dcode is a fast, local-first coding agent in Rust.

- TUI + REPL + one-shot
- 57 registered built-in tools, MCP, LSP, web search (browser execution is disabled)
- OpenAI / Anthropic / Google
- permissions, approvals, hooks, and opt-in Linux Bubblewrap isolation for
  `run_command` and `run_background` (not all subprocesses)
- Rust SDK + JSONL daemon
- local-only telemetry and diagnostics

https://github.com/dikaofcx/dcode

## One-liners

- Small binary, serious agent.
- A coding agent you can read, audit and embed.
- Local-first by default, fast by construction.
