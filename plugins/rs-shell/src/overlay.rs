use crate::autostart::{
    autostart, autostart_handled, expected_autostart, fallback_commands, mark_autostart_done, mark_session_value,
    missing_autostart, record_running, start_night_light, startup_folder_ran, startup_run, store,
};
use crate::bar::{Absence, BAR, bar_down, bar_up, bar_window, desk_up};
use crate::overlay_boot::claim_overlay_singleton;
use crate::quiet;
use crate::restarts::Restarts;
use crate::schedule;
use crate::shell::{find_exe, hotkey_loop, watch_stray_windows};
use std::{
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::GetShellWindow;
use winrust_common::{reg, shell_log as log};

/// `rs-shell --overlay`: runs next to explorer.exe, which stays the real shell (Win+D / Win+E / wallpaper / Run keys are
/// its job). Starts arasaka-shell on top of it and keeps it alive. Started from the user's
/// Run key, so it can live in a folder the user owns (Windows stopped starting our own shell at logon).
/// The rust-explorer plugin's "replace Explorer" switch (HKCU\Software\rs-shell\ReplaceExplorer = 1).
pub(crate) fn replace_on() -> bool {
    winrust_common::reg::get_dword(r"HKCU\Software\rs-shell", "ReplaceExplorer") == Some(1)
}

/// Wallpaper/desktop organisers need Explorer's actual shell, not a second Progman
/// painted over it. NativeDesktop overrides replacement AND suppresses our desktop.
/// Keeping Explorer alive alone would still leave two competing desktop surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DesktopPolicy {
    pub(crate) replace: bool,
    pub(crate) custom_desktop: bool,
}

impl DesktopPolicy {
    pub(crate) fn new(replace: bool, native: bool) -> Self {
        Self { replace: replace && !native, custom_desktop: !native }
    }
}

/// Ends the Explorer that runs as the shell (started without arguments). Folder windows (started with a path) and the COM
/// host (`/factory ... -Embedding`) are other explorer.exe processes and keep running.
pub(crate) fn kill_shell_explorer() {
    let n = winrust_common::proc::kill_shell_explorers();
    log(&format!("explorer shell stopped: {n}"));
}


/// Use the same desktop-session launcher as other WinRust programs: inheriting
/// an elevated overlay's token can break packaged shell experiences.
fn start_native_explorer() {
    let started = winrust_common::launch::program(r"C:\Windows\explorer.exe");
    log(&format!("native explorer start requested: {started}"));
}

pub(crate) fn overlay() {
    if !claim_overlay_singleton() {
        log("overlay already running: duplicate start skipped");
        return;
    }
    let policy = DesktopPolicy::new(replace_on(), reg::get_dword(r"HKCU\Software\rs-shell", "NativeDesktop") == Some(1));
    let replace = policy.replace;
    log(&format!("overlay start (replace explorer: {replace}, native desktop: {})", !policy.custom_desktop));
    if !policy.custom_desktop && winrust_common::proc::shell_explorers().is_empty() {
        start_native_explorer();
    }
    // Explorer kept as the shell: it must be up before the bar and our desktop (each waits for it too), or it never becomes the
    // shell; and the watch below must not count the waiting bar as one that keeps dying
    if !replace {
        let t = Instant::now();
        let ok = winrust_common::settings::wait_for_explorer(winrust_common::settings::EXPLORER_WAIT);
        log(&format!("explorer shell {} after {} s", if ok { "up" } else { "not up" }, t.elapsed().as_secs()));
    }
    if replace { watch_stray_windows(); } // Explorer is ended below: keep its dialogs on screen (#191)
    start_night_light();
    if !bar_up() { log(&format!("bar spawn -> {:?}", quiet(find_exe(BAR)).spawn().map(|_| ()))); }
    // Win+I / Win+E / Win+D live in reshell: its Run entry may be missing (another account's HKCU), and without it Explorer's own Win+I
    // fails once the shell is gone. A second copy exits at once (one hook per session).
    let hk = find_exe("reshell.exe");
    if hk.exists() { log(&format!("reshell spawn -> {:?}", quiet(&hk).spawn().map(|_| ()))); }
    if replace {
        // Explorer is being replaced: this thread watches, the main one owns Win+D / Win+E
        thread::spawn(move || overlay_watch(policy));
        hotkey_loop();
    } else {
        overlay_watch(policy);
    }
}

/// Keeps the bar alive. With `replace` it also ends the shell Explorer once the bar and the desktop are up, and starts what
/// Explorer had not started yet.
fn overlay_watch(policy: DesktopPolicy) {
    let replace = policy.replace;
    let mut native_retry = Instant::now();
    let (mut restarts, mut misses, mut stable, mut killed, mut hung_since) = (Restarts::new(), 0, 0, false, None);
    let mut absence = Absence::default();
    let began = Instant::now();
    let (list, expected) = if replace {
        let list = autostart();
        let (expected, untracked) = expected_autostart(&list);
        log(&format!("autostart to watch: {} exe(s) {:?}, {} other entr(ies)", expected.len(), expected, untracked));
        (list, expected)
    } else {
        (Vec::new(), Vec::new())
    };
    let relaunch = replace && !autostart_handled();
    let mut pending = if relaunch { store::enabled() } else { vec![] };
    let mut seen_procs = std::collections::HashSet::new();
    loop {
        // every second until the handover, so that Explorer goes as soon as our desktop is up
        thread::sleep(Duration::from_secs(if replace && !killed { 1 } else { 3 }));
        if !policy.custom_desktop && native_retry.elapsed() >= Duration::from_secs(15) {
            native_retry = Instant::now();
            if winrust_common::proc::shell_explorers().is_empty() { start_native_explorer(); }
        }
        if replace && !killed {
            // both our surfaces must be on screen before the system's one goes away
            stable = if bar_up() && desk_up() { stable + 1 } else { 0 };
            let processes = winrust_common::proc::list();
            record_running(&mut seen_procs, &processes);
            store::observe(&mut pending, &processes);
            // not waited for: Explorer's own pass over the Run keys and the Startup folder. What it leaves is started below
            if stable >= 3 {
                log(&format!("handover (markers: {}, after {} s, not running: {:?})", startup_run(), began.elapsed().as_secs(), missing_autostart(&expected, &seen_procs)));
                kill_shell_explorer();
                killed = true;
                // also with no Explorer to end: one that never became the shell ran no Run entry
                thread::sleep(Duration::from_millis(600));
                let with_startup_folder = !startup_folder_ran();
                let processes = winrust_common::proc::list();
                record_running(&mut seen_procs, &processes);
                store::observe(&mut pending, &processes);
                let missing = fallback_commands(&list, &seen_procs, relaunch, with_startup_folder);
                // before the Store apps' host starts: without the marks it runs the autostart itself
                mark_autostart_done();
                mark_session_value("StartupHasBeenRun");
                mark_session_value("WinRustAutostartDone");
                if !missing.is_empty() || !pending.is_empty() {
                    let tasks = std::mem::take(&mut pending);
                    thread::spawn(move || {
                        if !tasks.is_empty() { wait_for_app_runtime(); }
                        store::replay(missing, tasks);
                    });
                }
                crate::runonce::start_hkcu_run_once(replace);
            }
        }
        if replace && killed { absence.look(misses == 0 && restarts.settled(Instant::now())); } else { schedule::apply(); }
        let (h, hung) = bar_window();
        if !bar_down(!h.is_null(), hung, &mut hung_since, Instant::now()) { misses = 0; continue; }
        misses += 1;
        if misses >= 2 && restarts.retry() { misses = 0; }
    }
}

/// Store apps only start with their host up, and the host only once Explorer's shell window is gone: ending Explorer is
/// not immediate.
fn wait_for_app_runtime() {
    let until = Instant::now() + Duration::from_secs(5);
    while !unsafe { GetShellWindow().is_null() } && Instant::now() < until {
        thread::sleep(Duration::from_millis(100));
    }
    winrust_common::settings::ensure_app_runtime();
}


/// Windows will not start a shell from a folder the user can write to (a boot from %LOCALAPPDATA% fell back to explorer),
/// so the copy in Program Files is only a loader: it runs the real rs-shell from %LOCALAPPDATA%\plugin-launcher\bin, which
/// can be updated without admin. true = the user-folder shell took over (the loader must not run the shell logic as well).
/// A missing copy or one that dies within 3 s (it started nothing yet) leaves false: the loader then does the job itself.
pub(crate) fn bootstrap() -> bool {
    let Ok(base) = std::env::var("LOCALAPPDATA") else { return false };
    let real = PathBuf::from(base).join(r"plugin-launcher\bin\rs-shell.exe");
    let me = std::env::current_exe().and_then(|p| p.canonicalize()).ok();
    let age = |p: &PathBuf| p.metadata().and_then(|m| m.modified()).ok();
    // an older user copy is a leftover (nothing writes there any more): the installed shell runs itself
    if !real.exists() || real.canonicalize().ok() == me || age(&real) < std::env::current_exe().ok().as_ref().and_then(age) {
        return false;
    }
    let t = Instant::now();
    match quiet(&real).spawn() {
        Ok(mut child) => {
            log(&format!("loader: started {}", real.display()));
            let _ = child.wait();
            t.elapsed() > Duration::from_secs(3)
        }
        Err(e) => {
            log(&format!("loader: cannot start {}: {e}", real.display()));
            false
        }
    }
}
