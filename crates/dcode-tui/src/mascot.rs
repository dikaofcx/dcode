use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

// 20×24 pixels sampled from the Dcode mascot; each terminal cell draws two pixels.
const PIXELS: [&str; 24] = [
    "....BBBBBBBBBBB.....",
    "..BBBAAAAAAAAAB.....",
    "..BBBAAAAAAAAAB.....",
    "..BBBAACCCAAAAAB....",
    "..BBBAAAAAAAAAAAB...",
    "..BBBAAAAAAAAAAAB...",
    "..BBBAAAAAAAAAAAB...",
    "..BBBAAAADAADDAAB...",
    "..BBBAAAAEAAEEAAB...",
    "CBBBBACAAAAAAACABBBC",
    "CBBBBACAAAAAAACABBBC",
    "..BBBAAAADDADDDAB...",
    "..BBBAAAAADDDDAAB...",
    "..BBBAAAAAAAAAAAB...",
    "..BBBAAAAAAAAAAAB...",
    "..BBBAAAAAAAAAAB....",
    "..BBBAAAAAAAAAB.....",
    "....BBBBBBBBBBB.....",
    "....BBBBBBBBBBB.....",
    ".......BB...BB......",
    ".......AA...AA......",
    "......BBB...BBB.....",
    "......BBB...BBB.....",
    "......BBB...BBB.....",
];

const PALETTE: [Color; 5] = [
    Color::Rgb(58, 72, 91),    // graphite-metal body
    Color::Rgb(15, 24, 39),    // deep-navy outline and limbs
    Color::Rgb(50, 143, 255),  // Dcode-blue accents
    Color::Rgb(54, 222, 101),  // bright-green eyes and smile
    Color::Rgb(108, 197, 255), // blue eye highlights
];

fn color(index: u8) -> Option<Color> {
    let index = match index {
        b'A'..=b'E' => (index - b'A') as usize,
        _ => return None,
    };
    PALETTE.get(index).copied()
}

pub(super) fn lines() -> Vec<Line<'static>> {
    PIXELS
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let top = pair[0].as_bytes();
            let bottom = pair[1].as_bytes();
            let spans: Vec<Span<'static>> = (0..top.len())
                .map(|x| match (color(top[x]), color(bottom[x])) {
                    (None, None) => Span::raw(" "),
                    (Some(fg), None) => Span::styled("▀", Style::new().fg(fg).bg(Color::Reset)),
                    (None, Some(fg)) => Span::styled("▄", Style::new().fg(fg).bg(Color::Reset)),
                    (Some(fg), Some(bg)) if fg == bg => Span::styled("█", Style::new().fg(fg)),
                    (Some(fg), Some(bg)) => Span::styled("▀", Style::new().fg(fg).bg(bg)),
                })
                .collect();
            Line::from(spans)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{lines, PIXELS};

    #[test]
    fn sprite_fits_compact_terminal_dimensions() {
        let lines = lines();
        assert_eq!(lines.len(), 12);
        assert!(lines.iter().all(|line| line.width() == 20));
        assert!(PIXELS.iter().all(|row| row.len() == 20));
    }

    #[test]
    fn sprite_has_dcode_robot_arms_face_and_legs() {
        assert_eq!(PIXELS[0], "....BBBBBBBBBBB.....");
        assert!(PIXELS[7].contains("D"));
        assert!(PIXELS[8].contains("E"));
        assert_eq!(PIXELS[9].as_bytes()[0], b'C');
        assert_eq!(PIXELS[9].as_bytes()[19], b'C');
        assert_eq!(PIXELS[20], ".......AA...AA......");
    }
}
