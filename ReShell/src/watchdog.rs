//! Safety net for topbar: if the bar process is gone while the real taskbar is still hidden (crash, kill, bad boot),
//! the user would have no taskbar at all. reshell is already running from its logon task (or the Run key), so it watches: first
//! `topbar.exe --restore` (the taskbar is back at once), then, if the bar crashed, it starts the bar again. A bar the user
//! ended (Task Manager, taskkill, Stop-Process) stays closed: they get the taskbar back and nothing more. A bar that keeps
//! dying is given up after `MAX_RESTARTS` tries in a row, so a bar that crashes on start cannot loop forever; the taskbar
//! then stays. What each try did goes to `%LOCALAPPDATA%\reshell\log.txt`.
//! Under ArasakaOS the bar is arasaka-shell, started again from its own exe. Its logon shell rs-shell keeps it, and is kept
//! here (`keep_shell`): this watch over a taskbar runs only while there is no rs-shell.
use std::{io::{self, Write}, os::windows::process::CommandExt, path::{Path, PathBuf}, process::{Command, ExitStatus}, thread, time::{Duration, Instant}};
use windows_sys::Win32::{Foundation::{CloseHandle, HANDLE, STILL_ACTIVE}, System::{SystemInformation::GetLocalTime, Threading::{GetExitCodeProcess, INFINITE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject}}, UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId, IsWindowVisible}};

const MAX_RESTARTS: u32 = 3;
const STABLE_CHECKS: u32 = 12; // ~60 s of a running bar: it was a one-off crash, the tries start over
/// rs-shell running this long: its crash was a one-off, the tries start over.
const STABLE_SHELL: Duration = Duration::from_secs(600);
const NO_WINDOW: u32 = 0x0800_0000;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Broken = no bar, and a taskbar that exists but is hidden.
fn broken(bar_up: bool, tray_present: bool, tray_visible: bool) -> bool {
    !bar_up && tray_present && !tray_visible
}

/// How the bar's last process ended, from its exit code once its window is gone.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum End {
    /// An exception nobody caught: an NTSTATUS warning or error code (0xC0000005, 0xC0000409 for a panic, ...).
    Crashed(u32),
    /// Ended on purpose: Task Manager and `taskkill /f` give 1, Stop-Process 0xFFFFFFFF (no NTSTATUS), its own exit 0.
    Stopped(u32),
    /// Still running without its window, never seen, or its exit code could not be read: handled like a crash.
    Unknown,
}

fn end_of(code: Option<u32>) -> End {
    match code {
        None => End::Unknown,
        Some(c) if c == STILL_ACTIVE as u32 => End::Unknown,
        Some(c) if c >= 0x8000_0000 && c != u32::MAX => End::Crashed(c),
        Some(c) => End::Stopped(c),
    }
}

/// The bar's process, or the logon shell's, held open while it runs so that its exit code can still be read once it is
/// gone. An unelevated process may open an elevated one for this (PROCESS_QUERY_LIMITED_INFORMATION).
struct BarProcess {
    pid: u32,
    handle: HANDLE,
}

impl BarProcess {
    fn open(pid: u32, rights: u32) -> Option<Self> {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | rights, 0, pid) };
        (!handle.is_null()).then_some(Self { pid, handle })
    }

    fn exit_code(&self) -> Option<u32> {
        let mut code = 0;
        (unsafe { GetExitCodeProcess(self.handle, &mut code) } != 0).then_some(code)
    }
}

impl Drop for BarProcess {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.handle) };
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Act {
    Nothing,
    /// The user ended the bar, or it keeps dying: bring the taskbar back and leave the bar closed.
    Restore,
    /// Bring the taskbar back, then start the bar again.
    Recover,
}

#[derive(Default)]
struct Guard {
    strikes: u32,
    restarts: u32,
    stable: u32,
}

impl Guard {
    /// One look (every 5 s): what to do now. `stopped`: the bar that is gone was ended on purpose.
    fn step(&mut self, bar_up: bool, broke: bool, stopped: bool) -> Act {
        self.stable = if bar_up { self.stable + 1 } else { 0 };
        if self.stable >= STABLE_CHECKS {
            self.restarts = 0;
        }
        self.strikes = if broke { self.strikes + 1 } else { 0 };
        // two checks in a row (~10 s): a bar that is only just starting must not be "restored" under its feet
        if self.strikes == 2 && (stopped || self.restarts >= MAX_RESTARTS) {
            self.strikes = 0;
            return Act::Restore; // uses no try: nothing is started
        }
        if self.strikes == 2 {
            self.strikes = 0;
            if self.restarts >= MAX_RESTARTS {
                return Act::Restore; // given up on the bar, never on the taskbar
            }
            self.restarts += 1;
            return Act::Recover;
        }
        Act::Nothing
    }
}

/// How long before rs-shell is started again after it ended so, having run for `lived`: after a crash only, and for ever,
/// as it is what brings the desktop back. `restarts`: how often in a row.
fn again(end: End, lived: Duration, restarts: &mut u32) -> Option<Duration> {
    if !matches!(end, End::Crashed(_)) {
        return None;
    }
    if lived >= STABLE_SHELL {
        *restarts = 0;
    }
    *restarts += 1;
    Some(winrust_common::arasaka::restart_wait(*restarts - 1))
}

/// The process that runs `exe`, to wait on.
fn running(exe: &Path) -> Option<BarProcess> {
    let (name, path) = (exe.file_name()?.to_str()?, exe.to_str()?);
    let pid = winrust_common::proc::pids(name).into_iter().find(|&p| winrust_common::proc::exe_path(p).is_some_and(|e| e.eq_ignore_ascii_case(path)))?;
    BarProcess::open(pid, PROCESS_SYNCHRONIZE)
}

/// Waits on the logon shell `p`, of `exe`, at no cost, and starts it again when it crashes: Windows does not, and without it
/// nothing brings the bar back. Beside what runs (`--overlay`), as the shell mode would start the autostart programs a
/// second time. Returns once it ended on purpose.
fn keep_shell(exe: &Path, mut shell: BarProcess) {
    let mut restarts = 0;
    let mut since = Instant::now();
    loop {
        unsafe { WaitForSingleObject(shell.handle, INFINITE) };
        let end = end_of(shell.exit_code());
        shell = loop {
            let Some(wait) = again(end, since.elapsed(), &mut restarts) else {
                return log(&format!("rs-shell gone ({}), left so", how(end)));
            };
            thread::sleep(wait);
            since = Instant::now();
            // the user or the installer may have started one meanwhile
            if let Some(p) = running(exe) {
                break p;
            }
            let started = Command::new(exe).arg("--overlay").creation_flags(NO_WINDOW).spawn();
            log(&format!("rs-shell gone ({}), started again: {}", how(end), started.as_ref().map_or_else(|e| e.to_string(), |_| "yes".into())));
            if let Some(p) = started.ok().and_then(|c| BarProcess::open(c.id(), PROCESS_SYNCHRONIZE)) {
                break p;
            }
        };
    }
}

pub fn run() {
    let mut g = Guard::default();
    let mut seen: Option<BarProcess> = None;
    loop {
        // again each time: the installer starts another, and one of us may start before it at logon
        let shell = arasaka_shell().map(|bar| bar.with_file_name(SHELL));
        if let Some((exe, p)) = shell.and_then(|exe| running(&exe).map(|p| (exe, p))) {
            keep_shell(&exe, p);
            (g, seen) = (Guard::default(), None);
        }
        thread::sleep(Duration::from_secs(5));
        // arasaka-shell's dock is the bar too: without it, ArasakaOS would get topbar started under its own dock
        let bar = unsafe { [wide("topbar"), wide("ArasakaBar")].iter().map(|c| FindWindowW(c.as_ptr(), std::ptr::null())).find(|h| !h.is_null()).unwrap_or(std::ptr::null_mut()) };
        let tray = unsafe { FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null()) };
        if !bar.is_null() {
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(bar, &mut pid) };
            if seen.as_ref().map(|p| p.pid) != Some(pid) {
                seen = BarProcess::open(pid, 0);
            }
        }
        let broke = broken(!bar.is_null(), !tray.is_null(), !tray.is_null() && unsafe { IsWindowVisible(tray) } != 0);
        let end = if broke { end_of(seen.as_ref().and_then(BarProcess::exit_code)) } else { End::Unknown };
        let act = g.step(!bar.is_null(), broke, matches!(end, End::Stopped(_)));
        if act != Act::Nothing {
            // a bar started now is a new process. If --restore fails after a Stop, the next looks have no exit code, so the bar
            // is handled like a crashed one and comes back: better than no taskbar at all
            seen = None;
            if let Ok(exe) = std::env::current_exe() {
                let (bar, topbar) = recovery(arasaka_shell(), &exe);
                log(&recover(&bar, topbar, end, act == Act::Recover));
            }
        }
    }
}

const ARASAKA: &str = "arasaka-shell.exe";
const SHELL: &str = "rs-shell.exe";

/// ArasakaOS installs arasaka-shell next to us. WinRust's own reshell can start first at logon and take the hotkeys
/// mutex, so it also looks in ArasakaOS's install folder.
pub fn arasaka_shell() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().map(|e| e.with_file_name(ARASAKA));
    let installed = winrust_common::env_dir("LOCALAPPDATA").map(|d| d.join("ArasakaOS").join(ARASAKA));
    first_existing([beside, installed], |p| p.is_file())
}

fn first_existing(candidates: [Option<PathBuf>; 2], exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    candidates.into_iter().flatten().find(|p| exists(p))
}

/// The bar to start again, and whether it is topbar. Under ArasakaOS, arasaka-shell is the bar: topbar there would
/// reserve its strip under the dock.
fn recovery(arasaka: Option<PathBuf>, exe: &Path) -> (PathBuf, bool) {
    match arasaka {
        Some(shell) => (shell, false),
        None => (exe.with_file_name("topbar.exe"), true),
    }
}

/// One try: the taskbar back, then, with `restart`, the bar. The bar's own logon task (`topbar`, made by the installer) starts
/// it elevated, as at sign-in, and the user may run their own task without elevation. Without that task (a Run-key install,
/// user mode) the exe itself, with this process's normal rights. arasaka-shell has no taskbar to give back and no task: its
/// exe is started. Returns what happened, for the log.
fn recover(bar: &Path, topbar: bool, end: End, restart: bool) -> String {
    let how = how(end);
    if !topbar {
        let done = format!("arasaka-shell gone ({how})");
        if !restart {
            return format!("{done}, bar left closed");
        }
        let exe = Command::new(bar).creation_flags(NO_WINDOW).spawn();
        return format!("{done}, bar started from the exe: {}", exe.map_or_else(|e| e.to_string(), |_| "yes".into()));
    }
    let restore = Command::new(bar).arg("--restore").creation_flags(NO_WINDOW).status();
    let done = format!("topbar gone ({how}), taskbar hidden: --restore {}", shown(&restore));
    if !restart {
        return format!("{done}, bar left closed");
    }
    let start = match Command::new("schtasks").args(["/run", "/tn", "topbar"]).creation_flags(NO_WINDOW).status() {
        Ok(s) if s.success() => "bar started by its task".to_string(),
        task => {
            let exe = Command::new(bar).creation_flags(NO_WINDOW).spawn(); // detached: the bar outlives this call
            format!("task: {}, bar started from the exe: {}", shown(&task), exe.map_or_else(|e| e.to_string(), |_| "yes".into()))
        }
    };
    format!("{done}, {start}")
}

fn how(end: End) -> String {
    match end {
        End::Crashed(c) => format!("crashed, exit code {c:#X}"),
        End::Stopped(c) => format!("ended, exit code {c:#X}"),
        End::Unknown => "exit code unknown".into(),
    }
}

fn shown(r: &io::Result<ExitStatus>) -> String {
    r.as_ref().map_or_else(|e| e.to_string(), |s| s.to_string())
}

fn log(line: &str) {
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crate::data_dir().join("log.txt")) {
        let _ = writeln!(f, "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {line}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_bar_gone_and_taskbar_hidden_is_broken() {
        assert!(broken(false, true, false));
        assert!(!broken(true, true, false)); // bar running: taskbar is meant to be hidden
        assert!(!broken(false, true, true)); // taskbar already back
        assert!(!broken(false, false, false)); // explorer restarting
    }

    #[test]
    fn arasaka_os_never_gets_topbar() {
        let exe = Path::new(r"C:\Program Files\topbar\reshell.exe");
        let shell = PathBuf::from(r"C:\ArasakaOS\arasaka-shell.exe");
        assert_eq!(recovery(Some(shell.clone()), exe), (shell, false));
        assert_eq!(recovery(None, exe), (PathBuf::from(r"C:\Program Files\topbar\topbar.exe"), true));
    }

    #[test]
    fn arasaka_shell_beside_us_wins_over_the_install_folder() {
        let beside = PathBuf::from(r"C:\a\arasaka-shell.exe");
        let installed = PathBuf::from(r"C:\b\arasaka-shell.exe");
        let both = || [Some(beside.clone()), Some(installed.clone())];
        assert_eq!(first_existing(both(), |_| true), Some(beside.clone()));
        assert_eq!(first_existing(both(), |p| p == installed), Some(installed.clone()));
        assert_eq!(first_existing(both(), |_| false), None);
        assert_eq!(first_existing([None, Some(installed.clone())], |_| true), Some(installed.clone()));
    }

    #[test]
    fn recovers_after_two_broken_checks() {
        let mut g = Guard::default();
        assert_eq!(g.step(false, true, false), Act::Nothing);
        assert_eq!(g.step(false, true, false), Act::Recover);
    }

    #[test]
    fn a_bar_that_keeps_crashing_is_given_up() {
        let mut g = Guard::default();
        let mut recovered = 0;
        for _ in 0..40 {
            // the bar starts, dies at once: broken again
            if g.step(false, true, false) == Act::Recover {
                recovered += 1;
            }
        }
        assert_eq!(recovered, MAX_RESTARTS);
        g.step(false, true, false);
        assert_eq!(g.step(false, true, false), Act::Restore, "the taskbar still comes back");
    }

    #[test]
    fn exhausted_restarts_still_restores_the_taskbar() {
        let mut g = Guard::default();
        for _ in 0..MAX_RESTARTS {
            assert_eq!(g.step(false, true, false), Act::Nothing);
            assert_eq!(g.step(false, true, false), Act::Recover);
        }
        assert_eq!(g.restarts, MAX_RESTARTS);
        assert_eq!(g.step(false, true, false), Act::Nothing);
        assert_eq!(g.step(false, true, false), Act::Restore);
        assert_eq!(g.restarts, MAX_RESTARTS);
    }

    #[test]
    fn a_crash_is_told_from_an_end_by_hand() {
        assert_eq!(end_of(Some(0xC000_0409)), End::Crashed(0xC000_0409)); // a panic under panic = "abort"
        assert_eq!(end_of(Some(0xC000_0005)), End::Crashed(0xC000_0005)); // access violation
        assert_eq!(end_of(Some(0xE06D_7363)), End::Crashed(0xE06D_7363)); // a C++ exception nobody caught
        assert_eq!(end_of(Some(1)), End::Stopped(1)); // Task Manager, taskkill /f
        assert_eq!(end_of(Some(u32::MAX)), End::Stopped(u32::MAX)); // Stop-Process
        assert_eq!(end_of(Some(0)), End::Stopped(0));
        assert_eq!(end_of(Some(259)), End::Unknown); // STILL_ACTIVE: the window is gone, the process not yet
        assert_eq!(end_of(None), End::Unknown); // never seen, or its exit code could not be read
    }

    #[test]
    fn a_bar_ended_on_purpose_only_gets_the_taskbar_back() {
        let mut g = Guard::default();
        assert_eq!(g.step(false, true, true), Act::Nothing);
        assert_eq!(g.step(false, true, true), Act::Restore);
        assert_eq!(g.restarts, 0); // no try used up: a crash right after is still brought back
        assert_eq!(g.step(false, true, false), Act::Nothing);
        assert_eq!(g.step(false, true, false), Act::Recover);
    }

    #[test]
    fn the_logon_shell_comes_back_from_every_crash_and_ever_later() {
        let crash = End::Crashed(0xC000_0409);
        let mut n = 0;
        let waits: Vec<u64> = (0..8).map(|_| again(crash, Duration::from_secs(5), &mut n).expect("never given up").as_secs()).collect();
        assert_eq!(waits, [0, 0, 0, 10, 20, 40, 60, 60]);
        assert_eq!(again(crash, STABLE_SHELL, &mut n), Some(Duration::ZERO), "it had run for long");
        for end in [End::Stopped(0), End::Stopped(1), End::Stopped(u32::MAX), End::Unknown] {
            assert!(again(end, STABLE_SHELL, &mut 0).is_none(), "{end:?}: the session's end, Explorer back, the installer, the user");
        }
    }

    #[test]
    fn the_logon_shell_is_found_by_its_whole_path() {
        let me = std::env::current_exe().unwrap();
        let p = running(&me).expect("this test runs");
        assert_eq!(end_of(p.exit_code()), End::Unknown, "still there");
        assert!(running(&Path::new(r"C:\elsewhere").join(me.file_name().unwrap())).is_none(), "another folder's");
    }

    #[test]
    fn a_stable_bar_gives_the_tries_back() {
        let mut g = Guard::default();
        for _ in 0..4 {
            g.step(false, true, false);
        }
        assert_eq!(g.restarts, 2);
        for _ in 0..STABLE_CHECKS {
            g.step(true, false, false);
        }
        assert_eq!(g.restarts, 0);
    }
}
