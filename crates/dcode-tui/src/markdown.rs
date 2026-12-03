use ratatui::prelude::*;
use ratatui::text::{Line, Span};

/// Tiny markdown → styled lines renderer. Covers what an agent actually emits:
/// headings, fenced+inline code, bold/italic, links, lists, quotes, tables, rules.
pub fn render(text: &str) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let mut code_fence_len = None;

    for raw in text.lines() {
        let line = raw.trim_end();
        if let Some(fence_len) = code_fence_len {
            if is_closing_fence(line, fence_len) {
                out.push(Line::from(Span::styled(
                    "└─",
                    Style::new().fg(Color::DarkGray),
                )));
                code_fence_len = None;
                continue;
            }
            out.push(Line::from(Span::styled(
                format!("│ {line}"),
                Style::new().fg(Color::Gray).bg(Color::Rgb(26, 26, 32)),
            )));
            continue;
        }
        if let Some((fence_len, lang)) = opening_fence(line) {
            code_fence_len = Some(fence_len);
            out.push(Line::from(Span::styled(
                format!("┌─ {lang}"),
                Style::new().fg(Color::DarkGray),
            )));
            continue;
        }
        if line.trim().is_empty() {
            out.push(Line::from(""));
            continue;
        }
        if is_horizontal_rule(line) {
            out.push(Line::from(Span::styled(
                "─".repeat(40),
                Style::new().fg(Color::DarkGray),
            )));
            continue;
        }

        let hashes = line.bytes().take_while(|b| *b == b'#').count();
        if hashes > 0 && hashes <= 6 && line.as_bytes().get(hashes) == Some(&b' ') {
            let style = match hashes {
                1 => Style::new().fg(Color::Cyan).bold(),
                2 => Style::new().fg(Color::LightBlue).bold(),
                _ => Style::new().fg(Color::LightMagenta).bold(),
            };
            let spans: Vec<Span<'static>> = inline(&line[hashes + 1..])
                .into_iter()
                .map(|s| Span::styled(s.content, s.style.patch(style)))
                .collect();
            out.push(Line::from(spans));
            continue;
        }

        if let Some(rest) = line.strip_prefix("> ") {
            let mut spans = vec![Span::styled("▎ ", Style::new().fg(Color::DarkGray))];
            spans.extend(inline(rest).into_iter().map(|s| {
                Span::styled(
                    s.content,
                    s.style.patch(Style::new().fg(Color::Gray).italic()),
                )
            }));
            out.push(Line::from(spans));
            continue;
        }

        let mut indent = 0;
        while line.as_bytes().get(indent) == Some(&b' ') {
            indent += 1;
        }
        let body = &line[indent..];
        let bullet = if body.starts_with("- ") || body.starts_with("* ") {
            Some(("• ".to_string(), &body[2..]))
        } else {
            let digits = body.bytes().take_while(u8::is_ascii_digit).count();
            let whitespace_after_marker = body
                .as_bytes()
                .get(digits + 1)
                .is_none_or(u8::is_ascii_whitespace);
            if digits > 0 && body.as_bytes().get(digits) == Some(&b'.') && whitespace_after_marker {
                Some((format!("{}. ", &body[..digits]), &body[digits + 1..]))
            } else {
                None
            }
        };
        if let Some((marker, rest)) = bullet {
            let mut spans = vec![Span::styled(
                format!("{}{}", " ".repeat(indent), marker),
                Style::new().fg(Color::LightCyan),
            )];
            spans.extend(inline(rest.trim_start()));
            out.push(Line::from(spans));
            continue;
        }

        out.push(Line::from(inline(line)));
    }
    if code_fence_len.is_some() {
        out.push(Line::from(Span::styled(
            "└─",
            Style::new().fg(Color::DarkGray),
        )));
    }
    out
}

fn opening_fence(line: &str) -> Option<(usize, &str)> {
    let indent = line.bytes().take_while(|byte| *byte == b' ').count();
    if indent > 3 {
        return None;
    }
    let content = &line[indent..];
    let fence_len = content.bytes().take_while(|byte| *byte == b'`').count();
    if fence_len < 3 || content[fence_len..].contains('`') {
        return None;
    }
    Some((fence_len, &content[fence_len..]))
}

fn is_closing_fence(line: &str, opening_len: usize) -> bool {
    let indent = line.bytes().take_while(|byte| *byte == b' ').count();
    if indent > 3 {
        return false;
    }
    let content = &line[indent..];
    let fence_len = content.bytes().take_while(|byte| *byte == b'`').count();
    fence_len >= opening_len && content[fence_len..].trim().is_empty()
}

fn is_horizontal_rule(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.len() >= 3 && trimmed.bytes().all(|byte| byte == b'-')
}

fn link_destination_end(text: &str, start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut escaped = false;
    for (offset, ch) in text[start..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '(' => depth += 1,
            ')' if depth == 0 => return Some(start + offset),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

fn unescape_link_destination(destination: &str) -> String {
    let mut chars = destination.chars();
    let mut output = String::with_capacity(destination.len());
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some(next) if next.is_ascii_punctuation() => output.push(next),
                Some(next) => {
                    output.push('\\');
                    output.push(next);
                }
                None => output.push('\\'),
            }
        } else {
            output.push(ch);
        }
    }
    output
}

fn inline(text: &str) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut buffer = String::new();
    let mut bold = false;
    let mut italic = false;
    let mut code = false;
    let bytes = text.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if code {
            if bytes[i] == b'`' {
                flush(&mut spans, &mut buffer, inline_style(bold, italic, true));
                code = false;
                i += 1;
                continue;
            }
            let ch = text[i..].chars().next().unwrap();
            buffer.push(ch);
            i += ch.len_utf8();
            continue;
        }

        if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'*') {
            if bold || text[i + 2..].contains("**") {
                flush(&mut spans, &mut buffer, inline_style(bold, italic, false));
                bold = !bold;
                i += 2;
                continue;
            }
            buffer.push_str("**");
            i += 2;
            continue;
        }
        if bytes[i] == b'*'
            && bytes.get(i + 1) != Some(&b'*')
            && (italic || text[i + 1..].contains('*'))
        {
            flush(&mut spans, &mut buffer, inline_style(bold, italic, false));
            italic = !italic;
            i += 1;
            continue;
        }
        if bytes[i] == b'`' && text[i + 1..].contains('`') {
            flush(&mut spans, &mut buffer, inline_style(bold, italic, false));
            code = true;
            i += 1;
            continue;
        }
        if bytes[i] == b'[' {
            if let Some(close) = text[i + 1..].find("](") {
                let label_start = i + 1;
                let label_end = i + 1 + close;
                let url_start = label_end + 2;
                if let Some(end) = link_destination_end(text, url_start) {
                    flush(&mut spans, &mut buffer, inline_style(bold, italic, false));
                    spans.push(Span::styled(
                        text[label_start..label_end].to_string(),
                        Style::new().fg(Color::LightBlue).underlined(),
                    ));
                    let destination = unescape_link_destination(&text[url_start..end]);
                    spans.push(Span::raw(format!(" <{destination}>")));
                    i = end + 1;
                    continue;
                }
            }
        }

        let ch = text[i..].chars().next().unwrap();
        buffer.push(ch);
        i += ch.len_utf8();
    }
    flush(&mut spans, &mut buffer, inline_style(bold, italic, code));
    spans
}

fn inline_style(bold: bool, italic: bool, code: bool) -> Style {
    let mut style = Style::new();
    if code {
        style = style.fg(Color::Yellow).bg(Color::Rgb(40, 38, 30));
    }
    if bold {
        style = style.add_modifier(Modifier::BOLD);
    }
    if italic {
        style = style.add_modifier(Modifier::ITALIC);
    }
    style
}

fn flush(spans: &mut Vec<Span<'static>>, buffer: &mut String, style: Style) {
    if !buffer.is_empty() {
        spans.push(Span::styled(std::mem::take(buffer), style));
    }
}

#[cfg(test)]
mod tests {
    use super::{inline, render};
    use ratatui::prelude::{Color, Modifier};

    fn text(spans: &[ratatui::text::Span<'static>]) -> String {
        spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>()
    }

    #[test]
    fn bold_and_italic_close_without_leaking_styles() {
        let spans = inline("**bold** and *italic*");
        assert_eq!(text(&spans), "bold and italic");
        assert!(spans[0].style.add_modifier.contains(Modifier::BOLD));
        assert!(!spans[0].style.add_modifier.contains(Modifier::ITALIC));
        assert_eq!(spans[1].content, " and ");
        assert!(!spans[1].style.add_modifier.contains(Modifier::BOLD));
        assert!(!spans[1].style.add_modifier.contains(Modifier::ITALIC));
        assert!(spans[2].style.add_modifier.contains(Modifier::ITALIC));
        assert!(!spans[2].style.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn unmatched_emphasis_markers_remain_visible() {
        let spans = inline("**unclosed and *literal");
        assert_eq!(text(&spans), "**unclosed and *literal");
    }

    #[test]
    fn decimal_prose_is_not_rendered_as_an_ordered_list() {
        let prose = render("3.14 is pi");
        assert_eq!(text(&prose[0].spans), "3.14 is pi");

        let item = render("3. item");
        assert_eq!(text(&item[0].spans), "3. item");
        assert_eq!(item[0].spans[0].content, "3. ");
        assert_eq!(item[0].spans[0].style.fg, Some(Color::LightCyan));
    }

    #[test]
    fn horizontal_rule_does_not_swallow_hyphen_prefixed_text() {
        let prose = render("---x");
        assert_eq!(text(&prose[0].spans), "---x");
        assert_eq!(text(&render("---")[0].spans), "─".repeat(40));
    }

    #[test]
    fn code_fence_closes_only_on_a_bare_matching_fence() {
        let rendered = render("```text\n```note\nstill inside\n```\nafter");
        let lines: Vec<String> = rendered.iter().map(|line| text(&line.spans)).collect();
        assert_eq!(
            lines,
            ["┌─ text", "│ ```note", "│ still inside", "└─", "after"]
        );
    }

    #[test]
    fn plain_text_pipes_are_not_replaced_with_box_drawing_glyphs() {
        let rendered = render("echo value | grep value");
        assert_eq!(text(&rendered[0].spans), "echo value | grep value");
    }

    #[test]
    fn markdown_links_decode_backslash_escaped_destination_punctuation() {
        let rendered = render(r"[guide](https://example.com/a\(b\))");
        assert_eq!(text(&rendered[0].spans), "guide <https://example.com/a(b)>");
    }

    #[test]
    fn markdown_links_keep_balanced_parentheses_in_the_destination() {
        let rendered = render("[guide](https://example.com/a_(b))");
        assert_eq!(
            text(&rendered[0].spans),
            "guide <https://example.com/a_(b)>"
        );
    }
}
