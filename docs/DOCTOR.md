# Doctor

```bash
dcode doctor
```

Read-only checks:

- workspace writable
- `git`, `bwrap`, Chrome/Chromium, `rust-analyzer`, `python3` on PATH
- tool count
- saved sessions and token totals

Output is JSON so editors and CI can consume it. No network, no prompts.
