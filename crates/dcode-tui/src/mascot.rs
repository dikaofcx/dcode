use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

const MARK: [&str; 5] = ["██████ ", "██   ██", "██   ██", "██   ██", "██████ "];

pub(super) fn lines() -> Vec<Line<'static>> {
    MARK.iter()
        .map(|row| {
            Line::from(Span::styled(
                (*row).to_string(),
                Style::new()
                    .fg(Color::Rgb(99, 161, 255))
                    .add_modifier(Modifier::BOLD),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{lines, MARK};

    #[test]
    fn mark_is_a_compact_distinctive_d() {
        let rendered = lines();
        assert_eq!(rendered.len(), 5);
        assert!(rendered.iter().all(|line| line.width() == 7));
        assert_eq!(MARK[0], "██████ ");
        assert_eq!(MARK[1], "██   ██");
    }
}
