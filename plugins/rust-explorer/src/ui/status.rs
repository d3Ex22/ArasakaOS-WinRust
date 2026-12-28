#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use winrust_common::{tf};

/// Repaints the strip left of the list. The main window draws it, with a piece of the header when the list shows details,
/// so a list that changes its view leaves the old piece there.
pub(crate) unsafe fn margin_dirty(list: HWND) {
    let parent = GetParent(list);
    let mut r: RECT = std::mem::zeroed();
    if parent.is_null() || GetClientRect(list, &mut r) == 0 { return; }
    MapWindowPoints(list, parent, &mut r as *mut RECT as *mut POINT, 2);
    InvalidateRect(parent, &rc(r.left - list_margin(), r.top, r.left, r.bottom), 0);
}

/// The status line's strip along the bottom of the content.
unsafe fn strip(h: HWND) -> RECT {
    let c = winrust_common::caption::content(h);
    rc(c.left, c.bottom - dp(dims().status), c.right, c.bottom)
}

/// What the window paints itself: along the bottom edge the item / selection counts and the sort order, then the caption
/// and the border.
pub(crate) unsafe fn paint_main(h: HWND, printed: HDC) {
    let p = winrust_common::look::Painting::new(h, printed);
    let strip = strip(h);
    paint_margin(h, p.dc);
    if p.area().bottom > strip.top { paint_status(p.dc, strip); }
    winrust_common::caption::paint(h, p.dc);
}

/// The gutter between the side pane and the list: the list's background, the header's bar along its top, and the drag
/// box of a selection that started there.
unsafe fn paint_margin(h: HWND, dc: HDC) {
    let c = winrust_common::caption::content(h);
    let d = dims();
    let (top, bottom) = (c.top + chrome_height(c.right - c.left), c.bottom - dp(d.status));
    if bottom <= top { return; }
    let nav = NAVWND.get() as HWND;
    let mut left = c.left;
    let mut nr: RECT = std::mem::zeroed();
    if !nav.is_null() && GetWindowRect(nav, &mut nr) != 0 {
        let mut p = POINT { x: nr.right, y: 0 };
        ScreenToClient(h, &mut p);
        left = p.x.max(c.left);
    }
    let right = left + list_margin();
    fill(dc, rc(left, top, right, bottom), listbg(), 0);
    let list = ST.with(|c| c.try_borrow().ok().map_or(ptr::null_mut(), |s| s.list));
    let hdr: HWND = if list.is_null() { ptr::null_mut() } else { SendMessageW(list, LVM_GETHEADER, 0, 0) as HWND };
    let mut hr: RECT = std::mem::zeroed();
    if !hdr.is_null() && IsWindowVisible(hdr) != 0 && GetClientRect(hdr, &mut hr) != 0 && hr.bottom > 0 {
        fill(dc, rc(left, top, right, (top + hr.bottom).min(bottom)), pal().bg, 0);
    }
    if let Some(mr) = marquee_rect_for(list) {
        let mut m = mr;
        MapWindowPoints(list, h, &mut m as *mut RECT as *mut POINT, 2);
        draw_marquee(dc, rc(left, top, right, bottom), m);
    }
}

unsafe fn paint_status(dc: HDC, strip: RECT) {
    fill_rect_solid(dc, &strip, pal().bg);
    fill(dc, rc(strip.left, strip.top, strip.right, strip.top + 1), pal().line, 0); // hairline above the status line
    if let Some(p) = crate::jobs::progress().map(|s| s.pct as f32 / 100.0) {
        // a copy, a pack or an unpack fills the rule, 2 px tall
        fill(dc, rc(strip.left, strip.top, strip.left + ((strip.right - strip.left) as f32 * p) as i32, strip.top + sc(2).max(2)), pal().accent, 0);
    }
    let snap = ST.with(|c| {
        c.try_borrow().ok().map(|s| {
            // selected count and the total size of the selected files
            let (mut n, mut bytes, mut i) = (0usize, 0u64, -1isize);
            loop {
                i = SendMessageW(s.list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
                let Some(r) = usize::try_from(i).ok().and_then(|i| s.rows.get(i)) else { break };
                if r.hdr { continue; }
                n += 1;
                if r.size != SIZE_UNKNOWN { bytes += r.size; } // folders count once their size is known
            }
            let total = s.rows.iter().filter(|r| !r.hdr).count() + s.hidden.iter().map(Vec::len).sum::<usize>();
            (total, n, bytes, this_pc(&s.dir) && !searching(), crate::sh::is_network(&s.dir))
        })
    });
    if let Some((n, sel, bytes, drives, network)) = snap {
        let selected = |s: usize| tf!("выбрано: {}", "{} selected", ar: "تم تحديد {}", ja: "{} 個選択", pt: "{} selecionado(s)", zh: "已选择 {} 项", es: "{} seleccionados", de: "{} ausgewählt", fr: "{} élément(s) sélectionné(s)", tr: "{} seçili", tw: "已選取 {} 個項目", uk: "вибрано: {}", s);
        let left = match (sel, bytes) {
            (0, _) => items_text(n),
            (s, 0) => format!("{}  \u{00B7}  {}", items_text(n), selected(s)),
            (s, b) => format!("{}  \u{00B7}  {}  \u{00B7}  {}", items_text(n), selected(s), size_text(b)),
        };
        let left = crate::jobs::status_text().or_else(|| crate::sh::network_status(network)).unwrap_or(left); // a copy, packing or unpacking in progress, a network question
        let by = [
            t!("Имя", "Name", ar: "الاسم", ja: "名前", pt: "Nome", zh: "名称", es: "Nombre", fr: "Nom", tr: "Ad", tw: "名稱", ko: "이름", uk: "Ім'я"),
            t!("Дата", "Date", fr: "Date", ar: "التاريخ", ja: "日付", pt: "Data", zh: "日期", es: "Fecha", de: "Datum", tr: "Tarih", tw: "日期", ko: "날짜", uk: "Дата"),
            t!("Тип", "Type", fr: "Type", ar: "النوع", ja: "種類", pt: "Tipo", zh: "类型", es: "Tipo", de: "Typ", tr: "Tür", tw: "類型", ko: "유형", uk: "Тип"),
            t!("Размер", "Size", ar: "الحجم", ja: "サイズ", pt: "Tamanho", zh: "大小", es: "Tamaño", de: "Größe", fr: "Taille", tr: "Boyut", tw: "大小", ko: "크기", uk: "Розмір"),
        ][SORT_COL.load(Relaxed).min(3)];
        let (f, g) = (font(dims().label, FW_NORMAL, ui_face()) as HFONT, font(dims().note, FW_NORMAL, winrust_common::style::icon_face()) as HFONT);
        let of = SelectObject(dc, f);
        SetBkMode(dc, TRANSPARENT as i32);
        let d = dims();
        let mid = (strip.left + strip.right) / 2;
        text(dc, &left, rc(strip.left + dp(d.status_x), strip.top, mid, strip.bottom), pal().dim, DT_LEFT);
        if !drives {
            let end = strip.right - dp(d.status_x);
            text(dc, by, rc(mid, strip.top, end - dp(d.glyph), strip.bottom), pal().dim, DT_RIGHT);
            SelectObject(dc, g);
            text(dc, sort_glyph(), rc(end - dp(d.glyph), strip.top, end, strip.bottom), pal().dim, DT_CENTER);
        }
        SelectObject(dc, of);
        DeleteObject(g);
        DeleteObject(f);
    }
}

/// Paste and the PowerShell buttons work without a selection; cut, copy, rename and delete need one.
pub(crate) fn cmd_enabled(i: usize) -> bool { matches!(i, 2 | 5 | 6) || SELECTED.get() }

pub unsafe fn status_dirty(h: HWND) {
    InvalidateRect(h, &strip(h), 0);
}

/// The selection changed: the status line's counts, and the command buttons when it became empty or not.
pub(crate) unsafe fn selection_dirty(h: HWND) {
    status_dirty(h);
    let (tab, selected) = ST.with(|c| c.try_borrow().map_or((ptr::null_mut(), false), |s| (s.tab, SendMessageW(s.list, LVM_GETSELECTEDCOUNT, 0, 0) > 0)));
    if selected != SELECTED.get() && !tab.is_null() { InvalidateRect(tab, ptr::null(), 0); }
    if checks::on() { // the box over the list tells whether all are selected
        let hdr = ST.with(|c| c.try_borrow().map_or(ptr::null_mut(), |st| put(st.list, LVM_GETHEADER, 0, 0) as HWND));
        if !hdr.is_null() { InvalidateRect(hdr, ptr::null(), 0); }
    }
}
