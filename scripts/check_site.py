#!/usr/bin/env python3
"""Lightweight, dependency-free checks for the static dcode website."""
from __future__ import annotations

import re
import shutil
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

    if errors:
        for message in errors:
            fail(message)
        print(f"Website checks failed with {len(errors)} issue(s).", file=sys.stderr)
        return 1

    print(
        "Website checks passed: HTML structure and a11y basics, local references, "
        "CSS delimiters, and inline JavaScript syntax."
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
