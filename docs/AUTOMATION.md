# Automation

## Batch prompts

```bash
dcode run prompts.txt
dcode run prompts.txt --out report.json
dcode run prompts.txt --stop-on-error --yes
```

`prompts.txt` has one prompt per line. Blank lines and lines starting with `#`
are skipped. The report is JSON:

```json
{"total": 2, "passed": 2, "failed": 0, "results": [{"prompt": "...", "ok": true, "text": "..."}]}
```

The batch runner disables session persistence. Approvals are still enforced;
pass `--yes` only when the batch is trusted.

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
