# Contributing

- Rust stable, edition 2021.
- No new dependency unless stdlib or an existing crate cannot do it.
- Keep provider logic in `dcode-client`, side effects in `dcode-tools`, orchestration in `dcode-agent`.
- Add a test for non-trivial logic; harness cases for agent behavior.
- Run `scripts/check.sh` before opening a pull request.
- Run `python3 scripts/check_site.py` (Python 3 and Node.js) to check the static website before opening a pull request.
- Do not commit API keys, session files or generated build output.
