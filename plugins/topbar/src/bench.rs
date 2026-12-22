//! The settings window on the render bench (tools/render-bench), with `ARASAKA_BENCH` set:
//!   topbar --settings --page <id|all> [--expand] [--search <query>] [--snapshot <dir>]
//! opens the window on that page, its advanced folds open, the search typed: PrintWindow takes it as shown. With
//! `--snapshot`, each page is drawn at its full height in a hidden window through WM_PRINTCLIENT, as PrintWindow has
//! it drawn, and written as raw BGRA beside the shell's snapshots, then the process ends. Not drawing code.
use super::*;

/// Each page's id and section.
const PAGES: [(&str, usize); 15] = [
    ("essentials", ESSENTIALS),
    ("style", 0),
    ("layout", LAYOUT),
    ("bars", BARS),
    ("desktop", DESK),
    ("animations", 7),
    ("my-styles", 1),
    ("widgets", 8),
    ("icons", 9),
    ("groups", manage::GROUPS),
    ("actions", manage::ACTIONS),
    ("buttons", 3),
    ("windows", 4),
    ("language", 5),
    ("reset", 6),
];

thread_local! {
    static TALL: Cell<bool> = const { Cell::new(false) };
}

/// The hidden window grows past the screen to take a page whole.
pub(crate) fn grow(mm: &mut MINMAXINFO) {
    if TALL.get() {
        mm.ptMaxTrackSize = POINT { x: i16::MAX as i32, y: i16::MAX as i32 };
    }
}

pub(crate) struct Ask {
    page: String,
    expand: bool,
    search: Option<String>,
    pub(crate) dir: Option<String>,
}

fn arg(name: &str) -> Option<String> {
    std::env::args().skip_while(|a| a != name).nth(1)
}

/// What the bench asks of the window; `None` off the bench.
pub(crate) fn ask() -> Option<Ask> {
    std::env::var_os("ARASAKA_BENCH")?;
    Some(Ask { page: arg("--page").unwrap_or_else(|| "all".into()), expand: std::env::args().any(|a| a == "--expand"), search: arg("--search"), dir: arg("--snapshot") })
}

fn pages(a: &Ask) -> impl Iterator<Item = &'static (&'static str, usize)> + '_ {
    PAGES.iter().filter(move |(id, _)| a.page == "all" || a.page == *id)
}

/// Puts the open window on the asked page, as asked.
pub(crate) unsafe fn show(a: &Ask) {
    let h = WIN.get();
    if let Some(&(_, s)) = pages(a).next() {
        goto(h, s);
    }
    if a.expand {
        studio::expand();
    }
    if let Some(q) = &a.search {
        goto(h, ESSENTIALS);
        SEARCH.set(q.clone());
    }
    ROWS_STALE.store(true, Relaxed);
    InvalidateRect(h, null(), 0);
}

/// Writes every asked page, then its folds open when it has any, then the search.
pub(crate) unsafe fn shoot(a: &Ask, dir: &str) {
    let (hi, class) = (GetModuleHandleW(null()), wide(CLASS));
    let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi, lpszClassName: class.as_ptr(), ..zeroed() };
    RegisterClassW(&wc);
    let h = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), wide(title()).as_ptr(), WS_OVERLAPPEDWINDOW & !WS_MAXIMIZEBOX, 0, 0, sc(960), sc(720), null_mut(), null_mut(), hi, null());
    if h.is_null() {
        return;
    }
    (WIN.set(h), TALL.set(true));
    winrust_common::caption::attach(h);
    (SEC.set(usize::MAX), refresh());
    for &(id, s) in pages(a) {
        goto(h, s);
        let shut = rows(s).len();
        shot(h, dir, &format!("settings-{id}"));
        if a.expand {
            studio::expand();
            if rows(s).len() != shut {
                shot(h, dir, &format!("settings-{id}-open"));
            }
        }
    }
    if let Some(q) = &a.search {
        goto(h, ESSENTIALS);
        SEARCH.set(q.clone());
        shot(h, dir, "settings-search");
    }
    DestroyWindow(h);
}

/// The window as tall as its page, taken whole: laid out once to know its tiles' width, then drawn.
unsafe fn shot(h: HWND, dir: &str, name: &str) {
    size(h);
    // off screen, in the screen's colours: the caption keeps what it draws on
    let sdc = GetDC(null_mut());
    let (dc, bmp) = (CreateCompatibleDC(sdc), CreateCompatibleBitmap(sdc, 1, 1));
    ReleaseDC(null_mut(), sdc);
    let old = SelectObject(dc, bmp);
    SendMessageW(h, WM_PRINTCLIENT, dc as WPARAM, PRF_CLIENT as LPARAM);
    SelectObject(dc, old);
    (DeleteObject(bmp), DeleteDC(dc));
    size(h);
    take(h, dir, name);
}

unsafe fn size(h: HWND) {
    let total = *tops(&rows(SEC.get())).last().unwrap_or(&0);
    let mut wr: RECT = zeroed();
    GetWindowRect(h, &mut wr);
    let c = winrust_common::caption::content(h);
    let frame = (wr.bottom - wr.top) - (c.bottom - c.top);
    let tall = sc(max_scroll(total, 0)).max(sc(720) - frame);
    SetWindowPos(h, null_mut(), 0, 0, wr.right - wr.left, tall + frame, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
}

unsafe fn take(h: HWND, dir: &str, name: &str) {
    let mut cr: RECT = zeroed();
    GetClientRect(h, &mut cr);
    let (w, ht) = (cr.right, cr.bottom);
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -ht, biPlanes: 1, biBitCount: 32, ..zeroed() };
    let mut bits: *mut std::ffi::c_void = null_mut();
    let sdc = GetDC(null_mut());
    let bmp = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    let dc = CreateCompatibleDC(sdc);
    ReleaseDC(null_mut(), sdc);
    let old = SelectObject(dc, bmp);
    // PrintWindow skips a hidden window: its client part directly, the window drawing its own caption there
    SendMessageW(h, WM_PRINTCLIENT, dc as WPARAM, PRF_CLIENT as LPARAM);
    GdiFlush();
    let mut px = std::slice::from_raw_parts(bits as *const u8, (w * ht * 4) as usize).to_vec();
    px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    let _ = std::fs::write(format!(r"{dir}\{name}-{w}x{ht}.raw"), px);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
}
