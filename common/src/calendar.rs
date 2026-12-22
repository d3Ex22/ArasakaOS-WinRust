//! Calendar arithmetic for the date panels: months, weekdays and a month's grid.

/// Days in a week, and the rows a month's grid takes at most.
pub const WEEK: u32 = 7;
pub const WEEKS: u32 = 6;

pub fn days_in(y: i32, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// 0 for Monday.
pub fn weekday(y: i32, m: u32, d: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if m < 3 { y - 1 } else { y };
    ((y + y / 4 - y / 100 + y / 400 + T[m as usize - 1] + d as i32 + 6) % 7) as u32
}

/// Saturday or Sunday, for column `col` of a grid that starts on weekday `first`.
pub fn weekend(first: u32, col: u32) -> bool {
    (first + col) % WEEK >= 5
}

/// The month `by` months from (`y`, `m`).
pub fn shifted((y, m): (i32, u32), by: i32) -> (i32, u32) {
    let k = y * 12 + m as i32 - 1 + by;
    (k.div_euclid(12), k.rem_euclid(12) as u32 + 1)
}

/// The grid place of a day: its column counted from the region's first weekday, and its row.
pub fn cell_of(y: i32, m: u32, d: u32, first: u32) -> (u32, u32) {
    let lead = (weekday(y, m, 1) + WEEK - first) % WEEK;
    let slot = lead + d - 1;
    (slot % WEEK, slot / WEEK)
}

/// A span of milliseconds as hours and minutes.
pub fn hours(ms: u64) -> String {
    let m = ms / 60_000;
    format!("{} h {:02}", m / 60, m % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_dates() {
        assert_eq!(weekday(2026, 12, 7), 0);
        assert_eq!(weekday(2024, 2, 29), 3);
        assert_eq!(weekday(2027, 1, 3), 6);
        assert_eq!(days_in(2024, 2), 29);
        assert_eq!(days_in(2100, 2), 28);
        assert_eq!(days_in(2026, 11), 30);
        assert_eq!(shifted((2026, 12), 1), (2027, 1));
        assert_eq!(shifted((2026, 1), -1), (2025, 12));
        // December 2026 starts on a Tuesday: second column from Monday, third from Sunday
        assert_eq!(cell_of(2026, 12, 1, 0), (1, 0));
        assert_eq!(cell_of(2026, 12, 1, 6), (2, 0));
        assert_eq!(cell_of(2026, 12, 31, 0), (3, 4));
        assert!(weekend(0, 5) && weekend(6, 0) && !weekend(6, 1));
    }

    #[test]
    fn hours_and_minutes() {
        assert_eq!(hours(0), "0 h 00");
        assert_eq!(hours((3 * 60 + 12) * 60_000 + 59_999), "3 h 12");
        assert_eq!(hours(75 * 3_600_000), "75 h 00");
    }
}
