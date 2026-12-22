//! Each captioned window the module holds: cloaked from its creation until the shell played its opening, its commands
//! held back until the shell played them, and its frame.
use crate::{appsdk, band, caption, contour, control_msg, frame, guard, notify, quitting, shell_listens, style};
use arasaka_winfx::{control, event, flag};
use std::sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::{
        Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute},
        Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    },
    System::Threading::GetCurrentThreadId,
    UI::{
        Accessibility::HWINEVENTHOOK,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const SUBCLASS_ID: usize = 0xA7A5_0F00;
const TIMER_ID: usize = 0xA7A5_0F01;
/// Waited for the shell when the style names no time, and the bounds of the time it names: a window never stays
/// hidden long behind a shell that does not answer.
const FALLBACK_WAIT_MS: u32 = 800;
const WAIT_MS: (u32, u32) = (200, 10_000);
/// Windows' classes that are no app window of their own.
const LEFT_ALONE: [&str; 2] = ["Windows.UI.Core.CoreWindow", "PseudoConsoleWindow"];
/// The frames Windows' shared hosts show for other programs, the old Store apps' and the classic consoles': framed,
/// never cloaked nor held back, a host's windows being every such program's.
const HOSTED: [&str; 2] = ["ApplicationFrameWindow", "ConsoleWindowClass"];

static WINS: Mutex<Vec<Win>> = Mutex::new(Vec::new());
/// Threads whose windows wait to be adopted, with the hook that does it on their own thread.
static ADOPTING: Mutex<Vec<(u32, usize, Vec<usize>)>> = Mutex::new(Vec::new());
/// The session ends: commands run at once.
static ENDING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Minimize,
    Zoom,
    Close,
}

struct Win {
    hwnd: usize,
    cloaked: bool,
    /// Created cloaked, not shown yet.
    opening: bool,
    /// A command held back, with the message that carried it.
    held: Option<(Kind, WPARAM, LPARAM)>,
    /// The command runs: its messages pass.
    running: bool,
    closing: bool,
}

fn with<R>(h: HWND, f: impl FnOnce(&mut Win) -> R) -> Option<R> {
    let mut wins = WINS.lock().unwrap_or_else(|e| e.into_inner());
    wins.iter_mut().find(|w| w.hwnd == h as usize).map(f)
}

/// Every held window paints its frame again, each on its own thread.
pub(crate) fn restyle_all() {
    let all: Vec<usize> = WINS.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|w| w.hwnd).collect();
    for h in all {
        unsafe { PostMessageW(h as HWND, control_msg(), control::RESTYLE, 0) };
    }
}

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// A window of ours that draws its own caption and edge (`common::caption`): the frame and contour the module puts on
/// others would show through its transparent margin.
fn draws_own(h: HWND) -> bool {
    unsafe { !GetPropA(h, c"ArasakaCaption".as_ptr().cast()).is_null() }
}

/// A top-level app window with a caption: the kind the module holds.
pub(crate) fn adoptable(h: HWND) -> bool {
    unsafe {
        let st = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        GetAncestor(h, GA_PARENT) == GetDesktopWindow()
            && st & WS_CHILD == 0
            && st & WS_CAPTION == WS_CAPTION
            && ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) == 0
            && ex & (WS_EX_LAYERED | WS_EX_TRANSPARENT) != (WS_EX_LAYERED | WS_EX_TRANSPARENT)
            && !LEFT_ALONE.contains(&class_of(h).as_str())
            && !draws_own(h)
    }
}

fn cloak(h: HWND, on: bool) {
    let v: i32 = on.into();
    unsafe { DwmSetWindowAttribute(h, DWMWA_CLOAK as u32, (&raw const v).cast(), 4) };
    with(h, |w| w.cloaked = on);
}

fn arm_timeout(h: HWND) {
    let ms = match style().timeout_ms {
        0 => FALLBACK_WAIT_MS,
        ms => ms.clamp(WAIT_MS.0, WAIT_MS.1),
    };
    unsafe { SetTimer(h, TIMER_ID, ms, None) };
}

/// A window without a caption over its whole monitor: a game, a video, a browser in fullscreen.
fn borderless_fullscreen(h: HWND) -> bool {
    unsafe {
        let st = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        if st & WS_CAPTION == WS_CAPTION || IsWindowVisible(h) == 0 || IsIconic(h) != 0 {
            return false;
        }
        let mut r = RECT::default();
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetWindowRect(h, &mut r);
        GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
        let m = mi.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

fn hosted(h: HWND) -> bool {
    HOSTED.contains(&class_of(h).as_str())
}

/// Takes `h` on its own thread: cloaked when `opening`, its frame painted.
fn take(h: HWND, opening: bool) {
    let motion = opening && style().has(flag::MOTION) && !hosted(h);
    {
        let mut wins = WINS.lock().unwrap_or_else(|e| e.into_inner());
        if wins.iter().any(|w| w.hwnd == h as usize) {
            return;
        }
        wins.push(Win { hwnd: h as usize, cloaked: false, opening: motion, held: None, running: false, closing: false });
    }
    unsafe {
        SetWindowSubclass(h, Some(subclass), SUBCLASS_ID, 0);
        // a shell without elevation drives an elevated app
        ChangeWindowMessageFilterEx(h, control_msg(), MSGFLT_ALLOW, std::ptr::null_mut());
    }
    if motion {
        cloak(h, true);
    }
    settle_adoptions();
    // the libraries a program loads for its windows are there once it makes one
    guard::cover();
    frame::paint(h);
    appsdk::adopt(h);
}

/// Lets go of `h` on its own thread: shown, its frame the system's, its messages its own.
fn release(h: HWND, why: usize) {
    unsafe {
        KillTimer(h, TIMER_ID);
        RemoveWindowSubclass(h, Some(subclass), SUBCLASS_ID);
    }
    let cloaked = with(h, |w| w.cloaked).unwrap_or(false);
    if cloaked {
        cloak(h, false);
    }
    band::give_back(h);
    contour::forget(h);
    frame::clear(h);
    caption::give_back(h);
    appsdk::give_back(h);
    WINS.lock().unwrap_or_else(|e| e.into_inner()).retain(|w| w.hwnd != h as usize);
    notify(why, h as isize);
}

/// The module quits: each window lets go on its own thread, and the windows still waiting to be adopted stay as they
/// are.
pub(crate) fn release_all() {
    for (_, hook, _) in ADOPTING.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
        unsafe { UnhookWindowsHookEx(hook as HHOOK) };
    }
    let all: Vec<usize> = WINS.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|w| w.hwnd).collect();
    for h in all {
        unsafe { PostMessageW(h as HWND, control_msg(), control::QUIT, 0) };
    }
}

/// Adopts `h`, shown before the module came, on `thread`: a message hook there takes it at its next message.
pub(crate) fn adopt_on(thread: u32, h: HWND) {
    let mut adopting = ADOPTING.lock().unwrap_or_else(|e| e.into_inner());
    match adopting.iter_mut().find(|a| a.0 == thread) {
        Some(a) => a.2.push(h as usize),
        None => {
            let hook = unsafe { SetWindowsHookExW(WH_GETMESSAGE, Some(adopt_hook), crate::module(), thread) };
            if hook.is_null() {
                return;
            }
            adopting.push((thread, hook as usize, vec![h as usize]));
        }
    }
    unsafe { PostMessageW(h, WM_NULL, 0, 0) };
}

/// Drops the adoptions whose windows are all gone: their thread may never pump again.
fn settle_adoptions() {
    ADOPTING.lock().unwrap_or_else(|e| e.into_inner()).retain(|(_, hook, wins)| {
        let live = wins.iter().any(|&w| unsafe { IsWindow(w as HWND) } != 0);
        if !live {
            unsafe { UnhookWindowsHookEx(*hook as HHOOK) };
        }
        live
    });
}

/// Our caption and contour on `h`, shown.
fn dress(h: HWND) {
    caption::own(h);
    contour::own(h);
}

unsafe extern "system" fn adopt_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let me = unsafe { GetCurrentThreadId() };
    let mine = {
        let mut adopting = ADOPTING.lock().unwrap_or_else(|e| e.into_inner());
        adopting.iter().position(|a| a.0 == me).map(|i| adopting.swap_remove(i))
    };
    if let Some((_, hook, wins)) = mine {
        unsafe { UnhookWindowsHookEx(hook as HHOOK) };
        // a window taken at its creation meanwhile is no late one
        for h in wins.into_iter().map(|h| h as HWND).filter(|&h| unsafe { IsWindow(h) } != 0 && adoptable(h) && with(h, |_| ()).is_none()) {
            take(h, false);
            band::unseen(h);
            if unsafe { IsWindowVisible(h) } != 0 {
                dress(h);
                notify(event::LATE, h as isize);
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wp, lp) }
}

pub(crate) unsafe extern "system" fn on_event(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW || child != CHILDID_SELF as i32 || quitting() {
        return;
    }
    match ev {
        EVENT_OBJECT_CREATE if adoptable(h) => take(h, shell_listens()),
        EVENT_OBJECT_CREATE if appsdk::controls(h) => appsdk::found(h),
        EVENT_OBJECT_SHOW => shown(h),
        _ => {}
    }
}

/// `h` shows: left alone in fullscreen, else dressed, and played in if it was made cloaked.
fn shown(h: HWND) {
    if borderless_fullscreen(h) {
        if with(h, |_| ()).is_some() {
            release(h, event::LEFT);
        }
        return;
    }
    if with(h, |_| ()).is_some() {
        if draws_own(h) {
            return release(h, event::LEFT);
        }
        dress(h);
    }
    if with(h, |w| std::mem::replace(&mut w.opening, false)) == Some(true) {
        if notify(event::OPEN, h as isize) { arm_timeout(h) } else { cloak(h, false) }
    }
}

fn reveal(h: HWND) {
    unsafe { KillTimer(h, TIMER_ID) };
    if with(h, |w| w.cloaked) == Some(true) {
        cloak(h, false);
        notify(event::SHOWN, h as isize);
    }
}

/// Runs the held command, the window cloaked by the shell meanwhile.
fn proceed(h: HWND) {
    unsafe { KillTimer(h, TIMER_ID) };
    let Some(Some((kind, wp, lp))) = with(h, |w| {
        w.running = true;
        w.closing = w.held.is_some_and(|c| c.0 == Kind::Close);
        w.held.take()
    }) else {
        return;
    };
    unsafe { DefSubclassProc(h, WM_SYSCOMMAND, wp, lp) };
    if unsafe { IsWindow(h) } == 0 {
        return;
    }
    with(h, |w| (w.running, w.closing) = (false, false));
    match kind {
        Kind::Minimize => cloak(h, false),
        Kind::Zoom => {
            notify(event::PLACED, h as isize);
            arm_timeout(h);
        }
        // a dialog during the close brought it back already
        Kind::Close if with(h, |w| w.cloaked) == Some(true) => {
            cloak(h, false);
            notify(event::KEPT, h as isize);
        }
        Kind::Close => {}
    }
}

/// Holds command `kind` back until the shell played it: false when it runs now.
fn hold(h: HWND, kind: Kind, ev: usize, wp: WPARAM, lp: LPARAM) -> bool {
    let free = with(h, |w| !w.running && w.held.is_none() && !w.opening).unwrap_or(false);
    if !free || hosted(h) || ENDING.load(Relaxed) || !style().has(flag::MOTION) || unsafe { IsWindowVisible(h) } == 0 || !notify(ev, h as isize) {
        return false;
    }
    with(h, |w| w.held = Some((kind, wp, lp)));
    arm_timeout(h);
    true
}

unsafe extern "system" fn subclass(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    if msg == WM_NCDESTROY || msg == control_msg() || quitting() {
        return unsafe { route(h, msg, wp, lp) };
    }
    band::message(h, msg, wp, lp, |wp, lp| unsafe { route(h, msg, wp, lp) })
}

unsafe fn route(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCDESTROY {
            KillTimer(h, TIMER_ID);
            RemoveWindowSubclass(h, Some(subclass), SUBCLASS_ID);
            caption::forget(h);
            band::forget(h);
            contour::forget(h);
            frame::forget(h);
            appsdk::forget(h);
            WINS.lock().unwrap_or_else(|e| e.into_inner()).retain(|w| w.hwnd != h as usize);
            return DefSubclassProc(h, msg, wp, lp);
        }
        if quitting() {
            release(h, event::LEFT);
            return DefSubclassProc(h, msg, wp, lp);
        }
        if msg == control_msg() {
            match wp {
                control::HIDE if with(h, |w| w.held.is_some()) == Some(true) => cloak(h, true),
                control::PROCEED => proceed(h),
                control::REVEAL => reveal(h),
                control::RESTYLE if draws_own(h) => release(h, event::LEFT),
                control::RESTYLE => {
                    frame::paint(h);
                    dress(h);
                    appsdk::own(h);
                }
                control::FOCUS => contour::replay(h),
                control::QUIT => crate::quit(),
                _ => {}
            }
            return 0;
        }
        if msg == WM_NCACTIVATE {
            let r = caption::message(h, msg, wp, lp).or_else(|| frame::message(h, msg, wp, lp)).unwrap_or_else(|| DefSubclassProc(h, msg, wp, lp));
            contour::activate(h, wp != 0);
            return r;
        }
        if msg == WM_TIMER && (contour::tick(h, wp) || caption::tick(h, wp) || band::tick(h, wp)) {
            return 0;
        }
        if let Some(r) = caption::message(h, msg, wp, lp) {
            return r;
        }
        if let Some(r) = frame::message(h, msg, wp, lp) {
            return r;
        }
        match msg {
            WM_TIMER if wp == TIMER_ID => {
                // the shell did not answer in time: the window acts alone
                if with(h, |w| w.held.is_some()) == Some(true) {
                    proceed(h);
                }
                reveal(h);
                return 0;
            }
            WM_SYSCOMMAND => {
                let cmd = (wp & 0xFFF0) as u32;
                if cmd == SC_RESTORE && IsIconic(h) != 0 && style().has(flag::MOTION) && with(h, |w| !w.running) == Some(true) && shell_listens() && !hosted(h) {
                    cloak(h, true);
                    let r = DefSubclassProc(h, msg, wp, lp);
                    if notify(event::RESTORE, h as isize) { arm_timeout(h) } else { cloak(h, false) }
                    return r;
                }
                let kind = match cmd {
                    SC_MINIMIZE if IsIconic(h) == 0 => Some((Kind::Minimize, event::MINIMIZE)),
                    SC_MAXIMIZE if IsZoomed(h) == 0 => Some((Kind::Zoom, event::MAXIMIZE)),
                    SC_RESTORE if IsZoomed(h) != 0 => Some((Kind::Zoom, event::MAXIMIZE)),
                    SC_CLOSE => Some((Kind::Close, event::CLOSE)),
                    _ => None,
                };
                if let Some((kind, ev)) = kind
                    && hold(h, kind, ev, wp, lp)
                {
                    return 0;
                }
            }
            // a "save changes?" dialog during the close: the window comes back at once
            WM_ENABLE if wp == 0 && with(h, |w| w.closing && w.cloaked) == Some(true) => {
                cloak(h, false);
                notify(event::KEPT, h as isize);
            }
            WM_QUERYENDSESSION => ENDING.store(true, Relaxed),
            // a session end cancelled: the commands are played again
            WM_ENDSESSION => ENDING.store(wp != 0, Relaxed),
            WM_STYLECHANGED | WM_WINDOWPOSCHANGED if borderless_fullscreen(h) => {
                let r = DefSubclassProc(h, msg, wp, lp);
                release(h, event::LEFT);
                return r;
            }
            _ => {}
        }
        let r = DefSubclassProc(h, msg, wp, lp);
        if msg == WM_WINDOWPOSCHANGED {
            caption::square(h);
            contour::follow(h);
        }
        // redrawing turned back on shows a hidden window without the event of one that shows
        if matches!(msg, WM_SETREDRAW | WM_STYLECHANGED | WM_WINDOWPOSCHANGED | WM_ACTIVATE | WM_PAINT) && IsWindowVisible(h) != 0 && with(h, |w| w.opening) == Some(true) {
            shown(h);
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::{null, null_mut};

    #[test]
    fn a_window_shown_by_its_redrawing_is_not_left_cloaked() {
        unsafe {
            let class = arasaka_winfx::wide("Static");
            let h = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, class.as_ptr(), null(), WS_CAPTION, -9000, -9000, 50, 50, null_mut(), null_mut(), null_mut(), null());
            take(h, false);
            with(h, |w| w.opening = true);
            cloak(h, true);
            SendMessageW(h, WM_SETREDRAW, 0, 0);
            assert_eq!(with(h, |w| w.opening), Some(true), "still hidden");
            SendMessageW(h, WM_SETREDRAW, 1, 0);
            assert_ne!(IsWindowVisible(h), 0);
            assert_eq!(with(h, |w| w.opening), Some(false));
            // a running shell may have been told, and does not answer for a program it does not hold: the timer does
            let mut msg = std::mem::zeroed();
            while with(h, |w| w.cloaked) == Some(true) && GetMessageW(&mut msg, h, 0, 0) > 0 {
                DispatchMessageW(&msg);
            }
            assert_eq!(with(h, |w| w.cloaked), Some(false));
            DestroyWindow(h);
        }
    }
}
