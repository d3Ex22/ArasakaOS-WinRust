#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use std::path::Path;
use windows_sys::Win32::{UI::Input::KeyboardAndMouse::{GetFocus}};
use winrust_common::{lang, Lang, t, tf};

/// Today's and yesterday's local date texts, the days `friendly_date_in` names. Made once for a batch of rows, so a
/// batch converts each row's time once instead of three times.
pub(crate) struct Days { pub(crate) today: String, pub(crate) yest: String }

pub(crate) fn days_now() -> Days {
    let mut now: windows_sys::Win32::Foundation::FILETIME = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime(&mut now) };
    let now = (now.dwHighDateTime as u64) << 32 | now.dwLowDateTime as u64;
    Days { today: date_text(now), yest: date_text(now.saturating_sub(864_000_000_000)) } // 24 h in 100 ns ticks
}

/// "Today, 09:48" / "Yesterday, 21:50" for recent files, the plain date otherwise.
pub(crate) fn friendly_date(ft: u64) -> String {
    thread_local!(static DAYS: RefCell<Option<(std::time::Instant, Days)>> = const { RefCell::new(None) });
    DAYS.with_borrow_mut(|d| {
        if d.as_ref().is_none_or(|(at, _)| at.elapsed().as_secs() >= 1) { *d = Some((std::time::Instant::now(), days_now())); } // once per paint, not per row
        friendly_date_in(date_text(ft), &d.as_ref().unwrap().1)
    })
}

/// `friendly_date` of the date text `s` (from `date_text`) against `days`.
pub(crate) fn friendly_date_in(s: String, days: &Days) -> String {
    let (today, yest) = (&days.today, &days.yest);
    match s.get(..10) {
        Some(d) if s.len() >= 16 && today.get(..10) == Some(d) => tf!("Сегодня, {}", "Today, {}", ar: "اليوم، {}", ja: "今日 {}", pt: "Hoje, {}", zh: "今天 {}", es: "Hoy, {}", de: "Heute, {}", fr: "Aujourd’hui, {}", tr: "Bugün, {}", tw: "今天 {}", uk: "Сьогодні, {}", &s[11..]),
        Some(d) if s.len() >= 16 && yest.get(..10) == Some(d) => tf!("Вчера, {}", "Yesterday, {}", ar: "أمس، {}", ja: "昨日 {}", pt: "Ontem, {}", zh: "昨天 {}", es: "Ayer, {}", de: "Gestern, {}", fr: "Hier, {}", tr: "Dün, {}", tw: "昨天 {}", uk: "Учора, {}", &s[11..]),
        _ => s,
    }
}

/// "3 items" with the right plural: the status line counts rows and the selection.
pub(crate) fn items_text(k: usize) -> String {
    match lang!() {
        Lang::Ru => match (k % 10, k % 100) {
            (1, x) if x != 11 => format!("{k} объект"),
            (2..=4, x) if !(12..=14).contains(&x) => format!("{k} объекта"),
            _ => format!("{k} объектов"),
        },
        Lang::Uk => match (k % 10, k % 100) {
            (1, x) if x != 11 => format!("{k} об'єкт"),
            (2..=4, x) if !(12..=14).contains(&x) => format!("{k} об'єкти"),
            _ => format!("{k} об'єктів"),
        },
        Lang::Ja => format!("{k} 個の項目"),
        Lang::Pt => format!("{k} ite{}", if k == 1 { "m" } else { "ns" }),
        Lang::Zh => format!("{k} 个项目"),
        Lang::ZhTw => format!("{k} 個項目"),
        Lang::Tr => format!("{k} öğe"),
        Lang::Ko => format!("{k}개 항목"),
        Lang::Fr => format!("{k} élément{}", if k == 1 { "" } else { "s" }),
        Lang::De => format!("{k} Element{}", if k == 1 { "" } else { "e" }),
        Lang::Es => format!("{k} elemento{}", if k == 1 { "" } else { "s" }),
        Lang::Ar => match (k, k % 100) {
            (1, _) => format!("{k} عنصر"),
            (2, _) => format!("{k} عنصران"),
            (_, 3..=10) => format!("{k} عناصر"),
            (_, 11..=99) => format!("{k} عنصرًا"),
            _ => format!("{k} عنصر"),
        },
        Lang::En | Lang::Cs => format!("{k} item{}", if k == 1 { "" } else { "s" }),
    }
}

/// Top of the empty area below the last details row, or `None` when rows fill the view.
pub(crate) fn empty_below_top(hdr_h: i32, last_bottom: Option<i32>, client_bottom: i32) -> Option<i32> {
    let top = last_bottom.unwrap_or(hdr_h).max(hdr_h);
    (top < client_bottom).then_some(top)
}

/// Paints over comctl32's themed `LVP_COLUMNDETAIL` divider lines below the last row in Details view.
pub(crate) unsafe fn clear_below_rows(list: HWND, dc: HDC, cr: RECT, count: isize) {
    let hdr = SendMessageW(list, LVM_GETHEADER, 0, 0) as HWND;
    let mut hr: RECT = std::mem::zeroed();
    let hdr_h = if !hdr.is_null() && GetWindowRect(hdr, &mut hr) != 0 { hr.bottom - hr.top } else { 0 };
    let last_bottom = if count > 0 {
        let mut r = RECT { left: LVIR_BOUNDS as i32, ..std::mem::zeroed() };
        if SendMessageW(list, LVM_GETITEMRECT, (count - 1) as usize, &mut r as *mut _ as isize) != 0 { Some(r.bottom) } else { Some(cr.bottom) }
    } else {
        None
    };
    if let Some(top) = empty_below_top(hdr_h, last_bottom, cr.bottom) {
        fill_rect_solid(dc, &rc(0, top, cr.right, cr.bottom), listbg());
    }
}

/// Width of the usage bar in This PC's "Free space" column.
pub(crate) const USAGE_W: i32 = 110;

/// What the text of a row or tile card stands on: the selection (stronger while the list has the focus), a soft tint under
/// the pointer.
pub(crate) fn card_bg(sel: bool, hot: bool, focus: bool) -> u32 {
    let hovered = winrust_common::theme::of(winrust_common::theme::Element::Apps).hovered(listbg());
    match (sel, focus) {
        (true, true) => mix(listbg(), pal().accent, dims().press / 2.0),
        _ if sel || hot => hovered,
        _ => listbg(),
    }
}

/// A row or tile card on `under`: chosen, a copied file waiting to be pasted (a thin accent outline), or under the pointer.
pub(crate) unsafe fn draw_card(dc: HDC, card: RECT, under: u32, sel: bool, hot: bool, focus: bool, copied: bool) {
    let hovered = winrust_common::theme::of(winrust_common::theme::Element::Apps).hovered(under);
    if sel { winrust_common::look::chosen(dc, card, under, corner(card), focus); }
    else if copied { winrust_common::look::outline(dc, card, mix(under, pal().accent, 0.55), if hot { hovered } else { under }, corner(card), 1); }
    else if hot { fill(dc, card, hovered, dp(dims().glow)); }
}

/// The details rows, painted by hand (NM_CUSTOMDRAW of the list): a rounded accent pill with a marker for the selection,
/// a soft one under the pointer, the name bright and the rest dimmed. The thumbnail view keeps the list's own drawing.
pub unsafe fn list_draw(lp: LPARAM) -> LRESULT {
    let cd = &*(lp as *const NMLVCUSTOMDRAW);
    let list = cd.nmcd.hdr.hwndFrom;
    let (drives, thumbs, grouped_icons) = ST.with(|c| c.try_borrow().map_or((false, true, false), |s| (this_pc(&s.dir) && !searching(), s.thumbs, s.grouped_icons && s.glist == list)));
    if grouped_icons { return grouped_icons_draw(lp); } // the system list's date headings, repainted like the details ones
    if thumbs && drives { return drive_tiles::draw(cd); }
    if thumbs {
        // the list paints the pictures and labels; the drag box sits above them
        return match cd.nmcd.dwDrawStage {
            CDDS_PREPAINT => CDRF_NOTIFYPOSTPAINT as isize,
            CDDS_POSTPAINT => {
                let list = cd.nmcd.hdr.hwndFrom;
                let mut cr: RECT = std::mem::zeroed();
                GetClientRect(list, &mut cr);
                draw_link_arrows(list, cd.nmcd.hdc, cr, false);
                if !desk() && type_badges::on() { type_badges::draw_all(list, cd.nmcd.hdc, cr); }
                checks::draw_all(list, cd.nmcd.hdc);
                if let Some(mr) = marquee_rect_for(list) { draw_marquee(cd.nmcd.hdc, cr, mr); }
                CDRF_DODEFAULT as isize
            }
            _ => CDRF_DODEFAULT as isize,
        };
    }
    let dc = cd.nmcd.hdc;
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(list, &mut cr);
    let d = dims();
    thread_local! {
        static LIST_METRICS: Cell<(isize, [i32; 4], isize, i32, i32)> = const { Cell::new((0, [0; 4], 0, 0, 0)) };
    }
    let fetch_metrics = || {
        let cw = [
            SendMessageW(list, LVM_GETCOLUMNWIDTH, 0, 0) as i32,
            SendMessageW(list, LVM_GETCOLUMNWIDTH, 1, 0) as i32,
            SendMessageW(list, LVM_GETCOLUMNWIDTH, 2, 0) as i32,
            SendMessageW(list, LVM_GETCOLUMNWIDTH, 3, 0) as i32,
        ];
        let himl = SendMessageW(list, LVM_GETIMAGELIST, LVSIL_SMALL as usize, 0);
        let (mut iw, mut ih) = (0, 0);
        ImageList_GetIconSize(himl as _, &mut iw, &mut ih);
        (list as isize, cw, himl, iw, ih)
    };
    let get_metrics = || {
        let m = LIST_METRICS.get();
        if m.0 == list as isize { m } else { fetch_metrics() }
    };
    match cd.nmcd.dwDrawStage {
        CDDS_PREPAINT => {
            LIST_METRICS.set(fetch_metrics());
            (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT) as isize
        }
        CDDS_POSTPAINT => {
            let hdr = SendMessageW(list, LVM_GETHEADER, 0, 0) as HWND;
            let mut hr: RECT = std::mem::zeroed();
            let mut top = 0;
            if !hdr.is_null() { GetClientRect(hdr, &mut hr); top = hr.bottom; }
            let n = SendMessageW(list, LVM_GETITEMCOUNT, 0, 0);
            clear_below_rows(list, dc, cr, n);
            if n == 0 {
                // an empty folder says so instead of showing a blank list
                let (f_big, f_txt) = (kept_font(d.empty_glyph, FW_NORMAL, winrust_common::style::icon_face()) as HFONT, kept_font(d.body, FW_NORMAL, ui_face()) as HFONT);
                SetBkMode(dc, TRANSPARENT as i32);
                let mid = cr.bottom / 3;
                let of = SelectObject(dc, f_big);
                let note = ST.with(|c| c.try_borrow().ok().and_then(|s| crate::sh::network_note(&s.dir)));
                let (glyph, msg, hint) = if let Some((msg, hint)) = note {
                    ("\u{E839}", msg, hint)
                } else if crate::listing::loading() {
                    ("\u{E8B7}", t!("Загрузка…", "Loading…", ja: "読み込み中…", pt: "Carregando…", zh: "正在加载…", cs: "Načítání…", es: "Cargando…", de: "Wird geladen…", fr: "Chargement…", tr: "Yükleniyor…", tw: "載入中…", ko: "불러오는 중…", uk: "Завантаження…", ar: "جارٍ التحميل…"), "")
                } else if SEARCHING.with_borrow(|s| s.is_none()) {
                    ("\u{E8B7}", t!("Эта папка пуста", "This folder is empty", ar: "هذا المجلد فارغ", ja: "このフォルダーは空です", pt: "Esta pasta está vazia", zh: "此文件夹为空", es: "Esta carpeta está vacía", de: "Dieser Ordner ist leer", fr: "Ce dossier est vide", tr: "Bu klasör boş", tw: "此資料夾是空的", ko: "이 폴더는 비어 있습니다", uk: "Ця тека порожня"), "")
                } else if crate::finding::search_live() {
                    ("\u{E721}", t!("Поиск…", "Searching…", ar: "جارٍ البحث…", ja: "検索中…", pt: "Procurando…", zh: "正在搜索…", es: "Buscando…", de: "Suche…", fr: "Recherche en cours…", tr: "Aranıyor…", tw: "搜尋中…", ko: "검색 중…", uk: "Пошук…"), "")
                } else {
                    ("\u{E8B7}", t!("Ничего не найдено", "Nothing found", ar: "لم يتم العثور على شيء", ja: "何も見つかりません", pt: "Nada encontrado", zh: "未找到任何内容", es: "No se encontró nada", de: "Nichts gefunden", fr: "Aucun résultat", tr: "Bir şey bulunamadı", tw: "找不到任何項目", ko: "검색 결과가 없습니다", uk: "Нічого не знайдено"), "")
                };
                text(dc, glyph, rc(0, mid - dp(d.empty_up), cr.right, mid + dp(d.empty_down)), mix(listbg(), pal().dim, d.empty_ink), DT_CENTER);
                SelectObject(dc, f_txt);
                text(dc, msg, rc(0, mid + dp(d.empty_msg[0]), cr.right, mid + dp(d.empty_msg[1])), pal().dim, DT_CENTER);
                text(dc, hint, rc(0, mid + dp(d.empty_msg[1]), cr.right, mid + dp(d.empty_hint)), mix(listbg(), pal().dim, d.hint_ink), DT_CENTER);
                SelectObject(dc, of);
            }
            draw_link_arrows(list, dc, cr, true);
            if let Some(mr) = marquee_rect_for(list) {
                draw_marquee(dc, rc(0, top, cr.right, cr.bottom), mr); // the drag box sits above the margins and the rows
            }
            CDRF_DODEFAULT as isize
        }
        CDDS_ITEMPREPAINT => {
            let i = cd.nmcd.dwItemSpec;
            let row = ST.with(|c| {
                let st = c.try_borrow().ok()?;
                let r = st.rows.get(i)?;
                let fetch = (r.icon < 0 && !r.hdr).then(|| (r.name.clone(), r.dir));
                Some((r.name.clone(), r.dir, r.shown_time(), r.size, r.icon, r.hdr, fetch, st.dir.clone()))
            });
            let Some((name, is_dir, time, size, mut icon, hdr, fetch, dir)) = row else { return CDRF_DODEFAULT as isize };
            if let Some((fname, fdir)) = fetch {
                icon = icon_soon(GetParent(list), &dir, i, &fname, fdir);
            }
            let clip = if hdr || !clipcue::any() { clipcue::NONE } else { clipcue::state(&dir.join(&name)) };
            let mut r = RECT { left: LVIR_BOUNDS as i32, ..std::mem::zeroed() };
            SendMessageW(list, LVM_GETITEMRECT, i, &mut r as *mut _ as isize);
            let right = columns_right(cr.right);
            let base = listbg();
            let row_bg = zebra::stripe_bg(base, winrust_common::style::style().light(), zebra::on(), i, hdr);
            let row_r = rc(0, r.top, cr.right, r.bottom);
            fill_rect_solid(dc, &row_r, row_bg);
            if hdr {
                // a group heading: a chevron (folded / unfolded) and its name in the accent colour, never highlighted
                let folded = ST.with_borrow(|st| st.collapsed.contains(&name[1..]));
                draw_group_heading(dc, rc(r.left, r.top, right, r.bottom), &name[1..], folded, ROWHOT.get() == i as isize);
                return CDRF_SKIPDEFAULT as isize;
            }
            let sel = SendMessageW(list, LVM_GETITEMSTATE, i, (LVIS_SELECTED | LVIS_DROPHILITED) as isize) as u32 & (LVIS_SELECTED | LVIS_DROPHILITED) != 0; // or a drag is over it
            let hot = ROWHOT.get() == i as isize;
            let focus = GetFocus() == list;
            let pill = card_rect(r, cr);
            draw_card(dc, pill, row_bg, sel, hot, focus, clip == clipcue::COPY);
            if checks::on() && !drives && (sel || hot) { checks::draw(dc, checks::row_box(r.left, pill), sel); }
            // columns from the header widths cached in CDDS_PREPAINT (left of the row = minus the horizontal scroll)
            let (_, cw, himl, iw, ih) = get_metrics();
            let x = [r.left, r.left + cw[0], r.left + cw[0] + cw[1], r.left + cw[0] + cw[1] + cw[2]];
            let seen = |r: RECT| RectVisible(dc, &r) != 0; // a dragged divider repaints only what is right of it
            let icon_seen = icon >= 0 && seen(rc(0, r.top, x[0] + icon_x() + iw, r.bottom));
            if icon_seen && clip == clipcue::CUT { draw_dimmed(himl, icon, dc, x[0] + icon_x(), (r.top + r.bottom - ih) / 2, iw, ih); } // a cut file waits half-faded, like in Explorer
            else if icon_seen { ImageList_Draw(himl as _, icon, dc, x[0] + icon_x(), (r.top + r.bottom - ih) / 2, ILD_TRANSPARENT); }
            let (f_name, f_det) = list_fonts();
            SetBkMode(dc, TRANSPARENT as i32);
            let of = SelectObject(dc, f_name as HFONT);
            let p = Path::new(&name);
            let hit_of_search = p.is_absolute(); // search hits are absolute paths: the name column shows only the file name
            let shown = if drives { drive_text(&name, 0) } else {
                let raw = if hit_of_search { p.file_name().map_or(name.clone(), |n| n.to_string_lossy().into_owned()) } else { name.clone() };
                crate::shown_name(&raw, false)
            };
            if EDIT_ROW.get() == i as isize {
                let er = EDIT_RECT.get();
                let frame = rc(er.left - (sp(&[S2]) + 1), er.top - (sp(&[S1]) + 1), er.right + (sp(&[S2]) + 1), er.bottom + (sp(&[S1]) + 1));
                winrust_common::look::outline(dc, frame, pal().line, self::pill(), corner(frame), 1);
                fill(dc, rc(frame.left + 1, frame.bottom - sc(2), frame.right - 1, frame.bottom), pal().accent, 0);
            } else if seen(rc(x[0], r.top, x[1], r.bottom)) {
                text(dc, &shown, rc(x[0] + icon_x() + iw + dp(d.icon_gap), pill.top, x[1] - dp(d.cell_end), pill.bottom), pal().text, DT_LEFT);
            }
            SelectObject(dc, f_det as HFONT);
            let dim = if sel { mix(pal().dim, pal().text, d.sel_detail) } else { pal().dim };
            let details = if drives { drive_text(&name, 1) } else { friendly_date(time) };
            text(dc, &details, rc(x[1] + dp(d.cell_x), pill.top, x[2] - dp(d.cell_end), pill.bottom), dim, DT_LEFT);
            if let Some(cap) = if drives { drive_info(&name).and_then(|d| d.2) } else { None } {
                // how full the drive is, right of its free space; a column too narrow for both keeps the number
                let (right, mid) = (x[2] - dp(d.num_end), (pill.top + pill.bottom) / 2);
                if x[1] + dp(d.cell_x) + sp(&[S4]) + label_width(dc, &details) <= right - sc(USAGE_W) {
                    usage_bar(dc, rc(right - sc(USAGE_W), mid - dp(d.side_bar_h) / 2, right, mid - dp(d.side_bar_h) / 2 + dp(d.side_bar_h)), row_bg, cap);
                }
            }
            let kind = if drives { drive_text(&name, 2) } else { kind_text(&dir, &name, is_dir) };
            text(dc, &kind, rc(x[2] + dp(d.cell_x), pill.top, x[3] - dp(d.cell_end), pill.bottom), dim, DT_LEFT | DT_PATH_ELLIPSIS);
            if drives || size != SIZE_UNKNOWN { // folders show their size once the background walk has found it
                let capacity = if drives { drive_text(&name, 3) } else { size_text(size) };
                text(dc, &capacity, rc(x[3] + sp(&[S4, S1]), pill.top, x[3] + cw[3] - dp(d.num_end), pill.bottom), dim, DT_LEFT);
            }
            SelectObject(dc, of);
            CDRF_SKIPDEFAULT as isize
        }
        _ => CDRF_DODEFAULT as isize,
    }
}
