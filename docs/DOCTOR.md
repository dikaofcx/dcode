# Doctor

```bash
dcode doctor
```

Local, non-interactive checks (including a transient workspace write probe):

- workspace writable
- `git`, `bwrap`, Chrome/Chromium, `rust-analyzer`, `python3` on PATH
- tool count
- saved sessions and token totals

Output is JSON so editors and CI can consume it. No network, no prompts. The
checks inspect local workspace writability, executable presence on `PATH`,
registered tool count, and saved-session usage totals. Doctor does not validate
provider credentials, contact an LLM endpoint, or test provider connectivity.
It briefly creates and removes a workspace probe file to test writability.
