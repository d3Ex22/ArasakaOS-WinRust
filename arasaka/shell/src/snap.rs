//! WinRust's window handling, which Explorer would do: a window dropped with the pointer on a screen edge snaps to it,
//! one dragged near an edge or another window sticks to it (WinRust's magnet setting), and Ctrl+Alt+T tiles them all.
use std::{
    cell::Cell,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
            Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow},
        },
        System::Threading::{INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
        UI::{
            HiDpi::{GetDpiForSystem, GetDpiForWindow},
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, w},
};

thread_local! {
    /// The window being dragged, as the drag started: the end tells a move from a resize.
    static DRAG: Cell<Drag> = const { Cell::new(Drag { size: (0, 0), zoomed: false, dpi: 0 }) };
}

#[derive(Clone, Copy)]
struct Drag {
    size: (i32, i32),
    /// A maximized window dragged by its title is restored on the way: a move that changes its size.
    zoomed: bool,
    /// Moved to a screen of another scale, a window is resized to it.
    dpi: u32,
}

/// A move or resize of `w` starts or ends; `others`: the open windows it may stick to.
pub fn moved(w: HWND, start: bool, others: impl FnOnce() -> Vec<HWND>) {
    let r = frame(w);
    if start {
        DRAG.set(Drag { size: (r.right - r.left, r.bottom - r.top), zoomed: unsafe { IsZoomed(w) }.as_bool(), dpi: unsafe { GetDpiForWindow(w) } });
        return;
    }
    // a resize dragged to a screen edge neither snaps nor sticks
    if !is_move(DRAG.get(), r, unsafe { GetDpiForWindow(w) }) || unsafe { !IsWindowVisible(w).as_bool() || IsZoomed(w).as_bool() } {
        return;
    }
    let Some((pt, m)) = edge(w) else {
        if crate::config::bar_opt("stick") != 0 {
            stick(w, r, &others());
        }
        return;
    };
    unsafe {
        let a = work(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)).1;
        let middle = a.left + (a.right - a.left) / 2;
        if pt.y <= m.top + 1 {
            let _ = ShowWindowAsync(w, SW_MAXIMIZE);
        } else if pt.x <= m.left + 1 {
            put(w, RECT { right: middle, ..a });
        } else {
            put(w, RECT { left: middle, right: 2 * middle - a.left, ..a });
        }
    }
}

/// Moves and sizes `w` to `r`, on its own thread's time: a program that does not answer must not hold the shell.
fn put(w: HWND, r: RECT) {
    let _ = unsafe { SetWindowPos(w, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS) };
}

/// The pointer and its screen, when a resizable window is dropped with the pointer on the top, left or right edge.
fn edge(w: HWND) -> Option<(POINT, RECT)> {
    let pt = crate::cursor()?;
    unsafe {
        if GetWindowLongW(w, GWL_STYLE) as u32 & WS_THICKFRAME.0 == 0 {
            return None;
        }
        let m = work(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)).0;
        (pt.y <= m.top + 1 || pt.x <= m.left + 1 || pt.x >= m.right - 2).then_some((pt, m))
    }
}

/// Whether a drag that started as `start` and ended on `r` at `dpi` moved the window rather than resized it.
fn is_move(start: Drag, r: RECT, dpi: u32) -> bool {
    start.zoomed || start.dpi != dpi || start.size == (r.right - r.left, r.bottom - r.top)
}

/// Whether a thread already waits for WinRust's topbar to end.
static TOPBAR_WATCHED: AtomicBool = AtomicBool::new(false);

/// Frees a strip still reserved for a bar. While WinRust's topbar runs the strip is its own and stays: it is freed once
/// topbar is gone, killed included, which neither gives the strip back nor says so. `host` gets the notice then.
pub fn reclaim_work_areas(host: HWND) {
    let Ok(topbar) = (unsafe { FindWindowW(w!("topbar"), None) }) else {
        return free_work_areas();
    };
    if TOPBAR_WATCHED.swap(true, Relaxed) {
        return;
    }
    let Ok(p) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, crate::apps::pid_of(topbar)) }) else {
        return TOPBAR_WATCHED.store(false, Relaxed);
    };
    let (p, host) = (p.0 as isize, host.0 as isize);
    std::thread::spawn(move || unsafe {
        WaitForSingleObject(HANDLE(p as _), INFINITE);
        let _ = CloseHandle(HANDLE(p as _));
        TOPBAR_WATCHED.store(false, Relaxed);
        let _ = PostMessageW(Some(HWND(host as _)), WM_SETTINGCHANGE, WPARAM(SPI_SETWORKAREA.0 as usize), LPARAM(0));
    });
}

/// The strip topbar reserves at 100 %, by its bar size, along the top or bottom edge and along a side.
const TOPBAR_STRIPS: ([i32; 4], [i32; 4]) = ([40, 34, 48, 30], [60, 54, 68, 50]);

/// The work area `old` on the screen `full` with topbar's strip given back, when that strip is all it lacks: one edge
/// in by exactly a thickness topbar reserves at `scale`. Any other shape belongs to another bar, which keeps it.
fn without_topbar(full: RECT, old: RECT, scale: f32) -> Option<RECT> {
    let gaps = [old.top - full.top, full.bottom - old.bottom, old.left - full.left, full.right - old.right];
    let mut open = gaps.iter().enumerate().filter(|(_, g)| **g != 0);
    let (edge, &gap) = open.next()?;
    let sizes = if edge < 2 { TOPBAR_STRIPS.0 } else { TOPBAR_STRIPS.1 };
    (open.next().is_none() && sizes.iter().any(|&s| (s as f32 * scale) as i32 == gap)).then_some(full)
}

/// Gives the primary screen the strip topbar left reserved: our bars float over the windows. Another app's appbar, or a
/// window of another app standing in the strip, keeps it.
fn free_work_areas() {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, _: LPARAM) -> BOOL {
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            let _ = GetMonitorInfoW(m, &mut mi);
        }
        let old = mi.rcWork;
        let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
        let Some(mut full) = (mi.dwFlags & MONITORINFOF_PRIMARY != 0).then(|| without_topbar(mi.rcMonitor, old, scale)).flatten() else { return true.into() };
        if strip_free(full, old) {
            unsafe {
                // SPIF_SENDCHANGE waits on every top-level window: set quietly, then post the notice
                let _ = SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&mut full as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
                let _ = PostMessageW(Some(HWND_BROADCAST), WM_SETTINGCHANGE, WPARAM(SPI_SETWORKAREA.0 as usize), LPARAM(0));
                let _ = EnumWindows(Some(fit), LPARAM(&(m, old, full) as *const _ as isize));
            }
        }
        true.into()
    }
    // Windows leaves maximized windows at the old work area's size
    unsafe extern "system" fn fit(w: HWND, lp: LPARAM) -> BOOL {
        let &(m, old, full) = unsafe { &*(lp.0 as *const (HMONITOR, RECT, RECT)) };
        unsafe {
            if IsWindowVisible(w).as_bool() && IsZoomed(w).as_bool() && MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST) == m {
                let mut r = RECT::default();
                let _ = GetWindowRect(w, &mut r);
                put(w, regrow(r, old, full));
            }
        }
        true.into()
    }
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(0));
    }
}

/// Whether no visible window of another app stands in the strip between the screen `full` and its work area `old`: one
/// that does is a bar of its own.
fn strip_free(full: RECT, old: RECT) -> bool {
    let strip = if old.top > full.top {
        RECT { bottom: old.top, ..full }
    } else if old.bottom < full.bottom {
        RECT { top: old.bottom, ..full }
    } else if old.left > full.left {
        RECT { right: old.left, ..full }
    } else {
        RECT { left: old.right, ..full }
    };
    unsafe extern "system" fn each(w: HWND, lp: LPARAM) -> BOOL {
        let (strip, found) = unsafe { &mut *(lp.0 as *mut (RECT, bool)) };
        if crate::apps::pid_of(w) == std::process::id() || unsafe { !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool() } {
            return true.into();
        }
        let r = frame(w);
        let inside = r.left >= strip.left && r.top >= strip.top && r.right <= strip.right && r.bottom <= strip.bottom && r.right > r.left && r.bottom > r.top;
        *found |= inside;
        (!inside).into()
    }
    let mut seek = (strip, false);
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut seek as *mut _ as isize));
    }
    !seek.1
}

/// A maximized window's rectangle `r` once its work area goes from `old` to `new`: each edge moves with the work area's,
/// so the app keeps its own overhang.
fn regrow(r: RECT, old: RECT, new: RECT) -> RECT {
    RECT { left: r.left + new.left - old.left, top: r.top + new.top - old.top, right: r.right + new.right - old.right, bottom: r.bottom + new.bottom - old.bottom }
}

/// A screen and its work area.
fn work(mon: HMONITOR) -> (RECT, RECT) {
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(mon, &mut mi);
    }
    (mi.rcMonitor, mi.rcWork)
}

/// The window's visible frame, without the invisible resize borders Windows 10 and 11 add around it.
pub fn frame(w: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, size_of::<RECT>() as u32).is_err() {
            let _ = GetWindowRect(w, &mut r);
        }
    }
    r
}

/// How far to move `r` so that its nearest edge within `d` px lands on one of the lines (0 when none is that close).
fn pull(r: RECT, xs: &[i32], ys: &[i32], d: i32) -> (i32, i32) {
    let best = |a: i32, b: i32, es: &[i32]| es.iter().flat_map(|&e| [e - a, e - b]).filter(|v| v.abs() <= d).min_by_key(|v| v.abs()).unwrap_or(0);
    (best(r.left, r.right, xs), best(r.top, r.bottom, ys))
}

/// Sticks a dropped window to its work area's edges, or to the edges of the windows beside it.
fn stick(w: HWND, r: RECT, others: &[HWND]) {
    let a = work(unsafe { MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST) }).1;
    let (mut xs, mut ys) = (vec![a.left, a.right], vec![a.top, a.bottom]);
    // only windows beside this one (overlapping along the other axis): a far one does not pull
    for &o in others.iter().filter(|&&o| o != w && unsafe { !IsIconic(o).as_bool() && !IsZoomed(o).as_bool() }) {
        let f = frame(o);
        if f.top < r.bottom && f.bottom > r.top {
            xs.extend([f.left, f.right]);
        }
        if f.left < r.right && f.right > r.left {
            ys.extend([f.top, f.bottom]);
        }
    }
    let d = (14 * unsafe { GetDpiForWindow(w) } as i32 / 96).max(14);
    let (dx, dy) = pull(r, &xs, &ys, d);
    if (dx, dy) != (0, 0) {
        let mut wr = RECT::default();
        unsafe {
            let _ = GetWindowRect(w, &mut wr);
            let _ = SetWindowPos(w, None, wr.left + dx, wr.top + dy, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        }
    }
}

/// Puts the open windows that are not minimized side by side in the primary screen's work area. On a thread of its own:
/// Windows' tiling waits for every window to move.
pub fn tile(wins: &[HWND]) {
    let wins: Vec<isize> = wins.iter().map(|w| w.0 as isize).collect();
    std::thread::spawn(move || tile_now(wins));
}

fn tile_now(wins: Vec<isize>) {
    let wins: Vec<HWND> = wins.into_iter().map(|w| HWND(w as *mut _)).filter(|&w| unsafe { !IsIconic(w).as_bool() && !IsHungAppWindow(w).as_bool() }).collect();
    if wins.is_empty() {
        return;
    }
    let a = work(unsafe { MonitorFromPoint(POINT::default(), windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTOPRIMARY) }).1;
    unsafe {
        for &w in &wins {
            let _ = ShowWindow(w, SW_RESTORE); // a maximized window ignores tiling
        }
        TileWindows(None, MDITILE_VERTICAL, Some(&a), Some(&wins));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_topbars_own_strip_is_given_back() {
        let r = |left, top, right, bottom| RECT { left, top, right, bottom };
        let full = r(0, 0, 1920, 1080);
        assert_eq!(without_topbar(full, r(0, 40, 1920, 1080), 1.0), Some(full));
        assert_eq!(without_topbar(full, r(0, 0, 1920, 1020), 1.5), Some(full));
        assert_eq!(without_topbar(full, r(68, 0, 1920, 1080), 1.0), Some(full));
        assert_eq!(without_topbar(full, full, 1.0), None);
        assert_eq!(without_topbar(full, r(0, 41, 1920, 1080), 1.0), None);
        assert_eq!(without_topbar(full, r(0, 40, 1920, 1040), 1.0), None);
        assert_eq!(without_topbar(full, r(40, 0, 1920, 1080), 1.0), None);
    }

    #[test]
    fn only_a_move_snaps() {
        let r = RECT { left: 0, top: 0, right: 300, bottom: 200 };
        let drag = |w, h| Drag { size: (w, h), zoomed: false, dpi: 96 };
        assert!(is_move(drag(300, 200), r, 96));
        assert!(!is_move(drag(300, 180), r, 96));
        assert!(!is_move(drag(280, 200), r, 96));
        assert!(is_move(Drag { zoomed: true, ..drag(1920, 1040) }, r, 96));
        assert!(is_move(drag(450, 300), r, 144));
    }

    #[test]
    fn a_window_sticks_to_the_nearest_line_within_reach() {
        let r = RECT { left: 105, top: 50, right: 305, bottom: 250 };
        assert_eq!(pull(r, &[100, 400], &[0], 14), (-5, 0));
        assert_eq!(pull(r, &[310], &[262], 14), (5, 12));
        assert_eq!(pull(r, &[50, 500], &[300], 14), (0, 0));
    }

    #[test]
    fn a_window_that_does_not_answer_holds_no_one() {
        let (tell, made) = std::sync::mpsc::channel();
        let (done, wait) = std::sync::mpsc::channel::<()>();
        // never shown, and its thread reads no message
        let owner = std::thread::spawn(move || unsafe {
            let w = CreateWindowExW(WS_EX_TOOLWINDOW, w!("Static"), None, WS_POPUP, 0, 0, 10, 10, None, None, None, None).unwrap();
            tell.send(w.0 as isize).unwrap();
            let _ = wait.recv_timeout(std::time::Duration::from_secs(5));
            let _ = DestroyWindow(w);
        });
        let w = HWND(made.recv().unwrap() as *mut _);
        let since = std::time::Instant::now();
        put(w, RECT { left: 5, top: 5, right: 50, bottom: 50 });
        let took = since.elapsed();
        done.send(()).unwrap();
        owner.join().unwrap();
        assert!(took < std::time::Duration::from_secs(1), "{took:?}");
    }

    #[test]
    fn a_maximized_window_follows_the_freed_strip() {
        let old = RECT { left: 0, top: 0, right: 2560, bottom: 1400 };
        let new = RECT { bottom: 1440, ..old };
        let r = RECT { left: -8, top: -8, right: 2568, bottom: 1408 };
        assert_eq!(regrow(r, old, new), RECT { bottom: 1448, ..r });
        assert_eq!(regrow(r, old, old), r);
    }
}
