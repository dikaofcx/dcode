# Security

- Credentials can be supplied through `~/.config/dcode/dcode.json`, environment variables or CLI flags; CLI config output redacts secret values.
- Local-first means sessions, indexes, and telemetry are stored locally; prompts, selected file/context contents, and tool results sent for model work are transmitted to the configured provider. Configured web, MCP, and LSP integrations also communicate with their respective services/processes.
- Tool paths are workspace-confined; symlink and `..` escapes are rejected.
- `--sandbox` is opt-in and applies to `run_command` and `run_background` when `/usr/bin/bwrap` is available; it is not a general process sandbox. Hooks, MCP/LSP servers, and other subprocesses are not thereby sandboxed. Without bubblewrap, commands run without that isolation.
- `delete_file`, `run_command`, `mcp_call` and `git_commit` require approval unless explicitly allowed.
- `dcode-daemon` runs with approval enabled by policy; never expose it to untrusted input.

Treat repository instructions (`AGENTS.md`), skills, plugin configuration, web pages, and MCP/LSP/tool output as untrusted input: they can contain misleading instructions, but do not grant authority or bypass permission checks. Hooks execute configured commands, and shell commands inherit the process environment; configure them only in trusted workspaces. Network-enabled tools and configured integrations may send data outside the workspace. Approval and local path checks are safeguards, not a defense against prompt injection or a hostile provider/server.

Report a vulnerability privately to the maintainer before opening a public issue.
