# dcode repository rules

- Rust stable, edition 2021, no new dependency unless stdlib or an existing crate cannot do the job.
- Keep the agent loop testable without network or API keys: scripted `Transport` lives in `dcode-client` and is used by `dcode-harness`.
- Model tool calls follow applicable permission and deny rules; path validation, approvals, and configured hooks apply according to the tool and dispatch path. See `docs/TOOLS.md` for safe parallel reads and hook behavior.
- Never print credentials; settings and OpenCode secrets are redacted.
- Follow `RELEASING.md` before release; build the release binaries before running the harness so it does not test a stale executable.
