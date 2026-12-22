//! A shell for the tests, of names of its own: it answers each window at once, but those it is told to ignore. Every
//! test window is this process's own, off the screen and never activated.
use crate::{MODULE, MSG_CONTROL_ID, MSG_EVENT_ID, QUIT_EVENT, STYLE, WAKE_EVENT, atlas, control_msg, shell_class};
use arasaka_winfx::{LOADED_PREFIX, Style, buttons, control, event, flag, wide};
use std::{
    ptr::{null, null_mut},
    sync::{Mutex, Once, atomic::Ordering::Relaxed, mpsc},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{CreateEventW, CreateMutexW},
    },
    UI::WindowsAndMessaging::*,
};

/// The longest a window waits here, and long enough past it for a busy machine.
pub(crate) const WAIT: u32 = 300;
pub(crate) const PAST: Duration = Duration::from_millis(900);

static EVENTS: Mutex<Vec<(usize, isize)>> = Mutex::new(Vec::new());
static IGNORED: Mutex<Vec<isize>> = Mutex::new(Vec::new());

unsafe extern "system" fn answer(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg != MSG_EVENT_ID.load(Relaxed) {
        return unsafe { DefWindowProcW(h, msg, wp, lp) };
    }
    EVENTS.lock().unwrap().push((wp, lp));
    if !IGNORED.lock().unwrap().contains(&lp) {
        let tell = |what: usize| unsafe { PostMessageW(lp as HWND, control_msg(), what, 0) };
        match wp {
            event::OPEN | event::PLACED | event::RESTORE => _ = tell(control::REVEAL),
            event::CLOSE | event::MINIMIZE | event::MAXIMIZE => _ = (tell(control::HIDE), tell(control::PROCEED)),
            _ => {}
        }
    }
    0
}

pub(crate) fn start() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        // the installed module stays out of this process
        CreateMutexW(null(), 0, wide(&format!("{LOADED_PREFIX}{}", std::process::id())).as_ptr());
        // our own calls are not the program's
        MODULE.store(GetModuleHandleW(null()), Relaxed);
        MSG_EVENT_ID.store(RegisterWindowMessageW(wide("ArasakaOS.WinFx.Test.Event").as_ptr()), Relaxed);
        MSG_CONTROL_ID.store(RegisterWindowMessageW(wide("ArasakaOS.WinFx.Test.Control").as_ptr()), Relaxed);
        QUIT_EVENT.store(CreateEventW(null(), 1, 0, null()), Relaxed);
        WAKE_EVENT.store(CreateEventW(null(), 0, 0, null()), Relaxed);
        let mut sizes = [[(0, 0, 0); buttons::SCALES.len()]; buttons::SETS];
        sizes.iter_mut().for_each(|s| s[0] = (28, 22, 8));
        let pixels = vec![0u32; 1 << 18].leak();
        let len = size_of_val(pixels);
        assert!(arasaka_winfx::hub::draw_pictures(pixels.as_mut_ptr().cast(), len, 2, sizes, (0, 0), |_, _, _, _, _, _, _| {}));
        atlas::stand_in(pixels.as_mut_ptr().cast(), len);
        let style = Style { version: 2, flags: flag::ON | flag::MOTION | flag::BUTTONS, timeout_ms: WAIT, ..Style::default() };
        STYLE.store(Box::leak(Box::new(style)), Relaxed);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let class = wide(&shell_class());
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(answer), lpszClassName: class.as_ptr(), ..std::mem::zeroed() });
            let h = CreateWindowExW(0, class.as_ptr(), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), null_mut(), null());
            tx.send(h.is_null()).unwrap();
            let mut m = std::mem::zeroed();
            while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
                DispatchMessageW(&m);
            }
        });
        assert!(!rx.recv().unwrap());
        std::thread::spawn(crate::keep);
    });
}

/// A captioned window, hidden, whose procedure is `proc`.
pub(crate) fn window(owner: HWND, proc: WNDPROC) -> HWND {
    start();
    unsafe {
        let h = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, wide("Static").as_ptr(), null(), WS_OVERLAPPEDWINDOW, -9000, -9000, 400, 200, owner, null_mut(), null_mut(), null());
        assert!(!h.is_null());
        SetWindowLongPtrW(h, GWLP_WNDPROC, proc.map_or(DefWindowProcW as *const () as isize, |p| p as *const () as isize) as _);
        h
    }
}

/// The shell answers nothing about `h`.
pub(crate) fn ignore(h: HWND) {
    IGNORED.lock().unwrap().push(h as isize);
}

pub(crate) fn show(h: HWND) {
    unsafe { ShowWindow(h, SW_SHOWNOACTIVATE) };
}

pub(crate) fn told(h: HWND, what: usize) -> usize {
    EVENTS.lock().unwrap().iter().filter(|&&e| e == (what, h as isize)).count()
}

pub(crate) fn cloaked(h: HWND) -> bool {
    let mut v = 0u32;
    assert_eq!(unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED as u32, (&raw mut v).cast(), 4) }, 0);
    v != 0
}

/// Runs this thread's messages until `done`, for `PAST` at most: whether it came.
pub(crate) fn pump(done: impl Fn() -> bool) -> bool {
    let since = Instant::now();
    while !done() {
        if since.elapsed() > PAST {
            return false;
        }
        unsafe {
            let mut m = std::mem::zeroed();
            while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&m);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}
