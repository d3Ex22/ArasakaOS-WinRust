//! Opens a Settings page (`ms-settings:...`). The shell's protocol handler opens it directly while Windows' immersive shell
//! services run, with or without Explorer as the shell. Where activation fails (0x80040900) and no other process holds the
//! shell window: start Explorer for as long as Settings is open, then end it again, which keeps the RAM saving. ArasakaOS
//! never does: it starts ShellAppRuntime and asks again. Done on a background thread: it waits for processes, a hook or UI
//! thread must not. Shared by Win+I (reshell), the topbar's menus and arasaka-shell.
mod explorer;

pub use explorer::{
    ensure_explorer_shell, explorer_comes, explorer_lent, explorer_ready, explorer_shell, EXPLORER_WAIT,
    ensure_app_runtime, mark_autostart_done, replaces_explorer, wait_for_explorer,
};

use crate::proc;
use explorer::{
    ENROLL, LENT, SETTINGS, any_hung, explorer_tray, has_desktop, kill_hung, kill_stale, raise,
    settings_shell, shell_pid, showing, w, wait,
};
use std::{
    process::{Command, Stdio},
    thread::sleep,
    time::Duration,
};

/// Through the protocol handler, without explorer.exe in between: false when activation failed.
fn direct(uri: &str) -> bool {
    use windows_sys::Win32::{System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx}, UI::Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW}};
    let (verb, file) = (w("open"), w(uri));
    unsafe {
        CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let mut ei: SHELLEXECUTEINFOW = std::mem::zeroed();
        ei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        ei.fMask = SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC;
        ei.lpVerb = verb.as_ptr();
        ei.lpFile = file.as_ptr();
        ei.nShow = 1; // SW_SHOWNORMAL
        ShellExecuteExW(&mut ei) != 0
    }
}

/// Another process than Explorer or our desktop holds the shell window: an Explorer started then never becomes the shell,
/// it only opens a file window.
fn foreign_shell() -> bool {
    shell_pid().is_some_and(|p| !proc::pids("rust-explorer.exe").contains(&p) && !proc::pids("explorer.exe").contains(&p))
}

/// How often, and how far apart, a page is asked for again while ShellAppRuntime comes up.
const HOST_TRIES: u32 = 20;
const HOST_PAUSE: Duration = Duration::from_millis(500);

#[derive(Debug, PartialEq)]
enum Opened {
    Shown,
    Refused,
    /// Only Explorer as the shell can show the page.
    NeedsExplorer,
}

/// Asks for a page with `open`. Under ArasakaOS (`ours`) one that fails is asked for again after `host`, never through
/// Explorer.
fn open_page(ours: bool, mut open: impl FnMut() -> bool, host: impl FnOnce(), pause: Duration) -> Opened {
    if open() {
        return Opened::Shown;
    }
    if !ours {
        return Opened::NeedsExplorer;
    }
    host();
    let shown = (0..HOST_TRIES).any(|_| {
        sleep(pause);
        open()
    });
    if shown { Opened::Shown } else { Opened::Refused }
}

fn run(uri: &str) {
    kill_stale();
    // an Explorer still there runs the session's autostart: rs-shell starts the runtime after it
    let host = || if proc::shell_explorers().is_empty() { ensure_app_runtime() };
    match open_page(crate::arasaka::installed(), || direct(uri), host, HOST_PAUSE) {
        Opened::Shown => {
            wait(50, || !proc::pids(SETTINGS).is_empty());
            sleep(Duration::from_secs(1));
            raise();
        }
        Opened::Refused => crate::shell_log(&format!("{uri} not opened: Windows refused it with ShellAppRuntime as the host")),
        Opened::NeedsExplorer => through_explorer(uri),
    }
}

fn through_explorer(uri: &str) {
    let mut started = false;
    let mut lent = std::ptr::null_mut();
    if !settings_shell() && !foreign_shell() {
        lent = unsafe { windows_sys::Win32::System::Threading::CreateMutexW(std::ptr::null(), 0, w(LENT).as_ptr()) };
        // our desktop is a window of class Progman too: with it up Explorer thinks a shell exists and starts as a plain folder host
        proc::pids("rust-explorer.exe").into_iter().filter(|&p| has_desktop(p)).for_each(proc::kill);
        // a frame host left from an earlier Explorer stays tied to that dead shell: the Settings frame it hosts is cloaked for
        // good. Without a shell its windows are not on screen anyway; COM starts a fresh one for the new Explorer.
        proc::pids("ApplicationFrameHost.exe").into_iter().for_each(proc::kill);
        mark_autostart_done();
        let _ = proc::start_shell_explorer();
        wait(200, explorer_shell);
        // the shell window appears before the immersive shell services behind it are up
        wait(150, explorer_tray);
        sleep(Duration::from_secs(1));
        started = true;
    }
    // through explorer.exe: the page opens with the user's normal token even when this process is elevated
    // Explorer that never became the shell would take the address for a folder and show a file window (#328)
    for _ in 0..if settings_shell() { 2 } else { 0 } {
        let _ = Command::new(r"C:\Windows\explorer.exe").arg(uri).status();
        wait(80, || !proc::pids(SETTINGS).is_empty());
        // a cold start takes several seconds to make its window: raise it once it is there, not at a fixed moment
        wait(100, || proc::pids(SETTINGS).into_iter().any(showing));
        sleep(Duration::from_millis(300));
        raise();
        sleep(Duration::from_secs(3));
        raise();
        if !any_hung() {
            break;
        }
        kill_hung();
    }
    if started {
        // ends when Settings is closed, or when it hangs for good
        // the PIN / Windows Hello dialog is a process of its own hosted by Explorer's immersive shell, and Settings looks hung
        // while it waits on it: Explorer stays until both are gone (ending it under the dialog left it blank, #110)
        let (mut bad, mut shown, mut waited) = (0, false, 0);
        loop {
            let enrolling = !proc::pids(ENROLL).is_empty();
            // never on screen within a minute: it will not show any more (Explorer must not stay as the shell for good)
            if !enrolling && (bad >= 5 || proc::pids(SETTINGS).is_empty() || (!shown && waited >= 30)) {
                break;
            }
            sleep(Duration::from_secs(2));
            waited += 1;
            // closing Settings leaves its process suspended with the window cloaked: that counts as closed, but only once it
            // was on screen (while the blue splash shows, its window is still cloaked)
            let on_screen = proc::pids(SETTINGS).into_iter().any(showing);
            shown |= on_screen;
            bad = if !enrolling && (any_hung() || (shown && !on_screen)) { bad + 1 } else { 0 };
        }
        kill_stale();
        proc::kill_shell_explorers();
        let rx = rust_explorer_exe();
        if rx.is_file() && !proc::pids("rust-explorer.exe").into_iter().any(has_desktop) {
            // with the user's normal token: the bar runs elevated and calls this from its own process, and an elevated desktop
            // shuts out wallpaper apps (Wallpaper Engine, Lively): Windows refuses their 0x052C request for the window behind
            // the icons, sent from a normal process to an elevated one (UIPI, #840)
            let _ = crate::launch::executable_args(&rx, &["--desktop"]);
        }
    }
    if !lent.is_null() {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(lent) };
    }
}

pub(crate) fn rust_explorer_exe() -> std::path::PathBuf {
    std::path::PathBuf::from(crate::launch::program_files_dir()).join(r"rust-explorer\rust-explorer.exe")
}

#[derive(Debug, PartialEq, Eq)]
enum Own {
    Home,
    Page(&'static str),
}

/// The rust-settings target for an exact `ms-settings:` address (a bare `ms-settings:` is Win+I: the home grid).
/// Only these: any other address keeps going to Windows' own Settings.
fn own_page(uri: &str) -> Option<Own> {
    match uri.trim().to_ascii_lowercase().as_str() {
        "ms-settings:" => Some(Own::Home),
        "ms-settings:display" | "ms-settings:nightlight" => Some(Own::Page("display")),
        "ms-settings:sound" | "ms-settings:apps-volume" => Some(Own::Page("sound")),
        "ms-settings:personalization" | "ms-settings:colors" | "ms-settings:personalization-colors" | "ms-settings:themes" => Some(Own::Page("personalization")),
        "ms-settings:lockscreen" | "ms-settings:personalization-background" => Some(Own::Page("lockscreen")),
        "ms-settings:powersleep" | "ms-settings:storagesense" | "ms-settings:batterysaver" => Some(Own::Page("power")),
        "ms-settings:network" | "ms-settings:network-status" | "ms-settings:network-wifi" | "ms-settings:network-wifisettings" | "ms-settings:network-vpn" | "ms-settings:network-proxy" | "ms-settings:network-mobilehotspot" => Some(Own::Page("network")),
        "ms-settings:bluetooth" | "ms-settings:network-airplanemode" => Some(Own::Page("bluetooth")),
        "ms-settings:appsfeatures" => Some(Own::Page("apps")),
        "ms-settings:defaultapps" => Some(Own::Page("defaultapps")),
        "ms-settings:windowsupdate" => Some(Own::Page("update")),
        "ms-settings:about" => Some(Own::Page("about")),
        "ms-settings:shortcuts" | "ms-settings:keyboardshortcuts" => Some(Own::Page("shortcuts")),
        _ => None,
    }
}

/// rust-settings.exe where the installer puts it: Program Files is writable by administrators only (a user-writable
/// folder would let any program swap the exe that Win+I starts).
pub(crate) fn own_exe() -> Option<std::path::PathBuf> {
    let exe = std::path::PathBuf::from(crate::launch::program_files_dir()).join("rust-settings").join("rust-settings.exe");
    exe.is_file().then_some(exe)
}

/// `%APPDATA%\winrust-settings-native.txt`: when it exists, Win+I and every `ms-settings:` address open Windows' own
/// Settings instead of rust-settings (the bar's "Win+I opens" choice).
fn native_marker() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("winrust-settings-native.txt"))
}

/// True when Windows' own Settings is chosen over rust-settings.
pub fn native() -> bool {
    native_marker().is_some_and(|f| f.exists())
}

pub fn set_native(on: bool) {
    if let Some(f) = native_marker() {
        let _ = if on { std::fs::write(f, "1") } else { std::fs::remove_file(f) };
    }
}

/// The `ms-settings:` address of a rust-settings page: what "Open in Windows Settings" opens for it.
pub fn native_uri(page: &str) -> &'static str {
    match page {
        "display" => "ms-settings:display",
        "sound" => "ms-settings:sound",
        "power" => "ms-settings:powersleep",
        "network" => "ms-settings:network-status",
        "bluetooth" => "ms-settings:bluetooth",
        "apps" => "ms-settings:appsfeatures",
        "update" => "ms-settings:windowsupdate",
        "personalization" => "ms-settings:personalization",
        "lockscreen" => "ms-settings:lockscreen",
        "about" => "ms-settings:about",
        _ => "ms-settings:",
    }
}

/// A second call while the first still waits is harmless.
pub fn open(uri: &str) {
    open_with(uri, !native());
}

/// Windows' own Settings at `uri`, whatever the "Win+I opens" choice is.
pub fn open_native(uri: &str) {
    open_with(uri, false);
}

/// Dispatches an `ms-settings:` URI to `rust-settings.exe` via `launch` (passing no args for home, or `[page]`).
fn open_own_with(
    uri: &str,
    own: bool,
    exe: impl FnOnce() -> Option<std::path::PathBuf>,
    launch: impl FnOnce(&std::path::Path, &[&str]) -> bool,
) -> bool {
    let (true, Some(target)) = (own, own_page(uri)) else {
        return false;
    };
    let Some(exe) = exe() else {
        return false;
    };
    match target {
        Own::Home => launch(&exe, &[]),
        Own::Page(page) => launch(&exe, &[page]),
    }
}

fn open_with(uri: &str, own: bool) {
    // with the desktop user's normal token: topbar runs elevated, and an elevated rust-settings would skip UAC on
    // security changes, leak elevation to its children, and break drag-and-drop via UIPI (#2822)
    if open_own_with(uri, own, own_exe, crate::launch::executable_args) {
        return;
    }
    open_windows(uri);
}

/// Windows' own Settings, for what only they can do.
pub fn open_windows(uri: &str) {
    // run() ends the desktop, so the desktop cannot run it itself: it died half way, with a black screen left (#412)
    if has_desktop(std::process::id()) {
        if let Ok(me) = std::env::current_exe() {
            let _ = Command::new(me).args(["--settings", uri]).stdin(Stdio::null()).spawn();
            return;
        }
    }
    let uri = uri.to_string();
    let _ = std::thread::Builder::new().spawn(move || run(&uri)); // shortcut: dies with the host process, which is long-lived (reshell, topbar)
}

/// `rust-explorer --settings <address>`: the desktop's helper, lives until Settings is closed.
pub fn open_and_wait(uri: &str) {
    run(uri);
}

/// Windows Settings > Default apps > this app: where the user picks the app as the default for its file types.
/// `app` is the value name under HKLM\SOFTWARE\RegisteredApplications (a per-machine install). Windows lets only the
/// user change the default, so a program can only open this page. The name is escaped for the query string.
pub fn default_apps_uri(app: &str) -> String {
    let mut s = String::from("ms-settings:defaultapps?registeredAppMachine=");
    for b in app.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::{HOST_TRIES, Opened, Own, explorer::should_wait_for_explorer, open_own_with, open_page, own_page};
    use std::{
        cell::Cell,
        path::{Path, PathBuf},
        time::Duration,
    };

    #[test]
    fn arasaka_asks_again_and_never_needs_explorer() {
        let (asked, hosts) = (Cell::new(0), Cell::new(0));
        let ask = |ours, opens_at| {
            asked.set(0);
            hosts.set(0);
            let open = || {
                asked.set(asked.get() + 1);
                asked.get() == opens_at
            };
            let r = open_page(ours, open, || hosts.set(hosts.get() + 1), Duration::ZERO);
            (r, asked.get(), hosts.get())
        };
        assert_eq!(ask(true, 1), (Opened::Shown, 1, 0));
        assert_eq!(ask(true, 4), (Opened::Shown, 4, 1), "once the host is up");
        assert_eq!(ask(true, 0), (Opened::Refused, 1 + HOST_TRIES, 1), "given up, without Explorer");
        assert_eq!(ask(false, 0), (Opened::NeedsExplorer, 1, 0));
    }

    #[test]
    fn default_apps_page_escapes_the_registered_name() {
        assert_eq!(super::default_apps_uri("WinRust Notepad"), "ms-settings:defaultapps?registeredAppMachine=WinRust%20Notepad");
        assert_eq!(super::default_apps_uri("WinRust-1.0_x~"), "ms-settings:defaultapps?registeredAppMachine=WinRust-1.0_x~");
        assert_eq!(super::default_apps_uri("Блокнот"), "ms-settings:defaultapps?registeredAppMachine=%D0%91%D0%BB%D0%BE%D0%BA%D0%BD%D0%BE%D1%82");
        assert_eq!(super::default_apps_uri("A&B=C"), "ms-settings:defaultapps?registeredAppMachine=A%26B%3DC");
    }

    #[test]
    fn wait_for_explorer_honors_native_desktop_override() {
        // Explorer is not the configured Winlogon shell -> never wait.
        assert!(!should_wait_for_explorer(false, false, false));
        assert!(!should_wait_for_explorer(true, true, false));
        // Explorer stays the shell (ReplaceExplorer off) -> wait.
        assert!(should_wait_for_explorer(false, false, true));
        assert!(should_wait_for_explorer(false, true, true));
        // Explorer is being replaced (ReplaceExplorer on, NativeDesktop off) -> do not wait.
        assert!(!should_wait_for_explorer(true, false, true));
        // NativeDesktop = 1 overrides ReplaceExplorer = 1 -> must wait so topbar/rs-shell do not race Explorer.
        assert!(should_wait_for_explorer(true, true, true));
    }

    #[test]
    fn lent_marker_lives_as_long_as_its_handle() {
        use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::CreateMutexW};
        let h = unsafe { CreateMutexW(std::ptr::null(), 0, super::explorer::w(super::explorer::LENT).as_ptr()) };
        assert!(!h.is_null());
        assert!(super::explorer_lent());
        unsafe { CloseHandle(h) };
        assert!(!super::explorer_lent(), "gone with the last handle (no Settings page is open during the test)");
    }

    #[test]
    fn only_exact_addresses_go_to_rust_settings() {
        assert_eq!(own_page("ms-settings:"), Some(Own::Home));
        assert_eq!(own_page("  MS-Settings: "), Some(Own::Home));
        assert_eq!(own_page("ms-settings:display"), Some(Own::Page("display")));
        assert_eq!(own_page("MS-Settings:Sound"), Some(Own::Page("sound")));
        assert_eq!(own_page("ms-settings:themes"), Some(Own::Page("personalization")));
        assert_eq!(own_page("ms-settings:powersleep"), Some(Own::Page("power")));
        assert_eq!(own_page("ms-settings:network"), Some(Own::Page("network"))); // the Win+X menu, the bar's network icon
        assert_eq!(own_page("ms-settings:network-status"), Some(Own::Page("network")));
        assert_eq!(own_page("ms-settings:personalization-background"), Some(Own::Page("lockscreen"))); // one page holds both
        assert_eq!(own_page("ms-settings:defaultapps"), Some(Own::Page("defaultapps")));
        assert_eq!(own_page("ms-settings:defaultapps?registeredAppMachine=WinRust"), None, "one app's page: Windows only");
        assert_eq!(own_page("ms-settings:lockscreen"), Some(Own::Page("lockscreen")));
        assert_eq!(own_page("MS-Settings:LockScreen"), Some(Own::Page("lockscreen")));
        assert_eq!(own_page("ms-settings:network-wifi"), Some(Own::Page("network")));
        assert_eq!(own_page("ms-settings:bluetooth"), Some(Own::Page("bluetooth")));
        assert_eq!(own_page("ms-settings:network-mobilehotspot"), Some(Own::Page("network")));
        assert_eq!(own_page("ms-settings:windowsupdate"), Some(Own::Page("update")));
        assert_eq!(own_page("ms-settings:shortcuts"), Some(Own::Page("shortcuts")));
        assert_eq!(own_page("ms-settings:easeofaccess"), None);
        assert_eq!(own_page("ms-settings:sound; calc"), None);
    }

    #[test]
    fn every_own_page_has_a_windows_address_that_comes_back_to_it() {
        for page in ["display", "sound", "power", "network", "bluetooth", "apps", "update", "personalization", "lockscreen", "about"] {
            assert_eq!(own_page(super::native_uri(page)), Some(Own::Page(page)), "{page}");
        }
        assert_eq!(super::native_uri("nope"), "ms-settings:");
    }

    #[test]
    fn open_own_with_passes_expected_exe_and_args() {
        let fake = PathBuf::from(r"C:\Program Files\rust-settings\rust-settings.exe");
        let mut seen: Option<(PathBuf, Vec<String>)> = None;
        let ok = open_own_with("ms-settings:", true, || Some(fake.clone()), |exe: &Path, args: &[&str]| {
            seen = Some((exe.to_path_buf(), args.iter().map(|s| (*s).to_string()).collect()));
            true
        });
        assert!(ok);
        assert_eq!(seen, Some((fake.clone(), Vec::new())));

        seen = None;
        let ok = open_own_with("MS-Settings:Network-Wifi", true, || Some(fake.clone()), |exe: &Path, args: &[&str]| {
            seen = Some((exe.to_path_buf(), args.iter().map(|s| (*s).to_string()).collect()));
            true
        });
        assert!(ok);
        assert_eq!(seen, Some((fake.clone(), vec!["network".to_string()])));

        // launch failure propagates so open_with can fall back to Windows Settings
        let ok = open_own_with("ms-settings:display", true, || Some(fake.clone()), |exe: &Path, args: &[&str]| {
            assert_eq!(exe, fake.as_path());
            assert_eq!(args, &["display"]);
            false
        });
        assert!(!ok);
    }

    #[test]
    fn open_own_with_skips_launch_when_disabled_unmapped_or_missing() {
        let never_exe = || -> Option<PathBuf> { panic!("exe lookup should be skipped") };
        let never_launch = |_: &Path, _: &[&str]| -> bool { panic!("launch should be skipped") };
        assert!(!open_own_with("ms-settings:", false, never_exe, never_launch));
        assert!(!open_own_with("ms-settings:easeofaccess", true, never_exe, never_launch));
        assert!(!open_own_with("ms-settings:sound", true, || None, never_launch));
    }
}
