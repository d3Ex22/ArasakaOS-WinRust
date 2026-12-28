use std::ptr::null;
use winapi::shared::windef::HWND;
use super::*;

/// Asks for the paint that found the state in use.
pub const REPAINT_TIMER: usize = 78;
pub const TOAST_TIMER: usize = 79;

/// A button of the header without its label: only the icon, the label is its tooltip.
pub fn icon_btn_w() -> f64 {
    steps(&[S7, S4, S2])
}

/// The header's buttons lose their labels from the left until together they fit in `room`, so that they never reach the search.
fn fit_buttons(widths: &mut [i32], icon: i32, room: i32) {
    for i in 0..widths.len() {
        if widths.iter().sum::<i32>() <= room {
            return;
        }
        widths[i] = widths[i].min(icon);
    }
}

impl App {
    // ================= раскладка =================
    pub fn compute_layout(&self, g: &G, ui: &Ui, d: &Data, w: i32, h: i32) -> Lay {
        let s = g.s;
        let px = |v: f64| (v * s).round() as i32;
        let nav_w = px(if ui.nav_open { rail_open() } else { rail_w() });
        let nav = R::new(0, 0, nav_w, h);
        let (pitch, first) = (steps(&[S7, S4, S5]), steps(&[S7, S4, S7]));
        let nav_toggle = R::new(0, px(steps(&[S3])), px(rail_w()), px(steps(&[S3]) + pitch));
        let nav_items: Vec<R> = (0..NAV.len()).map(|i| R::new(0, px(first + i as f64 * pitch), nav_w, px(first + (i + 1) as f64 * pitch))).collect();
        let band = R::new(nav_w, 0, w, px(band_h()));
        let title_l = band.l + px(steps(&[S6, S2]));
        let (btn_t, btn_b) = (px(steps(&[S4, S1])), px(steps(&[S7, S4, S4, S1])));
        // кнопки справа налево
        let mut buttons = vec![];
        let mut right = band.r - px(steps(&[S5]));
        // like Windows' own: with Explorer selected on "Processes" the button restarts it instead of taking the desktop away
        let restart = ui.page == Page::Processes && ui.sel.as_ref().and_then(|k| ui.rows.iter().find(|r| &r.key == k)).is_some_and(crate::restart::offered);
        let mut all = page_buttons(ui.page);
        if let Some(b) = all.iter_mut().find(|b| restart && b.0 == Btn::EndTask) {
            *b = (Btn::Restart, crate::restart::label(), '\u{E72C}');
        }
        let mut widths: Vec<i32> = all.iter().map(|b| if b.1.is_empty() { px(icon_btn_w()) } else { g.text_w(b.1, Font::Ui) + px(steps(&[S7, S4, S6])) }).collect();
        let search_l = title_l + (g.text_w(page_title(ui.page), Font::Title) + px(steps(&[S6, S2]))).max(px(190.0));
        let cue_w = g.text_w(search_placeholder(), Font::Ui);
        let need_search = search_min_w(cue_w, s).max(px(dims().search_min as f64));
        if ui.page_has_search() {
            let room = right - search_l - need_search - px(steps(&[S5])) - px(steps(&[S2])) * all.len() as i32;
            fit_buttons(&mut widths, px(icon_btn_w()), room);
        }
        for ((btn, label, glyph), bw) in all.into_iter().zip(widths).rev() {
            let r = R::new(right - bw, btn_t, right, btn_b);
            buttons.push((r, btn, label, glyph));
            right -= bw + px(steps(&[S2]));
        }
        buttons.reverse();
        let btn_left = buttons.first().map_or(band.r, |b| b.0.l);
        let room_r = btn_left - px(steps(&[S5]));
        let sw = px(SEARCH_MAX_LOGICAL).max(need_search).min((room_r - search_l).max(px(SEARCH_MIN_LOGICAL)));
        let sx = ((band.l + btn_left) / 2 - sw / 2 + px(steps(&[S7, S4, S7, S2]))).min(room_r - sw).max(search_l);
        let search = R::new(sx, btn_t, sx + sw, btn_b);
        // the title ends with an ellipsis before the field or the buttons
        let title = R::new(title_l, 0, if ui.page_has_search() { sx } else { btn_left } - px(steps(&[S3])), band.b);
        let search_cue = search_cue_for_width(sw, cue_w, s, lang!());
        let body = R::new(nav_w, band.b, w, h);
        let mut lay = Lay {
            client: R::new(0, 0, w, h),
            nav,
            nav_toggle,
            nav_items,
            band,
            title,
            search,
            search_cue,
            buttons,
            body,
            header: R::new(0, 0, 0, 0),
            rows_area: R::new(0, 0, 0, 0),
            cols: vec![],
            col_x: vec![],
            vbar: R::new(0, 0, 0, 0),
            perf_list: R::new(0, 0, 0, 0),
            perf_items: vec![],
            perf_main: R::new(0, 0, 0, 0),
            perf_content_h: 0.0,
            perf_last_bottom: 0,
            setting_cards: vec![],
            run_panel: R::new(0, 0, 0, 0),
            run_label: R::new(0, 0, 0, 0),
            run_input: R::new(0, 0, 0, 0),
            run_ok: R::new(0, 0, 0, 0),
            run_cancel: R::new(0, 0, 0, 0),
            run_browse: R::new(0, 0, 0, 0),
        };
        if ui.has_table() {
            let cols = columns(ui.page);
            let hh = px(if ui.page == Page::Processes { 56.0 } else { 36.0 });
            lay.header = R::new(body.l, body.t, body.r, body.t + hh);
            lay.rows_area = R::new(body.l, body.t + hh, body.r, body.b);
            lay.cols = order::shown(&order::whole(d.cfg.cols.get(&(ui.page as usize)), cols.len()));
            let least = px(140.0);
            let mut ws: Vec<i32> = lay.cols.iter().map(|&i| px(col_width(&d.cfg, ui.page, i, cols[i].w))).collect();
            let flexible = lay.cols.iter().any(|&i| cols[i].w == 0.0);
            // a text column the user has not resized widens to its widest cell from the flexible column's room, or the
            // free room past the last column; the columns that nearly fit come first
            let mut spare = body.w() - ws.iter().sum::<i32>() - if flexible { least } else { 0 };
            let pad = 2 * px(steps(&[S4]));
            let mut grows: Vec<(i32, usize)> = lay
                .cols
                .iter()
                .enumerate()
                .skip(1)
                .map(|(n, &i)| (n, i, &cols[i]))
                .filter(|&(_, i, c)| c.w > 0.0 && c.align == Align::Left && c.metric.is_none() && col_width(&d.cfg, ui.page, i, c.w) == c.w)
                .map(|(n, i, c)| {
                    let mut seen = HashSet::new();
                    let cells = ui.rows.iter().filter_map(|r| r.cells.get(i)).filter(|t| seen.insert(t.as_str())).map(|t| g.text_w(t, Font::Ui));
                    (cells.chain([g.text_w(c.title, Font::Semibold)]).max().unwrap_or(0) + pad - ws[n], n)
                })
                .collect();
            grows.sort_unstable();
            for (grow, n) in grows {
                let grow = grow.clamp(0, spare.max(0));
                ws[n] += grow;
                spare -= grow;
            }
            let rest = (body.w() - ws.iter().sum::<i32>()).max(least);
            let mut x = body.l;
            lay.col_x.push(x);
            for (&i, w) in lay.cols.iter().zip(ws) {
                x += if cols[i].w == 0.0 { rest } else { w };
                lay.col_x.push(x);
            }
            lay.vbar = lay.rows_area;
        }
        match ui.page {
            Page::Performance => {
                // «Сводка графиков»: список ресурсов убран, график занимает всю страницу
                if d.cfg.summary {
                    lay.perf_list = R::new(body.l, body.t, body.l, body.b);
                    lay.perf_main = R::new(body.l + px(steps(&[S6])), body.t + px(steps(&[S4])), body.r - px(steps(&[S6])), body.b - px(steps(&[S4])));
                } else {
                    let wide = px(268.0);
                    let list_w = wide.min((body.w() / 3).max(wide - px(steps(&[S7, S7, S6, S2]))));
                    lay.perf_list = R::new(body.l, body.t, body.l + list_w, body.b);
                    let n = perf_kinds(d).len().max(1) as i32;
                    let item_h = px(steps(&[S7, S4, S7, S4, S5])).min((body.h() - px(steps(&[S6]))) / n); // при множестве устройств пункты сжимаются
                    lay.perf_items = (0..n).map(|i| R::new(lay.perf_list.l + px(steps(&[S3])), body.t + px(steps(&[S4])) + i * item_h, lay.perf_list.r - px(steps(&[S3])), body.t + px(steps(&[S4])) + (i + 1) * item_h)).collect();
                    lay.perf_main = R::new(lay.perf_list.r + px(steps(&[S7])), body.t + px(steps(&[S6])), body.r - px(steps(&[S7])), body.b - px(steps(&[S5])));
                    lay.vbar = R::new(lay.perf_list.r + px(1.0), lay.perf_main.t, body.r, lay.perf_main.b);
                    let pl = perf_layout(lay.perf_main, s, perf_metrics(d, ui.perf_sel));
                    lay.perf_content_h = pl.content_h as f64;
                    lay.perf_last_bottom = pl.last_bottom;
                }
            }
            Page::Settings => {
                let ids = [SettingId::Theme, SettingId::Tray, SettingId::Autostart, SettingId::Etw, SettingId::GpuTemp, SettingId::AskEnd];
                let cw = (body.w() - px(steps(&[S7, S4, S6]))).min(px(900.0));
                lay.setting_cards = ids.iter().enumerate().map(|(i, id)| (R::new(body.l + px(steps(&[S7])), body.t + px(steps(&[S6])) + i as i32 * px(steps(&[S7, S4, S7, S4, S5])), body.l + px(steps(&[S7])) + cw, body.t + px(steps(&[S6])) + i as i32 * px(steps(&[S7, S4, S7, S4, S5])) + px(steps(&[S7, S4, S7, S4, S1]))), *id)).collect();
            }
            _ => {}
        }
        // окно «Запустить новую задачу» — по центру рабочей области
        if ui.run {
            let w = px(560.0).min(body.w() - px(40.0));
            let h = px(196.0);
            let x = body.l + (body.w() - w) / 2;
            let y = body.t + ((body.h() - h) / 2 - px(56.0)).max(px(16.0));
            lay.run_panel = R::new(x, y, x + w, y + h);
            lay.run_label = R::new(x + px(24.0), y + px(56.0), x + px(24.0) + px(58.0), y + px(56.0) + px(30.0));
            lay.run_input = R::new(x + px(24.0) + px(66.0), y + px(56.0), x + w - px(24.0), y + px(56.0) + px(30.0));
            // кнопки справа налево: «Обзор…», «Отмена», «ОК» (как в «Выполнить»)
            let bw = px(96.0);
            let (bt, bb) = (y + h - px(26.0) - px(30.0), y + h - px(26.0));
            lay.run_browse = R::new(x + w - px(24.0) - bw, bt, x + w - px(24.0), bb);
            lay.run_cancel = R::new(lay.run_browse.l - px(12.0) - bw, bt, lay.run_browse.l - px(12.0), bb);
            lay.run_ok = R::new(lay.run_cancel.l - px(12.0) - bw, bt, lay.run_cancel.l - px(12.0), bb);
        }
        lay
    }

    pub(super) fn scroll_area_h(&self, ui: &Ui, lay: &Lay) -> f64 {
        match ui.page {
            Page::Performance => lay.perf_main.h() as f64,
            _ if ui.has_table() => lay.rows_area.h() as f64,
            _ => lay.body.h() as f64,
        }
    }

    pub(super) fn content_height(&self, g: &G, ui: &Ui, lay: &Lay, d: &Data) -> f64 {
        match ui.page {
            Page::Performance => lay.perf_content_h,
            Page::Insights => {
                let w = (lay.body.w() - g.sp(&[S7, S4, S6])).min(g.px(900.0));
                d.hints().iter().map(|h| (g.wrap_h(h, Font::Ui, w - g.sp(&[S7, S4])) + g.sp(&[S7, S4, S1])) as f64).sum::<f64>() + g.sp(&[S7, S4]) as f64
            }
            _ => ui.rows.len() as f64 * g.px(row_h()) as f64,
        }
    }

    // ================= рисование =================
    pub fn paint(&self, hwnd: HWND, printed: winapi::shared::windef::HDC) {
        let (Ok(d), Ok(mut ui)) = (self.data.try_borrow(), self.ui.try_borrow_mut()) else {
            // the state is in use further up the stack: left invalid, the window would get WM_PAINT again at once, in a loop
            unsafe {
                ValidateRect(hwnd, null());
                SetTimer(hwnd, REPAINT_TIMER, 15, None);
            }
            return;
        };
        // a column that has just widened moves the parts this painting does not reach
        let mut moved = false;
        unsafe {
            let p = winrust_common::look::Painting::new(hwnd as _, printed as _);
            let hdc = p.dc as winapi::shared::windef::HDC;
            let c = winrust_common::caption::content(hwnd as _);
            let (w, h) = (c.right - c.left, c.bottom - c.top);
            if w > 0 && h > 0 {
                let mem = winapi::um::wingdi::CreateCompatibleDC(hdc);
                let bmp = winapi::um::wingdi::CreateCompatibleBitmap(hdc, w, h);
                let old = winapi::um::wingdi::SelectObject(mem, bmp as *mut _);
                // `seen` answers in the content's coordinates, below the caption
                let saved = winapi::um::wingdi::SaveDC(hdc);
                winapi::um::wingdi::OffsetViewportOrgEx(hdc, c.left, c.top, std::ptr::null_mut());
                let fonts = self.fonts.borrow();
                let g = G { dc: mem, seen: hdc, s: self.scale, th: ui.th, fonts: &fonts };
                let lay = self.compute_layout(&g, &ui, &d, w, h);
                // прокрутка не должна выходить за содержимое
                let area_h = self.scroll_area_h(&ui, &lay);
                let max_scroll = (self.content_height(&g, &ui, &lay, &d) - area_h).max(0.0);
                ui.scroll = ui.scroll.clamp(0.0, max_scroll);
                let a = p.area();
                let area = R::new(a.left - c.left, a.top - c.top, a.right - c.left, a.bottom - c.top);
                let whole = area.l <= 0 && area.t <= 0 && area.r >= w && area.b >= h;
                moved = !whole && ui.lay.as_ref().is_some_and(|l| l.col_x != lay.col_x);
                ui.lay = Some(lay);
                // the wheel and the refresh move rows under a pointer that stands still
                if ui.hover_list && ui.drag.is_none() && ui.col_drag.is_none() && ui.head_drag.is_none() {
                    ui.hit = self.hit_test(&ui, ui.mouse.0, ui.mouse.1);
                }
                let ui = &*ui;
                let Some(lay) = &ui.lay else { unreachable!() };
                g.fill(area, ui.th.bg);
                match ui.page {
                    Page::Performance => self.draw_performance(&g, ui, &d, lay),
                    Page::Insights => self.draw_insights(&g, ui, &d, lay),
                    Page::Settings => self.draw_settings(&g, ui, &d, lay),
                    _ => self.draw_table(&g, ui, &d, lay),
                }
                self.draw_band(&g, ui, &d, lay);
                self.draw_nav(&g, ui, lay);
                self.draw_overlay(&g, ui, lay.client);
                self.draw_run_dialog(&g, ui, lay);
                self.keep_looks(&g, ui, &d);
                winapi::um::wingdi::BitBlt(hdc, 0, 0, w, h, mem, 0, 0, winapi::um::wingdi::SRCCOPY);
                winapi::um::wingdi::RestoreDC(hdc, saved);
                winapi::um::wingdi::SelectObject(mem, old);
                winapi::um::wingdi::DeleteObject(bmp as *mut _);
                winapi::um::wingdi::DeleteDC(mem);
                if let Some(path) = layout_log_path() {
                    // только для автотестов: где лежат кнопки, шапка и первая строка (физические пиксели клиентской области)
                    let at = |r: &R| (r.l + c.left, r.t + c.top, r.r + c.left, r.b + c.top);
                    let mut t = format!("scale={}\nrow0={:?}\nheader={:?}\n", self.scale, at(&lay.rows_area), at(&lay.header));
                    for (r, b, _, _) in &lay.buttons {
                        let (l, tp, rr, bt) = at(r);
                        t += &format!("{:?}={l},{tp},{rr},{bt}\n", b);
                    }
                    for (i, r) in lay.nav_items.iter().enumerate() {
                        let (l, tp, rr, bt) = at(r);
                        t += &format!("nav{i}={l},{tp},{rr},{bt}\n");
                    }
                    let (l, tp, rr, bt) = at(&lay.nav_toggle);
                    t += &format!("toggle={l},{tp},{rr},{bt}\ncols={:?}\n", lay.col_x.iter().map(|x| x + c.left).collect::<Vec<_>>());
                    let ((l, tp, rr, bt), (ol, ot, or, ob)) = (at(&lay.run_panel), at(&lay.run_ok));
                    t += &format!("run={l},{tp},{rr},{bt}\nrunok={ol},{ot},{or},{ob}\n");
                    if ui.page == Page::Performance {
                        let ((l, tp, rr, bt), (vl, vt, vr, vb)) = (at(&lay.perf_main), at(&lay.vbar));
                        t += &format!(
                            "perf_main={l},{tp},{rr},{bt}\nperf_vbar={vl},{vt},{vr},{vb}\nperf_content_h={:.0}\nperf_scroll={:.0}\nperf_max_scroll={:.0}\nperf_last_bottom={}\n",
                            lay.perf_content_h, ui.scroll, max_scroll, lay.perf_last_bottom + c.top
                        );
                    }
                    let _ = std::fs::write(path, t);
                }
                winrust_common::caption::paint(hwnd as _, hdc as _);
            }
        }
        drop(ui);
        if moved {
            self.invalidate();
        }
        self.place_search();
        self.place_run_input();
    }

    /// Ставит поле поиска в шапку (оно настоящее, а рамка вокруг нарисована).
    pub fn place_search(&self) {
        let ui = self.ui.borrow();
        let Some(lay) = &ui.lay else { return };
        let show = ui.page_has_search() && !ui.run; // окно «Запустить новую задачу» убирает поиск
        let s = self.scale;
        let r = lay.search;
        if self.search_rect.get() != r || self.search.visible() != show {
            self.search_rect.set(r);
            // in pixels: nwg's own positions follow the system DPI, not the window's scale
            let p = |v: f64| (v * s).round() as i32;
            let c = self.content();
            let eh = p(steps(&[S6, S2]));
            if let Some(e) = self.search.handle.hwnd() {
                unsafe { SetWindowPos(e, std::ptr::null_mut(), r.l + c.l + p(steps(&[S4, S1])), r.t + c.t + (r.h() - eh) / 2, (r.w() - p(steps(&[S7, S4, S5]))).max(p(steps(&[S7, S4, S4]))), eh, SWP_NOZORDER | SWP_NOACTIVATE) };
            }
            self.search.set_visible(show);
        }
        if self.search_cue.get() != lay.search_cue {
            self.search_cue.set(lay.search_cue);
            self.search.set_placeholder_text(Some(lay.search_cue));
        }
    }

    pub fn invalidate(&self) {
        if let Some(h) = self.win.handle.hwnd() {
            unsafe { InvalidateRect(h, null(), 0) };
        }
    }

    // ================= окно «Запустить новую задачу» =================

}

#[cfg(test)]
mod tests {
    use super::fit_buttons;

    #[test]
    fn labels_go_from_the_left_until_the_buttons_fit() {
        let fit = |room| {
            let mut w = [200, 130, 190, 36];
            fit_buttons(&mut w, 36, room);
            w
        };
        assert_eq!(fit(556), [200, 130, 190, 36], "all fit");
        assert_eq!(fit(555), [36, 130, 190, 36]);
        assert_eq!(fit(300), [36, 36, 190, 36]);
        assert_eq!(fit(0), [36; 4], "never narrower than the icons");
    }
}
