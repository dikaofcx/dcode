# dcode-daemon

`dcode-daemon` is a newline-delimited JSON session server for editors, scripts, and other agents. Start it with the desired model credentials in the environment:

```bash
DCODE_MODEL=... DCODE_API_KEY=... dcode-daemon
```

## Basic requests

Legacy requests still receive one response line each:

```json
{"id":"1","ping":true}
{"id":"2","slash":"/tools"}
{"id":"3","prompt":"summarize this repository"}
```

Prompt responses include the active `session_id`. Errors return `{"id":...,"ok":false,"error":"..."}` and do not terminate the session.

## Live prompts

Add `"stream":true` to receive progress and tool events while a prompt runs. Each event is a JSON line correlated by the prompt's `id`; the terminal response retains the usual `text` (or `error`) field and sets `done:true`:

```json
{"id":"p1","prompt":"run the tests","stream":true}
{"id":"p1","ok":true,"accepted":true,"streaming":true,"session_id":"..."}
{"id":"p1","session_id":"...","event":{"type":"step","step":1}}
{"id":"p1","session_id":"...","event":{"type":"tool_start","name":"run_tests","args":"..."}}
{"id":"p1","session_id":"...","event":{"type":"tool_end","name":"run_tests","ok":true,"output":"..."}}
{"id":"p1","ok":true,"session_id":"...","text":"...","done":true}
```

Events cover model text deltas, steps, tool start/end, usage, notices, model/theme changes, completion, and errors. Consumers should match responses by `id` and treat only the final response with `done:true` as the terminal prompt result.

Streaming is JSONL event forwarding, not a resumable or replayable stream. The
protocol does not advertise a flow-control or backpressure contract, nor a
maximum event/output size; clients should read promptly and avoid assuming
events can be recovered after disconnect. A prompt error is returned as its
terminal response when possible; a broken client connection can prevent delivery.

## Interactive approvals

Approvals remain denied by default. A client may opt in for one prompt with `"interactive_approval":true`:

```json
{"id":"p2","prompt":"edit the config and run checks","stream":true,"interactive_approval":true}
```

When a risky action needs approval, the daemon emits an `approval_required` event with a unique `approval_id`, description, optional command key, and choices. `always` is offered only when the server supplies a non-empty command key; the daemon uses that exact key and ignores any client-provided key. Answer it on stdin:

```json
{"id":"a1","approval_id":"p2:approval:1","decision":"once"}
```

`decision` is `once`, `always`, or `deny`. An acknowledgment is returned with the response's own `id`. The daemon also accepts `ping` and approval decisions while the prompt is active. If stdin closes, pending approvals are denied. `DCODE_AUTO_APPROVE=1` remains a separate explicit opt-in and is intended only for trusted integrations.

## Cancellation and busy behavior

While `stream:true` or `interactive_approval:true` is active, send a correlated cancellation request:

```json
{"id":"c1","cancel":"p2"}
```

The daemon acknowledges the request and later returns the terminal response for `p2`. Cancellation is cooperative: an in-flight model or tool operation may reach its next cancellation point before stopping, and completed side effects are not rolled back. Cancellation also propagates to active `delegate` and `parallel` child agents. An isolated delegate's worktree is preserved so any partial work remains recoverable. A session runs one prompt at a time; additional prompt requests during a run receive a busy error rather than interleaving history. `ping`, matching approval decisions, and cancellation remain available during that run.

## Sessions and safety

Session checkpoints are written atomically during execution unless `save_sessions` is `false`. Resuming an interrupted tool call marks its outcome unknown rather than replaying it automatically. Interactive approval and cancellation do not bypass deny rules, permissions, hooks, or workspace path checks.

Use `/resume <session-id>` to load a saved session, or `/resume latest` to select the most recently modified session file. A successful resume adopts that session's ID, so subsequent checkpoints continue updating the resumed session instead of creating a disconnected one.
