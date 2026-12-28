//! Our caption on a classic window whose caption the system draws: DWM stops drawing the frame (painting under its
//! caption never shows), the frame keeps the system's layout, borders, menu bar and hit-testing, and we paint its
//! caption, edges and buttons over it. The buttons answer as the system's do (`HTMINBUTTON`, `HTMAXBUTTON`, `HTCLOSE`),
//! so snap layouts and accessibility see them where they are drawn. Windows that draw their own title bar are left to
//! DWM.
use crate::{
    atlas::{self, FRAME_MS, Fade},
    band, style,
};
use arasaka_winfx::{
    Style,
    buttons::{self, CLASSIC},
    flag,
};
use std::{
    ptr::{null, null_mut},
    sync::Mutex,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::{
        Dwm::{DWMNCRP_DISABLED, DWMWA_NCRENDERING_POLICY, DwmSetWindowAttribute},
        Gdi::*,
    },
    System::SystemInformation::GetTickCount64,
    UI::{
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi, SystemParametersInfoForDpi},
        Input::KeyboardAndMouse::{TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent},
        Shell::DefSubclassProc,
        WindowsAndMessaging::*,
    },
};

/// The buttons as the caption shows them, right to left.
const MIN: usize = 0;
const MAX: usize = 1;
const CLOSE: usize = 2;
const FADE_TIMER: usize = 0xA7A5_0F04;

#[derive(Clone, Copy)]
struct Cap {
    hwnd: usize,
    active: bool,
    hot: Option<usize>,
    down: Option<usize>,
    /// The window's region is ours.
    region: bool,
    fades: [Fade; 3],
    /// The caption's font and the DPI it was made for.
    font: usize,
    font_dpi: u32,
}

static CAPS: Mutex<Vec<Cap>> = Mutex::new(Vec::new());

fn with<T>(h: HWND, f: impl FnOnce(&mut Cap) -> T) -> Option<T> {
    CAPS.lock().unwrap_or_else(|e| e.into_inner()).iter_mut().find(|c| c.hwnd == h as usize).map(f)
}

pub(crate) fn owned(h: HWND) -> bool {
    with(h, |_| ()).is_some()
}

/// The cell of `h`'s buttons, at its scale.
fn cell_of(h: HWND) -> buttons::Cell {
    atlas::pictures().and_then(|p| p.cell(CLASSIC, atlas::percent(unsafe { GetDpiForWindow(h) }))).unwrap_or_default()
}

/// The frame's parts in window coordinates: the side and top edges' thickness, the caption's bottom, the buttons.
struct Layout {
    w: i32,
    h: i32,
    edge: (i32, i32),
    bottom: i32,
    /// Where the buttons stand from the top: under the edge of a maximized window, which is off its screen.
    top: i32,
    /// An edge line's thickness.
    line: i32,
    buttons: [Option<RECT>; 3],
    cell: buttons::Cell,
    dpi: u32,
}

fn metric(m: SYSTEM_METRICS_INDEX, dpi: u32) -> i32 {
    unsafe { GetSystemMetricsForDpi(m, dpi) }
}

fn layout(h: HWND, cell: buttons::Cell) -> Layout {
    unsafe {
        let mut wr = RECT::default();
        GetWindowRect(h, &mut wr);
        let dpi = GetDpiForWindow(h);
        let st = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        let pad = metric(SM_CXPADDEDBORDER, dpi);
        let edge = if st & WS_THICKFRAME != 0 { (metric(SM_CXSIZEFRAME, dpi) + pad, metric(SM_CYSIZEFRAME, dpi) + pad) } else { (metric(SM_CXFIXEDFRAME, dpi) + pad, metric(SM_CYFIXEDFRAME, dpi) + pad) };
        let (w, wh) = (wr.right - wr.left, wr.bottom - wr.top);
        let bottom = edge.1 + metric(SM_CYCAPTION, dpi);
        let line = (dpi as i32 + 48) / 96;
        let top = if IsZoomed(h) != 0 { edge.1 } else { line };
        let bh = if cell.h > 0 { cell.h as i32 } else { bottom - line - top };
        let bw = if cell.w > 0 { cell.w as i32 } else { bh };
        let top = bottom - line - bh;
        let mut buttons = [None; 3];
        let mut right = w - edge.0;
        let has = [st & WS_MINIMIZEBOX != 0, st & WS_MAXIMIZEBOX != 0, true];
        for i in [CLOSE, MAX, MIN] {
            if has[i] || (i != CLOSE && has[MIN] != has[MAX]) {
                buttons[i] = Some(RECT { left: right - bw, top, right, bottom: top + bh });
                right -= bw;
            }
        }
        Layout { w, h: wh, edge, bottom, top, line, buttons, cell, dpi }
    }
}

/// The frame's thinner edge on `h`: the band a contour drawn outside takes.
pub(crate) fn edge(h: HWND) -> i32 {
    let l = layout(h, buttons::Cell::default());
    l.edge.0.min(l.edge.1)
}

/// Whether the system draws `h`'s caption in its standard layout: its client area starts under the frame and the
/// caption, not over them as in a window that draws its own title bar.
pub(crate) fn classic(h: HWND) -> bool {
    unsafe {
        let st = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        if st & WS_SYSMENU == 0 || st & WS_CAPTION != WS_CAPTION || IsWindowVisible(h) == 0 {
            return false;
        }
        let (mut wr, mut cr) = (RECT::default(), RECT::default());
        GetWindowRect(h, &mut wr);
        GetClientRect(h, &mut cr);
        let mut at = POINT { x: 0, y: 0 };
        ClientToScreen(h, &mut at);
        let l = layout(h, buttons::Cell::default());
        let zoom_gap = if IsZoomed(h) != 0 { 0 } else { 1 };
        (at.x - wr.left - l.edge.0).abs() <= zoom_gap && at.y - wr.top >= l.bottom - zoom_gap
    }
}

/// Whether style `s` wants our caption on a classic window: its buttons asked, and no glass showing through the
/// system's caption, unless the contour is drawn outside: its band needs our caption, and wins over the glass.
fn wants(s: &Style) -> bool {
    s.has(flag::BUTTONS) && (!s.has(flag::GLASS) || band::outside(s))
}

/// Takes `h`'s caption when it is ours to draw (`due`), or gives it back.
pub(crate) fn own(h: HWND) {
    let (due, has) = (due(h), owned(h));
    if due && !has {
        CAPS.lock().unwrap_or_else(|e| e.into_inner()).push(Cap { hwnd: h as usize, active: unsafe { GetForegroundWindow() } == h, hot: None, down: None, region: false, fades: [Fade::default(); 3], font: 0, font_dpi: 0 });
        policy(h, DWMNCRP_DISABLED);
        square(h);
    } else if !due && has {
        give_back(h);
    } else if has {
        redraw(h);
    }
}

/// Whether `h`'s caption is ours to draw: the style wants it (`wants`), its pictures are drawn and the system draws the
/// caption. A hidden or minimized window, whose frame tells nothing, keeps what it has.
fn due(h: HWND) -> bool {
    let kept = || owned(h) && unsafe { IsWindowVisible(h) == 0 || IsIconic(h) != 0 };
    wants(&style()) && atlas::pictures().is_some_and(|p| p.has(CLASSIC)) && (classic(h) || kept())
}

/// Whether `h`'s caption is to be taken or given back: its program hides its title bar, draws its own or no longer does.
pub(crate) fn changed(h: HWND) -> bool {
    due(h) != owned(h)
}

/// Takes `h`'s entry out, its font deleted.
fn remove(h: HWND) -> Option<Cap> {
    let mut caps = CAPS.lock().unwrap_or_else(|e| e.into_inner());
    let cap = caps.iter().position(|c| c.hwnd == h as usize).map(|i| caps.swap_remove(i))?;
    drop(caps);
    if cap.font != 0 {
        unsafe { DeleteObject(cap.font as HGDIOBJ) };
    }
    Some(cap)
}

/// A window going: nothing of it kept.
pub(crate) fn forget(h: HWND) {
    remove(h);
}

/// The system's caption again.
pub(crate) fn give_back(h: HWND) {
    if let Some(Cap { region, .. }) = remove(h) {
        unsafe { KillTimer(h, FADE_TIMER) };
        if region {
            unsafe { SetWindowRgn(h, null_mut(), 1) };
        }
        policy(h, band::app_policy(h) as i32);
    }
}

fn policy(h: HWND, p: i32) {
    unsafe {
        DwmSetWindowAttribute(h, DWMWA_NCRENDERING_POLICY as u32, (&raw const p).cast(), 4);
        SetWindowPos(h, null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// The corners of `h`, when its caption is ours, kept square (`squared`).
pub(crate) fn square(h: HWND) {
    if let Some(ours) = with(h, |c| c.region)
        && squared(h, ours)
    {
        with(h, |c| c.region = true);
    }
}

/// The classic frame's theme rounds the top corners with a window region once DWM stops drawing the frame, and sets it
/// again when it is taken away: a region of our own, all of the window that shows (`shows`), keeps the corners square.
/// `ours`: the region is already one of ours. True when it sets one.
pub(crate) fn squared(h: HWND, ours: bool) -> bool {
    unsafe {
        let rgn = CreateRectRgn(0, 0, 0, 0);
        let mut wr = RECT::default();
        GetWindowRect(h, &mut wr);
        let (w, wh) = (wr.right - wr.left, wr.bottom - wr.top);
        let mut b = RECT::default();
        let kind = GetWindowRgn(h, rgn);
        GetRgnBox(rgn, &mut b);
        let whole = b.right - b.left == w && b.bottom - b.top == wh;
        let r = if IsZoomed(h) != 0 { zoomed_shows(h, wr) } else { RECT { left: 0, top: 0, right: w, bottom: wh } };
        let set = (kind == COMPLEXREGION && whole) || (ours && kind == SIMPLEREGION && EqualRect(&b, &r) == 0);
        if set {
            SetWindowRgn(h, CreateRectRgn(r.left, r.top, r.right, r.bottom), 1);
        }
        DeleteObject(rgn);
        set
    }
}

/// `shows` of `h`, maximized at `win`.
fn zoomed_shows(h: HWND, win: RECT) -> RECT {
    unsafe {
        let (mut c, mut o) = (RECT::default(), POINT { x: 0, y: 0 });
        GetClientRect(h, &mut c);
        ClientToScreen(h, &mut o);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
        shows(win, RECT { left: o.x, top: o.y, right: o.x + c.right, bottom: o.y + c.bottom }, mi.rcWork)
    }
}

/// What shows of a window maximized at `win`, in its own coordinates: its client area and what is within the work
/// area. Its borders reach past it, onto the next screen.
fn shows(win: RECT, client: RECT, work: RECT) -> RECT {
    RECT {
        left: win.left.max(work.left).min(client.left) - win.left,
        top: win.top.max(work.top).min(client.top) - win.top,
        right: win.right.min(work.right).max(client.right) - win.left,
        bottom: win.bottom.min(work.bottom).max(client.bottom) - win.top,
    }
}

fn redraw(h: HWND) {
    unsafe { RedrawWindow(h, null(), null_mut(), RDW_FRAME | RDW_INVALIDATE | RDW_NOCHILDREN) };
}

fn fill(dc: HDC, r: RECT, c: u32) {
    unsafe {
        let b = CreateSolidBrush(c);
        FillRect(dc, &r, b);
        DeleteObject(b);
    }
}

/// The caption, edges and buttons, over what the system painted; the buttons' light fading on a timer. A contour drawn
/// outside (`band`) takes the frame's outer band, see-through, instead of the edges.
fn paint(h: HWND) {
    let Some(mut cap) = with(h, |c| *c) else { return };
    let s = style();
    let pics = atlas::pictures();
    let cell = pics.as_ref().and_then(|p| p.cell(CLASSIC, atlas::percent(unsafe { GetDpiForWindow(h) }))).unwrap_or_default();
    let l = layout(h, cell);
    let mut moving = false;
    unsafe {
        let dc = GetWindowDC(h);
        if dc.is_null() {
            return;
        }
        let (ex, ey) = l.edge;
        let edge = if cap.active { s.border } else { s.border_inactive };
        let zoomed = IsZoomed(h) != 0;
        let band = band::inset(h);
        let o = band.filter(|_| !zoomed).unwrap_or(0);
        fill(dc, RECT { left: o, top: o, right: l.w - o, bottom: l.bottom }, s.caption);
        fill(dc, RECT { left: o, top: l.bottom, right: ex, bottom: l.h - o }, s.caption);
        fill(dc, RECT { left: l.w - ex, top: l.bottom, right: l.w - o, bottom: l.h - o }, s.caption);
        fill(dc, RECT { left: ex, top: l.h - ey, right: l.w - ex, bottom: l.h - o }, s.caption);
        let line = l.line;
        if !zoomed && band.is_none() {
            for r in [
                RECT { left: 0, top: 0, right: l.w, bottom: line },
                RECT { left: 0, top: l.h - line, right: l.w, bottom: l.h },
                RECT { left: 0, top: 0, right: line, bottom: l.h },
                RECT { left: l.w - line, top: 0, right: l.w, bottom: l.h },
            ] {
                fill(dc, r, edge);
            }
        }
        fill(dc, RECT { left: ex, top: l.bottom - line, right: l.w - ex, bottom: l.bottom }, edge);
        let first = l.buttons.iter().flatten().map(|r| r.left).min().unwrap_or(l.w - ex);
        title(h, dc, &l, cap.active, first, s.text, s.text_inactive);
        if let Some(p) = pics.filter(|_| cell.w > 0) {
            let now = GetTickCount64();
            let mut px = vec![0u32; cell.w as usize * cell.h as usize];
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: cell.w as i32, biHeight: -(cell.h as i32), biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
            for (i, r) in l.buttons.iter().enumerate() {
                let Some(r) = *r else { continue };
                let kind = match i {
                    MIN => buttons::MINIMIZE,
                    MAX if zoomed => buttons::RESTORE,
                    MAX => buttons::MAXIMIZE,
                    _ => buttons::CLOSE,
                };
                let state = if cap.down == Some(i) {
                    buttons::DOWN
                } else if cap.hot == Some(i) {
                    buttons::HOT
                } else if cap.active {
                    buttons::REST
                } else {
                    buttons::INACTIVE
                };
                moving |= cap.fades[i].toward(state, now, &p.atlas);
                if cap.fades[i].draw(&mut px, |st| p.picture(&cell, kind, st)) {
                    for q in px.iter_mut() {
                        *q = buttons::over(*q, s.caption);
                    }
                    SetDIBitsToDevice(dc, r.left, r.top, cell.w, cell.h, 0, 0, 0, cell.h, px.as_ptr().cast(), &bmi, DIB_RGB_COLORS);
                }
            }
        }
        if band.is_some() {
            band::paint_on(h, dc);
            band::finish_on(h, dc);
        }
        ReleaseDC(h, dc);
        with(h, |c| c.fades = cap.fades);
        if moving {
            SetTimer(h, FADE_TIMER, FRAME_MS, None);
        } else {
            KillTimer(h, FADE_TIMER);
        }
    }
    square(h);
}

/// A timer of `h`'s: true when it was the buttons' fade.
pub(crate) fn tick(h: HWND, id: usize) -> bool {
    if id != FADE_TIMER {
        return false;
    }
    if owned(h) {
        paint(h);
    } else {
        unsafe { KillTimer(h, FADE_TIMER) };
    }
    true
}

fn title(h: HWND, dc: HDC, l: &Layout, active: bool, right: i32, text: u32, text_inactive: u32) {
    unsafe {
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32).max(0);
        if n == 0 {
            return;
        }
        let old = SelectObject(dc, font(h, l.dpi));
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, if active { text } else { text_inactive });
        let x = l.edge.0 + l.cell.title_x as i32;
        let mut r = RECT { left: x, top: l.top.max(l.edge.1), right: right - l.edge.0, bottom: l.bottom };
        DrawTextW(dc, buf.as_ptr(), n, &mut r, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
        SelectObject(dc, old);
    }
}

/// `h`'s caption font at `dpi`, made once.
fn font(h: HWND, dpi: u32) -> HGDIOBJ {
    if let Some(f) = with(h, |c| (c.font != 0 && c.font_dpi == dpi).then_some(c.font)).flatten() {
        return f as HGDIOBJ;
    }
    unsafe {
        let mut m: NONCLIENTMETRICSW = std::mem::zeroed();
        m.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
        SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, m.cbSize, (&raw mut m).cast(), 0, dpi);
        let made = CreateFontIndirectW(&m.lfCaptionFont);
        let old = with(h, |c| {
            c.font_dpi = dpi;
            std::mem::replace(&mut c.font, made as usize)
        });
        if let Some(old) = old.filter(|&o| o != 0) {
            DeleteObject(old as HGDIOBJ);
        }
        made
    }
}

/// `h`'s caption font is made again at its next paint: the system's caption font may have changed.
fn new_font(h: HWND) {
    if let Some(old) = with(h, |c| std::mem::take(&mut c.font)).filter(|&o| o != 0) {
        unsafe { DeleteObject(old as HGDIOBJ) };
    }
}

/// The button under screen point `lp`.
fn button_at(h: HWND, lp: LPARAM) -> Option<usize> {
    let mut wr = RECT::default();
    unsafe { GetWindowRect(h, &mut wr) };
    let (x, y) = ((lp & 0xFFFF) as i16 as i32 - wr.left, ((lp >> 16) & 0xFFFF) as i16 as i32 - wr.top);
    layout(h, cell_of(h)).buttons.iter().position(|r| r.is_some_and(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom))
}

const HITS: [u32; 3] = [HTMINBUTTON, HTMAXBUTTON, HTCLOSE];

/// Whether `h`'s program lets its user close it: a system menu whose Close is greyed or gone does nothing, as the system's
/// own button.
fn closes(h: HWND) -> bool {
    unsafe {
        let state = GetMenuState(GetSystemMenu(h, 0), SC_CLOSE, MF_BYCOMMAND);
        state != u32::MAX && state & (MF_GRAYED | MF_DISABLED) == 0 && GetClassLongW(h, GCL_STYLE) & CS_NOCLOSE == 0
    }
}

fn command(h: HWND, i: usize) -> u32 {
    match i {
        MIN => SC_MINIMIZE,
        MAX if unsafe { IsZoomed(h) } != 0 => SC_RESTORE,
        MAX => SC_MAXIMIZE,
        _ => SC_CLOSE,
    }
}

fn set(h: HWND, f: impl FnOnce(&mut Cap) -> bool) {
    if with(h, f) == Some(true) {
        paint(h);
    }
}

/// Messages of an owned caption: `Some` when answered here.
pub(crate) fn message(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if !owned(h) {
        return None;
    }
    unsafe {
        match msg {
            WM_NCPAINT => {
                // the system paints the menu bar and the scroll bars, the rest is ours
                let l = layout(h, buttons::Cell::default());
                let mut wr = RECT::default();
                GetWindowRect(h, &mut wr);
                let rest = CreateRectRgn(wr.left + l.edge.0, wr.top + l.bottom, wr.right - l.edge.0, wr.bottom - l.edge.1);
                if wp > 1 {
                    CombineRgn(rest, rest, wp as HRGN, RGN_AND);
                }
                let r = DefSubclassProc(h, msg, rest as WPARAM, lp);
                band::drop_region(rest);
                paint(h);
                Some(r)
            }
            // -1: the system does not paint its own caption for the change
            WM_NCACTIVATE => {
                with(h, |c| c.active = wp != 0);
                let r = DefSubclassProc(h, msg, wp, -1);
                paint(h);
                Some(r)
            }
            WM_NCHITTEST => Some(match button_at(h, lp) {
                Some(i) => HITS[i] as LRESULT,
                // the classic buttons stand elsewhere than ours: their place is caption
                None => match DefSubclassProc(h, msg, wp, lp) {
                    r if [HTMINBUTTON, HTMAXBUTTON, HTCLOSE, HTHELP].contains(&(r as u32)) => HTCAPTION as LRESULT,
                    r => r,
                },
            }),
            WM_NCMOUSEMOVE => {
                let hot = HITS.iter().position(|&x| x as usize == wp);
                if hot.is_some() {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: h, dwHoverTime: 0 };
                    TrackMouseEvent(&mut t);
                }
                // the system repaints its own buttons when the one under the pointer changes, as ours do: painted once then
                let changed = with(h, |c| std::mem::replace(&mut c.hot, hot) != hot) == Some(true);
                let r = DefSubclassProc(h, msg, wp, lp);
                if changed {
                    paint(h);
                }
                Some(r)
            }
            WM_NCMOUSELEAVE => {
                set(h, |c| c.hot.take().is_some() | c.down.take().is_some());
                let r = DefSubclassProc(h, msg, wp, lp);
                paint(h);
                Some(r)
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if HITS.iter().any(|&x| x as usize == wp) => {
                let i = HITS.iter().position(|&x| x as usize == wp);
                set(h, |c| std::mem::replace(&mut c.down, i) != i);
                Some(0)
            }
            WM_NCLBUTTONUP => {
                let was = with(h, |c| c.down.take()).flatten();
                let here = HITS.iter().position(|&x| x as usize == wp);
                paint(h);
                match (was, here) {
                    (Some(a), Some(b)) if a == b && (a != CLOSE || closes(h)) => {
                        PostMessageW(h, WM_SYSCOMMAND, command(h, a) as WPARAM, lp);
                        Some(0)
                    }
                    (Some(_), _) => Some(0),
                    _ => None,
                }
            }
            // the system paints its caption itself for these
            WM_SETTEXT | WM_SETICON | WM_INITMENUPOPUP | WM_DPICHANGED | WM_THEMECHANGED | WM_SETTINGCHANGE => {
                if matches!(msg, WM_THEMECHANGED | WM_SETTINGCHANGE) {
                    new_font(h);
                }
                let r = DefSubclassProc(h, msg, wp, lp);
                if owned(h) {
                    paint(h);
                }
                Some(r)
            }
            WM_GETTITLEBARINFOEX => {
                let r = DefSubclassProc(h, msg, wp, lp);
                let info = lp as *mut TITLEBARINFOEX;
                if !info.is_null() {
                    let mut wr = RECT::default();
                    GetWindowRect(h, &mut wr);
                    let l = layout(h, cell_of(h));
                    // the system's slots: 2 minimize, 3 maximize, 5 close
                    for (i, slot) in [(MIN, 2), (MAX, 3), (CLOSE, 5)] {
                        if let Some(b) = l.buttons[i] {
                            (*info).rgrect[slot] = RECT { left: wr.left + b.left, top: wr.top + b.top, right: wr.left + b.right, bottom: wr.top + b.bottom };
                        }
                    }
                }
                Some(r)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{stand_in, win};
    use arasaka_winfx::contour::{BRACKETS, OUTER_BRACKETS};

    #[test]
    fn a_maximized_window_shows_nothing_on_the_next_screen() {
        let at = |left, top, right, bottom| RECT { left, top, right, bottom };
        let same = |a: RECT, b: RECT| unsafe { EqualRect(&a, &b) } != 0;
        let (win, screen) = (at(-2568, -21, 8, 1435), at(-2560, -13, 0, 1427));
        assert!(same(shows(win, screen, screen), at(8, 8, 2568, 1448)));
        let caption = at(-2560, 18, 0, 1427);
        assert!(same(shows(win, caption, screen), at(8, 8, 2568, 1448)), "its caption shows");
        let above_a_bar = at(-2560, -13, 0, 1387);
        assert!(same(shows(at(-2568, -21, 8, 1395), above_a_bar, above_a_bar), at(8, 8, 2568, 1408)));
        assert!(same(shows(screen, screen, above_a_bar), at(0, 0, 2560, 1440)), "a client area over all of the screen is kept whole");
    }

    #[test]
    fn an_outer_contour_takes_the_caption_glass_would_leave() {
        let at = |flags: u32, contour: u32| wants(&Style { flags: flag::ON | flag::FRAME | flags, contour, ..Style::default() });
        assert!(at(flag::BUTTONS, BRACKETS));
        assert!(!at(flag::BUTTONS | flag::GLASS, BRACKETS), "glass shows through the system's caption");
        assert!(at(flag::BUTTONS | flag::GLASS, OUTER_BRACKETS), "the band needs our caption");
        assert!(!at(flag::GLASS, OUTER_BRACKETS), "no buttons asked");
    }

    /// Lays its client area over its caption once its window has the property.
    unsafe extern "system" fn undressing(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe {
            if msg == WM_NCCALCSIZE && !GetPropA(h, c"bare".as_ptr().cast()).is_null() { 0 } else { DefWindowProcW(h, msg, wp, lp) }
        }
    }

    fn reframe(h: HWND) {
        unsafe { SetWindowPos(h, null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    #[test]
    fn a_title_bar_given_up_takes_our_caption_with_it() {
        unsafe {
            let h = stand_in::window(null_mut(), Some(undressing));
            win::take(h, true);
            stand_in::show(h);
            assert!(owned(h));
            SetPropA(h, c"bare".as_ptr().cast(), 1 as _);
            reframe(h);
            assert!(!owned(h), "its own frame");
            RemovePropA(h, c"bare".as_ptr().cast());
            reframe(h);
            assert!(owned(h), "the system's again");
            SetWindowLongPtrW(h, GWL_STYLE, (WS_POPUP | WS_VISIBLE) as _);
            reframe(h);
            assert!(!owned(h), "no frame at all");
            DestroyWindow(h);
        }
    }

    #[test]
    fn a_close_its_program_turned_off_does_nothing() {
        unsafe {
            let h = stand_in::window(null_mut(), None);
            win::take(h, true);
            stand_in::show(h);
            assert!(owned(h) && stand_in::pump(|| !stand_in::cloaked(h)));
            let click = || {
                SendMessageW(h, WM_NCLBUTTONDOWN, HTCLOSE as WPARAM, 0);
                SendMessageW(h, WM_NCLBUTTONUP, HTCLOSE as WPARAM, 0);
                stand_in::pump(|| IsWindow(h) == 0)
            };
            EnableMenuItem(GetSystemMenu(h, 0), SC_CLOSE, MF_BYCOMMAND | MF_GRAYED);
            assert!(!click(), "greyed");
            EnableMenuItem(GetSystemMenu(h, 0), SC_CLOSE, MF_BYCOMMAND | MF_ENABLED);
            assert!(closes(h));
            DeleteMenu(GetSystemMenu(h, 0), SC_CLOSE, MF_BYCOMMAND);
            assert!(!closes(h), "gone from the menu");
            GetSystemMenu(h, 1);
            assert!(click(), "back");
        }
    }
}
