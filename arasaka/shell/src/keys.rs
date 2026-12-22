//! The system keys, taken over as WinRust's bar does: the Windows key alone and Ctrl+Esc open our Start, Win+X its
//! right-click menu, the volume keys our level display, Alt+Tab our window switcher; with Explorer ended, the keys it
//! answered: Win+R, Win+Space, PrtSc and Win+Shift+S. The hook runs on a time-critical thread of its own, so a busy
//! shell or a game using every core never delays the keyboard. Windows hides the keys going to an elevated app (a game
//! run as admin) from a normal process: when the user turns that on, the hook also runs in an elevated copy of the
//! shell, `--keys`, started by the arasaka-keys task, which posts to the shell the same way; the shell's own hook steps
//! aside while it runs. Both hooks count how long keys wait on them and what they inject, for the settings window.
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU32, Ordering::Relaxed},
};
use winrust_common::arasaka::{KEYS_SHARED, KEYS_STALE_AT, KeyStats};
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HLOCAL, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, LocalFree, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM},
        Security::{
            Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, PSECURITY_DESCRIPTOR,
            SECURITY_ATTRIBUTES, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel,
        },
        System::{
            LibraryLoader::GetModuleHandleW,
            Memory::{CreateFileMappingW, FILE_MAP_ALL_ACCESS, MapViewOfFile, OpenFileMappingW, PAGE_READWRITE},
            Threading::{
                ABOVE_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW, CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, GetCurrentProcess, GetCurrentProcessId, GetCurrentThread, MEMORY_PRIORITY_INFORMATION,
                INFINITE, MEMORY_PRIORITY_NORMAL, OpenEventW, OpenProcess, OpenProcessToken, PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, ProcessMemoryPriority, ProcessPowerThrottling, SetEvent,
                SetPriorityClass, SetProcessInformation, SetThreadPriority, Sleep, THREAD_PRIORITY_TIME_CRITICAL, WaitForMultipleObjects,
            },
            SystemInformation::{GetTickCount, GetTickCount64},
            SystemServices::SECURITY_MANDATORY_MEDIUM_RID,
        },
        UI::{
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput,
                VIRTUAL_KEY, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_LMENU, VK_LWIN, VK_MENU, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RWIN, VK_SHIFT,
                VK_TAB, VK_UP, VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, PCWSTR, w},
};

/// The argument that runs the elevated key helper.
pub const HELPER_ARG: &str = "--keys";
/// The scheduled task that starts the helper elevated, with no prompt.
const HELPER_TASK: &str = "arasaka-keys";
/// The user's switch for the helper, a bar setting the settings window writes: off unless turned on.
const HELPER_OPT: &str = "elevated-keys";
const HELPER_CLASS: PCWSTR = w!("ArasakaKeys");
/// What the shell signals when the user turns the helper off, made by the helper.
const OFF_EVENT: PCWSTR = w!("Local\\arasaka-keys-off");
/// SYSTEM and the admins hold the event, the session's users may only signal it, nothing below medium integrity.
const OFF_SDDL: PCWSTR = w!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x2;;;IU)S:(ML;;NW;;;ME)");
/// The least time between two wakes of the helper, and how often it rereads the switch without its event.
const WAKE_MS: u32 = 1000;
/// How often the hook is set again.
const REHOOK_MS: u32 = 30_000;
/// The layout of `Shared`, which the helper writes in it: one from an older build is to be installed again. Raise it with
/// each change to `Shared`, adding fields only at its end.
const LAYOUT: u32 = 1;

/// wParam: the volume key.
pub const WM_VOLKEY: u32 = WM_APP + 5;
pub const WM_START: u32 = WM_APP + 6;
pub const WM_WINX: u32 = WM_APP + 7;
/// Alt+Tab, or a step while switching. wParam 1: backwards.
pub const WM_ALTTAB: u32 = WM_APP + 10;
/// The switcher's end. wParam: SWITCH, CANCEL, or CLOSE (the selected window, the switcher stays).
pub const WM_ALTUP: u32 = WM_APP + 11;
pub const SWITCH: usize = 0;
pub const CANCEL: usize = 1;
pub const CLOSE: usize = 2;
/// A key Explorer answers, while it is not running. wParam: RUN, LANG, LANG_BACK or SNIP.
pub const WM_SHELLKEY: u32 = WM_APP + 15;
pub const RUN: usize = 0;
pub const LANG: usize = 1;
pub const LANG_BACK: usize = 2;
pub const SNIP: usize = 3;

/// What the shell and its key helper share, in a named mapping the shell makes: the helper only opens it, so the
/// shell keeps the right to write it.
#[repr(C)]
#[derive(Default)]
struct Shared {
    /// First: the settings window reads it alone.
    stats: KeyStats,
    /// The user wants the helper: it ends when this turns false.
    enabled: AtomicBool,
    /// The shell's window the keys are posted to.
    target: AtomicIsize,
    /// The shell's process: the helper ends with it.
    shell: AtomicU32,
    /// The helper's hook runs.
    helper: AtomicBool,
    /// Explorer's taskbar runs: it answers its own keys.
    explorer_up: AtomicBool,
    /// The switcher is open: the hook keeps its keys from the app behind it.
    switching: AtomicBool,
    /// The switcher opened from the dock's Task View button: no Alt is held, the keys still drive it.
    viewing: AtomicBool,
    /// The helper's `LAYOUT`, written as it starts; none before this field.
    version: AtomicU32,
    /// The installed helper is older than the shell: the shell starts it no more, the settings window says so.
    stale: AtomicBool,
}

const _: () = assert!(std::mem::offset_of!(Shared, stale) == KEYS_STALE_AT);

static STATE: OnceLock<&'static Shared> = OnceLock::new();

/// The shared state, made on first use in the shell; a private one under the render bench, which must not reach the
/// user's shell, and where no mapping can be had.
fn state() -> &'static Shared {
    STATE.get_or_init(|| {
        let shared = (!crate::bench::on()).then(|| map::<Shared>(PCWSTR(HSTRING::from(KEYS_SHARED).as_ptr()), false)).flatten();
        shared.unwrap_or_else(|| Box::leak(Box::new(Shared { explorer_up: AtomicBool::new(true), ..Default::default() })))
    })
}

/// The shared mapping `name`, made (`open` false) or only opened; all zeros when new. `T` holds atomics only.
pub fn map<T>(name: PCWSTR, open: bool) -> Option<&'static T> {
    let size = size_of::<T>() as u32;
    unsafe {
        let h = if open { OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, name) } else { CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, size, name) }.ok()?;
        // the view lives as long as the process
        let at = MapViewOfFile(h, FILE_MAP_ALL_ACCESS, 0, 0, size as usize).Value as *const T;
        at.as_ref()
    }
}

pub fn explorer_up() -> &'static AtomicBool {
    &state().explorer_up
}

pub fn switching() -> &'static AtomicBool {
    &state().switching
}

pub fn viewing() -> &'static AtomicBool {
    &state().viewing
}

/// A key Windows assigns to nothing: pressed between Win down and up, the release opens no Start.
const NO_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

/// This process is the key helper.
static HELPER: AtomicBool = AtomicBool::new(false);
static WIN_ALONE: AtomicBool = AtomicBool::new(false);
/// LWin 1, RWin 2, as the hook last saw them.
static WIN_DOWN: AtomicU8 = AtomicU8::new(0);
/// The Win keys this hook saw go down, then up, until the next key: the only ones it may release again as stuck.
static WIN_UP: AtomicU8 = AtomicU8::new(0);
/// The helper's shell passed the integrity check, made once per shell outside the hook: the hook asks Windows nothing.
static TRUSTED: AtomicBool = AtomicBool::new(false);

/// The shell process the helper watches, as it opened it; 0 in the shell.
static WATCHED: AtomicU32 = AtomicU32::new(0);
/// The last process `postable` found no more trusted than medium: its integrity does not change.
static MEDIUM: AtomicU32 = AtomicU32::new(0);

fn target() -> HWND {
    HWND(state().target.load(Relaxed) as *mut _)
}

fn post(msg: u32, wp: usize) {
    // the helper posts only to the shell it checked: the shared memory may have been written since
    if HELPER.load(Relaxed) && !of_shell(target(), WATCHED.load(Relaxed)) {
        return;
    }
    unsafe {
        let _ = PostMessageW(Some(target()), msg, WPARAM(wp), LPARAM(0));
    }
}

/// `target` is a window of process `shell`.
fn of_shell(target: HWND, shell: u32) -> bool {
    let mut pid = 0;
    shell != 0 && unsafe { GetWindowThreadProcessId(target, Some(&mut pid)) } != 0 && pid == shell
}

/// The elevated helper posts only to a window of the shell it watches, run no higher than medium integrity: any
/// process of the user can write the shared memory, and must not borrow the helper's rights to reach an elevated window.
fn postable(target: HWND, shell: u32) -> bool {
    of_shell(target, shell)
        && (MEDIUM.load(Relaxed) == shell || integrity(shell).is_some_and(|rid| rid <= SECURITY_MANDATORY_MEDIUM_RID as u32) && {
            MEDIUM.store(shell, Relaxed);
            true
        })
}

/// The integrity level of process `pid`, as its token's mandatory label RID.
fn integrity(pid: u32) -> Option<u32> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut token = HANDLE::default();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        let _ = CloseHandle(process);
        opened.ok()?;
        let mut buf = [0u64; 2 * size_of::<TOKEN_MANDATORY_LABEL>()];
        let mut len = 0;
        let read = GetTokenInformation(token, TokenIntegrityLevel, Some(buf.as_mut_ptr().cast()), size_of_val(&buf) as u32, &mut len);
        let _ = CloseHandle(token);
        read.ok()?;
        let sid = (*buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let n = *GetSidSubAuthorityCount(sid);
        Some(*GetSidSubAuthority(sid, u32::from(n).checked_sub(1)?))
    }
}

/// Whose hook answers a key: the helper's while it runs, else the shell's own. A helper that cannot reach the shell lets
/// the key through rather than swallow it.
fn answers(helper: bool, helper_up: bool, delivers: bool) -> bool {
    if helper { delivers } else { !helper_up }
}

fn held(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(vk.0 as i32) < 0 }
}

fn key(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: flags, ..Default::default() } } }
}

/// Releases a Win key with an unassigned key tap before it, in one SendInput so no real key lands in between.
/// false: Windows took nothing or only a part (UIPI, the secure desktop).
fn win_release(vk: VIRTUAL_KEY) -> bool {
    inject(&[key(NO_KEY, KEYBD_EVENT_FLAGS(0)), key(NO_KEY, KEYEVENTF_KEYUP), key(vk, KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY)])
}

/// Sends `v`, counted; true when Windows took it all. Nothing goes out from the bench, the user is at work beside it.
fn inject(v: &[INPUT]) -> bool {
    if crate::bench::on() {
        return false;
    }
    let sent = unsafe { SendInput(v, size_of::<INPUT>() as i32) };
    if sent > 0 {
        state().stats.injected.fetch_add(1, Relaxed);
    }
    sent == v.len() as u32
}

/// The longest Windows waits on a low-level hook before it passes the key on without it: `LowLevelHooksTimeout`, which
/// Windows caps at one second.
fn hook_timeout() -> u32 {
    winrust_common::reg::get_dword(r"HKCU\Control Panel\Desktop", "LowLevelHooksTimeout").map_or(1000, |ms| ms.min(1000))
}

static TIMEOUT_MS: AtomicU32 = AtomicU32::new(1000);

/// How long a key stamped at `at` waited until `now`, both in GetTickCount ms: a stamp a tick ahead counts as none.
fn waited(now: u32, at: u32) -> u32 {
    let w = now.wrapping_sub(at);
    if w > i32::MAX as u32 { 0 } else { w }
}

fn count_wait(ms: u32) {
    let st = &state().stats;
    st.max_ms.fetch_max(ms, Relaxed);
    if ms >= TIMEOUT_MS.load(Relaxed) {
        st.late.fetch_add(1, Relaxed);
    }
}

/// Whether the hook may tap a key now: only while it saw a Win key go down, or the switcher holds Alt. A tap at any other
/// time lands in the app in front, in the middle of its typing or of a window's drag.
fn may_tap(win_down: u8, switching: bool) -> bool {
    win_down != 0 || switching
}

/// An unassigned key tap: the next lone Win or Alt release then opens neither Start nor a menu bar.
pub fn no_start() {
    inject(&[key(NO_KEY, KEYBD_EVENT_FLAGS(0)), key(NO_KEY, KEYEVENTF_KEYUP)]);
}

/// The Win keys Windows still holds down although this hook saw them go down and come back up: never one it did not
/// see pressed, as a hook that missed the press would release a key the user holds.
fn stuck_win(seen: u8, released: u8, system: u8) -> u8 {
    system & !seen & released
}

unsafe extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let helper = HELPER.load(Relaxed);
        let swallow = answers(helper, state().helper.load(Relaxed), helper && TRUSTED.load(Relaxed)) && answer(k, wp);
        count_wait(waited(unsafe { GetTickCount() }, k.time));
        if swallow {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

/// What the hook does with key `k`: true swallows it.
fn answer(k: &KBDLLHOOKSTRUCT, wp: WPARAM) -> bool {
    let vk = VIRTUAL_KEY(k.vkCode as u16);
    let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
    // also the injected ones: the wheel on the sound button sends them
    if [VK_VOLUME_MUTE, VK_VOLUME_UP, VK_VOLUME_DOWN].contains(&vk) {
        if down {
            post(WM_VOLKEY, vk.0 as usize);
        }
        return true;
    }
    let bit = match vk { VK_LWIN => 1, VK_RWIN => 2, _ => 0 };
    if bit != 0 {
        if down {
            WIN_DOWN.fetch_or(bit, Relaxed);
            WIN_UP.fetch_and(!bit, Relaxed);
        } else if WIN_DOWN.fetch_and(!bit, Relaxed) & bit != 0 {
            WIN_UP.fetch_or(bit, Relaxed);
        }
    } else if down && k.flags.0 & LLKHF_INJECTED.0 == 0 {
        // a lost release leaves Win held: the next letter then runs a Windows shortcut. Only the first key after a
        // release this hook saw may repair it: a later press it missed would be the user's
        let system = held(VK_LWIN) as u8 | (held(VK_RWIN) as u8) << 1;
        let stuck = stuck_win(WIN_DOWN.load(Relaxed), WIN_UP.swap(0, Relaxed), system);
        for (b, v) in [(1, VK_LWIN), (2, VK_RWIN)] {
            if stuck & b != 0 {
                win_release(v);
            }
        }
    }
    if k.flags.0 & LLKHF_INJECTED.0 != 0 {
        // reshell swallows Win+E/D/I and the desktop keys and sends this "Win was used" key instead: the Win release then
        // must not open Start
        if vk == NO_KEY && down {
            WIN_ALONE.store(false, Relaxed);
        }
        return false;
    }
    let win = held(VK_LWIN) || held(VK_RWIN);
    // without the Windows switcher's window list, a fullscreen game would often take the focus straight back
    if vk == VK_TAB && k.flags.0 & LLKHF_ALTDOWN.0 != 0 && !held(VK_CONTROL) && !win {
        if down {
            state().switching.store(true, Relaxed);
            post(WM_ALTTAB, held(VK_SHIFT) as usize);
        }
        return true;
    }
    // the Alt release can go unseen (UAC, Ctrl+Alt+Del): without Alt down the switcher is over, whatever we missed
    if state().switching.load(Relaxed) && !held(VK_MENU) && !state().viewing.load(Relaxed) {
        state().switching.store(false, Relaxed);
        post(WM_ALTUP, CANCEL);
    }
    if state().switching.load(Relaxed) {
        if [VK_ESCAPE, VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN, VK_DELETE, VK_RETURN].contains(&vk) {
            if down {
                match vk {
                    VK_LEFT | VK_UP => post(WM_ALTTAB, 1),
                    VK_RIGHT | VK_DOWN => post(WM_ALTTAB, 0),
                    VK_DELETE => post(WM_ALTUP, CLOSE),
                    _ => {
                        state().switching.store(false, Relaxed);
                        no_start();
                        post(WM_ALTUP, if vk == VK_ESCAPE { CANCEL } else { SWITCH });
                    }
                }
            }
            return true;
        }
        if [VK_MENU, VK_LMENU, VK_RMENU].contains(&vk) && !down {
            state().switching.store(false, Relaxed);
            no_start();
            post(WM_ALTUP, SWITCH);
        }
    }
    if vk == VK_ESCAPE && held(VK_CONTROL) && !win && !held(VK_MENU) && !held(VK_SHIFT) {
        if down {
            post(WM_START, 0);
        }
        return true;
    }
    let plain = win && !held(VK_CONTROL) && !held(VK_MENU);
    let shell_key = match vk.0 {
        _ if state().explorer_up.load(Relaxed) => None,
        0x52 if plain && !held(VK_SHIFT) => Some(RUN),
        0x20 if plain => Some(if held(VK_SHIFT) { LANG_BACK } else { LANG }),
        0x53 if plain && held(VK_SHIFT) => Some(SNIP),
        0x2C if !win => Some(SNIP),
        _ => None,
    };
    // Win+X works with Explorer up, the others only stand in for it
    let sent = match shell_key {
        Some(k) => Some((WM_SHELLKEY, k)),
        None => (vk.0 == b'X' as u16 && win && !held(VK_CONTROL) && !held(VK_MENU) && !held(VK_SHIFT)).then_some((WM_WINX, 0)),
    };
    if let Some((msg, k)) = sent {
        if down {
            WIN_ALONE.store(false, Relaxed);
            if may_tap(WIN_DOWN.load(Relaxed), false) {
                no_start();
            }
            post(msg, k);
        }
        return true;
    }
    if bit != 0 {
        if down {
            WIN_ALONE.store(true, Relaxed);
        } else if WIN_ALONE.swap(false, Relaxed) {
            // the lone release is what opens Windows' Start: it is swallowed and replaced by a tap and a synthetic
            // release, which our hook skips as injected
            let sent = win_release(vk);
            post(WM_START, 0);
            if sent {
                return true;
            }
        }
    } else if down {
        WIN_ALONE.store(false, Relaxed);
    }
    false
}

/// Sets the hook again: Windows silently drops one that once answered too slowly (a busy boot), and whatever it
/// missed meanwhile makes the Win releases it saw stale. Callbacks run only while this thread reads its messages, so
/// the swap never delivers a key twice.
fn rehook(current: &mut Option<HHOOK>) {
    unsafe {
        if let Ok(new) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), None, 0)
            && let Some(old) = current.replace(new)
        {
            let _ = UnhookWindowsHookEx(old);
        }
    }
    WIN_UP.store(0, Relaxed);
}

/// Starts the hook thread, its messages going to `target`, and the elevated helper when the user wants it.
pub fn install(target: HWND) {
    let s = state();
    s.target.store(target.0 as isize, Relaxed);
    s.shell.store(unsafe { GetCurrentProcessId() }, Relaxed);
    let alive = helper_alive();
    reset(s, alive);
    let want = wanted();
    s.enabled.store(want, Relaxed);
    MEANT.store(want, Relaxed);
    LIVE.store(true, Relaxed);
    TIMEOUT_MS.store(hook_timeout(), Relaxed);
    std::thread::spawn(|| unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let mut current = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), None, 0).ok();
        SetTimer(None, 0, REHOOK_MS, None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if m.message == WM_TIMER {
                rehook(&mut current);
                // a helper that crashed leaves no window: the shell's hook answers again; one the user turned off
                // cleared the flag itself
                if state().helper.load(Relaxed) && !helper_alive() {
                    state().helper.store(false, Relaxed);
                    // no file is written on this thread: every key of the session waits on it
                    std::thread::spawn(ended);
                }
            }
        }
    });
    if want && !alive && !s.stale.load(Relaxed) {
        start();
    }
}

/// The user turned the helper on or off in the settings: started, or told to end. Each second, from the shell.
pub fn follow() {
    if !LIVE.load(Relaxed) {
        return;
    }
    let s = state();
    if older(MEANT.load(Relaxed), s.enabled.load(Relaxed), s.helper.load(Relaxed), s.version.load(Relaxed)) {
        s.stale.store(true, Relaxed);
    }
    let want = wanted();
    MEANT.store(want, Relaxed);
    match switch(s, want) {
        Some(true) if !s.stale.load(Relaxed) => start(),
        Some(false) => {
            // the next turn-on tries the helper again: it may have been installed anew since
            s.stale.store(false, Relaxed);
            // no event: no helper waits on it, or one rereads the switch on its own
            if let Ok(off) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, OFF_EVENT) } {
                unsafe {
                    let _ = SetEvent(off);
                    let _ = CloseHandle(off);
                }
            }
        }
        _ => {}
    }
}

static LIVE: AtomicBool = AtomicBool::new(false);
/// The switch as the shell last set it.
static MEANT: AtomicBool = AtomicBool::new(false);

fn wanted() -> bool {
    crate::config::bar_opt(HELPER_OPT) != 0
}

fn helper_alive() -> bool {
    unsafe { FindWindowExW(Some(HWND_MESSAGE), None, HELPER_CLASS, PCWSTR::null()) }.is_ok()
}

/// What a shell that ended left behind: the switcher it had open, a helper that died with it.
fn reset(s: &Shared, helper_alive: bool) {
    s.switching.store(false, Relaxed);
    s.viewing.store(false, Relaxed);
    s.helper.fetch_and(helper_alive, Relaxed);
}

/// Sets the shared switch to `on`: `Some(on)` when that changed it, so the helper is to be started or told to end.
fn switch(s: &Shared, on: bool) -> Option<bool> {
    (s.enabled.swap(on, Relaxed) != on).then_some(on)
}

/// Whether the helper the task started is older than the shell: it runs without writing this `LAYOUT`, or it cleared the
/// switch the shell had set, where an older layout keeps a field of its own. Started again, it would only end again.
fn older(meant: bool, enabled: bool, helper_up: bool, version: u32) -> bool {
    meant && (!enabled || helper_up && version != LAYOUT)
}

/// Has the task start the helper, unless it kept ending lately. No task, as before the admin install: the shell's hook
/// keeps every key but an elevated app's.
fn start() {
    if may_start(ends(&read_ends(), boot())) {
        run_task(HELPER_TASK);
    }
}

/// Has Task Scheduler run `task`; nothing when it is not registered.
pub fn run_task(task: &str) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("schtasks.exe")
        .args(["/run", "/tn", task])
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Each end of the helper while its shell ran, as the boot it happened in: the time Windows started, seconds since 1970.
fn ends_file() -> std::path::PathBuf {
    winrust_common::arasaka::dir().join("keys-helper-ends.txt")
}

fn boot() -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    now.saturating_sub(unsafe { GetTickCount64() } / 1000)
}

fn read_ends() -> Vec<u64> {
    std::fs::read_to_string(ends_file()).unwrap_or_default().lines().filter_map(|l| l.trim().parse().ok()).collect()
}

/// The ends in boot `now`: the boot time read again drifts by a second or two.
fn ends(all: &[u64], now: u64) -> usize {
    all.iter().filter(|&&b| b.abs_diff(now) <= 2).count()
}

fn ended() {
    let now = boot();
    let kept: String = read_ends().into_iter().filter(|b| b.abs_diff(now) <= 2).chain([now]).map(|b| format!("{b}\n")).collect();
    let _ = std::fs::write(ends_file(), kept);
}

/// Whether the shell starts the helper: not once it ended twice since Windows started (a crash loop, or the user
/// stopping it). The shell's own hook answers meanwhile; a restart of Windows gives the helper its chance again.
fn may_start(ends: usize) -> bool {
    ends < 2
}

unsafe extern "system" fn sign_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

/// Task Scheduler starts the helper below normal priority, with a low memory priority, and Windows slows down a process
/// that shows no window: each delays its hook, and every key of the session, the pointer behind it, waits on that hook.
fn keep_pace() {
    unsafe {
        let me = GetCurrentProcess();
        let _ = SetPriorityClass(me, ABOVE_NORMAL_PRIORITY_CLASS);
        let memory = MEMORY_PRIORITY_INFORMATION { MemoryPriority: MEMORY_PRIORITY_NORMAL };
        let _ = SetProcessInformation(me, ProcessMemoryPriority, (&raw const memory).cast(), size_of_val(&memory) as u32);
        let speed = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED, StateMask: 0 };
        let _ = SetProcessInformation(me, ProcessPowerThrottling, (&raw const speed).cast(), size_of_val(&speed) as u32);
    }
}

/// The helper's hook, on a thread that only reads its messages, and its sign for the shell: a message-only window,
/// which never takes the activation nor stands among the windows. `ready` says whether both were made.
fn hook_thread(ready: std::sync::mpsc::Sender<bool>) {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let Ok(module) = GetModuleHandleW(None) else {
            let _ = ready.send(false);
            return;
        };
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(sign_proc), hInstance: module.into(), lpszClassName: HELPER_CLASS, ..Default::default() });
        let sign = CreateWindowExW(WINDOW_EX_STYLE(0), HELPER_CLASS, PCWSTR::null(), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None);
        let mut current = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), None, 0).ok();
        let _ = ready.send(sign.is_ok() && current.is_some());
        SetTimer(None, 0, REHOOK_MS, None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if m.message == WM_TIMER {
                rehook(&mut current);
            }
            DispatchMessageW(&m);
        }
    }
}

/// The turn-off event `name`, made here: one another process made first may be of the kind that stays signalled and
/// wake the helper without end. None then, or when it cannot be made.
fn off_event(name: PCWSTR) -> Option<HANDLE> {
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(OFF_SDDL, 1, &mut sd, None).ok()?;
        let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
        let made = CreateEventW(Some(&sa), false, false, name);
        let taken = GetLastError() == ERROR_ALREADY_EXISTS;
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        let off = made.ok()?;
        if taken {
            let _ = CloseHandle(off);
            return None;
        }
        Some(off)
    }
}

/// Waits while `enabled` holds and `shell` runs, rereading the switch on each wake of `off` but no more often than
/// `WAKE_MS`, whoever signals it; without `off`, every `WAKE_MS`.
fn watch(shell: HANDLE, off: Option<HANDLE>, enabled: &AtomicBool) {
    let (handles, timeout) = match off {
        Some(off) => (vec![shell, off], INFINITE),
        None => (vec![shell], WAKE_MS),
    };
    while enabled.load(Relaxed) {
        match unsafe { WaitForMultipleObjects(&handles, false, timeout) } {
            r if r.0 == WAIT_OBJECT_0.0 + 1 => unsafe { Sleep(WAKE_MS) },
            WAIT_TIMEOUT => {}
            _ => return,
        }
    }
}

/// The elevated key helper: the shell's hook where it also sees the keys going to an elevated app, until the shell
/// is gone or the user turns it off. A shell restarting for a new look keeps it.
pub fn helper() -> windows::core::Result<()> {
    unsafe {
        let one = CreateMutexW(None, false, w!("Local\\arasaka-keys-single"))?;
        let shared = (GetLastError() != ERROR_ALREADY_EXISTS).then(|| map::<Shared>(PCWSTR(HSTRING::from(KEYS_SHARED).as_ptr()), true)).flatten();
        let Some(s) = shared.filter(|s| s.enabled.load(Relaxed)) else { return Ok(()) };
        s.version.store(LAYOUT, Relaxed);
        let off = off_event(OFF_EVENT);
        let _ = STATE.set(s);
        HELPER.store(true, Relaxed);
        TIMEOUT_MS.store(hook_timeout(), Relaxed);
        keep_pace();
        let (ready, hooked) = std::sync::mpsc::channel();
        std::thread::spawn(move || hook_thread(ready));
        if hooked.recv() == Ok(true) {
            let mut watched = 0;
            loop {
                let pid = s.shell.load(Relaxed);
                if pid == watched {
                    break;
                }
                let Ok(shell) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { break };
                watched = pid;
                WATCHED.store(pid, Relaxed);
                // an elevated shell, or UAC off: the shell's own hook sees every key, the helper steps aside for it
                let trusted = postable(target(), pid);
                TRUSTED.store(trusted, Relaxed);
                if trusted {
                    s.helper.store(true, Relaxed);
                    watch(shell, off, &s.enabled);
                }
                let _ = CloseHandle(shell);
                if !trusted || !s.enabled.load(Relaxed) {
                    break;
                }
            }
        }
        TRUSTED.store(false, Relaxed);
        s.helper.store(false, Relaxed);
        if let Some(off) = off {
            let _ = CloseHandle(off);
        }
        let _ = CloseHandle(one);
    }
    Ok(())
}

/// A window of this process, for the tests.
#[cfg(test)]
fn window_for_test() -> HWND {
    unsafe {
        let class = w!("ArasakaKeysTest");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(sign_proc), hInstance: GetModuleHandleW(None).unwrap().into(), lpszClassName: class, ..Default::default() });
        CreateWindowExW(WS_EX_TOOLWINDOW, class, PCWSTR::null(), WS_POPUP, 0, 0, 0, 0, None, None, None, None).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::{LAYOUT, Relaxed, Shared, answers, ends, integrity, map, may_start, may_tap, off_event, older, postable, reset, stuck_win, switch, waited, wanted, watch};
    use std::{os::windows::io::AsRawHandle, sync::atomic::AtomicBool};
    use windows::{
        Win32::{
            Foundation::{CloseHandle, HANDLE, HWND, WAIT_OBJECT_0, WAIT_TIMEOUT},
            System::Threading::{CreateEventW, GetCurrentProcessId, GetThreadTimes, SetEvent, WaitForSingleObject},
            UI::WindowsAndMessaging::GetDesktopWindow,
        },
        core::w,
    };

    #[test]
    fn the_helper_posts_only_to_the_shell_it_watches() {
        let me = unsafe { GetCurrentProcessId() };
        let window = super::window_for_test();
        assert!(!postable(window, 0), "no shell watched yet");
        assert!(!postable(window, me + 4), "a window of another process");
        assert!(!postable(HWND(std::ptr::null_mut()), me));
        assert!(!postable(unsafe { GetDesktopWindow() }, me), "a system window");
        let rid = integrity(me).expect("this process's integrity");
        assert_eq!(postable(window, me), rid <= super::SECURITY_MANDATORY_MEDIUM_RID as u32, "the shell's own window, refused only above medium");
    }

    #[test]
    fn the_helper_sees_what_the_shell_writes() {
        let name = w!("Local\\arasaka-keys-test");
        assert!(map::<Shared>(name, true).is_none(), "the helper never makes it");
        let (shell, helper) = (map::<Shared>(name, false).unwrap(), map::<Shared>(name, true).unwrap());
        shell.target.store(42, Relaxed);
        assert_eq!(helper.target.load(Relaxed), 42);
    }

    #[test]
    fn the_helper_answers_the_keys_while_it_runs() {
        assert!(!answers(false, true, false), "the shell steps aside");
        assert!(answers(false, false, false), "no helper: the shell answers");
        assert!(answers(true, true, true));
        assert!(!answers(true, true, false), "a helper the shell refuses lets the key through");
    }

    #[test]
    fn only_a_win_key_seen_released_is_stuck() {
        assert_eq!(stuck_win(0, 1, 1), 1);
        assert_eq!(stuck_win(1, 0, 1), 0, "still held");
        assert_eq!(stuck_win(2, 1, 3), 1);
        assert_eq!(stuck_win(0, 1, 0), 0, "Windows let it go too");
        assert_eq!(stuck_win(0, 0, 1), 0, "a press this hook missed is the user's: never released for them");
    }

    #[test]
    fn no_tap_without_a_win_press() {
        assert!(!may_tap(0, false), "typing, dragging: nothing is injected");
        assert!(may_tap(1, false));
        assert!(may_tap(2, false));
        assert!(may_tap(0, true), "the switcher holds Alt");
    }

    #[test]
    fn a_helper_that_keeps_ending_is_not_started_again() {
        let boot = 1_700_000_000;
        assert!(may_start(ends(&[], boot)));
        assert!(may_start(ends(&[boot + 1], boot)), "one end: once more");
        assert!(!may_start(ends(&[boot - 1, boot + 2], boot)), "twice since Windows started");
        assert!(may_start(ends(&[boot - 90_000, boot - 90_000], boot)), "a former boot's");
    }

    #[test]
    fn the_helper_starts_only_once_the_user_turns_it_on() {
        assert!(!wanted(), "no setting written: off");
        let s = Shared::default();
        assert_eq!(switch(&s, false), None, "off: no task started");
        assert_eq!(switch(&s, true), Some(true), "turned on: started");
        assert_eq!(switch(&s, true), None, "still on: not again");
        assert!(switch(&s, false) == Some(false) && !s.enabled.load(Relaxed), "turned off: the helper is told and ends");
    }

    #[test]
    fn an_older_helper_is_not_started_again() {
        assert!(!older(true, true, false, 0), "on, the helper not up yet");
        assert!(!older(true, true, true, LAYOUT), "this build's helper");
        assert!(older(true, true, true, 0), "a helper that writes no version");
        assert!(older(true, false, false, 0), "the switch cleared by an older layout's helper as it ended");
        assert!(!older(false, false, false, 0), "turned off by the user");
        assert!(!older(false, true, true, 0), "just turned on: the shell sets the switch next");
    }

    #[test]
    fn a_new_shell_clears_what_the_last_one_left() {
        let s = Shared::default();
        for f in [&s.switching, &s.viewing, &s.helper] {
            f.store(true, Relaxed);
        }
        reset(&s, false);
        assert!(!s.switching.load(Relaxed) && !s.viewing.load(Relaxed), "no switcher open: the arrows and Enter go to the apps");
        assert!(!s.helper.load(Relaxed), "a dead helper: the shell's hook answers");
        s.helper.store(true, Relaxed);
        reset(&s, true);
        assert!(s.helper.load(Relaxed), "a helper still running keeps answering");
    }

    #[test]
    fn a_turn_off_event_made_by_another_process_is_refused() {
        let name = w!("Local\\arasaka-keys-off-test");
        let squat = unsafe { CreateEventW(None, true, true, name) }.unwrap();
        assert!(off_event(name).is_none(), "made first, maybe left signalled");
        unsafe { CloseHandle(squat) }.unwrap();
        let ours = off_event(name).expect("free again: made here");
        unsafe { SetEvent(ours) }.unwrap();
        assert_eq!(unsafe { WaitForSingleObject(ours, 0) }, WAIT_OBJECT_0);
        assert_eq!(unsafe { WaitForSingleObject(ours, 0) }, WAIT_TIMEOUT, "auto-reset: one wake per signal");
        unsafe { CloseHandle(ours) }.unwrap();
    }

    #[test]
    fn an_event_left_signalled_does_not_spin_the_helper() {
        let shell = unsafe { CreateEventW(None, true, false, None) }.unwrap();
        let stuck = unsafe { CreateEventW(None, true, true, None) }.unwrap();
        let enabled = std::sync::Arc::new(AtomicBool::new(true));
        let (s, o, e) = (shell.0 as isize, stuck.0 as isize, enabled.clone());
        let helper = std::thread::spawn(move || watch(HANDLE(s as *mut _), Some(HANDLE(o as *mut _)), &e));
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let (mut created, mut exited, mut kernel, mut user) = Default::default();
        unsafe { GetThreadTimes(HANDLE(helper.as_raw_handle()), &mut created, &mut exited, &mut kernel, &mut user) }.unwrap();
        let busy_ms = (u64::from(kernel.dwLowDateTime) + u64::from(user.dwLowDateTime)) / 10_000;
        assert!(busy_ms < 50, "{busy_ms} ms busy in 1.5 s");
        enabled.store(false, Relaxed);
        helper.join().unwrap();
        let t = std::time::Instant::now();
        watch(shell, None, &AtomicBool::new(false));
        assert!(t.elapsed().as_millis() < 50, "turned off: no wait");
        unsafe { SetEvent(shell) }.unwrap();
        watch(shell, None, &AtomicBool::new(true));
        assert!(t.elapsed().as_millis() < 50, "the shell ended: no wait");
        unsafe { CloseHandle(shell) }.unwrap();
        unsafe { CloseHandle(stuck) }.unwrap();
    }

    #[test]
    fn a_key_stamped_a_tick_ahead_waited_nothing() {
        assert_eq!(waited(1_000, 990), 10);
        assert_eq!(waited(5, u32::MAX - 4), 10, "across the wrap");
        assert_eq!(waited(990, 1_000), 0);
    }
}
