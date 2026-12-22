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
static KEYS: AtomicU32 = AtomicU32::new(0); // our keys still down, each for the app or for us (see `take`)
/// When each of `TAKEN` was last heard, in ms since the system started.
static HEARD: [AtomicU32; TAKEN.len()] = [const { AtomicU32::new(0) }; TAKEN.len()];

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

/// Win+E: ArasakaOS's RustyFiles or rust-explorer, as every folder opens (`file_manager`), else Explorer, which a bare
/// start could make the shell: never under ArasakaOS.
/// Null std handles: this process has no console (FreeConsole) and a child that inherits the invalid ones fails to start.
fn open_files() {
    use std::process::{Command, Stdio};
    if winrust_common::rustyfiles::open_home() {
        return;
    }
    let Some(exe) = files_exe(winrust_common::file_manager(), winrust_common::arasaka::installed()) else { return };
    let _ = Command::new(exe).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

fn files_exe(found: Option<std::path::PathBuf>, arasaka: bool) -> Option<std::path::PathBuf> {
    found.or_else(|| (!arasaka).then(|| "explorer.exe".into()))
}

fn open_settings() {
    winrust_common::settings::open("ms-settings:");
}

/// What Win+<key> does here instead of in Explorer.
fn win_action(vk: u32) -> Option<fn()> {
    match vk {
        0x45 => Some(open_files),                               // E
        0x44 => Some(winrust_common::desktop::toggle_shortcut), // D
        0x49 => Some(open_settings),                            // I
        _ => None,
    }
}

/// The keys taken with Win: E, D, I, 1 to 3, `.
const TAKEN: [u32; 7] = [0x45, 0x44, 0x49, 0x31, 0x32, 0x33, 0xC0];

/// A key held repeats sooner than this, at the slowest Windows lets it: past it, one that goes down went up unheard, on
/// the lock screen or a UAC prompt.
const REPEAT_MS: u32 = 2500;

/// What becomes of an event of `TAKEN` key `i`: swallowed or not, and whether it sets its action off. `keys` holds a bit
/// per key down for the app, and one (from the 8th) per key down for us: a key goes up for whoever saw it go down, a
/// repeat sets nothing off, and one the app holds as Win comes down repeats for nobody. `since`: how long ago the key was
/// last heard, in ms.
fn take(keys: u32, i: usize, down: bool, win: bool, since: u32) -> (u32, bool, bool) {
    let (app, ours) = (1 << i, 1 << (i + 8));
    let keys = if down && since > REPEAT_MS { keys & !(app | ours) } else { keys };
    match (down, win) {
        (true, true) if keys & app != 0 => (keys, true, false),
        (true, true) => (keys | ours, true, keys & ours == 0),
        (true, false) => (keys & !ours | app, false, false),
        (false, _) => (keys & !(app | ours), keys & app == 0 && keys & ours != 0, false),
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
        if let (Some(i), true) = (TAKEN.iter().position(|&v| v == k.vkCode), k.flags & LLKHF_INJECTED == 0) {
            let since = k.time.wrapping_sub(HEARD[i].swap(k.time, Relaxed));
            let (keys, swallow, act) = take(KEYS.load(Relaxed), i, w == WM_KEYDOWN as usize || w == WM_SYSKEYDOWN as usize, m & 3 != 0, since);
            KEYS.store(keys, Relaxed);
            // with Alt it is no key of ours
            if act && w == WM_KEYDOWN as usize {
                queue(match win_action(k.vkCode) {
                    Some(act) => Job::Run(act),
                    None => Job::Desktop(if k.vkCode == 0xC0 { usize::MAX } else { k.vkCode as usize - 0x31 }),
                });
            }
            // swallowed so that Explorer's own handler, if it still answers, does not act as well
            if swallow {
                return 1;
            }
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
    // Windows silently drops a slow low-level hook, which nothing tells: set it again now and then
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
    fn win_e_never_starts_explorer_under_arasaka_os() {
        let found = || Some(std::path::PathBuf::from("rust-explorer.exe"));
        assert_eq!((super::files_exe(found(), true), super::files_exe(found(), false)), (found(), found()));
        assert_eq!(super::files_exe(None, true), None);
        assert_eq!(super::files_exe(None, false), Some("explorer.exe".into()));
    }

    #[test]
    fn finds_index() {
        let ids = [[1u8; 16], [2; 16], [3; 16]].concat();
        assert_eq!(super::index_in(&ids, &[2; 16]), Some((1, 3)));
        assert_eq!(super::index_in(&ids, &[9; 16]), None);
    }

    #[test]
    fn win_d_follows_the_primary_monitor_choice() {
        assert!(super::win_action(0x44).is_some_and(|f| std::ptr::fn_addr_eq(f, winrust_common::desktop::toggle_shortcut as fn())));
    }

    #[test]
    fn a_key_goes_up_for_whoever_saw_it_go_down() {
        const D: usize = 1;
        let take = |keys, i, down, win| super::take(keys, i, down, win, 30);
        // held in a game as Win comes down: neither acted on nor stuck in the game
        let (k, swallowed, _) = take(0, D, true, false);
        assert!(!swallowed);
        let (k, swallowed, act) = take(k, D, true, true);
        assert!(swallowed && !act, "its repeats under Win");
        assert_eq!(take(k, D, false, true), (0, false, false));
        // Win+D: once, whichever key is let go first
        let (k, swallowed, act) = take(0, D, true, true);
        assert!(swallowed && act);
        assert_eq!(take(k, D, true, true), (k, true, false), "a repeat");
        assert_eq!(take(k, D, false, false), (0, true, false));
        // Win let go first, D repeating: the app's from then on, its release too
        let (k, swallowed, _) = take(k, D, true, false);
        assert!(!swallowed);
        assert_eq!(take(k, D, false, false), (0, false, false));
    }

    #[test]
    fn a_release_never_heard_leaves_the_next_win_key_alone() {
        use super::{REPEAT_MS, take};
        const E: usize = 0;
        for win in [false, true] {
            // down as the lock screen comes, let go there
            let (k, ..) = take(0, E, true, win, u32::MAX);
            let (k, swallowed, act) = take(k, E, true, true, REPEAT_MS + 1);
            assert!(swallowed && act);
            assert_eq!(take(k, E, false, true, 80), (0, true, false));
        }
        // held long under another key's repeats: its release is still the app's
        let (k, ..) = take(0, E, true, false, u32::MAX);
        assert_eq!(take(k, E, false, false, 60_000), (0, false, false));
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
