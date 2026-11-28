# Tools

54 tools, all workspace-confined unless explicitly networked.

- Files (14): `read_file`, `read_many`, `write_file`, `append_file`, `edit_file`, `multi_edit`, `apply_workspace_edit`, `create_dir`, `delete_file`, `copy_file`, `move_file`, `list_files`, `search`, `file_info`
- Patch (1): `apply_patch`
- Shell (1): `run_command`
- Background (4): `run_background`, `process_output`, `process_list`, `process_kill`
- Verify (2): `run_tests`, `check`
- Git (9): `git_status`, `git_diff`, `git_log`, `git_branch`, `git_show`, `git_stage`, `git_unstage`, `git_commit`, `git_worktree`
- Environment (1): `env_info`
- Web (4): `web_fetch`, `http_request`, `web_search`, `browser_open`
- MCP (2): `mcp_tools`, `mcp_call`
- LSP (11): `lsp_definition`, `lsp_references`, `lsp_symbols`, `lsp_workspace_symbols`, `lsp_hover`, `lsp_completion`, `lsp_diagnostics`, `lsp_code_actions`, `lsp_formatting`, `lsp_apply_code_action`, `lsp_rename`
- Search (1): `semantic_search`
- Agent (4): `delegate`, `parallel`, `todo`, `remember`

Every call goes through path validation, permission rules, approval and hooks.
