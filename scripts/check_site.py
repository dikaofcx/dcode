#!/usr/bin/env python3
"""Lightweight, dependency-free checks for the static dcode website."""
from __future__ import annotations

import re
import shutil
import struct
import subprocess
import sys
import tempfile
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urlsplit

from build_site import build_site

ROOT = Path(__file__).resolve().parents[1]
DOCS = ROOT / "docs"
VOID_ELEMENTS = {
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link",
    "meta", "param", "source", "track", "wbr",
}
LOCAL_REFERENCE_ATTRIBUTES = {"href", "src", "poster", "data"}
ARIA_IDREF_ATTRIBUTES = {"aria-controls", "aria-describedby", "aria-labelledby", "aria-owns"}


class SiteParser(HTMLParser):
    """Collect enough document structure for focused static checks."""

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.elements: list[dict] = []
        self.stack: list[dict] = []
        self.errors: list[str] = []

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        names = [name for name, _ in attrs]
        duplicates = sorted({name for name in names if names.count(name) > 1})
        line, _ = self.getpos()
        if duplicates:
            self.errors.append(f"line {line}: <{tag}> repeats attribute(s): {', '.join(duplicates)}")
        element = {"tag": tag, "attrs": dict(attrs), "text": [], "line": line}
        self.elements.append(element)
        if tag not in VOID_ELEMENTS:
            self.stack.append(element)

    def handle_startendtag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        self.handle_starttag(tag, attrs)
        if tag not in VOID_ELEMENTS and self.stack:
            self.stack.pop()

    def handle_endtag(self, tag: str) -> None:
        if tag in VOID_ELEMENTS:
            line, _ = self.getpos()
            self.errors.append(f"line {line}: void element </{tag}> must not have an end tag")
            return
        if not self.stack or self.stack[-1]["tag"] != tag:
            line, _ = self.getpos()
            open_tags = " > ".join(element["tag"] for element in self.stack[-4:]) or "none"
            self.errors.append(f"line {line}: unexpected </{tag}> (open elements: {open_tags})")
            return
        self.stack.pop()

    def handle_data(self, data: str) -> None:
        for element in self.stack:
            element["text"].append(data)


def fail(message: str) -> None:
    print(f"ERROR: {message}", file=sys.stderr)


def check_css_delimiters(css: str) -> list[str]:
    """Catch unclosed CSS comments, strings, and balanced delimiters."""
    errors: list[str] = []
    pairs = {")": "(", "]": "[", "}": "{"}
    stack: list[tuple[str, int]] = []
    state = "normal"
    quote = ""
    i = 0
    while i < len(css):
        char = css[i]
        next_char = css[i + 1] if i + 1 < len(css) else ""
        if state == "comment":
            if char == "*" and next_char == "/":
                state = "normal"
                i += 2
                continue
        elif state == "string":
            if char == "\\":
                i += 2
                continue
            if char == quote:
                state = "normal"
        else:
            if char == "/" and next_char == "*":
                state = "comment"
                i += 2
                continue
            if char in ("'", '"'):
                state, quote = "string", char
            elif char in "([{":
                stack.append((char, i))
            elif char in ")]}" and char in pairs:
                if not stack or stack[-1][0] != pairs[char]:
                    errors.append(f"unmatched CSS delimiter {char!r} at character {i}")
                else:
                    stack.pop()
        i += 1
    if state == "comment":
        errors.append("unterminated CSS comment")
    elif state == "string":
        errors.append("unterminated CSS string")
    for char, position in stack:
        errors.append(f"unclosed CSS delimiter {char!r} at character {position}")
    return errors


def resolve_local_url(raw: str, source: Path, label: str, errors: list[str], site_root: Path) -> None:
    value = raw.strip()
    if not value or value.startswith("#"):
        return
    parsed = urlsplit(value)
    if parsed.scheme or parsed.netloc:
        return
    relative = unquote(parsed.path)
    if not relative:
        return
    candidate = (source.parent / relative).resolve()
    try:
        candidate.relative_to(site_root.resolve())
    except ValueError:
        errors.append(f"{label} escapes the site root: {raw}")
        return
    if candidate.is_dir():
        candidate = candidate / "index.html"
    if not candidate.is_file():
        errors.append(f"{label} points to missing local file: {raw}")


def check(site_root: Path = DOCS) -> int:
    errors: list[str] = []
    page = site_root / "index.html"
    if not page.is_file():
        fail(f"website page not found: {page}")
        return 1
    source = page.read_text(encoding="utf-8")
    if not source.lstrip().lower().startswith("<!doctype html>"):
        errors.append("site index.html must start with an HTML doctype")

    parser = SiteParser()
    try:
        parser.feed(source)
        parser.close()
    except Exception as exc:  # HTMLParser normally recovers; preserve a useful CI error.
        errors.append(f"HTML parser failed: {exc}")
    errors.extend(parser.errors)
    if parser.stack:
        open_tags = " > ".join(element["tag"] for element in parser.stack[-8:])
        errors.append(f"unclosed HTML elements at end of file: {open_tags}")

    elements = parser.elements
    by_tag: dict[str, list[dict]] = {}
    ids: dict[str, dict] = {}
    for element in elements:
        by_tag.setdefault(element["tag"], []).append(element)
        attrs = element["attrs"]
        element_id = attrs.get("id")
        if element_id:
            if element_id in ids:
                errors.append(f"line {element['line']}: duplicate id={element_id!r}")
            ids[element_id] = element

    html_elements = by_tag.get("html", [])
    if len(html_elements) != 1 or not html_elements[0]["attrs"].get("lang"):
        errors.append("document must have one <html> element with a non-empty lang attribute")
    if len(by_tag.get("main", [])) != 1:
        errors.append("document must have exactly one <main> landmark")
    if len(by_tag.get("h1", [])) != 1:
        errors.append("document must have exactly one <h1>")
    for element in by_tag.get("a", []):
        attrs = element["attrs"]
        if attrs.get("target") == "_blank":
            accessible_name = (attrs.get("aria-label") or " ".join("".join(element["text"]).split())).lower()
            if "opens in a new tab" not in accessible_name:
                errors.append(
                    f"line {element['line']}: target=_blank link name must say it opens in a new tab"
                )
    required_copy = {
        "file-tool writes and deletes snapshot": "file-tool writes and deletes snapshot",
        "undo shell-effects limitation": "undo does not reverse arbitrary shell effects",
        "opt-in sandbox flag": "--sandbox",
        "default sandbox policy": "commands are not sandboxed by default",
        "provider context disclosure": "prompts and relevant context are sent to your configured llm provider",
        "telemetry distinction": "separate from telemetry",
    }
    normalized_source = " ".join(source.lower().split())
    for label, phrase in required_copy.items():
        if phrase not in normalized_source:
            errors.append(f"site copy is missing required disclosure: {label}")
    harness_link = any(
        element["tag"] == "a"
        and element["attrs"].get("href") == "https://github.com/dikaofcx/dcode/blob/main/examples/cases.json"
        and "examples/cases.json" in "".join(element["text"])
        for element in elements
    )
    if not harness_link:
        errors.append("scripted harness count must link to examples/cases.json")
    share_button = ids.get("share-page")
    if not share_button or share_button["tag"] != "button":
        errors.append("document must include a share button with id=share-page")

    meta_elements = by_tag.get("meta", [])

    def required_meta(attribute: str, key: str) -> str:
        matches = [element for element in meta_elements if element["attrs"].get(attribute) == key]
        if len(matches) != 1:
            errors.append(f"document must have exactly one <meta {attribute}={key!r}> (found {len(matches)})")
        if not matches:
            return ""
        value = (matches[0]["attrs"].get("content") or "").strip()
        if not value:
            errors.append(f"<meta {attribute}={key!r}> needs non-empty content")
        elif "{{stats." in value:
            errors.append(f"<meta {attribute}={key!r}> contains an unresolved project metric")
        return value

    description = required_meta("name", "description")
    if len(description) > 200:
        errors.append("meta description should be 200 characters or fewer")
    og = {
        key: required_meta("property", key)
        for key in (
            "og:title", "og:description", "og:type", "og:url", "og:site_name",
            "og:image", "og:image:secure_url", "og:image:type", "og:image:width",
            "og:image:height", "og:image:alt",
        )
    }
    twitter = {
        key: required_meta("name", key)
        for key in (
            "twitter:card", "twitter:title", "twitter:description", "twitter:image",
            "twitter:image:alt",
        )
    }
    if og["og:type"] and og["og:type"] != "website":
        errors.append("og:type must be website")
    if twitter["twitter:card"] and twitter["twitter:card"] != "summary_large_image":
        errors.append("twitter:card must be summary_large_image")
    for og_key, twitter_key in (
        ("og:title", "twitter:title"),
        ("og:description", "twitter:description"),
        ("og:image", "twitter:image"),
        ("og:image:alt", "twitter:image:alt"),
    ):
        if og[og_key] and twitter[twitter_key] and og[og_key] != twitter[twitter_key]:
            errors.append(f"{og_key} and {twitter_key} must match")

    canonical_links = [
        element for element in by_tag.get("link", [])
        if "canonical" in (element["attrs"].get("rel") or "").lower().split()
    ]
    if len(canonical_links) != 1:
        errors.append(f"document must have exactly one canonical URL (found {len(canonical_links)})")
    canonical = canonical_links[0]["attrs"].get("href", "").strip() if canonical_links else ""
    canonical_parts = urlsplit(canonical)
    if not canonical or canonical_parts.scheme not in {"http", "https"} or not canonical_parts.netloc:
        errors.append("canonical URL must be an absolute HTTP(S) URL")
    if og["og:url"] and og["og:url"] != canonical:
        errors.append("og:url must exactly match the canonical URL")
    if og["og:image"]:
        image_parts = urlsplit(og["og:image"])
        if image_parts.scheme not in {"http", "https"} or not image_parts.netloc:
            errors.append("og:image must be an absolute HTTP(S) URL")
        if og["og:image:secure_url"] != og["og:image"]:
            errors.append("og:image:secure_url must match og:image")
        if og["og:image:type"] != "image/png":
            errors.append("og:image:type must be image/png")
        base_path = canonical_parts.path.rstrip("/") + "/" if canonical_parts.path else "/"
        if (image_parts.scheme, image_parts.netloc) != (canonical_parts.scheme, canonical_parts.netloc):
            errors.append("og:image must use the same origin as the canonical URL")
        elif not image_parts.path.startswith(base_path):
            errors.append("og:image must be inside the canonical site's path")
        else:
            relative_image = unquote(image_parts.path[len(base_path):])
            image_path = (site_root / relative_image).resolve()
            try:
                image_path.relative_to(site_root.resolve())
            except ValueError:
                errors.append("og:image path escapes the site root")
            else:
                if not image_path.is_file():
                    errors.append(f"og:image points to missing local file: {relative_image}")
                else:
                    with image_path.open("rb") as image_file:
                        header = image_file.read(24)
                    if len(header) < 24 or header[:8] != b"\x89PNG\r\n\x1a\n" or header[12:16] != b"IHDR":
                        errors.append("og:image asset must be a valid PNG")
                    else:
                        width, height = struct.unpack(">II", header[16:24])
                        if og["og:image:width"] != str(width) or og["og:image:height"] != str(height):
                            errors.append(
                                "og:image width/height metadata must match the PNG asset "
                                f"({width}x{height})"
                            )

    for element in elements:
        tag, attrs = element["tag"], element["attrs"]
        line = element["line"]
        if tag == "img" and "alt" not in attrs:
            errors.append(f"line {line}: <img> is missing an alt attribute")
        if tag in {"button", "summary"}:
            label = attrs.get("aria-label") or " ".join("".join(element["text"]).split())
            if not label:
                errors.append(f"line {line}: <{tag}> has no accessible name")
        if tag == "a":
            if not attrs.get("href"):
                errors.append(f"line {line}: <a> is missing a non-empty href")
            label = attrs.get("aria-label") or " ".join("".join(element["text"]).split())
            if not label:
                errors.append(f"line {line}: <a> has no accessible name")
            if attrs.get("target") == "_blank":
                rel = set((attrs.get("rel") or "").lower().split())
                if not {"noopener", "noreferrer"}.intersection(rel):
                    errors.append(f"line {line}: target=_blank link should include rel=noopener or noreferrer")
        if attrs.get("role") == "img" and not (attrs.get("aria-label") or attrs.get("aria-labelledby")):
            errors.append(f"line {line}: role=img needs an accessible name")

        for name, value in attrs.items():
            if name in LOCAL_REFERENCE_ATTRIBUTES and value:
                if name == "href" and value.startswith("#"):
                    fragment = unquote(value[1:])
                    if fragment and fragment not in ids:
                        errors.append(f"line {line}: href references missing id #{fragment}")
                elif not (name == "href" and value.startswith("#")):
                    resolve_local_url(value, page, f"line {line} {name}", errors, site_root)
            elif name in ARIA_IDREF_ATTRIBUTES and value:
                for reference in value.split():
                    if reference not in ids:
                        errors.append(f"line {line}: {name} references missing id {reference!r}")
            elif name == "for" and value and value not in ids:
                errors.append(f"line {line}: for= references missing id {value!r}")
            elif name == "data-copy" and value:
                selector = value.strip()
                if selector.startswith("#") and selector[1:] not in ids:
                    errors.append(f"line {line}: data-copy references missing id {selector}")

    css_blocks = ["".join(element["text"]) for element in by_tag.get("style", [])]
    for css in css_blocks:
        errors.extend(f"CSS: {message}" for message in check_css_delimiters(css))
        for match in re.finditer(r"url\(\s*(['\"]?)(.*?)\1\s*\)", css, flags=re.IGNORECASE):
            resolve_local_url(match.group(2), page, "CSS url()", errors, site_root)

    node = shutil.which("node")
    if not node:
        errors.append("Node.js is required to syntax-check inline JavaScript")
    else:
        for index, element in enumerate(by_tag.get("script", []), start=1):
            script = "".join(element["text"])
            if not script.strip():
                continue
            with tempfile.NamedTemporaryFile("w", suffix=f"-inline-{index}.js", encoding="utf-8") as temp:
                temp.write(script)
                temp.flush()
                result = subprocess.run(
                    [node, "--check", temp.name], capture_output=True, text=True, check=False
                )
                if result.returncode:
                    details = (result.stderr or result.stdout).strip()
                    errors.append(f"inline script {index} has invalid JavaScript:\n{details}")
                if "navigator.share" in script and not result.returncode:
                    behavior = subprocess.run(
                        [node, str(ROOT / "scripts/test_site_share.js"), temp.name],
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    if behavior.returncode:
                        details = (behavior.stderr or behavior.stdout).strip()
                        errors.append(f"share behavior test failed:\n{details}")

    if errors:
        for message in errors:
            fail(message)
        print(f"Website checks failed with {len(errors)} issue(s).", file=sys.stderr)
        return 1

    print(
        "Website checks passed: HTML structure and a11y basics, social metadata and PNG preview, "
        "share behavior, local references, CSS delimiters, and inline JavaScript syntax."
    )
    return 0


def main() -> int:
    if len(sys.argv) > 2:
        print("usage: check_site.py [built-site-directory]", file=sys.stderr)
        return 2
    if len(sys.argv) == 2:
        return check(Path(sys.argv[1]))

    with tempfile.TemporaryDirectory(prefix="dcode-site-check-") as temp_dir:
        built_site = Path(temp_dir) / "site"
        try:
            build_site(built_site)
        except Exception as exc:  # Report builder errors through the same CI-friendly path.
            fail(f"site build failed: {exc}")
            return 1
        return check(built_site)


if __name__ == "__main__":
    raise SystemExit(main())
