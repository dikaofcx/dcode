# Python SDK

Stdlib-only client for `dcode-daemon`.

```bash
pip install -e sdk/python   # or add this directory to PYTHONPATH
python sdk/python/example.py
```

```python
from dcode_sdk import DcodeDaemon

with DcodeDaemon() as daemon:
    print(daemon.prompt("summarize this repo"))
```

For live tool/progress events, use `prompt_events()`. It yields event dictionaries
and then a final `{"type": "done", "text": ...}` record. To allow the client to
answer risky-action approvals, pass `interactive_approval=True`; reply to an
`approval_required` event before advancing the iterator:

```python
with DcodeDaemon() as daemon:
    events = daemon.prompt_events("run the tests", interactive_approval=True)
    for event in events:
        if event["type"] == "approval_required":
            daemon.respond_approval(event["approval_id"], "once")
        elif event["type"] == "tool_start":
            print("running", event["name"])
        elif event["type"] == "done":
            print(event["text"])
```

Call `daemon.cancel()` between yielded events to request cooperative cancellation
of the active streamed prompt. Cancellation waits for the current operation to
reach a cancellation point; it does not roll back side effects.

Set `DCODE_DAEMON` if the binary is not on `PATH`. Approval-required actions are
denied by default. Use `interactive_approval=True` and `respond_approval()` for
client decisions; `DCODE_AUTO_APPROVE=1` is a separate automatic-approval opt-in
for trusted integrations.
