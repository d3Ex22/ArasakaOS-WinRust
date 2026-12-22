//! The render bench's side in the apps (tools/render-bench): with `ARASAKA_BENCH` set and `--snapshot <dir>` given, an
//! app opens its views hidden, on its fixed data, and writes each one as raw BGRA beside the shell's snapshots. No input
//! is simulated and nothing is captured from the screen. Not drawing code.
use std::{ptr, time::{Duration, Instant}};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::*,
};

/// Under the bench.
pub fn on() -> bool {
    std::env::var_os("ARASAKA_BENCH").is_some()
}

/// The primary screen's scale the bench fakes in `ARASAKA_SCREENS` (`x,y,w,h,scale;...`).
pub fn scale() -> Option<f32> {
    on().then(|| std::env::var("ARASAKA_SCREENS").ok()?.split(';').next()?.rsplit(',').next()?.parse().ok()).flatten()
}

/// The folder the bench wants the pictures in.
pub fn snapshot_dir() -> Option<String> {
    on().then(|| std::env::args().skip_while(|a| a != "--snapshot").nth(1)).flatten()
}

/// Runs the window's messages until none came for `quiet`, at most `cap`: what it loads in the background lands.
pub fn settle(quiet: Duration, cap: Duration) {
    let (start, mut last) = (Instant::now(), Instant::now());
    while start.elapsed() < cap && last.elapsed() < quiet {
        let mut m: MSG = unsafe { std::mem::zeroed() };
        if unsafe { PeekMessageW(&mut m, ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            unsafe {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            if m.message != WM_TIMER {
                last = Instant::now();
            }
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Lays a window out that was never shown: `WM_SIZE` comes with the first `ShowWindow` only.
pub unsafe fn lay_out(h: HWND) {
    let mut r: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        // a caption attached while the window was being created has its frame computed only here
        SetWindowPos(h, ptr::null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        GetClientRect(h, &mut r);
        SendMessageW(h, WM_SIZE, SIZE_RESTORED as usize, ((r.bottom as isize) << 16) | r.right as isize);
    }
}

/// `h` and the children it shows, bottom first, each at its place from (`x0`, `y0`). `WM_PRINT` leaves out the children
/// of a hidden window: they are not visible to it.
unsafe fn print(h: HWND, dc: HDC, x0: i32, y0: i32, top: bool) {
    unsafe {
        // the top window's own caption is in its client; what the system would draw around it never shows live
        let r = if top { client(h) } else { let mut r: RECT = std::mem::zeroed(); GetWindowRect(h, &mut r); r };
        let saved = SaveDC(dc);
        SetViewportOrgEx(dc, r.left - x0, r.top - y0, ptr::null_mut());
        IntersectClipRect(dc, 0, 0, r.right - r.left, r.bottom - r.top);
        let frame = if top { 0 } else { PRF_NONCLIENT };
        SendMessageW(h, WM_PRINT, dc as usize, (frame | PRF_CLIENT | PRF_ERASEBKGND) as isize);
        RestoreDC(dc, saved);
        let mut kids = Vec::new();
        let mut c = GetWindow(h, GW_CHILD);
        while !c.is_null() {
            kids.push(c);
            c = GetWindow(c, GW_HWNDNEXT);
        }
        for k in kids.into_iter().rev().filter(|&k| GetWindowLongW(k, GWL_STYLE) as u32 & WS_VISIBLE != 0) {
            let saved = SaveDC(dc);
            let mut kr: RECT = std::mem::zeroed();
            GetWindowRect(k, &mut kr);
            IntersectClipRect(dc, kr.left - x0, kr.top - y0, kr.right - x0, kr.bottom - y0);
            print(k, dc, x0, y0, false);
            RestoreDC(dc, saved);
        }
    }
}

/// `h`'s client area on the screen.
unsafe fn client(h: HWND) -> RECT {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(h, &mut r);
        let mut o = POINT { x: 0, y: 0 };
        ClientToScreen(h, &mut o);
        RECT { left: o.x, top: o.y, right: o.x + r.right, bottom: o.y + r.bottom }
    }
}

/// The window `h`, hidden, drawn with its children, and written as `<name>-<w>x<h>.raw`.
pub unsafe fn shoot(h: HWND, dir: &str, name: &str) {
    let wr = unsafe { client(h) };
    let (w, ht) = (wr.right - wr.left, wr.bottom - wr.top);
    if w <= 0 || ht <= 0 {
        return;
    }
    unsafe {
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -ht, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
        let mut bits: *mut std::ffi::c_void = ptr::null_mut();
        let sdc = GetDC(ptr::null_mut());
        let bmp = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        let dc = CreateCompatibleDC(sdc);
        ReleaseDC(ptr::null_mut(), sdc);
        let old = SelectObject(dc, bmp);
        print(h, dc, wr.left, wr.top, true);
        GdiFlush();
        let mut px = std::slice::from_raw_parts(bits as *const u8, (w * ht * 4) as usize).to_vec();
        px.chunks_exact_mut(4).for_each(|p| p[3] = u8::MAX);
        let _ = std::fs::write(format!(r"{dir}\{name}-{w}x{ht}.raw"), px);
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
    }
}
