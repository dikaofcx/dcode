# Telemetry

Local-only usage summary. No network, no background upload, no service.

```bash
dcode telemetry
```

Reads `.dcode/sessions/*.json` in the current workspace and reports locally
aggregated counters; it does not create a separate telemetry database or upload
anything. Session files themselves persist independently until removed:

- session count
- prompt / completion tokens
- model call count
- sessions per model
- malformed session files

The summary is computed from those persisted session files each time. Delete
`.dcode/sessions` to remove the source data and reset the summary (this also
deletes saved conversations; it is not a telemetry-only purge).
