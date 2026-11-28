# Security

- Credentials are read from OpenCode config, environment or CLI flags and are always redacted in output.
- Tool paths are workspace-confined; symlink and `..` escapes are rejected.
- `run_command` can be sandboxed with `--sandbox` (bubblewrap: no network, workspace-only writes).
- `delete_file`, `run_command`, `mcp_call` and `git_commit` require approval unless explicitly allowed.
- `dcode-daemon` runs with approval enabled by policy; never expose it to untrusted input.

Report a vulnerability privately to the maintainer before opening a public issue.
