# dcode-daemon

Newline-delimited JSON on stdin/stdout. One request per line, one response per line.

```bash
DCODE_MODEL=... DCODE_API_KEY=... dcode-daemon
```

Requests:

```json
{"id":"1","ping":true}
{"id":"2","slash":"/tools"}
{"id":"3","prompt":"summarize this repository"}
```

Responses:

```json
{"id":"1","ok":true,"pong":true}
{"id":"2","ok":true,"kind":"handled","text":"tools (39): ..."}
{"id":"3","ok":true,"text":"..."}
```

Errors return `{"id":...,"ok":false,"error":"..."}` and never terminate the session.

Approvals are denied by default. Set `DCODE_AUTO_APPROVE=1` only for trusted editor
integrations that need write or shell tools.
