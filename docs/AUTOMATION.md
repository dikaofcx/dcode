# Automation

## Batch prompts

```bash
dcode run prompts.txt
dcode run prompts.txt --out report.json
dcode run prompts.txt --stop-on-error --yes
dcode run prompts.txt --session
dcode run followup.txt --session latest
dcode run followup.txt --session 1700000000000000000
```

`prompts.txt` has one prompt per line. Blank lines and lines starting with `#`
are skipped. The report is JSON:

```json
{"total": 2, "passed": 2, "failed": 0, "results": [{"prompt": "...", "ok": true, "text": "..."}]}
```

By default, every prompt gets a fresh agent and session persistence is disabled.
`--session` opts into one shared, checkpointed session for the whole batch; its
JSON report includes `session_id`. Use `--session latest` or `--session <id>` to
resume an existing session before the batch. Shared mode requires
`save_sessions` to be enabled. Approvals remain enforced; pass `--yes` only for
a batch you trust.

## Background processes

The agent can start long-running commands without blocking the loop:

```text
run_background {"command": "npm run dev"}
process_output {"id": "bg-..."}
process_list {}
process_kill {"id": "bg-..."}
```

Logs go to `.dcode/processes/<id>.log`. Approval and the bubblewrap sandbox
apply to `run_background` just like `run_command`.

## Review a diff

```bash
dcode review
dcode review --base main
```

Reads `git diff HEAD` (or the given base), sends it to the agent, and asks for
correctness, regressions, security and missing tests with `file:line` citations.
