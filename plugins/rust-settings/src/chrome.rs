//! rust-settings: the thin thumb the page is scrolled by.

use super::*;

/// The client height in logical px: one step of Page Up / Page Down.
pub(super) fn page_height(ch: i32, dpi: i32) -> i32 {
    (ch * 96 / dpi.max(1) - HEAD).max(1)
}

/// The thumb (device px) for a view scrolled by `scroll` of `max` (logical px); None when everything fits.
fn thumb(scroll: i32, max: i32, cw: i32, ch: i32, dpi: i32) -> Option<RECT> {
    let p = |v: i32| v * dpi / 96;
    let (top, len) = (p(HEAD + 6), ch - p(HEAD + 12));
    if max <= 0 || len <= p(40) {
        return None;
    }
    let page = page_height(ch, dpi);
    let h = ((len as i64 * page as i64 / (page + max) as i64) as i32).max(p(36));
    let y = top + ((len - h) as i64 * scroll.clamp(0, max) as i64 / max as i64) as i32;
    Some(RECT { left: cw - p(9), top: y, right: cw - p(4), bottom: y + h })
}

pub(super) fn thumb_rect(a: &App, cw: i32, ch: i32) -> Option<RECT> {
    thumb(a.scroll, view_max(a, cw, ch), cw, ch, a.dpi)
}

/// Whether (x, y) is on the strip the thumb runs in.
pub(super) fn on_track(a: &App, cw: i32, x: i32, y: i32) -> bool {
    x >= cw - 13 * a.dpi / 96 && y >= HEAD * a.dpi / 96
}

/// A press on the strip: grabs the thumb, or turns a page towards the pointer. False when there is nothing to scroll.
pub(super) fn press_track(a: &mut App, cw: i32, ch: i32, y: i32) -> bool {
    let Some(r) = thumb_rect(a, cw, ch) else { return false };
    if y >= r.top && y < r.bottom {
        a.thumb = Some(y - r.top);
    } else {
        let by = page_height(ch, a.dpi) * if y < r.top { -1 } else { 1 };
        a.scroll = (a.scroll + by).clamp(0, view_max(a, cw, ch));
    }
    true
}

/// The held thumb follows the pointer.
pub(super) fn drag_thumb(a: &mut App, cw: i32, ch: i32, y: i32) {
    let (max, Some(grab)) = (view_max(a, cw, ch), a.thumb) else { return };
    let Some(r) = thumb(0, max, cw, ch, a.dpi) else { return };
    let run = (ch - 12 * a.dpi / 96 - HEAD * a.dpi / 96 - (r.bottom - r.top)).max(1);
    a.scroll = ((y - grab - r.top) as i64 * max as i64 / run as i64).clamp(0, max as i64) as i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(rows: usize, dpi: i32) -> App {
        let mut pages: Vec<Page> = (0..PAGE_KEYS.len()).map(|_| Page { title: String::new(), rows: Vec::new() }).collect();
        pages[0].rows = (0..rows).map(|i| Row::Info(i.to_string(), String::new())).collect();
        App { pages, dpi, ..App::default() }
    }

    #[test]
    fn the_thumb_runs_the_whole_strip_and_a_long_page_is_dragged_to_its_end() {
        for dpi in [96, 120, 144, 192] {
            let (cw, ch) = (1010 * dpi / 96, 720 * dpi / 96);
            assert!(thumb_rect(&app(3, dpi), cw, ch).is_none(), "a page that fits has no thumb");
            for rows in [20, 1500] {
                let mut a = app(rows, dpi);
                let max = view_max(&a, cw, ch);
                let first = thumb_rect(&a, cw, ch).unwrap();
                assert!(first.top >= HEAD * dpi / 96);
                assert!(press_track(&mut a, cw, ch, first.top + 2));
                drag_thumb(&mut a, cw, ch, ch * 2);
                assert_eq!(a.scroll, max);
                assert!(thumb_rect(&a, cw, ch).unwrap().bottom <= ch);
                drag_thumb(&mut a, cw, ch, -50);
                assert_eq!(a.scroll, 0);
            }
        }
    }

    #[test]
    fn a_press_beside_the_thumb_turns_one_page() {
        let mut a = app(100, 96);
        assert!(press_track(&mut a, 1010, 720, 700));
        assert_eq!((a.scroll, a.thumb), (720 - HEAD, None));
        assert!(press_track(&mut a, 1010, 720, HEAD + 7));
        assert_eq!(a.scroll, 0);
    }
}
