//! rust-explorer: "Decrease space between items (compact view)" (#1786), Explorer's Folder Options switch.
//! The spacing numbers (DIP) of the folder window: rows of the details list, the gaps between icon cells and the rows of
//! the navigation pane. Normal spacing is the default: the theme's sizes of the apps.

use crate::ui::{S1, S3, S5};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use winrust_common::theme::{self, Element};

/// The folder windows show the compact spacing (set from the marker file at startup and by the View menu).
static COMPACT: AtomicBool = AtomicBool::new(false);

/// Compact spacing is on.
pub(crate) fn on() -> bool { COMPACT.load(Relaxed) }
/// Turns compact spacing on or off (the marker file is the caller's job).
pub(crate) fn set(on: bool) { COMPACT.store(on, Relaxed); }

/// Spacing of the folder window in DIP.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spacing {
    /// Details row pitch: the row card plus its margins.
    pub(crate) row: f32,
    /// Extra margin between two cells of the icon / thumbnail grid, across and down.
    pub(crate) grid_gap_x: f32,
    pub(crate) grid_gap_y: f32,
    /// Blank space under the two label lines of an icon cell.
    pub(crate) label_gap: f32,
    /// Navigation pane: a section heading, a folder row, a drive row (which also shows a usage bar), and where the
    /// drive's usage bar starts below its title line.
    pub(crate) nav_head: f32,
    pub(crate) nav_row: f32,
    pub(crate) nav_drive: f32,
    pub(crate) nav_bar: f32,
}

/// The spacing of the switch's position `compact`: tighter rows and gaps, while a row still holds its 16 px icon and a
/// line of text and a drive row still holds its bar and label.
pub(crate) fn metrics(compact: bool) -> Spacing {
    let look = theme::of(Element::Apps);
    let d = look.apps();
    if compact {
        Spacing {
            row: 28.0, grid_gap_x: look.get(S3), grid_gap_y: look.get(S1), label_gap: look.get(S1),
            nav_head: 24.0, nav_row: 26.0, nav_drive: 46.0, nav_bar: 24.0,
        }
    } else {
        Spacing {
            row: d.row, grid_gap_x: look.get(S5), grid_gap_y: look.get(S3), label_gap: look.get(S3),
            nav_head: d.side_head, nav_row: d.side_row, nav_drive: d.side_drive, nav_bar: d.side_bar_y,
        }
    }
}

/// The spacing in effect now.
pub(crate) fn cur() -> Spacing { metrics(on()) }

/// Held by the tests that switch the spacing or measure rows by it: they run at the same time.
#[cfg(test)]
pub(crate) static TESTING: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_tightens_every_spacing() {
        let (normal, compact) = (metrics(false), metrics(true));
        for (name, normal, compact) in [
            ("details row", normal.row, compact.row),
            ("grid gap x", normal.grid_gap_x, compact.grid_gap_x),
            ("grid gap y", normal.grid_gap_y, compact.grid_gap_y),
            ("label gap", normal.label_gap, compact.label_gap),
            ("nav heading", normal.nav_head, compact.nav_head),
            ("nav row", normal.nav_row, compact.nav_row),
            ("nav drive", normal.nav_drive, compact.nav_drive),
            ("nav bar", normal.nav_bar, compact.nav_bar),
        ] {
            assert!(compact < normal, "{name}: compact {compact} must be smaller than {normal}");
        }
    }

    #[test]
    fn compact_still_fits_icons_labels_and_the_drive_bar() {
        let (c, d) = (metrics(true), theme::of(Element::Apps).apps());
        let card = c.row - 2.0 * d.row_edge;
        assert!(card >= 22.0, "a details card holds a 16 px icon and a line of text: {card}");
        assert!(c.nav_row >= 24.0 && c.nav_head >= 20.0, "navigation rows stay clickable");
        assert!(c.nav_drive - (c.nav_bar + d.side_bar_h) >= 16.0, "a drive's usage label fits under its bar");
        assert!(c.nav_bar >= c.nav_row - 4.0, "the bar stays below a normal row's title line");
    }
}
