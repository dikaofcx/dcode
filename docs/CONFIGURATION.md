# Configuration

DCode reads `dcode.json` from `DCODE_HOME` when set, otherwise from
`$XDG_CONFIG_HOME/dcode/`, or from `$HOME/.config/dcode/`. On Windows it uses
`USERPROFILE` when `HOME` is not set. `dcode init` creates this user-level file
without overwriting an existing one. Project overrides go in
`.dcode/config.json`; optional fields override user defaults, while lists are
merged.

## Providers and models

Provider names map to objects. Model references use `provider/model`; an
unqualified model ID uses `default_provider` when it is configured.

```json
{
  "model": "openai/gpt-4o-mini",
  "default_provider": "openai",
  "providers": {
    "openai": {
      "base_url": "https://api.openai.com/v1",
      "api_key_env": "OPENAI_API_KEY",
      "protocol": "openai",
      "models": ["gpt-4o-mini"]
    },
    "google": {
      "base_url": "https://generativelanguage.googleapis.com/v1beta",
      "api_key_env": "GOOGLE_API_KEY",
      "protocol": "google",
      "models": ["gemini-2.5-flash"]
    }
  },
  "vision_model": "google/gemini-2.5-flash"
}
```

The supported protocol values are `openai`, `anthropic`, and `google`. A
provider object accepts `base_url`, `api_key`, `api_key_env`, `protocol`, and a
list of string `models`. Prefer `api_key_env` and put the actual secret in the
named environment variable. The CLI also accepts `DCODE_PROTOCOL`,
`DCODE_MODEL`, `DCODE_BASE_URL`, and `DCODE_API_KEY` overrides.

## Optional vision adapter

`vision_model` is optional. When set, DCode sends attached images to that
configured model, turns its bounded visual observations into text, and gives
that text to the primary model. This lets a non-vision primary model use image
input without granting the vision model tools. The separate adapter call occurs
only when `vision_model` is configured; a primary model that natively supports
images may receive image input directly. When the adapter uses another provider,
configure that provider's own nonempty `base_url` and API key; DCode refuses to
fall back to the primary endpoint and does not reuse the primary provider's key
across providers. Explicitly configuring a shared endpoint is still possible.

## What is not read

DCode does **not** discover or load a standalone `models.json`. Put provider
and model configuration in `dcode.json` or `.dcode/config.json` using the JSON
shape above. Configuration keys not represented in the Rust settings schema are
ignored by Serde's default behavior and do not activate features.
