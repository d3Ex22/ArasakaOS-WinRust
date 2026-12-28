//! The bar and desktop this shell runs (arasaka-shell): whether they are up, and what a session without Explorer needs.

use crate::autostart::{same_session, split_exe_command};
use crate::overlay::kill_shell_explorer;
use crate::schedule;
use crate::shell::{find_exe, wide};
use std::{ptr, time::{Duration, Instant}};
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::{FindWindowExW, GetShellWindow, GetWindowThreadProcessId, IsHungAppWindow}};
use winrust_common::shell_log as log;

/// The bar and desktop this shell runs.
pub(crate) const BAR: &str = "arasaka-shell.exe";

/// Whether the program at `path` is the one at `exe`. An update renames a running exe aside, to `<name>.exe.<something>`,
/// and Windows then gives its new name.
fn same_exe(path: &str, exe: &str) -> bool {
    let (path, exe) = (path.to_lowercase(), exe.to_lowercase());
    path.strip_prefix(&exe).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// The first window of `class` that the exe at `exe` made, null when there is none. Another copy of the shell, such as the
/// render bench's, makes windows of the same classes: taken for ours, they would hide that ours is gone.
fn window_of(class: &str, exe: &std::path::Path) -> HWND {
    let class = wide(class);
    let mut h = ptr::null_mut();
    loop {
        h = unsafe { FindWindowExW(ptr::null_mut(), h, class.as_ptr(), ptr::null()) };
        if h.is_null() { return h; }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(h, &mut pid) };
        if winrust_common::proc::exe_path(pid).is_some_and(|p| same_exe(&p, &exe.to_string_lossy())) { return h; }
    }
}

/// The bar's window (null when there is none) and whether it stopped answering.
pub(crate) fn bar_window() -> (HWND, bool) {
    let h = window_of("ArasakaBar", &find_exe(BAR));
    (h, !h.is_null() && unsafe { IsHungAppWindow(h) } != 0)
}

/// A bar window that answers.
pub(crate) fn bar_up() -> bool {
    let (h, hung) = bar_window();
    !h.is_null() && !hung
}

pub(crate) fn desk_up() -> bool { !window_of("ArasakaDesk", &find_exe(BAR)).is_null() }

/// How long the bar may stay hung before it is ended: a GPU driver reset freezes it for ~25 s, and Windows only reports
/// a window as hung after it ignored messages for 5 s.
const HUNG_LIMIT: Duration = Duration::from_secs(30);

/// Watchdog view of the bar: down when its window is gone or has been hung for `HUNG_LIMIT` in a row. `hung_since`
/// carries when the current hang was first seen.
pub(crate) fn bar_down(window: bool, hung: bool, hung_since: &mut Option<Instant>, now: Instant) -> bool {
    if !window || !hung {
        *hung_since = None;
        return !window;
    }
    now.duration_since(*hung_since.get_or_insert(now)) >= HUNG_LIMIT
}

/// A bar still without its window after this long is stuck: it makes one as it starts.
const STUCK_AGE: Duration = Duration::from_secs(30);

/// Whether the process that runs `path`, started by `cmdline` and `age` ago, is a stuck bar once no bar has a window:
/// our own exe, as the desktop, not just started. What cannot be read is left alone.
fn stuck(path: Option<&str>, cmdline: Option<&str>, age: Duration, exe: &str) -> bool {
    path.is_some_and(|p| p.eq_ignore_ascii_case(exe)) && age > STUCK_AGE && cmdline.and_then(split_exe_command).is_some_and(|(_, args)| winrust_common::arasaka::is_desktop(&args))
}

/// Ends the bars of this session that never made their window, or outlived it: they hold the single-instance lock too.
fn end_stuck_bars() {
    use winrust_common::proc;
    use windows_sys::Win32::{Foundation::{CloseHandle, WAIT_OBJECT_0}, System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject}};
    let exe = find_exe(BAR);
    for pid in proc::pids(BAR).into_iter().filter(|&p| same_session(p)) {
        unsafe {
            // held open, so that the pid stays this process's
            let p = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if p.is_null() { continue; }
            // its window may have come meanwhile
            if stuck(proc::exe_path(pid).as_deref(), proc::cmdline(pid).as_deref(), proc::age(p), &exe.to_string_lossy()) && bar_window().0.is_null() {
                let ended = TerminateProcess(p, 1) != 0 && WaitForSingleObject(p, 5000) == WAIT_OBJECT_0;
                log(&format!("bar {pid} without a window ended: {ended}"));
            }
            CloseHandle(p);
        }
    }
}

/// Ends a hung bar and waits for it to exit: alive, it holds the single-instance lock and every new bar quits at once.
pub(crate) fn end_hung_bar() {
    use windows_sys::Win32::{Foundation::{CloseHandle, WAIT_OBJECT_0}, System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject}};
    let (h, hung) = bar_window();
    if h.is_null() { return end_stuck_bars(); }
    if !hung { return; }
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, &mut pid) };
    if !winrust_common::proc::exe_name(pid).is_some_and(|n| n.eq_ignore_ascii_case(BAR)) { return; }
    unsafe {
        let p = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid);
        if p.is_null() { return; }
        let ended = TerminateProcess(p, 1) != 0 && WaitForSingleObject(p, 5000) == WAIT_OBJECT_0;
        CloseHandle(p);
        log(&format!("hung bar {pid} ended: {ended}"));
    }
}

/// How often Explorer's absence is looked after: each look is a process snapshot.
const ABSENCE_LOOK: Duration = Duration::from_secs(30);

/// What a session without Explorer needs, for both watchdogs.
#[derive(Default)]
pub(crate) struct Absence {
    runtime: Option<Instant>,
    stray: Option<Instant>,
    night: Option<Instant>,
}

impl Absence {
    fn due(last: Option<Instant>) -> bool {
        last.is_none_or(|t| t.elapsed() >= ABSENCE_LOOK)
    }

    /// Called at each turn of a watchdog, once Explorer is gone; `steady`: the bar is up and does not keep dying.
    pub(crate) fn look(&mut self, steady: bool) {
        // only once Explorer's shell window is really gone (TerminateProcess is asynchronous), and again later: the runtime
        // can exit, leaving Store apps closed and Snipping Tool's clipboard formats without image data. Started earlier, while
        // Explorer has not made its desktop yet, ShellAppRuntime runs the autostart itself and ignores the Startup apps the
        // user turned off.
        if Self::due(self.runtime) && unsafe { GetShellWindow().is_null() } {
            winrust_common::settings::ensure_app_runtime();
            self.runtime = Some(Instant::now());
        }
        // the Night Light hours set in rust-settings
        if Self::due(self.night) {
            schedule::apply();
            self.night = Some(Instant::now());
        }
        // an Explorer that took the desktop is ended, unless Settings lent it; one that only shows folders stays. While the
        // bar keeps dying it is the user's way out
        if steady && Self::due(self.stray) && !winrust_common::settings::explorer_lent() {
            self.stray = Some(Instant::now());
            if winrust_common::settings::explorer_shell() {
                kill_shell_explorer();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow};

    #[test]
    fn bar_is_down_only_after_a_long_hang() {
        let t0 = std::time::Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let mut since = None;
        assert!(super::bar_down(false, false, &mut since, t0)); // no window
        assert!(!super::bar_down(true, false, &mut since, t0));
        // a driver reset: hung for 25 s, then answers again
        assert!(!super::bar_down(true, true, &mut since, at(1)));
        assert!(!super::bar_down(true, true, &mut since, at(25)));
        assert!(!super::bar_down(true, false, &mut since, at(26)));
        // the next hang counts from its own start
        assert!(!super::bar_down(true, true, &mut since, at(40)));
        assert!(!super::bar_down(true, true, &mut since, at(69)));
        assert!(super::bar_down(true, true, &mut since, at(70)));
    }

    #[test]
    fn takes_only_the_windows_of_its_own_exe() {
        let class = super::wide("Static");
        let h = unsafe { CreateWindowExW(0, class.as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null()) };
        assert!(!h.is_null());
        assert_eq!(super::window_of("Static", &std::env::current_exe().unwrap()), h);
        assert!(super::window_of("Static", std::path::Path::new(r"C:\elsewhere\arasaka-shell.exe")).is_null());
        unsafe { DestroyWindow(h) };
    }

    #[test]
    fn only_a_windowless_desktop_of_ours_that_is_not_new_is_stuck() {
        let exe = r"C:\My Apps\arasaka-shell.exe";
        let run = |args: &str| format!("\"{exe}\" {args}");
        let old = super::STUCK_AGE + Duration::from_secs(1);
        let stuck = |path, cmd: &str, age| super::stuck(path, Some(cmd), age, exe);
        assert!(stuck(Some(exe), &run(""), old));
        assert!(stuck(Some(exe), &run("--again --soft --card-wait=120"), old));
        assert!(!stuck(Some(exe), &run(""), super::STUCK_AGE), "still starting");
        assert!(!stuck(Some(r"C:\Bench\arasaka-shell.exe"), &run(""), old), "another copy");
        for helper in ["--keys", "--temp", "--desktop-menu", "--idle", "--snapshot C:\\x", "--soak 60", "--again --keys"] {
            assert!(!stuck(Some(exe), &run(helper), old), "{helper}");
        }
        assert!(!stuck(None, &run(""), old) && !super::stuck(Some(exe), None, old, exe), "what cannot be read is left alone");
    }

    #[test]
    fn explorers_absence_is_looked_after_every_30_s() {
        let now = std::time::Instant::now();
        assert!(super::Absence::due(None));
        assert!(!super::Absence::due(Some(now)));
        assert!(now.checked_sub(super::ABSENCE_LOOK).is_none_or(|t| super::Absence::due(Some(t))));
    }

    #[test]
    fn an_exe_renamed_by_an_update_is_still_ours() {
        let exe = r"C:\Apps\arasaka-shell.exe";
        assert!(super::same_exe(r"c:\apps\Arasaka-Shell.exe", exe));
        assert!(super::same_exe(r"C:\Apps\arasaka-shell.exe.80ce85f5.old", exe));
        assert!(!super::same_exe(r"C:\Apps\arasaka-shell.exe2", exe));
        assert!(!super::same_exe(r"C:\Bench\arasaka-shell.exe", exe));
    }
}
