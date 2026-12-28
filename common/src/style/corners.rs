//! Square or round corners in every style, over the style's own (#1741).
use super::{Cached, Style, read_file, save};
use std::io;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Corners {
    /// As the style has them.
    Style,
    Round,
    Square,
}

pub const CORNERS: [Corners; 3] = [Corners::Style, Corners::Round, Corners::Square];

static CORNER: Cached = Cached::new();

fn parse(text: Option<&str>) -> u8 {
    match text.map(str::trim) {
        Some("round") => 1,
        Some("square") => 2,
        _ => 0,
    }
}

/// The user's choice (corners.txt: round, square, or nothing for the style's own).
pub fn corners() -> Corners {
    CORNERS[CORNER.get(|| parse(read_file("corners.txt").as_deref())) as usize % CORNERS.len()]
}

pub fn set_corners(c: Corners) -> io::Result<()> {
    CORNER.set(c as u8);
    save("corners.txt", ["", "round", "square"][c as usize])
}

/// Whether `s` has square corners with the choice `c`. Windows 98 keeps its own: its bevels are drawn square.
pub(super) fn square_with(s: Style, c: Corners) -> bool {
    match c {
        _ if s == Style::Win98 => true,
        Corners::Style => s == Style::Terminal,
        Corners::Round => false,
        Corners::Square => true,
    }
}

#[cfg(test)]
mod tests {
    use super::super::ALL;
    use super::*;

    #[test]
    fn the_choice_goes_over_the_style_except_in_windows_98() {
        for s in ALL {
            assert_eq!(square_with(s, Corners::Style), matches!(s, Style::Terminal | Style::Win98), "{s:?}");
            assert_eq!(square_with(s, Corners::Round), s == Style::Win98, "{s:?}");
            assert!(square_with(s, Corners::Square), "{s:?}");
        }
    }

    #[test]
    fn the_file_is_read_and_anything_else_is_the_styles_own() {
        assert_eq!([parse(Some("round\r\n")), parse(Some(" square ")), parse(Some("")), parse(Some("oval")), parse(None)], [1, 2, 0, 0, 0]);
        assert!(CORNERS.iter().enumerate().all(|(i, &c)| c as usize == i));
    }
}
