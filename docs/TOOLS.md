# Tools

58 registered built-in tools, plus tools discovered from configured MCP servers.
File-tool paths are checked against the workspace, with remaining concurrent
filesystem race limitations; shell commands are not confined by those checks.
The registered `browser_open` tool is disabled.

- Files (14): `read_file`, `read_many`, `write_file`, `append_file`, `edit_file`, `multi_edit`, `apply_workspace_edit`, `create_dir`, `delete_file`, `copy_file`, `move_file`, `list_files`, `search`, `file_info`
- Patch (1): `apply_patch`
- Shell (1): `run_command`
- Background (5): `run_background`, `process_output`, `process_wait`, `process_list`, `process_kill`
- Verify (3): `run_tests`, `check`, `json_validate`
- Git (9): `git_status`, `git_diff`, `git_log`, `git_branch`, `git_show`, `git_stage`, `git_unstage`, `git_commit`, `git_worktree`
- Environment (1): `env_info`
- Web (4): `web_fetch`, `http_request`, `web_search`, `browser_open`
- MCP (2 built-in): `mcp_tools`, `mcp_call`; configured MCP tools are also exposed
  directly with their server-provided input schemas.
- LSP (11): `lsp_definition`, `lsp_references`, `lsp_symbols`, `lsp_workspace_symbols`, `lsp_hover`, `lsp_completion`, `lsp_diagnostics`, `lsp_code_actions`, `lsp_formatting`, `lsp_apply_code_action`, `lsp_rename`
- Search (1): `semantic_search`
- Agent (4): `delegate`, `parallel`, `todo`, `remember`
- Skills (2): `list_skills`, `read_skill`; these list and read regular Markdown
  workflows in the current workspace's `.dcode/skills/` directory. Reads are
  capped at 32 KB and reject path traversal and symlink escapes.

`json_validate` validates one JSON string up to 1 MiB and returns the parsed value
pretty-printed, or a parse error location. It is a pure validation tool: it does
not read or write workspace files.

## Focused file and Git inspection

`read_file` accepts optional `start_line` (1-based) and `line_count` (1–1,000).
Supplying either returns numbered lines; the defaults are line 1 and 200 lines.
Without a range, it returns unnumbered file content. Output is capped at 20,000
bytes, including the truncation marker. This byte limit can return fewer
multibyte characters than the previous character-based limit; a selected range
may also be incomplete.

`git_diff` defaults to an unstaged diff summary. Set `format` to `unified` for
patch content and `scope` to `staged` to inspect the index instead. `max_output`
selects the output cap in bytes (minimum 12, default 10,000, maximum 20,000),
including the truncation marker. For example:

```json
{"format":"unified","scope":"staged","max_output":12000}
```

Diffs can contain sensitive file contents. A truncated diff is not a complete
review; inspect the remaining changes before adopting or committing them.

`web_fetch` and `http_request` require matching `web_allow_hosts` entries in the
active user config (`dcode.json`; its directory can be changed with
`DCODE_HOME` or `XDG_CONFIG_HOME`) or `.dcode/config.json`; an empty list denies network
requests. DNS results are pinned for each checked request, private/reserved
destinations are rejected, and redirects are not followed. A private IP literal
can be used only when that exact IP is explicitly allowlisted. `browser_open`
remains in the schema for compatibility but is disabled: an unrestricted
headless browser could follow redirects or fetch private subresources.

Calls follow applicable deny and permission rules. Serial dispatch uses
approval and configured hooks where appropriate; eligible parallel reads check
deny and permission rules but bypass approval and hooks. File-tool path validation
applies to relevant workspace paths, not shell commands.

Risk is policy-based, not a complete capability boundary: destructive calls
include shell/background commands, deletion, patch/workspace edits, checks,
network requests and MCP tools; ordinary file writes and staging are write-risk.
MCP tools are treated as destructive because their effects are server-defined.
The default approval policy applies to destructive actions (including
`run_command`, `mcp_call`, `delete_file`, and `git_commit`); explicit rules or
auto-approval can change that behavior. See [SECURITY.md](../SECURITY.md).

`run_command` uses `sh -c` on Unix-like systems and `cmd.exe /C` on Windows,
defaults to a 120-second timeout (configurable), and returns output capped at
20,000 with invalid UTF-8 decoded lossily. Windows commands and shell hooks must
use CMD syntax, not Bash syntax.
Sandboxing for `run_command` and `run_background` is opt-in and Linux-only:
`sandbox_commands` or `--sandbox` requires `/usr/bin/bwrap`. If the requested
sandbox is unsupported or bwrap is missing, DCode refuses these commands instead
of falling back to unsandboxed execution. Commands are not sandboxed by default.
This option does not sandbox `check`, `run_tests`, hooks, MCP/LSP servers, or
other subprocesses.
`apply_patch` accepts Git's `git apply` patch format and checks the patch before
applying it; it does not provide fuzzy context matching. Text tools expect UTF-8.
`semantic_search` queries the local incremental term-count index; it is not
embedding-based semantic retrieval. See [Architecture](ARCHITECTURE.md) for its
scope.

`process_wait` waits for one session process to exit, up to 10 seconds by default
and 60 seconds maximum. It returns the exit status and a bounded log tail; pass
`tail` to choose the returned log size (20,000 bytes by default, capped at
50,000). A timeout or cancellation leaves the process running, and it never
restarts it. On-disk logs are capped at 1 MiB, retain recent output when the cap
is reached, and report truncation or a log-write failure to the caller. Unix log
directories and files use private owner-only permissions.

## Isolated delegate results

After `delegate` returns an isolated worktree and branch, review its summary and
diff first. The parent can then call
`git_worktree(action="adopt", branch="dcode/agent-<id>")` to apply the
complete delegate diff to the parent index. Adoption is destructive and follows
the normal approval policy. It only accepts recorded DCode delegate worktrees,
requires the parent source tree to be otherwise clean (generated DCode worktree
records are ignored) and its `HEAD` to match the recorded base, stages the
result without committing, and leaves the child worktree in place for
inspection or cleanup. If the parent has advanced, adoption refuses;
review the branches and re-delegate from the current base instead.

## Safe batching and verification

Independent built-in local reads (`read_file`, `read_many`, `list_files`, `search`,
`file_info`, `list_skills`, `read_skill`, read-only Git queries, and `env_info`)
returned in one model response
may run concurrently, in groups of at most eight. Results are fed back in the
model's original call order. `semantic_search` remains serial because it refreshes
and writes the local index. Writes, shell/check commands, network requests, MCP
tools, and batches with `before_tool` or `after_tool` hooks also stay on the serial
policy-and-hook path.

`/verify` (also `/test`) can make focused fixes, but the run is capped at eight
model steps and three total `check`/`run_tests` calls. Session checkpoints are
written atomically under `.dcode/sessions`; if a saved tool call has no result,
resume marks its outcome unknown and does not replay it automatically. Set
`save_sessions` to `false` to disable local persistence; the headless daemon
respects that setting and returns the active session ID with prompt responses.

For ordinary prompts, a successful workspace mutation creates verification debt.
If the agent reaches a final answer without a later passing `check` or
`run_tests`, DCode makes a bounded `check` attempt through the normal policy,
approval, and hook path. If that automatic check fails, the model gets one focused
repair attempt; if it changes the workspace, DCode makes one recheck through the
same path. Repair tools still use the normal permissions, approvals, hooks, and
the applicable tool-specific sandbox policy. Checks are not sandboxed by
`sandbox_commands`. Failed, unavailable, or declined checks remain explicit, and when no
supported check commands are detected DCode reports that without trying to run a
missing check. The agent does not claim an unconfirmed check passed. Explicit
`/verify` keeps its existing three-call budget instead of this automatic recovery.

The daemon accepts `{"stream":true}` to forward live agent events and
`{"interactive_approval":true}` to request client decisions for risky actions.
Both are request-scoped; approvals remain denied by default. A streamed or
interactive prompt can be cancelled by request ID, but cancellation is
cooperative and does not roll back completed side effects. Only one prompt may
run in a session at a time. See [DAEMON.md](DAEMON.md) for JSONL examples and
response schemas.

## MCP servers

Add local stdio servers to `.dcode/config.json` or the active user config
(`~/.config/dcode/dcode.json` by default; see [config path precedence](CONFIGURATION.md#configuration-files)):

```json
{
  "mcp_servers": [
    {"name": "my-tools", "command": "/absolute/path/to/mcp-server", "args": []}
  ]
}
```

When a session first connects to a configured server, Dcode discovers its tools
and gives each one to the model with its original JSON input schema. Connections
and schemas are reused for later prompts in that session. The model can call those
tools directly; `mcp_tools` and `mcp_call` remain available as a fallback. Dynamic
tools are displayed as `server/tool` and use an internal provider-safe function name.
They follow the same deny rules, permission rules, hooks, and approval flow as
`mcp_call`; MCP calls require approval unless explicitly allowed. If one server is
unavailable, its discovery error is reported and other tools remain usable.
Malformed or missing input schemas are skipped individually. Denying `mcp_call`
also prevents schema discovery and `mcp_tools` from starting configured servers.

## Standalone read-only MCP workspace server

The separate `dcode-mcp-server` binary speaks MCP JSON-RPC over newline-delimited
stdio. It exposes only `workspace_info`, `list_files`, and `read_file`; it cannot
edit files, run commands, or access provider credentials. `list_files` shows at
most 100 direct entries and reports whether the listing was truncated; it reads
no more than 101 directory entries per request. `read_file` accepts only a
workspace-relative regular UTF-8 file up to 64 KiB, rejecting absolute paths,
parent traversal, and symlinks. Unix builds pin the workspace directory and use
descriptor-relative no-follow opens for each path component, preventing a
concurrent rename or symlink replacement from redirecting a file read. On
non-Unix builds, path and symlink checks are applied, but concurrent filesystem
replacement may still race those checks. The default workspace is the process
current directory; `--workspace /absolute/project/path` selects a different root.

For example, an MCP host can launch it with:

```json
{"mcpServers":{"dcode-workspace":{"command":"dcode-mcp-server","args":["--workspace","/absolute/project/path"]}}}
```

The server is intentionally narrower than Dcode's agent tools. Its read-only
allowlist and size/path limits do not make the returned project contents
confidential from the MCP client that launches it.
