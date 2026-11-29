#!/usr/bin/env python3
"""Build the static website with project metrics derived from repository sources."""
from __future__ import annotations

import argparse
import html
import json
import re
import shutil
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DOCS = ROOT / "docs"
PAGE = DOCS / "index.html"
TEST_ATTRIBUTE = re.compile(r"^\s*#\[(?:tokio::)?test(?:\s*\([^]]*\))?\]\s*$", re.MULTILINE)


def require_match(pattern: str, text: str, label: str, flags: int = 0) -> re.Match[str]:
    match = re.search(pattern, text, flags)
    if not match:
        raise ValueError(f"could not find {label}; update the site-metrics builder")
    return match


def project_stats(page_template: str) -> dict[str, int | str]:
    root_manifest = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    workspace_members = root_manifest.get("workspace", {}).get("members", [])
    crate_names: list[str] = []
    member_manifests: list[Path] = []
    for member in workspace_members:
        matches = sorted(ROOT.glob(member))
        for match in matches:
            manifest_path = match / "Cargo.toml" if match.is_dir() else match
            if not manifest_path.is_file():
                raise ValueError(f"workspace member has no Cargo.toml: {member}")
            member_manifests.append(manifest_path)
            package = tomllib.loads(manifest_path.read_text(encoding="utf-8")).get("package", {})
            name = package.get("name")
            if not name:
                raise ValueError(f"workspace member has no package name: {manifest_path}")
            crate_names.append(name)

    tools_source = (ROOT / "crates/dcode-tools/src/lib.rs").read_text(encoding="utf-8")
    schemas = require_match(
        r"pub fn schemas\(\) -> Vec<Value> \{\s*vec!\[(.*?)^\s*\]\s*\n\s*\}",
        tools_source,
        "ToolRegistry::schemas()",
        re.DOTALL | re.MULTILINE,
    )
    tool_names = re.findall(r'\btool\(\s*"([^"]+)"', schemas.group(1))
    if len(tool_names) != len(set(tool_names)):
        raise ValueError("ToolRegistry::schemas() contains duplicate tool names")

    tests = 0
    for rust_file in ROOT.rglob("*.rs"):
        if any(part in {".git", "target", "_site", "node_modules"} for part in rust_file.parts):
            continue
        tests += len(TEST_ATTRIBUTE.findall(rust_file.read_text(encoding="utf-8")))

    client_source = (ROOT / "crates/dcode-client/src/lib.rs").read_text(encoding="utf-8")
    protocol_enum = require_match(
        r"pub enum ApiProtocol\s*\{(.*?)\}",
        client_source,
        "ApiProtocol enum",
        re.DOTALL,
    ).group(1)
    protocols = re.findall(r"^\s*([A-Z][A-Za-z0-9_]*)\s*,?\s*$", protocol_enum, re.MULTILINE)

    binary_count = 0
    for manifest_path in [ROOT / "Cargo.toml", *member_manifests]:
        manifest = tomllib.loads(manifest_path.read_text(encoding="utf-8"))
        binary_count += len(manifest.get("bin", []))

    harness_data = json.loads((ROOT / "examples/cases.json").read_text(encoding="utf-8"))
    harness_cases = harness_data.get("cases", [])
    if not isinstance(harness_cases, list):
        raise ValueError("examples/cases.json must contain a cases array")

    group_counts: dict[str, int] = {}
    grouped_tools: list[str] = []
    for details in re.finditer(r"<details\b(?P<attrs>[^>]*)>(?P<body>.*?)</details>", page_template, re.DOTALL):
        group = re.search(r'\bdata-tool-group="([a-z0-9_-]+)"', details.group("attrs"))
        if not group:
            continue
        group_id = group.group(1)
        if group_id in group_counts:
            raise ValueError(f"duplicate tool group id: {group_id}")
        paragraph = require_match(r"<p(?:\s[^>]*)?>(.*?)</p>", details.group("body"), f"tool list for {group_id}", re.DOTALL)
        visible = html.unescape(re.sub(r"<[^>]+>", "", paragraph.group(1)))
        names = [name.strip() for name in visible.split("·") if name.strip()]
        if not names:
            raise ValueError(f"tool group {group_id} is empty")
        group_counts[group_id] = len(names)
        grouped_tools.extend(names)

    unknown_tools = sorted(set(grouped_tools) - set(tool_names))
    missing_tools = sorted(set(tool_names) - set(grouped_tools))
    duplicate_tools = sorted({name for name in grouped_tools if grouped_tools.count(name) > 1})
    if unknown_tools or missing_tools or duplicate_tools:
        raise ValueError(
            "website tool inventory does not match Rust schemas: "
            f"unknown={unknown_tools}, missing={missing_tools}, duplicated={duplicate_tools}"
        )

    listed_crates = re.findall(r'<div class="crate">\s*<code>([^<]+)</code>', page_template)
    if set(listed_crates) != set(crate_names) or len(listed_crates) != len(crate_names):
        raise ValueError(
            "website crate inventory does not match Cargo workspace members: "
            f"missing={sorted(set(crate_names) - set(listed_crates))}, "
            f"unknown={sorted(set(listed_crates) - set(crate_names))}"
        )

    if not tool_names or not crate_names or not protocols or not tests or not binary_count:
        raise ValueError("project metrics unexpectedly resolved to zero")

    stats: dict[str, int | str] = {
        "version": root_manifest["package"]["version"],
        "tools": len(tool_names),
        "crates": len(crate_names),
        "tests": tests,
        "providers": len(protocols),
        "binaries": binary_count,
        "harness_cases": len(harness_cases),
    }
    stats.update({f"tool_group_{group}": count for group, count in group_counts.items()})
    return stats


def build_site(output: Path) -> dict[str, int | str]:
    template = PAGE.read_text(encoding="utf-8")
    stats = project_stats(template)
    rendered = template
    for key, value in stats.items():
        token = f"{{{{stats.{key}}}}}"
        if token not in rendered:
            raise ValueError(f"site template is missing metric token {token}")
        rendered = rendered.replace(token, html.escape(str(value), quote=True))
    if "{{stats." in rendered:
        raise ValueError("site template contains an unresolved metric token")

    output = output.expanduser().resolve()
    docs_resolved = DOCS.resolve()
    if output == docs_resolved or output in docs_resolved.parents or docs_resolved in output.parents:
        raise ValueError("build output must not be docs/ or a parent/child of docs/")
    if output.exists() and (not output.is_dir() or any(output.iterdir())):
        raise ValueError(f"build output must be a new or empty directory: {output}")
    output.mkdir(parents=True, exist_ok=True)
    shutil.copytree(DOCS, output, dirs_exist_ok=True)
    (output / "index.html").write_text(rendered, encoding="utf-8")
    return stats


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "_site", help="new or empty output directory")
    args = parser.parse_args()
    try:
        stats = build_site(args.output)
    except (OSError, ValueError, KeyError, json.JSONDecodeError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1
    print(
        "Built site with metrics: "
        f"v{stats['version']}, {stats['tools']} tools, {stats['crates']} crates, "
        f"{stats['tests']} declared Rust test functions, {stats['providers']} provider protocols, "
        f"{stats['binaries']} binaries, {stats['harness_cases']} harness cases."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
