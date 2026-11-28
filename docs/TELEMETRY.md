# Telemetry

Local-only usage summary. No network, no background upload, no service.

```bash
dcode telemetry
```

Reads `.dcode/sessions/*.json` and reports:

- session count
- prompt / completion tokens
- model call count
- sessions per model
- malformed session files

The data stays in the workspace. Delete `.dcode/sessions` to reset it.
