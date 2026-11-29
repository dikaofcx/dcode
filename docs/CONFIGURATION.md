# Configuration

## Configuration files

DCode reads a JSON file named `dcode.json` from its active user config directory. The directory is selected in this order:

1. `DCODE_HOME`, used as the directory itself (the file is `$DCODE_HOME/dcode.json`).
2. `$XDG_CONFIG_HOME/dcode/` when `XDG_CONFIG_HOME` is set.
3. `$HOME/.config/dcode/`; on Windows, `USERPROFILE` is used if `HOME` is unset.

On a typical Linux or macOS setup, the file is `~/.config/dcode/dcode.json`. `dcode init` creates it only when missing and does not overwrite an existing file. If the canonical file is missing but the old user-level `config.json` exists in the same directory, `dcode init` copies that legacy file to `dcode.json`. On Unix, the newly created file is set to mode `0600`.

Project settings live in `<workspace>/.dcode/config.json`. DCode loads the user file first and then the project file. Optional scalar values in the project file override user defaults; list values are appended. Provider objects merge by provider name, with provided project fields overriding matching user fields and model lists appended. Keep API credentials out of project files that may be committed.

The starter file [`examples/dcode.json`](../examples/dcode.json) is the exact template used by `dcode init`; a test keeps the generated file and the example in sync. It uses an environment variable name for the API key, not the key itself.

## Providers and models

Provider names map to objects. A model reference can use `provider/model`; an unqualified model ID uses `default_provider` when that provider is configured. The bundled starter example uses `openai/gpt-4o-mini`; replace the model ID and endpoint with values supported by your provider.

A provider object accepts these fields:

| Field | Type | Description |
|---|---|---|
| `base_url` | string | Provider API base URL. |
| `api_key_env` | string | Name of the environment variable containing the API key. Preferred over storing a key in JSON. |
| `api_key` | string | Direct key value accepted by the schema; avoid it when the config could be shared or committed. |
| `protocol` | string | One of `openai`, `anthropic`, or `google`. |
| `models` | array of strings | Model IDs offered under this provider; DCode lists them as `provider/model`. |

The top-level fields `base_url`, `api_key`, `api_key_env`, and `protocol` are also accepted as defaults for model resolution. Provider-specific fields take precedence when a provider is selected. A top-level `models` list adds model IDs to the model listing. `DCODE_PROTOCOL`, `DCODE_MODEL`, `DCODE_BASE_URL`, and `DCODE_API_KEY` can override saved settings for a process; `DCODE_HOME` and `XDG_CONFIG_HOME` select the config directory.

## Other recognized settings

DCode's top-level settings also include the following fields. Omit anything you do not need. This list mirrors the Rust settings type; nested server, policy, hook, and plugin structures are summarized below.

| Field | JSON type | Use |
|---|---|---|
| `model` | string | Default model ID or `provider/model` reference. |
| `vision_model` | string | Optional vision adapter model; see below. |
| `default_provider` | string | Provider used for an unqualified model ID. |
| `providers` | object | Map of provider names to provider objects described above. |
| `models` | array of strings | Additional model IDs; prefer provider-specific model lists for clarity. |
| `theme` | string | Default TUI theme. |
| `auto_approve` | boolean | Automatically approves otherwise approvable tool calls; leave false unless you trust the workspace and commands. |
| `max_steps` | integer | Maximum agent steps for a prompt. |
| `max_chars` | integer | Context-history size target used to trim older conversation history. |
| `command_timeout_secs` | integer | Time limit in seconds for managed command execution; defaults to 120 seconds. |
| `instructions` | array of strings | Extra instructions added to the agent's system context. |
| `allow_commands` | array of strings | Command prefixes allowed without a new prompt; see [tool policy](TOOLS.md). |
| `save_sessions` | boolean | Whether prompt sessions are persisted locally; defaults to true. |
| `mcp_servers` | array of objects | MCP stdio server definitions. |
| `lsp_servers` | array of objects | LSP stdio server definitions. |
| `permissions` | array of objects | Tool, path, or command allow/deny rules. |
| `hooks` | array of objects | Commands run on configured lifecycle events. |
| `web_allow_hosts` | array of strings | Host allowlist for web and HTTP tools; an empty list denies network requests. |
| `summarize` | boolean | Whether automatic context summarization is enabled; defaults to true. |
| `plan_mode` | boolean | Starts prompts in planning mode; defaults to false. |
| `sandbox_commands` | boolean | Requests Bubblewrap isolation for managed shell commands; defaults to false and fails closed when unavailable or unsupported. |
| `plugins` | array of objects | Inline plugin configuration using the fields below. |

Nested structures:

- `mcp_servers` entries use `name`, `command`, optional `args` (string array), and optional `env` (string-to-string object).
- `lsp_servers` entries use `name`, `command`, optional `args` (string array), and optional `extensions` (string array).
- `permissions` entries use `action` (`allow` or `deny`) and optional `tool`, `path`, and `command` matchers.
- `hooks` entries use `event` (`before_tool`, `after_tool`, `user_prompt`, or `done`), `command`, and optional `timeout_secs`.
- `plugins` entries use `name`, optional `enabled`, and optional `mcp_servers`, `lsp_servers`, `permissions`, `hooks`, `web_allow_hosts`, and `instructions`. Plugin manifest files can also be loaded from the user config's `plugins/` directory and the workspace's `.dcode/plugins/` directory.

See [Tools](TOOLS.md), [Security](../SECURITY.md), and [Automation](AUTOMATION.md) for how these settings affect execution. The Rust schema is in [`Settings`](../crates/dcode-core/src/settings.rs); unknown JSON fields are ignored and do not enable features.

## Optional vision adapter

`vision_model` is opt-in. When set, DCode sends attached images to that configured model, turns its bounded visual observations into text, and gives that text to the primary model. This lets a non-vision primary model use image input without granting the vision model tools. The separate adapter call happens only when `vision_model` is configured; a primary model that natively supports images may receive image input directly.

When the vision model uses another provider, configure that provider's own nonempty `base_url` and API key. DCode refuses to fall back to the primary endpoint and does not reuse the primary provider's key across providers. Explicitly configuring a shared endpoint is still possible.

## What is not read

DCode does **not** discover or load a standalone `models.json`. Put provider and model configuration in `dcode.json` or `.dcode/config.json` using the settings above. Separately, DCode can read provider/model details from OpenCode's `opencode.json` for compatibility; this is not a DCode config file or a `models.json` loader.
