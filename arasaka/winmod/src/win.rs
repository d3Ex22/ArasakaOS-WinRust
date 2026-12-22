//! Each captioned window the module holds: cloaked as it shows until the shell played its opening, its commands held back
//! until the shell played them, and its frame. A hidden window is never cloaked: the ones it owns would be too. What waits
//! for the shell or for the program itself waits for a time only: past it the module's own thread lets the window go
//! (`expire`), whether or not the program still answers.
use crate::{appsdk, band, caption, contour, control_msg, frame, guard, notify, quitting, shell_listens, style, wake};
use arasaka_winfx::{control, event, flag};
use std::sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::{
        Dwm::{DWM_CLOAKED_APP, DWMWA_CLOAK, DWMWA_CLOAKED, DwmGetWindowAttribute, DwmSetWindowAttribute},
        Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    },
    System::{
        SystemInformation::GetTickCount64,
        Threading::{GetCurrentThreadId, INFINITE},
    },
    UI::{
        Accessibility::HWINEVENTHOOK,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const SUBCLASS_ID: usize = 0xA7A5_0F00;
/// Waited for the shell when the style names no time, and the bounds of the time it names: a window never stays
/// hidden long behind a shell that does not answer.
const FALLBACK_WAIT_MS: u32 = 800;
const WAIT_MS: (u32, u32) = (200, 10_000);
/// The longest a window that goes, closing or minimizing, stays cloaked while its program works on it.
const WORK_MS: u64 = 5000;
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
    /// Cloaked by us.
    cloaked: bool,
    /// Cloaked by its program: what our cloak gives back.
    hidden: bool,
    /// When the window is let go, in ms since the system started: 0 while nothing waits.
    until: u64,
    /// The command that runs makes the window go: until when it may stay cloaked past its time, 0 for not at all.
    patience: u64,
    /// Not shown yet: its opening is to be played.
    opening: bool,
    /// A command held back, with the message that carried it.
    held: Option<(Kind, WPARAM, LPARAM)>,
    /// The command runs: its messages pass.
    running: bool,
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

/// Cloaks `h` for a time (`arm`), or gives it back as its program has it. Called from any thread of the process.
fn cloak(h: HWND, on: bool) {
    let set = |on: bool| {
        let v = i32::from(on);
        unsafe { DwmSetWindowAttribute(h, DWMWA_CLOAK as u32, (&raw const v).cast(), 4) >= 0 }
    };
    if on {
        let until = with(h, |w| {
            w.cloaked = true;
            w.until
        });
        if until == Some(0) {
            arm(h);
        }
        set(true);
        // let go meanwhile
        if with(h, |w| w.cloaked) == Some(true) {
            return;
        }
    }
    let back = with(h, |w| {
        w.cloaked = false;
        if w.held.is_none() {
            w.until = 0;
        }
        w.hidden
    })
    .unwrap_or(false);
    let mut done = set(back);
    // the program asked on its own thread meanwhile: it has the last word
    if let Some(now) = with(h, |w| w.hidden).filter(|&now| now != back) {
        done = set(now);
    }
    if !done {
        // docked into another window, which DWM does not take: once it stands alone again (`settle`)
        with(h, |w| w.cloaked = true);
    }
}

/// `h` waits, from now, no longer than the style says.
fn arm(h: HWND) {
    let ms = match style().timeout_ms {
        0 => FALLBACK_WAIT_MS,
        ms => ms.clamp(WAIT_MS.0, WAIT_MS.1),
    };
    with(h, |w| w.until = unsafe { GetTickCount64() } + u64::from(ms));
    wake();
}

/// Lets go of every window that waited its time: shown, and its command run on its own thread. One that goes is asked
/// first whether its program still answers, and waits on while it does not (`patience`). How long until the next one's,
/// in ms, `INFINITE` when none waits.
pub(crate) fn expire() -> u32 {
    let now = unsafe { GetTickCount64() };
    let (mut due, mut asked, mut next) = (Vec::new(), Vec::new(), None);
    for w in WINS.lock().unwrap_or_else(|e| e.into_inner()).iter_mut().filter(|w| w.until != 0) {
        if w.until > now {
            next = Some(next.map_or(w.until, |n: u64| n.min(w.until)));
        } else if w.patience > now {
            // shown now, a window about to go would only flash
            (w.until, w.patience) = (w.patience, 0);
            next = Some(next.map_or(w.until, |n: u64| n.min(w.until)));
            asked.push(w.hwnd);
        } else {
            w.until = 0;
            due.push((w.hwnd, w.held.is_some()));
        }
    }
    let post = |h: usize, what: usize| unsafe { PostMessageW(h as HWND, control_msg(), what, 0) };
    for h in asked {
        post(h, control::ANSWERS);
    }
    for (h, held) in due {
        reveal(h as HWND);
        if held {
            post(h, control::PROCEED);
        }
    }
    next.map_or(INFINITE, |n| (n - now) as u32)
}

/// Uncloaks `h` when DWM refused it before, once it is a window of the desktop.
fn settle(h: HWND) {
    if with(h, |w| w.cloaked && w.until == 0) == Some(true) && unsafe { GetAncestor(h, GA_PARENT) == GetDesktopWindow() } {
        cloak(h, false);
    }
}

/// The program cloaks `h` or uncloaks it: kept for when ours ends, true while it lasts.
pub(crate) fn asked_cloak(h: HWND, on: bool) -> bool {
    with(h, |w| {
        w.hidden = on;
        w.cloaked
    }) == Some(true)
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

/// Whether its program cloaked `h` before we held it: an owned window tells its owner's cloak as its own.
fn cloaked_before(h: HWND) -> bool {
    let mut v = 0u32;
    unsafe { GetWindow(h, GW_OWNER).is_null() && DwmGetWindowAttribute(h, DWMWA_CLOAKED as u32, (&raw mut v).cast(), 4) >= 0 && v & DWM_CLOAKED_APP != 0 }
}

fn hosted(h: HWND) -> bool {
    HOSTED.contains(&class_of(h).as_str())
}

/// Takes `h` on its own thread: its opening played once it shows when `opening`, its frame painted.
pub(crate) fn take(h: HWND, opening: bool) {
    let opening = opening && style().has(flag::MOTION) && !hosted(h);
    {
        let mut wins = WINS.lock().unwrap_or_else(|e| e.into_inner());
        if wins.iter().any(|w| w.hwnd == h as usize) {
            return;
        }
        wins.push(Win { hwnd: h as usize, cloaked: false, hidden: cloaked_before(h), until: 0, patience: 0, opening, held: None, running: false });
    }
    unsafe {
        if SetWindowSubclass(h, Some(subclass), SUBCLASS_ID, 0) == 0 {
            return drop_win(h);
        }
        // a shell without elevation drives an elevated app
        ChangeWindowMessageFilterEx(h, control_msg(), MSGFLT_ALLOW, std::ptr::null_mut());
    }
    settle_adoptions();
    // the libraries a program loads for its windows are there once it makes one
    guard::cover();
    frame::paint(h);
    appsdk::adopt(h);
}

/// Lets go of `h` on its own thread: shown, its frame the system's, its messages its own.
fn release(h: HWND, why: usize) {
    unsafe { RemoveWindowSubclass(h, Some(subclass), SUBCLASS_ID) };
    let cloaked = with(h, |w| w.cloaked).unwrap_or(false);
    if cloaked {
        cloak(h, false);
    }
    band::give_back(h);
    contour::forget(h);
    frame::clear(h);
    caption::give_back(h);
    appsdk::give_back(h);
    drop_win(h);
    notify(why, h as isize);
}

fn drop_win(h: HWND) {
    WINS.lock().unwrap_or_else(|e| e.into_inner()).retain(|w| w.hwnd != h as usize);
}

/// The module quits: each window shows now and lets go on its own thread, and the windows still waiting to be adopted
/// stay as they are.
pub(crate) fn release_all() {
    for (_, hook, _) in ADOPTING.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
        unsafe { UnhookWindowsHookEx(hook as HHOOK) };
    }
    let all: Vec<(usize, bool)> = WINS.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|w| (w.hwnd, w.cloaked)).collect();
    for (h, cloaked) in all {
        if cloaked {
            cloak(h as HWND, false);
        }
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

/// `h` is about to show for the first time: cloaked, to be played in.
fn showing(h: HWND) {
    if with(h, |w| w.opening && !w.cloaked && !w.hidden) == Some(true) && style().has(flag::MOTION) && shell_listens() {
        cloak(h, true);
    }
}

/// `h` shows: left alone in fullscreen, else dressed, and played in if it shows cloaked.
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
    match with(h, |w| (std::mem::replace(&mut w.opening, false), w.cloaked)) {
        Some((true, true)) => await_shell(h, event::OPEN),
        // it shows already, or its program cloaked it: its opening is missed
        Some((true, false)) => _ = notify(event::LATE, h as isize),
        _ => settle(h),
    }
}

/// `h` stands cloaked until the shell played `ev`: shown at once when no shell listens.
fn await_shell(h: HWND, ev: usize) {
    if notify(ev, h as isize) { arm(h) } else { cloak(h, false) }
}

fn reveal(h: HWND) {
    if with(h, |w| w.cloaked) == Some(true) {
        cloak(h, false);
        notify(event::SHOWN, h as isize);
    }
}

/// Runs the held command, the window cloaked by the shell meanwhile.
fn proceed(h: HWND) {
    let Some((kind, wp, lp)) = with(h, |w| w.held.take()).flatten() else { return };
    // a window that shows again meanwhile, for a dialog or past its time, has nothing left to play
    if !run(h, wp, lp, kind != Kind::Zoom).1 {
        return;
    }
    match kind {
        Kind::Minimize => cloak(h, false),
        Kind::Zoom => await_shell(h, event::PLACED),
        Kind::Close => {
            cloak(h, false);
            notify(event::KEPT, h as isize);
        }
    }
}

/// The program runs system command `wp` on `h`, which waits a time of its own for it: what it answered, and whether `h`
/// is still there and cloaked. One that `goes` stays cloaked while its program works; one that comes, restored or
/// maximized, shows past its time: late, it is better seen than missing.
fn run(h: HWND, wp: WPARAM, lp: LPARAM, goes: bool) -> (LRESULT, bool) {
    let now = unsafe { GetTickCount64() };
    with(h, |w| (w.running, w.patience) = (true, if goes { now + WORK_MS } else { 0 }));
    if with(h, |w| w.cloaked) == Some(true) {
        arm(h);
    }
    let r = unsafe { DefSubclassProc(h, WM_SYSCOMMAND, wp, lp) };
    let cloaked = with(h, |w| {
        (w.running, w.patience) = (false, 0);
        w.cloaked
    });
    (r, cloaked == Some(true))
}

/// Holds command `kind` back until the shell played it: false when it runs now.
fn hold(h: HWND, kind: Kind, ev: usize, wp: WPARAM, lp: LPARAM) -> bool {
    let free = with(h, |w| !w.running && w.held.is_none() && !w.opening && !w.hidden).unwrap_or(false);
    if !free || hosted(h) || ENDING.load(Relaxed) || !style().has(flag::MOTION) || unsafe { IsWindowVisible(h) } == 0 || !notify(ev, h as isize) {
        return false;
    }
    with(h, |w| w.held = Some((kind, wp, lp)));
    arm(h);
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
            RemoveWindowSubclass(h, Some(subclass), SUBCLASS_ID);
            caption::forget(h);
            band::forget(h);
            contour::forget(h);
            frame::forget(h);
            appsdk::forget(h);
            drop_win(h);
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
                control::ANSWERS if with(h, |w| w.running) == Some(true) => reveal(h),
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
        let shows = match msg {
            WM_SHOWWINDOW | WM_SETREDRAW => wp != 0,
            WM_WINDOWPOSCHANGING => (*(lp as *const WINDOWPOS)).flags & SWP_SHOWWINDOW != 0,
            WM_STYLECHANGING => wp as i32 == GWL_STYLE && (*(lp as *const STYLESTRUCT)).styleNew & WS_VISIBLE != 0,
            _ => false,
        };
        if shows && IsWindowVisible(h) == 0 {
            showing(h);
        }
        // about to be docked into another window, where DWM no longer takes its cloak back
        if msg == WM_STYLECHANGING && wp as i32 == GWL_STYLE && (*(lp as *const STYLESTRUCT)).styleNew & WS_CHILD != 0 {
            reveal(h);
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
            WM_SYSCOMMAND => {
                let cmd = (wp & 0xFFF0) as u32;
                if cmd == SC_RESTORE && IsIconic(h) != 0 && style().has(flag::MOTION) && with(h, |w| !w.running && !w.hidden) == Some(true) && shell_listens() && !hosted(h) {
                    cloak(h, true);
                    let (r, cloaked) = run(h, wp, lp, false);
                    if cloaked {
                        await_shell(h, event::RESTORE);
                    }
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
            // a dialog during the command, "save changes?" for one: the window comes back at once
            WM_ENABLE if wp == 0 && with(h, |w| w.running && w.cloaked) == Some(true) => {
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
            // its frame laid again, the caption the system draws may have come or gone
            if (*(lp as *const WINDOWPOS)).flags & SWP_FRAMECHANGED != 0 && caption::changed(h) {
                dress(h);
            }
            caption::square(h);
            contour::follow(h);
            settle(h);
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
    use crate::stand_in::{PAST, cloaked, ignore, pump, show, told, window};
    use std::ptr::null_mut;

    /// A window the module holds from its creation.
    fn held(owner: HWND) -> HWND {
        let h = window(owner, None);
        take(h, true);
        h
    }

    /// As `held`, the shell answering nothing about it.
    fn unanswered() -> HWND {
        let h = held(null_mut());
        ignore(h);
        h
    }

    fn command(h: HWND, cmd: u32) {
        unsafe { PostMessageW(h, WM_SYSCOMMAND, cmd as WPARAM, 0) };
    }

    #[test]
    fn a_window_shows_cloaked_then_plays_in() {
        let h = held(null_mut());
        assert!(!cloaked(h), "hidden");
        show(h);
        assert!(cloaked(h));
        assert!(pump(|| !cloaked(h)));
        assert_eq!((told(h, event::OPEN), told(h, event::LATE)), (1, 0));
        assert_eq!(with(h, |w| w.until), Some(0), "nothing waits any more");
        unsafe { DestroyWindow(h) };
    }

    #[test]
    fn a_dialog_shows_before_the_window_that_owns_it() {
        let main = held(null_mut());
        let dialog = held(main);
        show(dialog);
        assert!(pump(|| !cloaked(dialog)));
        unsafe { DestroyWindow(main) };
    }

    #[test]
    fn a_window_whose_thread_works_shows_all_the_same() {
        let h = unanswered();
        show(h);
        assert!(cloaked(h));
        std::thread::sleep(PAST);
        assert!(!cloaked(h));
        unsafe { DestroyWindow(h) };
    }

    #[test]
    fn a_window_whose_program_takes_its_messages_shows_all_the_same() {
        let h = held(null_mut());
        show(h);
        assert!(cloaked(h));
        unsafe { SetWindowLongPtrW(h, GWLP_WNDPROC, DefWindowProcW as *const () as _) };
        assert!(pump(|| !cloaked(h)));
        unsafe { DestroyWindow(h) };
        drop_win(h);
    }

    /// Asks whether to save when it closes, in a loop of its own, its window left enabled.
    unsafe extern "system" fn asking(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe {
            if msg == WM_CLOSE {
                SetPropA(h, c"asked".as_ptr().cast(), 1 as _);
                if cloaked(h) && pump(|| !cloaked(h)) {
                    SetPropA(h, c"shown".as_ptr().cast(), 1 as _);
                }
                return 0;
            }
            DefWindowProcW(h, msg, wp, lp)
        }
    }

    #[test]
    fn a_window_asking_before_it_closes_shows_again() {
        let h = window(null_mut(), Some(asking));
        let has = |name: &std::ffi::CStr| unsafe { !GetPropA(h, name.as_ptr().cast()).is_null() };
        take(h, true);
        show(h);
        assert!(pump(|| !cloaked(h)));
        command(h, SC_CLOSE);
        assert!(pump(|| has(c"asked")));
        assert!(has(c"shown"), "while it asks");
        assert!(!cloaked(h));
        unsafe { DestroyWindow(h) };
    }

    /// Works on each command for as long as its property says, in ms, answering nothing, and notes when its window shows
    /// meanwhile; a close ends it, the other commands change nothing.
    unsafe extern "system" fn working(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe {
            if !matches!(msg, WM_SYSCOMMAND | WM_CLOSE) || msg == WM_SYSCOMMAND && wp == SC_CLOSE as usize {
                return DefWindowProcW(h, msg, wp, lp);
            }
            let (since, ms) = (std::time::Instant::now(), GetPropA(h, c"works".as_ptr().cast()) as u128);
            let mut shown = 0;
            while since.elapsed().as_millis() < ms {
                if shown == 0 && !cloaked(h) {
                    shown = since.elapsed().as_millis().max(1);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            SHOWN_AT.lock().unwrap().push((h as usize, shown));
            if msg == WM_CLOSE { DestroyWindow(h) as LRESULT } else { 0 }
        }
    }

    static SHOWN_AT: Mutex<Vec<(usize, u128)>> = Mutex::new(Vec::new());

    /// When a window whose program works `ms` on command `cmd` showed meanwhile, in ms, 0 for never.
    fn shown_while_working(cmd: u32, ms: usize) -> u128 {
        let h = window(null_mut(), Some(working));
        take(h, true);
        show(h);
        assert!(pump(|| !cloaked(h)));
        unsafe { SetPropA(h, c"works".as_ptr().cast(), ms as _) };
        command(h, cmd);
        let at = || SHOWN_AT.lock().unwrap().iter().find(|s| s.0 == h as usize).map(|s| s.1);
        assert!(pump(|| at().is_some()));
        if cmd != SC_CLOSE {
            assert!(pump(|| !cloaked(h)), "once it is done");
            unsafe { DestroyWindow(h) };
        }
        at().unwrap()
    }

    #[test]
    fn a_window_that_goes_stays_away_while_its_program_works() {
        assert_eq!(shown_while_working(SC_CLOSE, 900), 0);
        assert_eq!(shown_while_working(SC_MINIMIZE, 900), 0);
    }

    #[test]
    fn a_window_whose_close_never_ends_shows_again() {
        let at = shown_while_working(SC_CLOSE, WORK_MS as usize + 1500);
        assert!(at >= u128::from(WORK_MS) - 100, "{at} ms");
    }

    #[test]
    fn a_window_that_comes_late_shows() {
        let at = shown_while_working(SC_MAXIMIZE, 1200);
        assert!(at >= u128::from(crate::stand_in::WAIT) - 100, "{at} ms: cloaked at first");
    }

    #[test]
    fn a_control_it_does_not_know_changes_nothing() {
        let h = unanswered();
        show(h);
        for what in [control::ANSWERS, 99] {
            unsafe { SendMessageW(h, control_msg(), what, 0) };
            assert!(cloaked(h), "{what}");
        }
        unsafe { DestroyWindow(h) };
    }

    #[test]
    fn a_command_the_shell_does_not_answer_runs_alone() {
        let h = held(null_mut());
        show(h);
        assert!(pump(|| !cloaked(h)));
        ignore(h);
        command(h, SC_CLOSE);
        assert!(pump(|| unsafe { IsWindow(h) } == 0));
        assert_eq!(told(h, event::CLOSE), 1);
    }

    #[test]
    fn a_late_answer_leaves_the_next_command_to_play() {
        let h = window(null_mut(), Some(asking));
        take(h, true);
        show(h);
        assert!(pump(|| !cloaked(h)));
        unsafe { SendMessageW(h, control_msg(), control::PROCEED, 0) };
        command(h, SC_CLOSE);
        assert!(pump(|| told(h, event::CLOSE) == 1));
        unsafe { DestroyWindow(h) };
    }

    #[test]
    fn a_window_docked_while_cloaked_shows_once_it_stands_alone() {
        unsafe {
            let host = window(null_mut(), None);
            show(host);
            let (h, abrupt) = (unanswered(), unanswered());
            show(h);
            SetWindowLongPtrW(h, GWL_STYLE, (WS_CHILD | WS_VISIBLE) as _);
            assert!(!cloaked(h), "before it is docked");
            SetParent(h, host);
            show(abrupt);
            SetParent(abrupt, host);
            std::thread::sleep(PAST);
            SetParent(abrupt, null_mut());
            assert!(pump(|| !cloaked(abrupt)), "docked with its style as it was");
            DestroyWindow(abrupt);
            DestroyWindow(host);
        }
    }

    #[test]
    fn a_programs_own_cloak_stays() {
        let ask = |h: HWND, on: i32| assert_eq!(unsafe { guard::set_attribute(h, DWMWA_CLOAK as u32, (&raw const on).cast(), 4) }, 0);
        let h = held(null_mut());
        ask(h, 1);
        show(h);
        assert!(!pump(|| !cloaked(h)), "cloaked before it shows");
        assert_eq!(told(h, event::OPEN), 0, "no opening for what does not show");
        ask(h, 0);
        assert!(!cloaked(h));
        let g = unanswered();
        show(g);
        ask(g, 1);
        std::thread::sleep(PAST);
        assert_eq!(with(g, |w| w.cloaked), Some(false));
        assert!(cloaked(g), "asked under ours, kept once ours ends");
        ask(g, 0);
        assert!(!cloaked(g));
        unsafe { (DestroyWindow(h), DestroyWindow(g)) };
    }

    #[test]
    fn a_window_shown_by_its_redrawing_plays_in() {
        unsafe {
            let h = held(null_mut());
            SendMessageW(h, WM_SETREDRAW, 0, 0);
            assert_eq!(with(h, |w| w.opening), Some(true), "still hidden");
            SendMessageW(h, WM_SETREDRAW, 1, 0);
            assert_ne!(IsWindowVisible(h), 0);
            assert!(pump(|| told(h, event::OPEN) == 1 && !cloaked(h)));
            DestroyWindow(h);
        }
    }
}
