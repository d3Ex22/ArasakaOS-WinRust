#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use windows_sys::Win32::{UI::Input::KeyboardAndMouse::{GetFocus}};

// ---------- painting ----------

/// GDI+ for the icons and pictures drawn by hand (started once in main).
pub fn gdiplus_start() {
    use windows_sys::Win32::Graphics::GdiPlus::{GdiplusStartup, GdiplusStartupInput};
    unsafe {
        let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
        inp.GdiplusVersion = 1;
        GdiplusStartup(&mut tok, &inp, ptr::null_mut());
    }
}

/// Fills `r` (right / bottom exclusive) in `c`. A `rad` from 8 px up (the size of a surface, not of a tick or a bar) gets
/// the family's control corner; the rest stays square.
pub(crate) unsafe fn fill(dc: HDC, r: RECT, c: u32, rad: i32) {
    winrust_common::look::chamfer(dc, r, c, if rad < dp(dims().square_below) { 0 } else { corner(r) });
}

/// Fast flat rectangle fill using the stock DC_BRUSH (no CreateSolidBrush / DeleteObject churn).
pub(crate) unsafe fn fill_rect_solid(dc: HDC, r: &RECT, c: u32) {
    let prev = SetDCBrushColor(dc, c);
    FillRect(dc, r, GetStockObject(DC_BRUSH) as HBRUSH);
    SetDCBrushColor(dc, prev);
}

pub(crate) unsafe fn text(dc: HDC, s: &str, mut r: RECT, c: u32, flags: u32) {
    SetTextColor(dc, c);
    thread_local! { static WIDE: RefCell<Vec<u16>> = RefCell::new(Vec::with_capacity(128)); }
    WIDE.with_borrow_mut(|buf| {
        buf.clear();
        buf.extend(s.encode_utf16());
        DrawTextW(dc, buf.as_ptr(), buf.len() as i32, &mut r, flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
    });
}

/// The colour of an error: a red that reads on a light and on a dark window.
pub(crate) fn error_red() -> u32 { mix(winrust_common::style::rgb(224, 48, 48), pal().text, 0.25) }

/// The sort order's mark, in the icon face.
pub(super) fn sort_glyph() -> &'static str {
    if SORT_ASC.load(Relaxed) { "\u{E70E}" } else { "\u{E70D}" }
}

/// A heading: capitals in the family's head face, at the size of the font in `dc`, with a little letter spacing.
pub(crate) unsafe fn caps(dc: HDC, s: &str, r: RECT, c: u32, flags: u32) {
    let mut lf: LOGFONTW = std::mem::zeroed();
    GetObjectW(GetCurrentObject(dc, OBJ_FONT as u32), size_of::<LOGFONTW>() as i32, &mut lf as *mut _ as _);
    let (face, weight) = winrust_common::look::head_face();
    lf.lfWeight = lf.lfWeight.max(weight);
    lf.lfFaceName = [0; 32];
    for (d, ch) in lf.lfFaceName.iter_mut().zip(face.encode_utf16().take(31)) { *d = ch; }
    let f = CreateFontIndirectW(&lf);
    let of = SelectObject(dc, f);
    SetTextCharacterExtra(dc, sc(1));
    let up = s.to_uppercase();
    // DrawText places right-aligned text without the letter spacing, which then runs past the right edge
    let r = if flags & DT_RIGHT != 0 {
        let (u, mut size) = (w(&up), SIZE { cx: 0, cy: 0 });
        GetTextExtentPoint32W(dc, u.as_ptr(), u.len() as i32 - 1, &mut size);
        RECT { left: (r.right - size.cx).max(r.left), ..r }
    } else { r };
    text(dc, &up, r, c, flags & !DT_RIGHT);
    SetTextCharacterExtra(dc, 0);
    SelectObject(dc, of);
    DeleteObject(f);
}

/// A rounded highlight that eases in on hover and flashes in the accent colour on click; `base` is what it sits on.
pub(crate) unsafe fn glow(dc: HDC, key: i32, r: RECT, base: u32, to: u32, rad: i32, on: bool) {
    let (t, p) = (hv(key, on), press_t(key));
    if t > f32::EPSILON || p > 0.0 { fill(dc, r, mix(mix(base, to, t), pal().accent, dims().press * p), rad); }
}

/// A folder's colour label, 8 px round.
pub(crate) unsafe fn spot(dc: HDC, cx: i32, cy: i32, c: u32) {
    let r = sp(&[S2]);
    fill(dc, rc(cx - r, cy - r, cx + r, cy + r), c, 2 * r);
}

pub(crate) unsafe fn paint_chrome(hwnd: HWND, printed: HDC) {
    let p = winrust_common::look::Painting::new(hwnd, printed);
    let wdc = p.dc;
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut cr);
    // everything painting needs from the window state, copied out so nothing is borrowed while drawing
    let snap = ST.with(|c| c.try_borrow().ok().map(|s| (s.tabs.iter().map(|t| label(&t.dir)).collect::<Vec<_>>(), s.active, s.hist.pos > 0 || searching(), s.hist.pos + 1 < s.hist.v.len(), s.thumbs, s.edit, s.dir.clone(), s.tabs.iter().map(|t| labels::color(&t.dir)).collect::<Vec<_>>(), SendMessageW(s.list, LVM_GETSELECTEDCOUNT, 0, 0) > 0)));
    let Some((labels, active, can_back, can_fwd, thumbs, edit, dir, colors, selected)) = snap else { return };
    thread_local!(static FRAME: winrust_common::backbuf::BackBuffer = const { winrust_common::backbuf::BackBuffer::new() });
    let dc = FRAME.with(|f| f.get(wdc, cr.right, cr.bottom));
    if dc.is_null() { return; }
    BUSY.set(false);
    fill_rect_solid(dc, &cr, pal().bg);
    SetBkMode(dc, TRANSPARENT as i32);
    let l = layout(cr.right, labels.len());
    let hot = HOT.get();
    let d = dims();
    let (f_txt, f_glyph, f_small, f_chip) = (kept_font(d.detail, FW_NORMAL, ui_face()) as HFONT, kept_font(d.glyph, FW_NORMAL, winrust_common::style::icon_face()) as HFONT, kept_font(d.label, FW_NORMAL, winrust_common::style::icon_face()) as HFONT, kept_font(d.label, FW_NORMAL, ui_face()) as HFONT);
    let of = SelectObject(dc, f_txt);

    // tabs
    let drag = TABDRAG.get().filter(|d| d.moved);
    for (i, t) in l.tabs.iter().enumerate() {
        let on = i == active;
        let (th, ta) = (hv(TAB + i as i32, hot == TAB + i as i32 || hot == CLOSE + i as i32), hv(1000 + i as i32, on));
        let p = press_t(TAB + i as i32);
        let base = mix(mix(pal().bg, pal().hover, th), pal().accent, d.press * p);
        let (picked, pulled) = drag.map_or((false, false), |d| (d.from == i, d.from == i && d.outside && (l.tabs.len() > 1 || !d.target.is_null())));
        // the dragged tab is dimmed in its old place (or lit while it is being pulled out into a new window)
        if pulled { fill(dc, *t, mix(base, pal().accent, d.press), dp(d.glow)); }
        else if picked { fill(dc, *t, mix(base, pal().bg, 1.0 - d.press), dp(d.glow)); }
        else if on { winrust_common::look::chosen(dc, *t, pal().bg, corner(*t), true); }
        else { fill(dc, *t, base, dp(d.glow)); }
        SelectObject(dc, f_txt);
        if let Some(c) = colors[i] { spot(dc, t.left + dp(d.tab_text) + sp(&[S1]), (t.top + t.bottom) / 2, c); }
        let start = dp(d.tab_text) + if colors[i].is_some() { sp(&[S5]) } else { 0 };
        text(dc, &labels[i], rc(t.left + start, t.top, t.right - dp(if labels.len() > 1 && l.close[i].right > 0 { d.tab_close_room } else { d.tab_end }), t.bottom), mix(pal().dim, pal().text, ta.max(th)), DT_LEFT);
        if labels.len() > 1 && l.close[i].right > 0 && (on || th > f32::EPSILON) {
            let c = l.close[i];
            glow(dc, CLOSE + i as i32, c, mix(pal().bg, pal().active, ta), pal().hover, dp(d.glow_small), hot == CLOSE + i as i32);
            SelectObject(dc, f_small);
            text(dc, "\u{E711}", c, mix(pal().dim, pal().text, if hot == CLOSE + i as i32 { 1.0 } else { d.close_idle }), DT_CENTER);
        }
    }
    // where a dragged tab would land: the halo in that gap (also while a tab from another explorer is over this window),
    // and a ghost of a locally dragged tab following the pointer
    let local = drag.filter(|d| !d.outside && l.tabs.len() > 1);
    let (ty0, ty1) = (dp(d.tab_y), dp(d.tab_y + d.tab_h));
    if let Some(slot) = local.map(|d| d.slot).or(REMOTE_HOVER.get()) {
        let n = l.tabs.len();
        let gx = if slot == 0 {
            l.tabs.first().map_or(dp(d.margin), |t| t.left - dp(d.tab_gap) / 2)
        } else if slot >= n {
            l.tabs.last().map_or(dp(d.margin), |t| t.right + dp(d.tab_gap) / 2)
        } else {
            l.tabs[slot].left - dp(d.tab_gap) / 2
        };
        fill(dc, rc(gx - dp(d.tab_gap), ty0 + dp(d.tab_gap), gx + dp(d.tab_gap), ty1 - dp(d.tab_gap)), mix(pal().bg, pal().accent, d.press), dp(d.tab_gap));
    }
    if let Some(dr) = local {
        if let Some(from_t) = l.tabs.get(dr.from) {
            let gw = (from_t.right - from_t.left).clamp(dp(d.tab_min), dp(d.tab_max));
            let gl = (dr.x - gw / 2).clamp(dp(d.margin), (cr.right - dp(d.margin) - gw).max(dp(d.margin)));
            let g = rc(gl, ty0, gl + gw, ty1);
            winrust_common::look::chosen(dc, g, pal().bg, corner(g), true);
            SelectObject(dc, f_txt);
            text(dc, &labels[dr.from], rc(g.left + dp(d.tab_text), g.top, g.right - dp(d.tab_text), g.bottom), pal().text, DT_LEFT);
        }
    }
    glow(dc, PLUS, l.plus, pal().bg, pal().hover, dp(d.glow_small), hot == PLUS);
    SelectObject(dc, f_small);
    text(dc, "\u{E710}", l.plus, pal().dim, DT_CENTER);

    // toolbar buttons
    SelectObject(dc, f_glyph);
    for (k, r, g, enabled) in [(BACK, l.back, "\u{E72B}", can_back), (FWD, l.fwd, "\u{E72A}", can_fwd), (UP, l.up, "\u{E74A}", true), (RELOAD, l.reload, "\u{E72C}", true), (SEARCH, l.search, "\u{E721}", true), (VIEW, l.view, if thumbs { "\u{E80A}" } else { "\u{E8FD}" }, true), (MORE, l.more, "\u{E712}", true)] {
        if r.right <= r.left { continue; }
        if enabled { glow(dc, k, r, pal().bg, pal().hover, dp(d.glow), hot == k); }
        text(dc, g, r, if enabled { pal().text } else { off() }, DT_CENTER);
    }
    // the details pane toggle: lit while the pane is shown
    if l.side.right > l.side.left {
        let side_on = crate::details::enabled();
        let side_base = if side_on { mix(pal().bg, pal().accent, dims().btn_hot) } else { pal().bg };
        if side_on { fill(dc, l.side, side_base, sp(&[S4])); }
        glow(dc, SIDE, l.side, side_base, pal().hover, sp(&[S4]), hot == SIDE);
        text(dc, "\u{E946}", l.side, if side_on { pal().accent } else { pal().text }, DT_CENTER);
    }

    // New button with its drop-down chevron
    if l.new.right > l.new.left {
        glow(dc, NEW, l.new, pal().bg, pal().hover, sp(&[S4]), hot == NEW);
        SelectObject(dc, f_glyph);
        text(dc, "\u{E710}", rc(l.new.left + sp(&[S4, S1]), l.new.top, l.new.left + sp(&[S7, S1]), l.new.bottom), pal().text, DT_CENTER);
        if l.new.right - l.new.left > dp(d.tool) {
            SelectObject(dc, f_txt);
            text(dc, new_label(), rc(l.new.left + sp(&[S7, S3]), l.new.top, l.new.right - sp(&[S6, S2]), l.new.bottom), pal().text, DT_LEFT);
            SelectObject(dc, f_small);
            text(dc, "\u{E70D}", rc(l.new.right - sp(&[S6, S2]), l.new.top, l.new.right - sp(&[S3]), l.new.bottom), pal().dim, DT_CENTER);
            SelectObject(dc, f_glyph);
        }
    }

    SELECTED.set(selected);
    for (i, r) in l.cmds.iter().enumerate() {
        let on = cmd_enabled(i);
        if on { glow(dc, CMD + i as i32, *r, pal().bg, pal().hover, dp(d.glow), hot == CMD + i as i32); }
        text(dc, CMD_GLYPHS[i], *r, if on { pal().text } else { off() }, DT_CENTER);
    }

    // address pill: accent outline while it is being edited
    let focused = !edit.is_null() && GetFocus() == edit;
    let f = hv(2000, focused);
    winrust_common::look::outline(dc, l.pill, mix(winrust_common::look::edge(), pal().accent, f), pill(), corner(l.pill), 1);
    SelectObject(dc, f_glyph);
    let searching = SEARCHING.with_borrow(|s| s.clone());
    text(dc, if recent() && !asking() { "\u{E823}" } else if searching.is_some() || asking() { "\u{E721}" } else { "\u{E838}" }, rc(l.pill.left + dp(d.pill_glyph_x), l.pill.top, l.pill.left + dp(d.pill_glyph_x + d.pill_glyph_w), l.pill.bottom), mix(pal().dim, pal().accent, f), DT_CENTER);
    let sr = if let Some((chip_label, chip_w)) = scope_chip_metrics(hwnd, &dir) {
        let sr = rc((l.pill.right - dp(d.glow_small) - chip_w).max(l.pill.left + dp(d.pill_text)), l.pill.top + dp(d.crumb_inset), l.pill.right - dp(d.glow_small), l.pill.bottom - dp(d.crumb_inset));
        SCOPE_RECT.set(sr);
        let chip_base = mix(pill(), pal().text, d.btn_rest);
        fill(dc, sr, chip_base, dp(d.glow));
        glow(dc, SCOPE, sr, chip_base, pal().hover, dp(d.glow), hot == SCOPE);
        SelectObject(dc, f_chip);
        text(dc, &chip_label, sr, if hot == SCOPE { pal().text } else { pal().accent }, DT_CENTER);
        sr
    } else {
        let empty = rc(0, 0, 0, 0);
        SCOPE_RECT.set(empty);
        empty
    };
    // not being edited: the path as clickable parts, like Windows 11 Explorer ("C: > Users > me"); the edit box is hidden
    let mut crumbs = vec![];
    if !focused {
        let (x0, x1) = (l.pill.left + dp(d.pill_text), if sr.right > sr.left { sr.left - sp(&[S4]) } else { l.pill.right - dp(d.pill_end) });
        let (t, b) = (l.pill.top + dp(d.crumb_inset), l.pill.bottom - dp(d.crumb_inset));
        if let Some(q) = &searching {
            SelectObject(dc, f_txt);
            text(dc, &if recent() { recent_label().to_string() } else { tf!("Результаты для «{q}»", "Results for \u{201C}{q}\u{201D}", ar: "نتائج “{q}”", ja: "「{q}」の検索結果", pt: "Resultados para \u{201C}{q}\u{201D}", zh: "“{q}”的搜索结果", es: "Resultados de «{q}»", de: "Ergebnisse für „{q}“", fr: "Résultats pour « {q} »", tr: "\u{201C}{q}\u{201D} için sonuçlar", tw: "「{q}」的搜尋結果", uk: "Результати для «{q}»") }, rc(x0 + sc(6), l.pill.top, x1.max(x0 + sc(6)), l.pill.bottom), pal().accent, DT_LEFT);
        } else {
            let parts = crumbs_of(&crate::bench::shown(&dir));
            let width = |s: &str| { let mut r = rc(0, 0, 0, 0); DrawTextW(dc, w(s).as_ptr(), -1, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX); r.right + dp(d.crumb_pad) };
            let chev = dp(d.chevron);
            SelectObject(dc, f_txt);
            let ws: Vec<i32> = parts.iter().map(|p| width(&p.0)).collect();
            // too long: drop parts from the left; a "..." part then opens the last one dropped
            let mut first = 0;
            while first + 1 < parts.len() && ws[first..].iter().sum::<i32>() + chev * (parts.len() - first) as i32 + width("\u{2026}") > x1 - x0 { first += 1; }
            let mut shown: Vec<(String, PathBuf, i32)> = vec![];
            if first > 0 { shown.push(("\u{2026}".into(), parts[first - 1].1.clone(), width("\u{2026}"))); }
            shown.extend(parts[first..].iter().zip(&ws[first..]).map(|(p, &wd)| (p.0.clone(), p.1.clone(), wd)));
            let mut x = x0;
            let last = shown.len().saturating_sub(1);
            for (i, (label, path, wd)) in shown.into_iter().enumerate() {
                let r = rc(x, t, (x + wd).min(x1), b);
                glow(dc, CRUMB + i as i32, r, pill(), pal().hover, dp(d.glow), hot == CRUMB + i as i32);
                SelectObject(dc, f_txt);
                text(dc, &label, r, if i == last { pal().text } else { mix(pal().dim, pal().text, if hot == CRUMB + i as i32 { 1.0 } else { d.crumb_idle }) }, DT_CENTER);
                crumbs.push((r, path));
                x = r.right;
                if i < last {
                    SelectObject(dc, f_small);
                    text(dc, "\u{E76C}", rc(x, t, x + chev, b), mix(pal().dim, pill(), d.chevron_ink), DT_CENTER);
                    x += chev;
                }
            }
        }
    }
    CRUMBS.set(crumbs);

    fill(dc, rc(0, cr.bottom - 1, cr.right, cr.bottom), pal().line, 0); // hairline under the chrome
    FRAME.with(|f| f.show(wdc, &cr));
    SelectObject(dc, of);
    if BUSY.get() { winrust_common::frames::next(hwnd, 4); } else { KillTimer(hwnd, 4); }
}
