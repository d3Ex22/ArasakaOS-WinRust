//! Full screen: the picture alone on its monitor, without the frame and over the taskbar.
use std::{cell::Cell, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ScreenToClient},
    UI::WindowsAndMessaging::*,
};
use winrust_common::caption as bar;

// the frame and the place of the window before it filled the screen
thread_local! { static BEFORE: Cell<Option<(i32, WINDOWPLACEMENT)>> = const { Cell::new(None) } }

pub(super) fn on() -> bool {
    BEFORE.get().is_some()
}

pub(super) fn toggle(hwnd: HWND) {
    const FLAGS: u32 = SWP_FRAMECHANGED | SWP_NOOWNERZORDER;
    unsafe {
        if let Some((style, place)) = BEFORE.take() {
            SetWindowLongW(hwnd, GWL_STYLE, style);
            SetWindowPlacement(hwnd, &place);
            SetWindowPos(hwnd, null_mut(), 0, 0, 0, 0, FLAGS | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
            return;
        }
        let mut place = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..std::mem::zeroed() };
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..std::mem::zeroed() };
        if GetWindowPlacement(hwnd, &mut place) == 0 || GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut m) == 0 {
            return;
        }
        let style = GetWindowLongW(hwnd, GWL_STYLE);
        BEFORE.set(Some((style, place)));
        SetWindowLongW(hwnd, GWL_STYLE, style & !(WS_OVERLAPPEDWINDOW as i32));
        let r = m.rcMonitor;
        SetWindowPos(hwnd, HWND_TOP, r.left, r.top, r.right - r.left, r.bottom - r.top, FLAGS);
    }
}

/// The caption's look at a message. In full screen it still follows the style and the activation, but has no place in the window.
pub(super) unsafe fn caption(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if on() && matches!(msg, WM_NCCALCSIZE | WM_NCHITTEST | WM_PAINT) {
        return None;
    }
    unsafe { bar::message(hwnd, msg, wp, lp) }
}

/// Where the picture goes, in client coordinates: under the caption, or everything in full screen.
pub(super) fn content(hwnd: HWND) -> RECT {
    if !on() {
        return bar::content(hwnd);
    }
    let mut r = RECT::default();
    unsafe { GetClientRect(hwnd, &mut r) };
    r
}

/// The width and height of `content`.
pub(super) fn size(hwnd: HWND) -> (i32, i32) {
    let r = content(hwnd);
    (r.right - r.left, r.bottom - r.top)
}

/// A mouse message's position in `content`; any other message's `lp` as it is.
pub(super) fn content_lp(hwnd: HWND, msg: u32, lp: LPARAM) -> LPARAM {
    if on() { lp } else { bar::content_lp(hwnd, msg, lp) }
}

/// A point on the screen in `content`.
pub(super) unsafe fn screen_to_content(hwnd: HWND, p: &mut POINT) {
    unsafe { if on() { ScreenToClient(hwnd, p); } else { bar::screen_to_content(hwnd, p) } }
}
