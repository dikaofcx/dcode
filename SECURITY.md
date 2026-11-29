# Security

- Credentials can be supplied through the active user config (`~/.config/dcode/dcode.json` by default; see [config path precedence](docs/CONFIGURATION.md#configuration-files)), environment variables or CLI flags; CLI config output redacts secret values.
- Local-first means sessions, indexes, and telemetry are stored locally; prompts, selected file/context contents, and tool results sent for model work are transmitted to the configured provider. Configured web, MCP, and LSP integrations also communicate with their respective services/processes.
- File-tool path checks reject symlink and `..` escapes but remain subject to concurrent filesystem races; unsandboxed shell commands are not confined by those checks.
- `--sandbox` is opt-in and applies to `run_command` and `run_background` on Linux with `/usr/bin/bwrap`; if unavailable or unsupported, these commands are refused rather than run unsandboxed. It is not a general process sandbox: `check`, `run_tests`, hooks, MCP/LSP servers, and other subprocesses are not thereby sandboxed.
- `delete_file`, `run_command`, `mcp_call` and `git_commit` require approval unless explicitly allowed.
- `dcode-daemon` denies approval-required actions by default; a prompt can opt into client-mediated approval with `interactive_approval:true`. `DCODE_AUTO_APPROVE=1` or `true` enables automatic approval. Never expose the daemon to untrusted input.

Treat repository instructions (`AGENTS.md`), skills, plugin configuration, web pages, and MCP/LSP/tool output as untrusted input: they can contain misleading instructions, but do not grant authority or bypass permission checks. Hooks execute configured commands, and shell commands inherit the process environment; configure them only in trusted workspaces. Network-enabled tools and configured integrations may send data outside the workspace. Approval and local path checks are safeguards, not a defense against prompt injection or a hostile provider/server.

Report a vulnerability privately to the maintainer before opening a public issue.
