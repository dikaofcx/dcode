# Launch kit

Short description:

> dcode is a fast, local-first coding agent written in Rust. One small binary:
> TUI, 57 registered built-in tools, MCP/LSP, OpenAI/Anthropic/Google, SDK and eval harness.

## Show HN

Title: `Show HN: dcode – a 5 MB local-first coding agent in Rust`

Body:

I built dcode because most coding agents ship a large runtime for what is
fundamentally a loop plus tools. dcode is a native Rust binary with a TUI, 57
registered built-in tools, MCP and LSP over stdio, three provider protocols, a
permission/sandbox layer, a scripted eval harness, an embeddable SDK and a
headless JSONL daemon.

It starts in a few milliseconds and uses about 5 MB for a headless session on my
machine. No account, no telemetry service, no background upload; normal agent
requests still send prompts and context to the configured model provider.

Repo: https://github.com/dikaofcx/dcode

I would especially appreciate feedback on the tool policy model, LSP framing and
the daemon protocol.

## Short post

dcode is a fast, local-first coding agent in Rust.

- TUI + REPL + one-shot
- 57 registered built-in tools, MCP, LSP, web search (browser execution is disabled)
- OpenAI / Anthropic / Google
- permissions, approvals, hooks, bubblewrap sandbox
- Rust SDK + JSONL daemon
- local-only telemetry and diagnostics

https://github.com/dikaofcx/dcode

## One-liners

- Small binary, serious agent.
- A coding agent you can read, audit and embed.
- Local-first by default, fast by construction.
