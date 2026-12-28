//! rust-explorer --bin: sorting, layout metrics, header painting, and row drawing.

use super::ui::selected;
use super::*;
use crate::ui::{self, dp};
use crate::{icon_of, name_key, put, size_text, sort_by};
use windows_sys::Win32::{Graphics::Gdi::*, UI::{Controls::*, Input::KeyboardAndMouse::GetFocus, Shell::{SHGSI_ICON, SHGSI_LARGEICON, SHGetStockIconInfo, SHSTOCKICONINFO, SIID_RECYCLER, SIID_RECYCLERFULL}, WindowsAndMessaging::*}};
use winrust_common::{caption, style::{mix, WHITE}, t, tf};

/// Orders the items by the sorted column: 0 name, 1 original folder, 2 date deleted, 3 size.
pub(super) fn sort(v: &mut [Item], col: usize, asc: bool) {
    let name = |i: &Item| i.orig.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = |i: &Item| i.orig.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    match col {
        1 => sort_by(v, asc, |i| name_key(&dir(i))),
        2 => sort_by(v, asc, |i| i.deleted),
        3 => sort_by(v, asc, |i| i.size),
        _ => sort_by(v, asc, |i| name_key(&name(i))),
    }
}

/// The search: every word of `q` somewhere in the item's original path, case ignored.
pub(super) fn matches(it: &Item, q: &str) -> bool {
    let p = it.orig.to_string_lossy().to_lowercase();
    q.split_whitespace().all(|w| p.contains(&w.to_lowercase()))
}

// ---------- the window ----------

pub(super) fn rc(l: i32, t: i32, r: i32, b: i32) -> RECT { RECT { left: l, top: t, right: r, bottom: b } }
pub(super) fn inside(r: &RECT, x: i32, y: i32) -> bool { x >= r.left && x < r.right && y >= r.top && y < r.bottom }
pub(super) fn title() -> &'static str { t!("Корзина", "Recycle Bin", ar: "سلة المحذوفات", ja: "ごみ箱", pt: "Lixeira", zh: "回收站", es: "Papelera de reciclaje", de: "Papierkorb", fr: "Corbeille", tr: "Geri Dönüşüm Kutusu", tw: "資源回收筒", ko: "휴지통", uk: "Кошик") }

pub(super) fn fonts() -> [HFONT; 4] {
    if FONTS.get()[0] == 0 {
        let d = ui::dims();
        FONTS.set([ui::font(d.title, FW_SEMIBOLD, ui::ui_face()), ui::font(d.body, FW_MEDIUM, ui::ui_face()), ui::font(d.detail, FW_NORMAL, ui::ui_face()), ui::font(d.body, FW_NORMAL, winrust_common::style::icon_face())]);
    }
    FONTS.get().map(|f| f as HFONT)
}

pub(super) fn label(id: usize) -> &'static str {
    match id {
        RESTORE => t!("Восстановить", "Restore", ar: "استعادة", ja: "元に戻す", pt: "Restaurar", zh: "还原", es: "Restaurar", de: "Wiederherstellen", fr: "Restaurer", tr: "Geri yükle", tw: "還原", uk: "Відновити"),
        DELETE => t!("Удалить", "Delete", ar: "حذف", ja: "削除", pt: "Excluir", zh: "删除", es: "Eliminar", de: "Löschen", fr: "Supprimer", tr: "Sil", tw: "刪除", uk: "Видалити"),
        // with a search it acts on what is shown, and says so
        RESTORE_ALL if !QUERY.with_borrow(|q| q.trim().is_empty()) => t!("Восстановить найденные", "Restore found", ar: "استعادة ما وُجد", ja: "見つかった項目を元に戻す", pt: "Restaurar encontrados", zh: "还原找到的项目", es: "Restaurar los encontrados", de: "Gefundene wiederherstellen", fr: "Restaurer les éléments trouvés", tr: "Bulunanları geri yükle", tw: "還原找到的項目", uk: "Відновити знайдені"),
        RESTORE_ALL => t!("Восстановить все", "Restore all", ar: "استعادة الكل", ja: "すべて元に戻す", pt: "Restaurar tudo", zh: "全部还原", es: "Restaurar todo", de: "Alle wiederherstellen", fr: "Tout restaurer", tr: "Hepsini geri yükle", tw: "全部還原", uk: "Відновити всі"),
        _ => t!("Очистить корзину", "Empty Recycle Bin", ar: "إفراغ سلة المحذوفات", ja: "ごみ箱を空にする", pt: "Esvaziar Lixeira", zh: "清空回收站", es: "Vaciar la Papelera de reciclaje", de: "Papierkorb leeren", fr: "Vider la Corbeille", tr: "Geri Dönüşüm Kutusu'nu boşalt", tw: "清理資源回收筒", uk: "Очистити Кошик"),
    }
}

pub(super) fn glyph(id: usize) -> &'static str {
    match id { RESTORE => "\u{E7A7}", DELETE => "\u{E74D}", RESTORE_ALL => "\u{E777}", _ => "\u{E894}" }
}

pub(super) fn count() -> usize { ITEMS.with_borrow(|v| v.len()) }

pub(super) fn enabled(id: usize) -> bool {
    if LOADING.get() { return false; }
    match id {
        RESTORE | DELETE => !selected().is_empty(),
        EMPTY => ALL.with_borrow(|v| !v.is_empty()), // the whole bin, whatever the search shows
        _ => count() > 0,
    }
}

/// The header buttons, in a row under the title, as wide as their labels.
pub(super) unsafe fn buttons(h: HWND) -> Vec<(usize, RECT)> {
    let d = ui::dims();
    let dc = GetDC(h);
    let of = SelectObject(dc, fonts()[1] as _);
    let top = caption::content(h).top;
    let (y0, y1) = (top + dp(d.btn_row[0]), top + dp(d.btn_row[1]));
    let mut x = dp(d.page_x);
    let v: Vec<(usize, RECT)> = BTNS.iter().map(|&id| {
        let s: Vec<u16> = label(id).encode_utf16().collect();
        let mut sz: SIZE = std::mem::zeroed();
        GetTextExtentPoint32W(dc, s.as_ptr(), s.len() as i32, &mut sz);
        let width = dp(d.btn_text) + sz.cx + dp(d.btn_after);
        let r = rc(x, y0, x + width, y1);
        x += width + dp(d.btn_gap);
        (id, r)
    }).collect();
    SelectObject(dc, of);
    ReleaseDC(h, dc);
    v
}

/// The search pill, top right.
pub(super) unsafe fn search_rect(h: HWND) -> RECT {
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    let d = ui::dims();
    let right = cr.right - dp(d.page_x);
    let top = caption::content(h).top;
    rc((right - dp(d.find_w[0])).max(dp(d.find_w[1])), top + dp(d.find_row[0]), right, top + dp(d.find_row[1]))
}

/// "Scanning the Recycle Bin…" while the folders are listed, then "Loading 12,400 / 27,259 (45%)".
pub(super) fn progress_text() -> String {
    let (done, total) = (READ.load(Relaxed), TOTAL.load(Relaxed));
    if PHASE.load(Relaxed) == 2 && total > 0 {
        let (n, pct) = (done.min(total), done.min(total) * 100 / total);
        tf!("Загрузка {} из {} ({}%)", "Loading {} of {} ({}%)", ar: "جارٍ التحميل {} من {} ({}%)", ja: "読み込み中 {} / {} ({}%)", pt: "Carregando {} de {} ({}%)", zh: "正在加载 {} / {}（{}%）", es: "Cargando {} de {} ({}%)", de: "Lade {} von {} ({}%)", fr: "Chargement de {} sur {} ({}%)", tr: "{} / {} yükleniyor (%{})", tw: "正在載入 {} / {}（{}%）", cs: "Načítání {} z {} ({}%)", ko: "{} / {} 불러오는 중 ({}%)", uk: "Завантаження {} із {} ({}%)", n, total, pct)
    } else {
        t!("Сканирование корзины…", "Scanning the Recycle Bin…", ar: "جارٍ فحص سلة المحذوفات…", ja: "ごみ箱をスキャンしています…", pt: "Verificando a Lixeira…", zh: "正在扫描回收站…", es: "Analizando la Papelera de reciclaje…", de: "Papierkorb wird durchsucht…", fr: "Analyse de la Corbeille…", tr: "Geri Dönüşüm Kutusu taranıyor…", tw: "正在掃描資源回收筒…", cs: "Prohledávání koše…", ko: "휴지통을 살펴보는 중…", uk: "Сканування Кошика…").to_string()
    }
}

/// "5 275 items · 12.4 GB", or that the bin is empty.
pub(super) fn summary() -> String {
    if LOADING.get() { return progress_text(); }
    ALL.with_borrow(|v| {
        if v.is_empty() { return t!("Пусто", "Empty", ar: "إفراغ", ja: "空です", pt: "Vazia", zh: "空", es: "Vacía", de: "Leer", fr: "Vide", tr: "Boş", tw: "空", uk: "Порожньо").to_string(); }
        let shown = ITEMS.with_borrow(|s| s.len());
        if shown != v.len() { return tf!("Найдено: {} из {}", "{} of {} items", ar: "{} من {} عنصر", ja: "{} / {} 個の項目", pt: "{} de {} itens", zh: "{} / {} 个项目", es: "{} de {} elementos", de: "{} von {} Elementen", fr: "{} sur {} éléments", tr: "{} / {} öğe", tw: "{} / {} 個項目", uk: "Знайдено: {} із {}", shown, v.len()); }
        let total: u64 = v.iter().map(|i| i.size).sum();
        tf!("Объектов: {} · {}", "{} items · {}", ar: "{} عنصر · {}", ja: "{} 個の項目 · {}", pt: "{} itens · {}", zh: "{} 个项目 · {}", es: "{} elementos · {}", de: "{} Elemente · {}", fr: "{} éléments · {}", tr: "{} öğe · {}", tw: "{} 個項目 · {}", uk: "Елементів: {} · {}", v.len(), size_text(total))
    })
}

pub(super) unsafe fn paint(h: HWND, printed: HDC) {
    let p = winrust_common::look::Painting::new(h, printed);
    let wdc = p.dc;
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    thread_local!(static FRAME: winrust_common::backbuf::BackBuffer = const { winrust_common::backbuf::BackBuffer::new() });
    let dc = FRAME.with(|f| f.get(wdc, cr.right, cr.bottom));
    if dc.is_null() { return; }
    let (pal, d) = (ui::pal(), ui::dims());
    ui::fill_rect_solid(dc, &cr, pal.bg);
    SetBkMode(dc, TRANSPARENT as i32);
    let [f_title, f_body, f_small, f_glyph] = fonts();
    // the bin's own icon, full or empty, on a soft tile
    let bar = caption::content(h).top;
    let tile = rc(dp(d.page_x), bar + dp(d.head_tile_y), dp(d.page_x + d.head_tile), bar + dp(d.head_tile_y + d.head_tile));
    ui::fill(dc, tile, mix(pal.bg, pal.text, d.btn_rest), dp(d.glow));
    if BIG_ICON.get() == 0 {
        let mut si: SHSTOCKICONINFO = std::mem::zeroed();
        si.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
        let id = if ALL.with_borrow(|v| !v.is_empty()) { SIID_RECYCLERFULL } else { SIID_RECYCLER };
        if SHGetStockIconInfo(id, SHGSI_ICON | SHGSI_LARGEICON, &mut si) >= 0 { BIG_ICON.set(si.hIcon as isize); }
    }
    let isz = dp(d.head_icon);
    DrawIconEx(dc, tile.left + (dp(d.head_tile) - isz) / 2, tile.top + (dp(d.head_tile) - isz) / 2, BIG_ICON.get() as HICON, isz, isz, 0, ptr::null_mut(), DI_NORMAL);
    let tx = tile.right + dp(d.head_gap);
    let of = SelectObject(dc, f_title as _);
    ui::text(dc, title(), rc(tx, bar + dp(d.head_title[0]), cr.right, bar + dp(d.head_title[1])), pal.text, DT_LEFT);
    SelectObject(dc, f_small as _);
    ui::text(dc, &summary(), rc(tx, bar + dp(d.head_sum[0]), cr.right, bar + dp(d.head_sum[1])), pal.dim, DT_LEFT);
    // a thin bar along the header while the bin is being scanned, so a full bin shows how far it is
    if LOADING.get() {
        let y = bar + dp(d.btn_row[1] + d.glow_small);
        let track = rc(dp(d.page_x), y, cr.right - dp(d.page_x), y + dp(d.btn_gap / 2.0));
        ui::fill(dc, track, mix(pal.bg, pal.text, d.btn_rest), dp(d.glow_small));
        let total = TOTAL.load(Relaxed);
        if total > 0 {
            let done = READ.load(Relaxed).min(total);
            let w = (track.right - track.left) as i64 * done as i64 / total as i64;
            if w > 0 { ui::fill(dc, rc(track.left, track.top, track.left + w as i32, track.bottom), pal.accent, dp(d.glow_small)); }
        }
    }
    // the search pill around the edit box: an accent ring while it has the focus
    let sr = search_rect(h);
    if GetFocus() == EDIT.get() { ui::fill(dc, sr, pal.accent, dp(d.glow)); }
    ui::fill(dc, rc(sr.left + 2, sr.top + 2, sr.right - 2, sr.bottom - 2), ui::pill(), dp(d.glow));
    SelectObject(dc, f_glyph as _);
    ui::text(dc, "\u{E721}", rc(sr.left + dp(d.find_glyph[0]), sr.top, sr.left + dp(d.find_glyph[1]), sr.bottom), pal.dim, DT_LEFT);
    // pill buttons: restore in the accent colour, the rest plain; greyed when they have nothing to act on
    for (id, r) in buttons(h) {
        let (en, hot) = (enabled(id), HOT.get() == id);
        let (bg, fg) = match id {
            _ if !en => (mix(pal.bg, pal.text, d.btn_off), ui::off()),
            RESTORE => (if hot { mix(pal.accent, WHITE, d.main_hot) } else { pal.accent }, winrust_common::style::on_accent()),
            EMPTY => (mix(pal.bg, pal.accent, if hot { d.danger_hot } else { d.danger_rest }), mix(pal.accent, pal.text, d.danger_ink)),
            _ => (mix(pal.bg, pal.text, if hot { d.btn_hot } else { d.btn_rest }), pal.text),
        };
        ui::fill(dc, r, bg, dp(d.glow));
        SelectObject(dc, f_glyph as _);
        ui::text(dc, glyph(id), rc(r.left + dp(d.btn_glyph[0]), r.top, r.left + dp(d.btn_glyph[1]), r.bottom), fg, DT_LEFT);
        SelectObject(dc, f_body as _);
        ui::text(dc, label(id), rc(r.left + dp(d.btn_text), r.top, r.right - dp(d.btn_end), r.bottom), fg, DT_LEFT);
    }
    SelectObject(dc, of);
    BitBlt(wdc, 0, 0, cr.right, cr.bottom, dc, 0, 0, SRCCOPY);
    caption::paint(h, wdc);
}

/// The rows, painted like the file manager's: accent pill for the selection, a soft one under the pointer.
pub(super) unsafe fn draw(lp: LPARAM) -> LRESULT {
    let cd = &*(lp as *const NMLVCUSTOMDRAW);
    let list = cd.nmcd.hdr.hwndFrom;
    let dc = cd.nmcd.hdc;
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(list, &mut cr);
    let pal = ui::pal();
    let d = ui::dims();
    let [_, f_body, f_small, _] = fonts();
    match cd.nmcd.dwDrawStage {
        CDDS_PREPAINT => (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT) as isize,
        CDDS_POSTPAINT => {
            ui::clear_below_rows(list, dc, cr, count() as isize);
            if count() == 0 && LOADING.get() {
                let mid = cr.bottom / 3;
                SetBkMode(dc, TRANSPARENT as i32);
                let of = SelectObject(dc, f_body as _);
                ui::text(dc, &progress_text(), rc(0, mid, cr.right, mid + dp(d.empty_msg[1] - d.empty_msg[0])), pal.dim, DT_CENTER);
                SelectObject(dc, of);
            } else if count() == 0 {
                let big = ui::kept_font(d.empty_glyph, FW_NORMAL, winrust_common::style::icon_face()) as HFONT;
                SetBkMode(dc, TRANSPARENT as i32);
                let mid = cr.bottom / 3;
                let of = SelectObject(dc, big as _);
                ui::text(dc, "\u{E74D}", rc(0, mid - dp(d.empty_up), cr.right, mid + dp(d.empty_down)), mix(ui::listbg(), pal.dim, d.empty_ink), DT_CENTER);
                SelectObject(dc, f_body as _);
                let msg = if QUERY.with_borrow(|q| q.trim().is_empty()) { t!("Корзина пуста", "The Recycle Bin is empty", ar: "سلة المحذوفات فارغة", ja: "ごみ箱は空です", pt: "A Lixeira está vazia", zh: "回收站为空", es: "La Papelera de reciclaje está vacía", de: "Der Papierkorb ist leer", fr: "La Corbeille est vide", tr: "Geri Dönüşüm Kutusu boş", tw: "資源回收筒是空的", uk: "Кошик порожній") } else { t!("Ничего не найдено", "Nothing found", ar: "لم يتم العثور على شيء", ja: "何も見つかりません", pt: "Nada encontrado", zh: "未找到任何内容", es: "No se encontró nada", de: "Nichts gefunden", fr: "Aucun résultat", tr: "Bir şey bulunamadı", tw: "找不到任何項目", ko: "검색 결과가 없습니다", uk: "Нічого не знайдено") };
                ui::text(dc, msg, rc(0, mid + dp(d.empty_msg[0]), cr.right, mid + dp(d.empty_msg[1])), pal.dim, DT_CENTER);
                SelectObject(dc, of);
            }
            CDRF_DODEFAULT as isize
        }
        CDDS_ITEMPREPAINT => {
            let i = cd.nmcd.dwItemSpec;
            let row = ITEMS.with(|c| {
                let v = c.try_borrow().ok()?;
                let it = v.get(i)?;
                let fetch = (it.icon < 0).then(|| (it.orig.clone(), it.dir));
                let name = it.orig.file_name().map_or_else(|| it.orig.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned());
                Some((name, it.orig.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(), it.deleted, it.size, it.icon, fetch))
            });
            let Some((name, from, deleted, size, mut icon, fetch)) = row else { return CDRF_DODEFAULT as isize };
            if let Some((orig, dir)) = fetch {
                icon = icon_of(&orig, dir);
                ITEMS.with(|c| if let Ok(mut v) = c.try_borrow_mut() {
                    if let Some(it) = v.get_mut(i).filter(|it| it.orig == orig && it.dir == dir && it.icon < 0) {
                        it.icon = icon;
                    }
                });
            }
            let mut r = RECT { left: LVIR_BOUNDS as i32, ..std::mem::zeroed() };
            put(list, LVM_GETITEMRECT, i, &mut r as *mut _ as isize);
            ui::fill_rect_solid(dc, &rc(0, r.top, cr.right, r.bottom), ui::listbg());
            let sel = put(list, LVM_GETITEMSTATE, i, LVIS_SELECTED as isize) as u32 & LVIS_SELECTED != 0;
            let hot = ui::row_hot() == i as isize;
            let focus = GetFocus() == list;
            // the file manager's selection and hover
            let pill = rc(dp(d.row_inset), r.top + dp(d.row_edge), cr.right - dp(d.row_inset), r.bottom - dp(d.row_edge));
            if sel {
                winrust_common::look::chosen(dc, pill, ui::listbg(), ui::corner(pill), focus);
            } else if hot {
                ui::fill(dc, pill, winrust_common::theme::of(winrust_common::theme::Element::Apps).hovered(ui::listbg()), dp(d.glow));
            }
            let cw = [
                put(list, LVM_GETCOLUMNWIDTH, 0, 0) as i32,
                put(list, LVM_GETCOLUMNWIDTH, 1, 0) as i32,
                put(list, LVM_GETCOLUMNWIDTH, 2, 0) as i32,
                put(list, LVM_GETCOLUMNWIDTH, 3, 0) as i32,
            ];
            let x = [r.left, r.left + cw[0], r.left + cw[0] + cw[1], r.left + cw[0] + cw[1] + cw[2]];
            let himl = put(list, LVM_GETIMAGELIST, LVSIL_SMALL as usize, 0);
            let (mut iw, mut ih) = (0, 0);
            ImageList_GetIconSize(himl as _, &mut iw, &mut ih);
            if icon >= 0 { ImageList_Draw(himl as _, icon, dc, x[0] + dp(d.icon_x), (r.top + r.bottom - ih) / 2, ILD_TRANSPARENT); }
            SetBkMode(dc, TRANSPARENT as i32);
            let of = SelectObject(dc, f_body as _);
            ui::text(dc, &name, rc(x[0] + dp(d.icon_x) + iw + dp(d.icon_gap), r.top, x[1] - dp(d.cell_end), r.bottom), pal.text, DT_LEFT);
            SelectObject(dc, f_small as _);
            let dim = if sel { mix(pal.dim, pal.text, d.sel_detail) } else { pal.dim };
            ui::text(dc, &from, rc(x[1] + dp(d.cell_x), r.top, x[2] - dp(d.cell_end), r.bottom), dim, DT_LEFT | DT_PATH_ELLIPSIS);
            ui::text(dc, &ui::friendly_date(deleted), rc(x[2] + dp(d.cell_x), r.top, x[3] - dp(d.cell_end), r.bottom), dim, DT_LEFT);
            ui::text(dc, &size_text(size), rc(x[3], r.top, x[3] + cw[3] - dp(d.num_end), r.bottom), dim, DT_RIGHT);
            SelectObject(dc, of);
            CDRF_SKIPDEFAULT as isize
        }
        _ => CDRF_DODEFAULT as isize,
    }
}

