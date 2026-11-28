use ratatui::prelude::*;
use ratatui::text::{Line, Span};

/// Tiny markdown → styled lines renderer. Covers what an agent actually emits:
/// headings, fenced+inline code, bold/italic, links, lists, quotes, tables, rules.
pub fn render(text: &str) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let mut in_code = false;

    for raw in text.lines() {
        let line = raw.trim_end();
        if let Some(lang) = line.strip_prefix("```") {
            if in_code {
                out.push(Line::from(Span::styled(
                    "└─",
                    Style::new().fg(Color::DarkGray),
                )));
                in_code = false;
            } else {
                in_code = true;
                out.push(Line::from(Span::styled(
                    format!("┌─ {}", lang),
                    Style::new().fg(Color::DarkGray),
                )));
            }
            continue;
        }
        if in_code {
            out.push(Line::from(Span::styled(
                format!("│ {line}"),
                Style::new().fg(Color::Gray).bg(Color::Rgb(26, 26, 32)),
            )));
            continue;
        }
        if line.trim().is_empty() {
            out.push(Line::from(""));
            continue;
        }
        if line.trim_start().starts_with("---") && line.trim().len() <= 4 {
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
            if digits > 0 && body.as_bytes().get(digits) == Some(&b'.') {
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
    if in_code {
        out.push(Line::from(Span::styled(
            "└─",
            Style::new().fg(Color::DarkGray),
        )));
    }
    out
}

fn inline(text: &str) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut buffer = String::new();
    let mut style = Style::new();
    let bytes = text.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'*') {
            if let Some(_end) = text[i + 2..].find("**") {
                flush(&mut spans, &mut buffer, style);
                style = style.add_modifier(Modifier::BOLD);
                i += 2;
                continue;
            }
        }
        if bytes[i] == b'*' {
            if let Some(_end) = text[i + 1..].find('*') {
                flush(&mut spans, &mut buffer, style);
                style = style.add_modifier(Modifier::ITALIC);
                i += 1;
                continue;
            }
        }
        if bytes[i] == b'`' {
            if let Some(_end) = text[i + 1..].find('`') {
                flush(&mut spans, &mut buffer, style);
                style = Style::new().fg(Color::Yellow).bg(Color::Rgb(40, 38, 30));
                i += 1;
                continue;
            }
        }
        if bytes[i] == b'[' {
            if let Some(close) = text[i + 1..].find("](") {
                let label_start = i + 1;
                let label_end = i + 1 + close;
                let url_start = label_end + 2;
                if let Some(end) = text[url_start..].find(')') {
                    flush(&mut spans, &mut buffer, style);
                    spans.push(Span::styled(
                        text[label_start..label_end].to_string(),
                        Style::new().fg(Color::LightBlue).underlined(),
                    ));
                    i = url_start + end + 1;
                    continue;
                }
            }
        }
        if bytes[i] == b'|' {
            flush(&mut spans, &mut buffer, style);
            spans.push(Span::styled("│", Style::new().fg(Color::DarkGray)));
            i += 1;
            continue;
        }
        if matches!(bytes[i], b'*' | b'`') && style != Style::new() {
            flush(&mut spans, &mut buffer, style);
            style = Style::new();
            i += 1;
            continue;
        }

        let ch = text[i..].chars().next().unwrap();
        buffer.push(ch);
        i += ch.len_utf8();
    }
    flush(&mut spans, &mut buffer, style);
    spans
}

fn flush(spans: &mut Vec<Span<'static>>, buffer: &mut String, style: Style) {
    if !buffer.is_empty() {
        spans.push(Span::styled(std::mem::take(buffer), style));
    }
}
