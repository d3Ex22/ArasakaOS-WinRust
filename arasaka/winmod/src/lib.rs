//! The window module, loaded into app processes by arasaka-shell and its elevated watcher. It holds a captioned window
//! cloaked as it first shows and its minimize, maximize, restore and close commands back while the shell animates its
//! real pixels, paints its frame in the theme, keeps the program from changing it, draws its contour, and shows our
//! caption buttons where the system or the Windows App SDK draws them. A window
//! that goes borderless or fullscreen is left for good; the module never runs a timer or a thread loop at rest, and its
//! thread wakes only for a window that waits (`win::expire`).
mod appsdk;
mod atlas;
mod band;
mod caption;
mod contour;
mod frame;
mod guard;
mod hook;
#[cfg(test)]
mod stand_in;
mod win;

use arasaka_winfx::{HELD_PREFIX, LOADED_PREFIX, MSG_CONTROL, MSG_EVENT, STYLE_MAP, Style, event, flag, wide};
use std::{
    ffi::c_void,
    ptr::null_mut,
    sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering::Relaxed},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HMODULE, HWND, LPARAM, TRUE, WAIT_FAILED, WAIT_OBJECT_0},
    System::{
        LibraryLoader::{DisableThreadLibraryCalls, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW},
        SystemServices::DLL_PROCESS_ATTACH,
        Threading::{CreateEventW, CreateMutexW, CreateThread, GetCurrentProcessId, SetEvent, WaitForMultipleObjects},
    },
    UI::{
        Accessibility::{SetWinEventHook, UnhookWinEvent},
        WindowsAndMessaging::{EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW, EnumWindows, FindWindowExW, GetWindowThreadProcessId, HWND_MESSAGE, IsWindow, PostMessageW, RegisterWindowMessageW, WINEVENT_INCONTEXT},
    },
};

#[cfg(not(test))]
fn shell_class() -> String {
    arasaka_winfx::SHELL_CLASS.into()
}

/// Tests stand in for the shell: they never reach the one that runs, nor that of other tests.
#[cfg(test)]
fn shell_class() -> String {
    format!("ArasakaOS.WinFx.Test.Shell.{}", std::process::id())
}

static MODULE: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static STYLE: AtomicPtr<Style> = AtomicPtr::new(null_mut());
static SHELL: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static QUIT_EVENT: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static WAKE_EVENT: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static QUIT: AtomicBool = AtomicBool::new(false);
static MSG_EVENT_ID: AtomicU32 = AtomicU32::new(0);
static MSG_CONTROL_ID: AtomicU32 = AtomicU32::new(0);

#[unsafe(no_mangle)]
extern "system" fn DllMain(module: HMODULE, reason: u32, _: *mut c_void) -> i32 {
    if reason == DLL_PROCESS_ATTACH {
        unsafe {
            DisableThreadLibraryCalls(module);
            // hooks and subclasses point into this image: it must never unload
            let mut pinned = null_mut();
            GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, DllMain as *const u16, &mut pinned);
            MODULE.store(module, Relaxed);
            let thread = CreateThread(null_mut(), 0, Some(keeper), null_mut(), 0, null_mut());
            if !thread.is_null() {
                CloseHandle(thread);
            }
        }
    }
    TRUE
}

/// The shell's style, or the one that touches nothing when the shell has none.
pub(crate) fn style() -> Style {
    let p = STYLE.load(Relaxed);
    if p.is_null() { Style::default() } else { unsafe { arasaka_winfx::read_style(p) } }
}

pub(crate) fn quitting() -> bool {
    QUIT.load(Relaxed)
}

pub(crate) fn control_msg() -> u32 {
    MSG_CONTROL_ID.load(Relaxed)
}

pub(crate) fn module() -> HMODULE {
    MODULE.load(Relaxed)
}

fn shell() -> HWND {
    let cached = SHELL.load(Relaxed);
    if !cached.is_null() && unsafe { IsWindow(cached) } != 0 {
        return cached;
    }
    let found = unsafe { FindWindowExW(HWND_MESSAGE, null_mut(), wide(&shell_class()).as_ptr(), null_mut()) };
    SHELL.store(found, Relaxed);
    found
}

/// Tells the shell: false when no shell listens.
pub(crate) fn notify(what: usize, arg: isize) -> bool {
    let to = shell();
    !to.is_null() && unsafe { PostMessageW(to, MSG_EVENT_ID.load(Relaxed), what, arg) } != 0
}

pub(crate) fn shell_listens() -> bool {
    !shell().is_null()
}

/// The module lets go of every window, for good.
pub(crate) fn quit() {
    if !QUIT.swap(true, Relaxed) {
        unsafe { SetEvent(QUIT_EVENT.load(Relaxed) as HANDLE) };
    }
}

/// The keeper looks at the windows that wait again.
pub(crate) fn wake() {
    unsafe { SetEvent(WAKE_EVENT.load(Relaxed) as HANDLE) };
}

/// Waits until the module quits, at no cost while no window waits, letting go of those that waited their time.
fn keep() {
    let events = [QUIT_EVENT.load(Relaxed) as HANDLE, WAKE_EVENT.load(Relaxed) as HANDLE];
    while !matches!(unsafe { WaitForMultipleObjects(2, events.as_ptr(), 0, win::expire()) }, WAIT_OBJECT_0 | WAIT_FAILED) {}
}

/// Holds the event hook, which dies with the thread that set it, and keeps the windows' time.
unsafe extern "system" fn keeper(_: *mut c_void) -> u32 {
    unsafe {
        let pid = GetCurrentProcessId();
        let marker = CreateMutexW(null_mut(), 0, wide(&format!("{LOADED_PREFIX}{pid}")).as_ptr());
        if marker.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            return 0;
        }
        MSG_EVENT_ID.store(RegisterWindowMessageW(wide(MSG_EVENT).as_ptr()), Relaxed);
        MSG_CONTROL_ID.store(RegisterWindowMessageW(wide(MSG_CONTROL).as_ptr()), Relaxed);
        if let Some((view, _)) = arasaka_winfx::open_view(STYLE_MAP, size_of::<Style>(), size_of::<Style>()) {
            STYLE.store(view.cast(), Relaxed);
        }
        if !style().has(flag::ON) || !shell_listens() {
            return 0;
        }
        QUIT_EVENT.store(CreateEventW(null_mut(), TRUE, 0, null_mut()), Relaxed);
        WAKE_EVENT.store(CreateEventW(null_mut(), 0, 0, null_mut()), Relaxed);
        // `Loaded` stays for good, since the module never comes back; this one tells the shell the module still acts,
        // made before the hook so that the shell believes the first events
        let held = CreateMutexW(null_mut(), 0, wide(&format!("{HELD_PREFIX}{pid}")).as_ptr());
        // a marker someone else made would tell the shell the opposite of what this module does
        if held.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(held);
            return 0;
        }
        // before any window is followed: one made from now on asks DWM through us from its start
        guard::cover();
        let hook = SetWinEventHook(EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW, module(), Some(win::on_event), pid, 0, WINEVENT_INCONTEXT);
        if hook.is_null() {
            CloseHandle(held);
            return 0;
        }
        notify(event::READY, pid as isize);
        contour::prepare();
        // windows made before the module came get their frame on their own thread
        EnumWindows(Some(adopt_each), pid as LPARAM);
        keep();
        QUIT.store(true, Relaxed);
        UnhookWinEvent(hook);
        win::release_all();
        CloseHandle(held);
        0
    }
}

unsafe extern "system" fn adopt_each(h: HWND, pid: LPARAM) -> i32 {
    let mut owner = 0u32;
    let thread = unsafe { GetWindowThreadProcessId(h, &mut owner) };
    if owner == pid as u32 && win::adoptable(h) {
        win::adopt_on(thread, h);
    }
    TRUE
}
