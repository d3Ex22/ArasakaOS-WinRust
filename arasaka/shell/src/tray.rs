//! The notification area, hosted the way WinRust's topbar hosts it (`winrust_common::tray`): our own "Shell_TrayWnd",
//! kept topmost so apps find it before Explorer's, receives Shell_NotifyIcon and ITaskbarList; the rest goes on to
//! Explorer's when it runs.
use std::cell::RefCell;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};
use winrust_common::tray::{self as wt, Cds, Icon};

thread_local! {
    static HOST: RefCell<HWND> = RefCell::new(HWND::default());
    static ICONS: RefCell<Vec<Icon>> = const { RefCell::new(Vec::new()) };
    /// Windows their app took off the taskbar (ITaskbarList::DeleteTab).
    static SKIP: RefCell<Vec<*mut core::ffi::c_void>> = const { RefCell::new(Vec::new()) };
}

pub fn shell_hook() -> u32 {
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) })
}

/// Apps report their taskbar buttons to us, not to Explorer's taskbar.
pub fn task_band() -> bool {
    HOST.with_borrow(|h| !h.is_invalid()) && explorer_tray().is_invalid()
}

/// Explorer's own taskbar, if it runs.
fn explorer_tray() -> HWND {
    let ours = HOST.with_borrow(|h| *h);
    let mut h = HWND::default();
    loop {
        h = unsafe { FindWindowExW(None, Some(h), w!("Shell_TrayWnd"), None) }.unwrap_or_default();
        if h.is_invalid() || h != ours {
            return h;
        }
    }
}

pub fn start() {
    unsafe {
        let hi = GetModuleHandleW(None).unwrap_or_default();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi.into(), lpszClassName: w!("Shell_TrayWnd"), ..Default::default() });
        let Ok(host) = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, w!("Shell_TrayWnd"), None, WS_POPUP, 0, 0, 0, 0, None, None, Some(hi.into()), None) else { return };
        HOST.with_borrow_mut(|h| *h = host);
        // the key helper keeps what the last shell said: each start takes over again
        crate::keys::explorer_up().store(true, std::sync::atomic::Ordering::Relaxed);
        // apps and Explorer run unelevated; UIPI would drop their messages to an elevated shell
        let _ = ChangeWindowMessageFilterEx(host, WM_COPYDATA, MSGFLT_ALLOW, None);
        let _ = ChangeWindowMessageFilterEx(host, shell_hook(), MSGFLT_ALLOW, None);
        for m in [crate::marks::PROGRESS_VALUE, crate::marks::PROGRESS_STATE, crate::marks::OVERLAY] {
            let _ = ChangeWindowMessageFilterEx(host, m, MSGFLT_ALLOW, None);
        }
        // ITaskbarList::HrInit reads the task band from this property of the first Shell_TrayWnd
        let _ = SetPropW(host, w!("TaskbandHWND"), Some(windows::Win32::Foundation::HANDLE(host.0)));
        wt::announce();
    }
}

/// Once a second: forgets dead icons, stays in front of Explorer's tray, asks apps again while none registered.
pub fn tick() {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    unsafe {
        ICONS.with_borrow_mut(|t| wt::prune(t));
        let host = HOST.with_borrow(|h| *h);
        let up = !explorer_tray().is_invalid();
        if crate::keys::explorer_up().swap(up, std::sync::atomic::Ordering::Relaxed) && !up && !crate::bench::on() {
            take_over(host);
            std::thread::spawn(system_wallpaper);
        }
        let _ = SetWindowPos(host, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        // every 4 s for the first minute, then once a minute: with no tray apps at all, the broadcast would wake every
        // window of the session forever
        let ask = if n < 60 { n % 4 == 2 } else { n % 60 == 2 };
        if ask && ICONS.with_borrow(|t| t.is_empty()) {
            wt::announce();
        }
    }
}

/// Explorer is gone: nobody is the taskman window, and minimized windows linger as caption stubs on the desktop; the icons
/// its tray held come to ours.
unsafe fn take_over(host: HWND) {
    unsafe {
        if let Some(f) = windows::Win32::System::LibraryLoader::GetProcAddress(GetModuleHandleW(w!("user32.dll")).unwrap_or_default(), windows::core::s!("SetTaskmanWindow")) {
            std::mem::transmute::<_, unsafe extern "system" fn(HWND) -> i32>(f)(host);
        }
        wt::announce();
    }
}

/// Explorer is gone: the session's own wallpaper, which UAC's secure desktop shows behind its prompt, was left to
/// Explorer, which paints it itself; without it that backdrop is black. Set as WinRust's shell sets it, a BMP (the system
/// desktop paints no other format), for this session only.
fn system_wallpaper() {
    let Some(bmp) = winrust_common::wallpaper::bmp(false) else { return };
    let mut path: Vec<u16> = bmp.as_os_str().to_string_lossy().encode_utf16().chain([0]).collect();
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(path.as_mut_ptr().cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
}

/// The icons to list: (index, label).
pub fn list() -> Vec<(usize, String)> {
    ICONS.with_borrow(|t| {
        t.iter().enumerate().filter(|(_, x)| !x.hidden).map(|(i, x)| (i, x.tip.lines().next().filter(|s| !s.is_empty()).unwrap_or(x.key.trim_end_matches(".exe")).to_string())).collect()
    })
}

pub fn click(i: usize, left: bool) {
    ICONS.with_borrow(|t| {
        if let Some(x) = t.get(i) {
            unsafe { wt::click(x.hwnd, x.uid, x.cb, x.ver, left) };
        }
    });
}

/// A window its app took off the taskbar.
pub fn skipped(h: HWND) -> bool {
    SKIP.with_borrow(|s| s.contains(&h.0))
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if crate::marks::message(msg, wp, lp) {
            return LRESULT(0);
        }
        if msg == shell_hook() {
            SKIP.with_borrow_mut(|s| wt::taskband(s, wp.0, lp.0 as _, |x| IsWindow(Some(HWND(x))).as_bool()));
            return LRESULT(0);
        }
        if msg == WM_COPYDATA {
            let c = &*(lp.0 as *const Cds);
            let d = if c.p.is_null() { &[][..] } else { std::slice::from_raw_parts(c.p, c.cb as usize) };
            if c.dw == 1 && d.len() >= wt::TRAY_DATA {
                ICONS.with_borrow_mut(|t| {
                    wt::apply(t, d, |h| crate::apps::exe_of(HWND(h)).to_lowercase(), |n, guid| (n == "explorer.exe" && wt::own_icon(guid)) || n == "arasaka-shell.exe")
                });
                return LRESULT(1);
            }
            if c.dw == 3 {
                if let Some(r) = ICONS.with_borrow(|t| wt::icon_rect(t, d, 24)) {
                    return LRESULT(r);
                }
            }
            // SHAppBarMessage and the rest belong to Explorer's taskbar; a hung Explorer must not freeze the shell
            let mut r = 0usize;
            let _ = SendMessageTimeoutW(explorer_tray(), msg, wp, lp, SMTO_ABORTIFHUNG, 2000, Some(&mut r));
            return LRESULT(r as isize);
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}
