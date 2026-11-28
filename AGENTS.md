# dcode repository rules

- Rust stable, edition 2021, no new dependency unless stdlib or an existing crate cannot do the job.
- Keep the agent loop testable without network or API keys: scripted `Transport` lives in `dcode-harness`.
- Every tool call goes through `ToolRegistry`: workspace path guard, permission rules, approval, hooks.
- Never print credentials; settings and OpenCode secrets are redacted.
- Run `cargo test --workspace` and `./target/release/dcode harness --file examples/cases.json --jobs 4` before release.
