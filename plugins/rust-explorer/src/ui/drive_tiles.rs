//! This PC in the icon views: a drive is a tile with its icon, name, usage bar and free space, in every size Ctrl+wheel steps
//! through, as in Explorer. The list view knows a tile as one big (empty) picture plus the label's line, so its own hit
//! test, keyboard and scrolling work on whole tiles; the tile itself is painted here.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use windows_sys::Win32::{Graphics::GdiPlus::*, UI::Input::KeyboardAndMouse::GetFocus};

const TEXT_W: f32 = 200.0; // the text and the bar are never narrower

/// The parts of a tile in DIP: from the card's edge to what is on it and between the icon and the text, the lines of the
/// name and of the note, the bar and the gap above and below it.
struct Parts { pad: f32, title: f32, note: f32, bar: f32, gap: f32 }

fn parts() -> Parts {
    let get = |t| type_px(t);
    let d = dims();
    Parts { pad: get(S4) + get(S1), title: get(S6) + get(S2), note: get(S6) + get(S1), bar: d.side_bar_h, gap: get(S2) }
}

impl Parts {
    fn text_h(&self) -> f32 { self.title + 2.0 * self.gap + self.bar + self.note }
}

/// The size of a tile with its margins, in DIP, and whether the text stands beside the icon or under it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tile { pub(crate) w: f32, pub(crate) h: f32, pub(crate) icon: i32, pub(crate) beside: bool }

/// The tile for a picture size of the icon views (one of THUMB_SIZES).
pub(crate) fn tile(icon: i32) -> Tile {
    let (beside, px, p, d) = (icon <= 96, icon as f32, parts(), dims());
    let (w, h) = if beside { (px + p.pad + TEXT_W, px.max(p.text_h())) } else { (px.max(TEXT_W), px + p.pad + p.text_h()) };
    Tile { w: w + 2.0 * (p.pad + d.row_inset), h: h + 2.0 * (p.pad + d.row_edge), icon, beside }
}

thread_local! { static IMAGES: Cell<isize> = const { Cell::new(0) }; } // the empty image list that gives the tiles their size

/// `list` shows This PC as tiles now.
pub(crate) fn on(list: HWND) -> bool {
    ST.with(|c| c.try_borrow().is_ok_and(|s| s.thumbs && s.main_list == list && this_pc(&s.dir))) && !searching()
}

/// Gives `list` cells of the current tile size.
pub(crate) unsafe fn lay_out(list: HWND, line_h: i32) {
    let t = tile(view_size());
    let (cw, ch) = (dp(t.w), dp(t.h));
    let new = ImageList_Create(cw, (ch - line_h).max(1), ILC_COLOR32, 1, 1) as isize;
    if new == 0 { return; }
    put(list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, new);
    let old = IMAGES.replace(new);
    if old != 0 { ImageList_Destroy(old as _); }
    let gap = compact::cur();
    put(list, LVM_SETICONSPACING, 0, (((ch + dp(gap.grid_gap_y)) as isize) << 16) | (cw + dp(gap.grid_gap_x)) as isize);
}

/// `list` shows something else again: it gets the pictures' image list back.
pub(crate) unsafe fn leave(list: HWND) {
    let il = IMAGES.replace(0);
    if il == 0 { return; }
    if put(list, LVM_GETIMAGELIST, LVSIL_NORMAL as usize, 0) == il {
        put(list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, ST.with_borrow(|s| s.himl));
    }
    ImageList_Destroy(il as _);
}

/// The usage bar of a drive like Windows' "This PC": neutral, the palette's warning colour once the drive is more than 90 % full.
pub(crate) unsafe fn usage_bar(dc: HDC, bar: RECT, back: u32, (free, total): (u64, u64)) {
    let d = dims();
    let (h, used) = (bar.bottom - bar.top, 1.0 - free as f32 / total as f32);
    fill(dc, bar, mix(back, pal().text, d.track), 0);
    let w = ((bar.right - bar.left) as f32 * used) as i32;
    fill(dc, rc(bar.left, bar.top, bar.left + w.max(h), bar.bottom), if used > d.full { winrust_common::style::warn() } else { mix(back, pal().text, d.full_ink) }, 0);
}

/// "56 GB free of 238 GB"
pub(crate) fn free_text((free, total): (u64, u64)) -> String {
    let gb = |b: u64| b as f64 / 1_073_741_824.0;
    // whole gigabytes would read "0 GB", or a number of four digits
    if free < 1 << 30 || !(10 << 30..1 << 40).contains(&total) {
        tf!("{} свободно из {}", "{} free of {}", ar: "{} حرة من {}", ja: "{} 空き / {}", pt: "{} livres de {}", zh: "{} 可用，共 {}", es: "{} libres de {}", de: "{} frei von {}", fr: "{} libres sur {}", tr: "{} boş / {}", tw: "可用 {}，共 {}", uk: "{} вільно з {}", size_text(free), size_text(total))
    } else {
        tf!("Свободно {} ГБ из {} ГБ", "{} GB free of {} GB", ar: "{} GB حرة من {} GB", ja: "空き {} GB / {} GB", pt: "{} GB livres de {} GB", zh: "可用 {} GB，共 {} GB", es: "{} GB libres de {} GB", de: "{} GB frei von {} GB", fr: "{} Go libres sur {} Go", tr: "{} GB boş / {} GB", tw: "可用 {} GB，共 {} GB", uk: "Вільно {} ГБ із {} ГБ", format!("{:.0}", gb(free)), format!("{:.0}", gb(total)))
    }
}

/// NM_CUSTOMDRAW of the list while it shows tiles.
pub(crate) unsafe fn draw(cd: &NMLVCUSTOMDRAW) -> LRESULT {
    let (dc, list, i) = (cd.nmcd.hdc, cd.nmcd.hdr.hwndFrom, cd.nmcd.dwItemSpec);
    match cd.nmcd.dwDrawStage {
        CDDS_PREPAINT => (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT) as isize,
        CDDS_POSTPAINT => {
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(list, &mut cr);
            if let Some(mr) = marquee_rect_for(list) { draw_marquee(dc, cr, mr); }
            CDRF_DODEFAULT as isize
        }
        CDDS_ITEMPREPAINT => {
            let row = ST.with(|c| c.try_borrow().ok().and_then(|s| s.rows.get(i).map(|r| (r.name.clone(), r.icon))));
            let Some((name, icon)) = row else { return CDRF_DODEFAULT as isize };
            let t = tile(view_size());
            let mut r = RECT { left: LVIR_ICON as i32, ..std::mem::zeroed() };
            SendMessageW(list, LVM_GETITEMRECT, i, &mut r as *mut _ as isize);
            let mid = (r.left + r.right) / 2;
            let cell = rc(mid - dp(t.w) / 2, r.top, mid - dp(t.w) / 2 + dp(t.w), r.top + dp(t.h));
            fill_rect_solid(dc, &cell, listbg());
            let sel = SendMessageW(list, LVM_GETITEMSTATE, i, (LVIS_SELECTED | LVIS_DROPHILITED) as isize) != 0; // or a drag is over it
            let (card, hot, focus) = (grid_card_rect(cell), ROWHOT.get() == i as isize, GetFocus() == list);
            draw_card(dc, card, listbg(), sel, hot, focus, false);
            draw_tile(dc, card, t, &name, icon, card_bg(sel, hot, focus));
            CDRF_SKIPDEFAULT as isize
        }
        _ => CDRF_DODEFAULT as isize,
    }
}

unsafe fn draw_tile(dc: HDC, card: RECT, t: Tile, root: &str, icon: i32, back: u32) {
    let Some((title, kind, cap)) = drive_info(root) else { return };
    let p = parts();
    let (pad, px) = (dp(p.pad), sc(t.icon));
    let text_h = dp(if cap.is_some() { p.text_h() } else { p.title + p.note }); // a drive without a known capacity has no bar
    let (ix, iy, left, mut y) = if t.beside {
        let mid = (card.top + card.bottom) / 2;
        (card.left + pad, mid - px / 2, card.left + 2 * pad + px, mid - text_h / 2)
    } else {
        ((card.left + card.right - px) / 2, card.top + pad, card.left + pad, card.top + 2 * pad + px)
    };
    draw_icon(dc, icon, ix, iy, px);
    let (right, align) = (card.right - pad, if t.beside { DT_LEFT } else { DT_CENTER });
    let (f_name, f_note) = list_fonts();
    SetBkMode(dc, TRANSPARENT as i32);
    let old = SelectObject(dc, f_name as HFONT);
    text(dc, &title, rc(left, y, right, y + dp(p.title)), pal().text, align);
    y += dp(p.title);
    if let Some(cap) = cap {
        y += dp(p.gap);
        usage_bar(dc, rc(left, y, right, y + dp(p.bar)), back, cap);
        y += dp(p.bar + p.gap);
    }
    SelectObject(dc, f_note as HFONT);
    text(dc, &cap.map_or_else(|| kind.to_string(), free_text), rc(left, y, right, y + dp(p.note)), pal().dim, align);
    SelectObject(dc, old);
}

/// The system image list's icon `idx` at `px` pixels, from its sharpest source.
unsafe fn draw_icon(dc: HDC, idx: i32, x: i32, y: i32, px: i32) {
    let (bmp, mut g) = (crate::desk_icons::ensure_cached(idx, px), ptr::null_mut());
    if !bmp.is_null() && GdipCreateFromHDC(dc, &mut g) == 0 && !g.is_null() {
        GdipDrawImageRectI(g, bmp as *mut GpImage, x, y, px, px);
        GdipDeleteGraphics(g);
    } else if idx >= 0 {
        ImageList_Draw(small_icons() as _, idx, dc, x, y, ILD_TRANSPARENT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_view_size_has_a_tile_that_holds_its_icon_and_text() {
        for size in THUMB_SIZES {
            let (t, p, d, px) = (tile(size), parts(), dims(), size as f32);
            let (w, h) = (t.w - 2.0 * (p.pad + d.row_inset), t.h - 2.0 * (p.pad + d.row_edge));
            let (need_w, need_h) = if t.beside { (px + p.pad + TEXT_W, px.max(p.text_h())) } else { (px.max(TEXT_W), px + p.pad + p.text_h()) };
            assert!(w >= need_w - 0.01 && h >= need_h - 0.01, "{size}: {t:?}");
        }
    }

    #[test]
    fn a_bigger_view_never_has_a_lower_tile() {
        assert!(THUMB_SIZES.windows(2).all(|s| tile(s[0]).h <= tile(s[1]).h));
        assert!(tile(96).beside && !tile(128).beside);
    }

    #[test]
    fn free_space_is_told_in_whole_gigabytes() {
        assert_eq!(free_text((60 << 30, 238 << 30)), "Свободно 60 ГБ из 238 ГБ");
        assert_eq!(free_text((300 << 30, 2 << 40)), "300.00 GB свободно из 2.00 TB");
    }
}
