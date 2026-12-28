//! rust-settings: drawing the window: colours, shapes, text and where things are.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

pub(super) fn theme() -> Theme {
    use winrust_common::style as st;
    let (p, card) = (st::pal(), st::card());
    let up = |t: f32| mix(p.bg, p.text, t);
    Theme { bg: p.bg, card, sep: up(0.1), hover: mix(card, p.text, 0.045), accent: p.accent, on_accent: st::on_accent(), fg: p.text, dim: p.dim, off: up(0.2), glass: glass::use_aurora(st::style(), glass::aurora_enabled()), light: st::style().light() }
}

/// Fills `r` in the family's shape: a corner `d` wide at most (0: square), never more than the family's control corner.
pub(super) unsafe fn shape(dc: HDC, r: RECT, color: u32, d: i32) {
    unsafe { winrust_common::look::chamfer(dc, r, color, glass::corner(d, r.bottom - r.top)) };
}

pub(super) unsafe fn text(dc: HDC, font: isize, s: &str, r: RECT, color: u32, flags: u32) {
    unsafe {
        SelectObject(dc, font as _);
        SetBkMode(dc, TRANSPARENT as _);
        winrust_common::dwrite::draw_text(dc, s, r, color, flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
    }
}

/// Draws a row label, optionally stacked with a muted subtitle inside the row.
pub(super) fn row_label(ink: &mut Ink, label: &str, hint: Option<&str>, r: RECT, lr: RECT, fg: u32, dim: u32, p: &dyn Fn(i32) -> i32) {
    if let Some(h) = hint.filter(|s| !s.is_empty()) {
        ink.body(ink.d.body, label, RECT { top: r.top + p(7), bottom: r.top + p(29), ..lr }, fg, DT_LEFT);
        ink.body(ink.d.label, h, RECT { top: r.top + p(27), bottom: r.bottom - p(7), ..lr }, dim, DT_LEFT);
    } else {
        ink.body(ink.d.body, label, lr, fg, DT_LEFT);
    }
}

/// Width of one line of `s` in `font` (device px).
pub(super) unsafe fn text_width(dc: HDC, font: isize, s: &str) -> i32 {
    unsafe {
        SelectObject(dc, font as _);
        winrust_common::dwrite::measure_text(dc, s, 0, DT_SINGLELINE | DT_NOPREFIX).0
    }
}

pub(crate) fn inset(r: RECT, n: i32) -> RECT {
    RECT { left: r.left + n, top: r.top + n, right: r.right - n, bottom: r.bottom - n }
}

/// Left and right edge of the content column (device px): at most `COL_MAX` wide, centred in the space beside the sidebar.
pub(super) fn col(cw: i32, dpi: i32) -> (i32, i32) {
    let p = |v: i32| v * dpi / 96;
    let avail = (cw - p(SIDE)).max(0);
    let w = (avail - p(48)).min(p(COL_MAX)).max(avail.min(p(200)));
    let l = p(SIDE) + (avail - w) / 2;
    (l, l + w)
}

/// Only a page inside a page (a view of Security) needs a way back: the sidebar leads everywhere else.
pub(super) fn show_back(a: &App) -> bool {
    !a.home && ((a.page == SECURITY_PAGE && !security::is_home()) || (a.page == TOPBAR_PAGE && !topbar_opts::is_home()))
}

pub(super) fn back_rect(cw: i32, dpi: i32) -> RECT {
    let p = |v: i32| v * dpi / 96;
    let l = col(cw, dpi).0;
    RECT { left: l - p(4), top: p(30), right: l + p(32), bottom: p(66) }
}

/// Left and right end of a row's slider for a client width `cw`.
pub(super) fn track(cw: i32, dpi: i32) -> (i32, i32) {
    let p = |v: i32| v * dpi / 96;
    let (l, r) = col(cw, dpi);
    (r - p(24) - p(240).min((r - l) / 2), r - p(24))
}

/// The volume (0..=1) a click or drag at `x` means.
pub(super) fn slider_value(x: i32, l: i32, r: i32) -> f32 {
    (((x - l) as f32 / (r - l).max(1) as f32).clamp(0.0, 1.0) * 100.0).round() / 100.0
}

/// Fits the displays into `bx`, with room around them to drag a display to the other side.
pub(super) fn arr_map(mons: &[display::Mon], bx: RECT) -> Map {
    let l = mons.iter().map(|m| m.x).min().unwrap_or(0);
    let t = mons.iter().map(|m| m.y).min().unwrap_or(0);
    let r = mons.iter().map(|m| m.x + m.w).max().unwrap_or(1);
    let b = mons.iter().map(|m| m.y + m.h).max().unwrap_or(1);
    let (w, h) = (((r - l) as f32 * 1.8).max(1.0), ((b - t) as f32 * 1.8).max(1.0));
    let s = ((bx.right - bx.left) as f32 / w).min((bx.bottom - bx.top) as f32 / h).max(0.0001);
    Map { s, cx: (l + r) as f32 / 2.0, cy: (t + b) as f32 / 2.0, ox: (bx.left + bx.right) as f32 / 2.0, oy: (bx.top + bx.bottom) as f32 / 2.0 }
}

/// The picture's rectangle on screen (device px), from the page's first arrangement slot.
pub(super) fn arr_box(a: &App, cw: i32) -> Option<RECT> {
    let p = |v: i32| (v as f64 * (a.dpi as f64 / 96.0)) as i32;
    let rows = &a.pages.get(a.page)?.rows;
    let i = rows.iter().position(|r| matches!(r, Row::Arrange(0)))?;
    let (cl, cr) = col(cw, a.dpi);
    let top = p(ROWS_TOP + row_top(rows, i) - a.scroll);
    Some(RECT { left: cl + p(16), top: top + p(10), right: cr - p(16), bottom: top + p(row_h() * 4) - p(10) })
}

/// The client area under the caption and inside the border, from (0, 0): where the pages are laid out.
pub(super) fn content_size(hwnd: HWND) -> RECT {
    let c = caption::content(hwnd);
    RECT { left: 0, top: 0, right: c.right - c.left, bottom: c.bottom - c.top }
}

/// An edit box over the content at `e`, in the client area.
pub(super) unsafe fn place_edit(hwnd: HWND, ed: HWND, e: RECT) {
    let c = caption::content(hwnd);
    unsafe { MoveWindow(ed, e.left + c.left, e.top + c.top, e.right - e.left, e.bottom - e.top, 1) };
}

/// (Re)creates the fonts when the family's face differs from the one in use: its body face for the text, its head face for
/// the page title and the section headers. 0 body, 1 page title, 2 icons, 3 small text, 4 section headers, 5 small icons.
pub(super) fn refresh_fonts() {
    let face = winrust_common::look::ui_face();
    APP.with_borrow_mut(|a| {
        if a.fonts[0] != 0 && a.face == face {
            return;
        }
        let font = |h: f32, w: i32, face: &str| unsafe { CreateFontW(-((h * a.dpi as f32 / USER_DEFAULT_SCREEN_DPI as f32).round() as i32), 0, 0, 0, w, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, wide(face).as_ptr()) as isize };
        let ((head, weight), icons) = (winrust_common::look::head_face(), winrust_common::style::icon_face());
        let d = dims();
        let new = [font(d.body, FW_NORMAL as i32, face), font(d.headline, weight, head), font(d.glyph, FW_NORMAL as i32, icons), font(d.label, FW_NORMAL as i32, face), font(d.detail, weight.max(FW_MEDIUM as i32), head), font(d.detail, FW_NORMAL as i32, icons)];
        for f in a.fonts.into_iter().filter(|&f| f != 0) {
            unsafe { DeleteObject(f as _) };
        }
        (a.fonts, a.face) = (new, face);
    });
}

/// The floating bar at the bottom of the content column and, inside it, the text field of a prompt (device px).
pub(super) fn bar(cw: i32, ch: i32, dpi: i32) -> (RECT, RECT) {
    let p = |v: i32| v * dpi / 96;
    let (cl, cr) = col(cw, dpi);
    let w = (cr - cl).min(p(620));
    let l = cl + (cr - cl - w) / 2;
    let r = RECT { left: l, top: ch - p(steps(&[S7, S4, S7, S4, S5, S1])), right: l + w, bottom: ch - p(steps(&[S7])) };
    let e = RECT { left: r.left + w * 11 / 20, top: r.top + p(steps(&[S5])), right: r.right - p(steps(&[S5])), bottom: r.bottom - p(steps(&[S5])) };
    (r, e)
}
mod cache;
mod ink;
mod menu_ui;
mod paint;
mod popups;
mod rows;
mod values;
mod video;

pub(super) use cache::clear_caches;
#[cfg(test)]
pub(super) use cache::scaled_wallpaper;
pub(super) use ink::Ink;
pub(super) use menu_ui::{menu_row, paint_detail, paint_item};
pub(super) use paint::{invalidate_sidebar, paint};
pub(super) use values::stale;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_content_column_stays_beside_the_sidebar_at_every_scale() {
        for dpi in [96, 120, 144, 192] {
            for w in [680, 940, 1010, 2200] {
                let (l, r) = col(w * dpi / 96, dpi);
                assert!(l >= SIDE * dpi / 96 && r <= w * dpi / 96 && r > l && r - l <= COL_MAX * dpi / 96);
                let (tl, tr) = track(w * dpi / 96, dpi);
                assert!(l < tl && tl < tr && tr < r);
            }
        }
    }
}
