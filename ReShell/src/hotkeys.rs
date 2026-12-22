//! ArasakaOS's Win+ keys, which WinRust's topbar takes in its own hook but arasaka-shell does not: Win+1/2/3 -> desktop
//! 1/2/3 (Win+Ctrl+1..3 as well), Win+` -> previous desktop, Win+E -> our file manager, Win+D -> show desktop, Win+I ->
//! Settings. Win+E/D/I are done here, not left to Explorer: Explorer is gone or hidden and stops answering them although
//! it still holds the hotkeys. Runs unelevated so that Win+E reaches RustyFiles, which an elevated caller must not start.
//! No undocumented COM: the current desktop comes from the registry, switching sends Ctrl+Win+Left/Right
//! (Win is already held by the user). shortcut: relies on the system shortcuts being enabled.
use std::sync::{OnceLock, atomic::{AtomicIsize, AtomicU32, AtomicUsize, Ordering::Relaxed}, mpsc::{SyncSender, sync_channel}};
use windows_sys::Win32::{Foundation::*, System::{LibraryLoader::GetModuleHandleW, Registry::*}, UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*}};

static PREV: AtomicUsize = AtomicUsize::new(usize::MAX);
static HOOK: AtomicIsize = AtomicIsize::new(0);
static MODS: AtomicU32 = AtomicU32::new(0); // Win held, from the hook's own events (see `mods`)
static HELD: AtomicU32 = AtomicU32::new(0); // the Win+letter key still down: auto-repeat must not toggle the desktop again and again

/// (current index, desktop count) from the registry.
fn desktops() -> Option<(usize, usize)> {
    let key: Vec<u16> = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops\0".encode_utf16().collect();
    let get = |name: &str| -> Option<Vec<u8>> {
        let n: Vec<u16> = format!("{name}\0").encode_utf16().collect();
        let mut buf = vec![0u8; 1024];
        let mut len = buf.len() as u32;
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), n.as_ptr(), RRF_RT_REG_BINARY, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len) };
        (r == 0).then(|| { buf.truncate(len as usize); buf })
    };
    index_in(&get("VirtualDesktopIDs")?, &get("CurrentVirtualDesktop")?)
}

fn index_in(ids: &[u8], cur: &[u8]) -> Option<(usize, usize)> {
    let i = ids.chunks_exact(16).position(|c| c == cur)?;
    Some((i, ids.len() / 16))
}

fn tap(vk: u16, up: bool) -> INPUT {
    let mut i: INPUT = unsafe { std::mem::zeroed() };
    i.r#type = INPUT_KEYBOARD;
    i.Anonymous.ki = KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0 };
    i
}

fn send(keys: &[INPUT]) {
    unsafe { SendInput(keys.len() as u32, keys.as_ptr(), size_of::<INPUT>() as i32) };
}

/// Win+E: ArasakaOS's RustyFiles or rust-explorer, as every folder opens (`file_manager`), else Explorer.
/// Null std handles: this process has no console (FreeConsole) and a child that inherits the invalid ones fails to start.
fn open_files() {
    use std::process::{Command, Stdio};
    if winrust_common::rustyfiles::open_home() {
        return;
    }
    let exe = winrust_common::file_manager().unwrap_or_else(|| "explorer.exe".into());
    let _ = Command::new(exe).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

fn open_settings() {
    winrust_common::settings::open("ms-settings:");
}

/// What Win+<key> does here instead of in Explorer.
fn win_action(vk: u32) -> Option<fn()> {
    match vk {
        0x45 => Some(open_files),                        // E
        0x44 => Some(winrust_common::desktop::toggle),   // D
        0x49 => Some(open_settings),                     // I
        _ => None,
    }
}

/// Win bits after one key event: LWin 1, RWin 2. GetAsyncKeyState cannot be used: it reads 0 here
/// while another app is in front (Win+D then worked only on the desktop). Injected events count too: topbar swallows the
/// real Win release and sends a synthetic one.
fn mods(m: u32, vk: u32, down: bool) -> u32 {
    if vk == 0x4C && down && m & 3 != 0 {
        return m & !3; // Win+L: the release goes to the lock screen (#450)
    }
    let bit = match vk as u16 { VK_LWIN => 1, VK_RWIN => 2, _ => return m };
    if down { m | bit } else { m & !bit }
}

fn go(target: usize) {
    let Some((cur, count)) = desktops() else { return };
    if target == cur || target >= count { return }
    PREV.store(cur, Relaxed);
    let key = if target > cur { VK_RIGHT } else { VK_LEFT };
    for _ in 0..cur.abs_diff(target) {
        send(&[tap(VK_CONTROL, false), tap(key, false), tap(key, true), tap(VK_CONTROL, true)]);
    }
}

/// What a Win+ key sets off, done on the worker thread: a low-level hook that calls SendInput or starts a thread can hold
/// up the other hooks until Windows drops it.
enum Job {
    Run(fn()),
    Desktop(usize),
}

static JOBS: OnceLock<SyncSender<Job>> = OnceLock::new();

fn start_jobs() {
    JOBS.get_or_init(|| {
        let (tx, rx) = sync_channel::<Job>(16);
        std::thread::spawn(move || {
            for job in rx {
                send(&[tap(0xE8, false), tap(0xE8, true)]); // an unassigned key tap: the Win release must not open Start
                match job {
                    Job::Run(act) => act(),
                    Job::Desktop(id) => go(if id == usize::MAX { PREV.load(Relaxed) } else { id }),
                }
            }
        });
        tx
    });
}

fn queue(job: Job) {
    if let Some(tx) = JOBS.get() {
        let _ = tx.try_send(job);
    }
}

unsafe extern "system" fn hook(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if n >= 0 {
        let k = unsafe { &*(l as *const KBDLLHOOKSTRUCT) };
        let m = mods(MODS.load(Relaxed), k.vkCode, w == WM_KEYDOWN as usize || w == WM_SYSKEYDOWN as usize);
        MODS.store(m, Relaxed);
        let win = m & 3 != 0;
        if (w == WM_KEYUP as usize || w == WM_SYSKEYUP as usize) && HELD.load(Relaxed) == k.vkCode {
            HELD.store(0, Relaxed); // also when Win was let go first
        }
        if let (Some(act), true) = (win_action(k.vkCode), win && k.flags & LLKHF_INJECTED == 0) {
            // swallow it so Explorer's own handler (if it still answers) does not act as well
            if w == WM_KEYDOWN as usize && HELD.swap(k.vkCode, Relaxed) != k.vkCode {
                queue(Job::Run(act));
            }
            return 1;
        }
        let id = match k.vkCode { 0x31..=0x33 => Some(k.vkCode as usize - 0x31), 0xC0 => Some(usize::MAX), _ => None };
        if let (Some(id), true, false) = (id, win, k.flags & LLKHF_INJECTED != 0) {
            if w == WM_KEYDOWN as usize {
                queue(Job::Desktop(id));
            }
            return 1;
        }
    }
    unsafe { CallNextHookEx(HOOK.load(Relaxed) as _, n, w, l) }
}

fn set() -> HHOOK {
    unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), GetModuleHandleW(std::ptr::null()), 0) }
}

/// Sets the hook on this thread, which must then `run`.
pub fn hooked() -> bool {
    start_jobs();
    let h = set();
    HOOK.store(h as isize, Relaxed);
    !h.is_null()
}

pub fn run() -> i32 {
    // Windows silently drops a slow low-level hook: set it again now and then
    unsafe { SetTimer(std::ptr::null_mut(), 0, 30_000, None) };
    let mut m: MSG = unsafe { std::mem::zeroed() };
    while unsafe { GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) } > 0 {
        if m.message == WM_TIMER {
            // shortcut: a release lost to a hook timeout would leave Win "held"; cleared here when no key is down at all
            if [VK_LWIN, VK_RWIN].iter().all(|v| unsafe { GetAsyncKeyState(*v as i32) } >= 0) { MODS.store(0, Relaxed); }
            let new = set();
            if !new.is_null() {
                unsafe { UnhookWindowsHookEx(HOOK.swap(new as isize, Relaxed) as _) };
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_index() {
        let ids = [[1u8; 16], [2; 16], [3; 16]].concat();
        assert_eq!(super::index_in(&ids, &[2; 16]), Some((1, 3)));
        assert_eq!(super::index_in(&ids, &[9; 16]), None);
    }

    #[test]
    fn tracks_modifiers() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        let m = super::mods(0, VK_LWIN as u32, true);
        assert_eq!(super::mods(m, 0x44, true), 1); // D leaves it alone
        assert_eq!(super::mods(m, 0x4C, true), 0); // Win+L
        assert_eq!(super::mods(0, 0x4C, true), 0);
        assert_eq!(super::mods(super::mods(m, VK_RWIN as u32, true), VK_LWIN as u32, false), 2);
        assert_eq!(super::mods(m, VK_RCONTROL as u32, true), 1); // Ctrl is not tracked
    }
}
