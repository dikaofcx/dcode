# Automation

## Batch prompts

```bash
dcode run prompts.txt
dcode run prompts.txt --out report.json
dcode run prompts.txt --stop-on-error --yes
dcode run prompts.txt --session
dcode run followup.txt --session latest
dcode run followup.txt --session 1700000000000000000
dcode run prompts.txt --resume-batch 1732840000000000000-1234
dcode run prompts.txt --resume-batch latest
dcode run prompts.txt --resume-batch 1732840000000000000-1234 --retry-interrupted
```

`prompts.txt` has one prompt per line. Blank lines and lines starting with `#`
are skipped. The report is JSON:

```json
{"total": 2, "passed": 2, "failed": 0, "results": [{"prompt": "...", "ok": true, "text": "..."}]}
```

By default, every prompt gets a fresh agent and session persistence is disabled.
`--session` opts into one shared, checkpointed session for the whole batch; its
JSON report includes `session_id`. Use `--session latest` or `--session <id>` to
resume an existing conversation before starting a new batch. Shared mode also
stores a local batch checkpoint, prints its `batch_id` immediately, and includes
the ID in the final report. Use that ID or `--resume-batch latest` to continue
after the last prompt result saved; the prompt file
path and contents must match the original. This is distinct from `--session`,
which still runs the whole supplied file in an existing conversation. Batch
checkpoints and session files live under `.dcode/` and should remain local.
Only one process may run a given batch ID at a time; a concurrent resume fails
fast. Report output paths cannot be placed inside `.dcode/batches/` or
`.dcode/sessions/`, which hold resumable state, or point at the prompt input.
Reports are written by atomic replacement so an output hard-linked to state
cannot truncate the checkpoint it shares an inode with.

Before a prompt runs, its index is checkpointed as active. If the process stops
before saving that prompt's result, resuming pauses instead of risking a duplicate
side effect. Pass `--retry-interrupted` only when you explicitly want to run that
prompt again; it may repeat changes already made. Completed failures are retained
in the report and are not replayed; resume continues at the next prompt. Shared
mode requires `save_sessions` to be enabled. Approvals remain enforced; pass
`--yes` only for a batch you trust.

## Background processes

The agent can start long-running commands without blocking the loop:

```text
run_background {"command": "npm run dev"}
process_output {"id": "bg-..."}
process_wait {"id": "bg-...", "timeout_ms": 60000, "tail": 50000}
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
