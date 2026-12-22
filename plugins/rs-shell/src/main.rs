#![windows_subsystem = "windows"]
// rs-shell              run as the user's shell: wallpaper, Run keys + Startup folders, arasaka-shell (restarted when it
//                       dies), explorer.exe as the fallback shell if arasaka-shell keeps dying
// rs-shell --enable     make it THIS user's shell (HKCU Winlogon\Shell; other users and the system are untouched)
// rs-shell --disable    back to the normal shell (deletes that one value)
// rs-shell --dry-run    print what it would start, change nothing
// rs-shell --overlay    run NEXT TO explorer.exe (it stays the shell): arasaka-shell + keep it alive. Started at logon by the "rs-overlay" scheduled task (HKCU Run as the fallback).
// Put it next to arasaka-shell.exe. Recovery from a black screen: Ctrl+Alt+Del -> Task Manager -> run explorer.exe,
// then `rs-shell --disable`; or sign in as another admin and run `reg delete` on the key printed by --enable.
// Also: Win+D = show desktop / bring the windows back (winrust-common), Win+E = file manager (RustyFiles or
// rust-explorer, as `file_manager` picks). arasaka-shell draws the desktop, so rust-explorer's --desktop is not started.
// shortcuts: Win+D only minimizes ordinary top-level windows (no per-monitor / virtual-desktop logic),
// Run/Startup entries are started through `cmd /c start` (Task Manager's disabled list in StartupApproved is honoured; no
// RunOnce, no startup-delay rules), the bar's "open" still shells out to explorer.exe for /select; upgrade when those matter.
use std::{os::windows::process::CommandExt, path::PathBuf, process::Command, ptr, thread, time::{Duration, Instant}};
use windows_sys::{core::BOOL, Win32::{Foundation::{HWND, LPARAM, RECT}, UI::{Input::KeyboardAndMouse::{MOD_NOREPEAT, MOD_WIN, RegisterHotKey}, WindowsAndMessaging::*}}};
use winrust_common::{reg, shell_log as log};

const WINLOGON: &str = r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon";
const NO_WINDOW: u32 = 0x0800_0000;
/// The bar and desktop this shell runs.
const BAR: &str = "arasaka-shell.exe";
/// A Command with null std handles and no console window. The shell has no valid std handles, and spawn() inheriting
/// them fails with "The handle is invalid" (this broke every start the first time); a console program it starts (reshell)
/// would flash a console at sign-in.
fn quiet(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).creation_flags(NO_WINDOW);
    c
}

fn reg(args: &[&str]) -> Option<String> {
    let o = Command::new("reg").args(args).creation_flags(NO_WINDOW).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

type Values = [(String, u32, Vec<u8>)];

/// (value name, command) pairs of a Run key's values (`reg::values`); empty commands are left out.
fn parse_run_named(vals: &Values) -> Vec<(String, String)> {
    vals.iter().filter_map(|(n, ty, b)| Some((n.clone(), reg::text(*ty, b)?.trim().to_string())).filter(|(_, v)| !v.is_empty())).collect()
}

/// Names (lowercase) the user turned off in Task Manager's Startup tab: under StartupApproved each entry is a
/// REG_BINARY whose first byte is even when enabled (02, 06) and odd when disabled (03, 07). Explorer skips those.
fn parse_disabled(vals: &Values) -> std::collections::HashSet<String> {
    vals.iter().filter(|(_, ty, b)| *ty == 3 && b.first().is_some_and(|f| f & 1 == 1)).map(|(n, _, _)| n.to_lowercase()).collect()
}

const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

/// The exe a Run command line points at, %VARS% expanded; None when it is not an .exe we can tell apart (scripts, URIs).
fn exe_path(cmd: &str) -> Option<String> {
    let mut c = cmd.trim().to_string();
    while let Some(a) = c.find('%') {
        let b = c[a + 1..].find('%')?;
        let val = std::env::var(&c[a + 1..a + 1 + b]).ok()?;
        c = format!("{}{}{}", &c[..a], val, &c[a + b + 2..]);
    }
    let path = match c.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?.to_string(),
        None => c[..c.to_ascii_lowercase().find(".exe")? + 4].to_string(),
    };
    path.to_lowercase().ends_with(".exe").then_some(path)
}

/// Everything the shell should start at logon (commands for `cmd /c start ""`).
fn autostart() -> Vec<String> {
    let mut v = vec![];
    let off = |key: String| parse_disabled(&reg::values(&key));
    // each Run key with the StartupApproved list Task Manager keeps for it; 32-bit programs register under WOW6432Node
    let runs = [
        (r"HKLM\Software\Microsoft\Windows\CurrentVersion\Run", format!(r"HKLM\{APPROVED}\Run")),
        (r"HKLM\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run", format!(r"HKLM\{APPROVED}\Run32")),
        (r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", format!(r"HKCU\{APPROVED}\Run")),
    ];
    for (key, approved) in runs {
        let disabled = off(approved);
        v.extend(parse_run_named(&reg::values(key)).into_iter().filter(|(n, _)| !disabled.contains(&n.to_lowercase())).map(|(_, c)| c));
    }
    let dirs = [
        (std::env::var("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\Startup")), format!(r"HKCU\{APPROVED}\StartupFolder")),
        (std::env::var("ProgramData").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\StartUp")), format!(r"HKLM\{APPROVED}\StartupFolder")),
    ];
    for (d, approved) in dirs {
        let Ok(d) = d else { continue };
        let disabled = off(approved); // Startup folder items are listed by file name
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name == "desktop.ini" || disabled.contains(&name) { continue; }
            v.push(format!("\"{}\"", e.path().display()));
        }
    }
    // the same program in the 64- and 32-bit keys starts once
    let mut seen = std::collections::HashSet::new();
    v.retain(|c| seen.insert(c.to_lowercase()));
    v.retain(|c| !c.to_lowercase().contains("rs-shell")); // never start ourselves twice
    // topbar's own helper (reshell) is started from our folder below, not from the Run entry that points into Program Files
    v.retain(|c| !c.to_lowercase().contains(r"\topbar\"));
    // a Run entry whose exe is gone is skipped silently by explorer; `cmd /c start` would pop an error dialog (Rave did)
    v.retain(|c| exe_path(c).is_none_or(|p| std::path::Path::new(&p).exists()));
    v
}

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

fn dir() -> PathBuf { std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())).unwrap_or_default() }

/// An exe next to us, else the one the topbar plugin installed (the rust-explorer plugin keeps only its own files in its folder).
fn find_exe(name: &str) -> PathBuf {
    let own = dir().join(name);
    if own.exists() { return own; }
    PathBuf::from(std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into())).join("topbar").join(name)
}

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
fn bar_window() -> (HWND, bool) {
    let h = window_of("ArasakaBar", &find_exe(BAR));
    (h, !h.is_null() && unsafe { IsHungAppWindow(h) } != 0)
}

/// A bar window that answers.
fn bar_up() -> bool {
    let (h, hung) = bar_window();
    !h.is_null() && !hung
}

/// How long the bar may stay hung before it is ended: a GPU driver reset freezes it for ~25 s, and Windows only reports
/// a window as hung after it ignored messages for 5 s.
const HUNG_LIMIT: Duration = Duration::from_secs(30);

/// Watchdog view of the bar: down when its window is gone or has been hung for `HUNG_LIMIT` in a row. `hung_since`
/// carries when the current hang was first seen.
fn bar_down(window: bool, hung: bool, hung_since: &mut Option<Instant>, now: Instant) -> bool {
    if !window || !hung {
        *hung_since = None;
        return !window;
    }
    now.duration_since(*hung_since.get_or_insert(now)) >= HUNG_LIMIT
}

/// Ends a hung bar and waits for it to exit: alive, it holds the single-instance lock and every new bar quits at once.
fn end_hung_bar() {
    use windows_sys::Win32::{Foundation::{CloseHandle, WAIT_OBJECT_0}, System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject}};
    let (h, hung) = bar_window();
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

/// Starts a new bar in place of a dead or hung one.
fn restart_bar() -> bool {
    end_hung_bar();
    quiet(find_exe(BAR)).spawn().is_ok()
}

/// Restart bookkeeping shared by both watchdogs: a bar that stayed up 2 minutes since its last start resets the count.
/// True when it has been restarted more than 3 times in a row: it will not stay up.
fn too_many_starts(starts: &mut u32, last: &mut Instant, now: Instant) -> bool {
    if now.duration_since(*last) > Duration::from_secs(120) { *starts = 0; }
    *starts += 1;
    *last = now;
    *starts > 3
}

/// Whether the session goes back to Explorer: the bar will not stay up, and none answers at this moment.
fn hand_over(too_many: bool, restart: impl FnOnce() -> bool, up: impl FnOnce() -> bool) -> bool {
    (too_many || !restart()) && !up()
}

fn desk_up() -> bool { !window_of("ArasakaDesk", &find_exe(BAR)).is_null() }

/// Explorer is not the shell, so the dialogs it normally places (Windows' "How do you want to open this file?" chooser,
/// Properties, ...) can be created at (0,0) or off the monitor and get clipped (#191). Pull a shown top-level window back
/// inside its monitor when it sticks out. Small windows only, so a maximized or full-screen one is never touched.
unsafe fn keep_inside(h: HWND) {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL};
    unsafe {
        if h.is_null() || IsWindowVisible(h) == 0 || IsIconic(h) != 0 || IsZoomed(h) != 0 { return; }
        if GetAncestor(h, GA_ROOT) != h { return; } // top-level only: a child's rectangle is relative to its parent
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRect(h, &mut r) == 0 || r.right <= r.left || r.bottom <= r.top { return; }
        // not on any monitor at all = parked there on purpose; a tool or no-activate window (bars, popups sliding in) is no dialog
        if MonitorFromWindow(h, MONITOR_DEFAULTTONULL).is_null() { return; }
        if GetWindowLongW(h, GWL_EXSTYLE) as u32 & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0 { return; }
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 { return; }
        let a = mi.rcWork;
        if r.right - r.left > a.right - a.left || r.bottom - r.top > a.bottom - a.top { return; } // bigger than the screen: not a stray dialog
        let x = r.left.min(a.right - (r.right - r.left)).max(a.left);
        let y = r.top.min(a.bottom - (r.bottom - r.top)).max(a.top);
        if (x, y) != (r.left, r.top) {
            SetWindowPos(h, ptr::null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

/// Keeps stray dialogs on screen for sessions without Explorer. A WinEvent hook, not a poll: nothing runs until a window
/// shows, and only that window is looked at. Installed on its own thread, which pumps the messages the hook needs.
fn watch_stray_windows() {
    use windows_sys::Win32::UI::Accessibility::SetWinEventHook;
    unsafe extern "system" fn on_show(_hook: *mut std::ffi::c_void, _event: u32, h: HWND, id_object: i32, id_child: i32, _thread: u32, _time: u32) {
        if id_object == OBJID_WINDOW && id_child == CHILDID_SELF as i32 { unsafe { keep_inside(h) }; }
    }
    thread::spawn(|| unsafe {
        SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, ptr::null_mut(), Some(on_show), 0, 0, WINEVENT_OUTOFCONTEXT);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, ptr::null_mut(), 0, 0) > 0 { TranslateMessage(&m); DispatchMessageW(&m); }
    });
}

/// A minimized window left on screen (or minimized before the hide setting was applied) shows as a caption stub on
/// the desktop: park it where Windows itself parks hidden minimized windows.
unsafe extern "system" fn park(h: HWND, _: LPARAM) -> BOOL {
    unsafe {
        if IsWindowVisible(h) != 0 && IsIconic(h) != 0 {
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(h, &mut r);
            if r.left > -30000 { SetWindowPos(h, ptr::null_mut(), -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE); }
        }
        1
    }
}

/// HKCU\Control Panel\Desktop\WallPaper through the registry API: `reg query` prints in the OEM code page, which garbled
/// non-ASCII paths (a Cyrillic user name), and REG_EXPAND_SZ came back unexpanded.
/// Shell mode only: without explorer's transcoder the system desktop paints only BMP. Next to Explorer (`--overlay`) the
/// system wallpaper is never touched: Explorer shows the original itself.
fn set_wallpaper() {
    let Some(path) = winrust_common::wallpaper::bmp(false) else { return };
    unsafe { SystemParametersInfoW(0x14, 0, wide(&path.to_string_lossy()).as_ptr() as _, 0) }; // SPI_SETDESKWALLPAPER
}

fn run_shell() {
    log("start");
    start_app_runtime();
    watch_stray_windows(); // Explorer is gone here: keep its dialogs (the "open this file" chooser) on screen (#191)
    // without explorer a minimized window is drawn as a little caption stub on the desktop (apps started with
    // --minimized left grey rectangles over the icons): hide them, the bar lists the windows anyway
    let mut mm = MINIMIZEDMETRICS { cbSize: size_of::<MINIMIZEDMETRICS>() as u32, iWidth: 0, iHorzGap: 0, iVertGap: 0, iArrange: ARW_HIDE };
    unsafe { SystemParametersInfoW(SPI_SETMINIMIZEDMETRICS, mm.cbSize, &mut mm as *mut _ as _, 0) };
    // the desktop is blank without explorer: repaint the user's wallpaper (again below, once the session has settled)
    thread::spawn(set_wallpaper); // the first conversion takes a second or two; do not hold up autostart
    let list = autostart();
    log(&format!("autostart: {} entries", list.len()));
    list.iter().for_each(|c| launch(c));
    thread::sleep(Duration::from_secs(4)); // the bar may already have been started by its own Run entry
    set_wallpaper();
    // no bar yet (its logon task is gone in user mode): start it and its hotkey helper from our folder, with our normal rights
    if !bar_up() { log(&format!("bar spawn -> {:?}", quiet(find_exe(BAR)).spawn().map(|_| ()))); }
    let hotkeys = find_exe("reshell.exe"); // lives in topbar's folder, not ours
    if hotkeys.exists() { log(&format!("reshell spawn -> {:?}", quiet(&hotkeys).spawn().map(|_| ()))); }
    // the supervisor runs on its own thread; this one owns the hotkeys (RegisterHotKey needs the thread's message loop)
    thread::spawn(supervise);
    hotkey_loop();
}

/// Win+D (show desktop) and Win+E (file manager) for sessions where Explorer is not the shell. Never returns.
fn hotkey_loop() {
    unsafe {
        RegisterHotKey(ptr::null_mut(), 1, MOD_WIN | MOD_NOREPEAT, 'D' as u32);
        RegisterHotKey(ptr::null_mut(), 2, MOD_WIN | MOD_NOREPEAT, 'E' as u32);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, ptr::null_mut(), 0, 0) > 0 {
            match (m.message == WM_HOTKEY).then_some(m.wParam) {
                Some(1) => winrust_common::desktop::toggle(),
                Some(2) => open_files(),
                _ => {}
            }
        }
    }
}

/// Win+E: RustyFiles when it is the file manager, else rust-explorer; never Explorer, which is not the shell here.
fn open_files() {
    if !winrust_common::rustyfiles::open_home() && let Some(fm) = winrust_common::file_manager() {
        let _ = quiet(fm).spawn();
    }
}

/// Keeps the bar alive; if it will not stay up, hands the session to explorer.exe and ends the shell.
fn supervise() {
    let (mut starts, mut since, mut misses, mut hung_since) = (0, Instant::now(), 0, None);
    loop {
        unsafe { EnumWindows(Some(park), 0) };
        let (h, hung) = bar_window();
        if bar_down(!h.is_null(), hung, &mut hung_since, Instant::now()) { misses += 1; } else { misses = 0; }
        if misses >= 6 { // ~6 s: the loop ticks every second now
            if hand_over(too_many_starts(&mut starts, &mut since, Instant::now()), restart_bar, bar_up) {
                // the bar will not stay up: hand the session to explorer so the user is never left with nothing
                if quiet("explorer.exe").spawn().is_ok() { std::process::exit(0); }
                starts = 0;
            }
            misses = 0;
        }
        thread::sleep(Duration::from_secs(1));
    }
}

/// `rs-shell --overlay`: runs next to explorer.exe, which stays the real shell (Win+D / Win+E / wallpaper / Run keys are
/// its job). Starts arasaka-shell on top of it and keeps it alive. Started from the user's
/// Run key, so it can live in a folder the user owns (Windows stopped starting our own shell at logon).
/// The rust-explorer plugin's "replace Explorer" switch (HKCU\Software\rs-shell\ReplaceExplorer = 1).
fn replace_on() -> bool {
    winrust_common::reg::get_dword(r"HKCU\Software\rs-shell", "ReplaceExplorer") == Some(1)
}

/// Wallpaper/desktop organisers need Explorer's actual shell, not a second Progman
/// painted over it. NativeDesktop overrides replacement AND suppresses our desktop.
/// Keeping Explorer alive alone would still leave two competing desktop surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DesktopPolicy {
    replace: bool,
    custom_desktop: bool,
}

impl DesktopPolicy {
    fn new(replace: bool, native: bool) -> Self {
        Self { replace: replace && !native, custom_desktop: !native }
    }
}

/// Ends the Explorer that runs as the shell (started without arguments). Folder windows (started with a path) and the COM
/// host (`/factory ... -Embedding`) are other explorer.exe processes and keep running.
fn kill_shell_explorer() -> bool {
    let n = winrust_common::proc::kill_shell_explorers();
    log(&format!("explorer shell stopped: {n}"));
    n > 0
}

/// How long after the overlay starts Explorer may be ended even without the markers below: newer Windows builds (26300)
/// no longer write them, and the overlay then waited forever. Explorer gets through the autostart well within this.
const AUTOSTART_GRACE: Duration = Duration::from_secs(90);

/// How long Explorer must have started no new program before it may go. It starts the autostart one program at a time,
/// about a second apart (up to 4 s between the Run keys and the Startup folder on a Windows 10 PC).
const AUTOSTART_QUIET: Duration = Duration::from_secs(8);

/// True once Explorer has begun this session's Run keys and Startup folder. The overlay starts at logon (a scheduled task),
/// before Explorer gets to them: ending Explorer earlier would lose the user's autostart apps. Explorer writes each marker
/// just before its pass, not after it (StartupHasBeenRun 30 ms before the first Startup folder app), so a marker alone
/// does not mean the programs are running: `may_end_explorer` also waits until Explorer stops starting new ones.
fn startup_run() -> bool {
    let k = format!(r"HKCU\{}", session_info());
    // read in place: this runs every 3 s during logon (it started two reg.exe processes each time)
    ["RunStuffHasBeenRun", "StartupHasBeenRun"].iter().all(|n| winrust_common::reg::exists(&format!(r"{k}\{n}"), None))
}

fn session_info() -> String {
    let mut sid = 0;
    unsafe { windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(std::process::id(), &mut sid) };
    format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{sid}")
}

fn launch(c: &str) {
    let r = quiet("cmd").raw_arg(format!("/c start \"\" {c}")).creation_flags(NO_WINDOW).spawn();
    log(&format!("start {c} -> {:?}", r.map(|_| ())));
}

/// What Explorer's autostart should leave running: the exe names (lowercase) of the entries we can recognise, and how many
/// we cannot (Startup folder shortcuts, scripts, URIs).
fn expected_autostart(list: &[String]) -> (Vec<String>, usize) {
    // Script hosts and command shells run their script and quit at once: waiting for them to stay up would hold Explorer
    // until the grace time when Explorer writes no session markers.
    let transient = |name: &str| matches!(name, "wscript.exe" | "cscript.exe" | "mshta.exe" | "cmd.exe" | "powershell.exe" | "pwsh.exe");
    let exes: Vec<String> = list
        .iter()
        .filter_map(|c| {
            // Squirrel apps (Discord, Slack...) autostart as `Update.exe --processStart "App.exe"`: Update.exe quits at once,
            // the app is what keeps running
            let lc = c.to_lowercase();
            let name = if let Some(i) = lc.find("--processstart") {
                let app = c[i + "--processstart".len()..].trim_start().trim_start_matches('"');
                app.split(['"', ' ']).next().filter(|a| a.to_lowercase().ends_with(".exe")).map(str::to_lowercase)
            } else {
                exe_path(c).and_then(|p| std::path::Path::new(&p).file_name().map(|n| n.to_string_lossy().to_lowercase()))
            }?;
            (!transient(&name)).then_some(name)
        })
        .collect();
    let untracked = list.len() - exes.len();
    (exes, untracked)
}

/// The expected exes that are not running yet.
fn missing_autostart<'a>(expected: &'a [String], running: &[(u32, String)]) -> Vec<&'a str> {
    expected.iter().filter(|e| !running.iter().any(|(_, n)| n.eq_ignore_ascii_case(e))).map(String::as_str).collect()
}

/// Explorer may go once it has started the autostart: its markers say so (older builds), or every program we expect is
/// running and Explorer had its startup delay (~10 s; 30 s when there are entries we cannot watch, such as Startup
/// folder shortcuts, which it runs in the same pass), or the grace time ran out (an app that starts and quits at once).
/// In every case Explorer must have started nothing new for `quiet`: ending it in the middle of a pass loses the rest (#159).
fn may_end_explorer(markers: bool, since_start: Duration, all_running: bool, untracked: usize, quiet: Duration) -> bool {
    let settle = Duration::from_secs(if untracked > 0 { 30 } else { 15 });
    quiet >= AUTOSTART_QUIET && (markers || since_start >= AUTOSTART_GRACE || (all_running && since_start >= settle))
}

/// Whether Explorer never got to the Run keys, so that we start what is not running ourselves. Only at sign-in, when
/// there was an Explorer to end: a later start (after an update) must not reopen closed programs. Not when Explorer
/// started anything: newer builds write no markers, and an entry that quit or handed over to another process would
/// open again.
fn relaunch_autostart(ended: bool, markers: bool, ran: bool) -> bool {
    ended && !markers && !ran
}

/// When Explorer last started a program: `kids` are its children now, `seen` the ones of the last look. Returns the
/// new `last` (now if a child is new) and keeps `kids` as the next `seen`.
fn last_start(seen: &mut Vec<u32>, kids: Vec<u32>, last: Instant, now: Instant) -> Instant {
    let new = kids.iter().any(|k| !seen.contains(k));
    *seen = kids;
    if new { now } else { last }
}

/// Store apps (Calculator) need the immersive shell services Explorer hosted: without them activation fails with "Class not
/// registered" or a hidden window (#242). ShellAppRuntime provides them without an Explorer shell. Once, after Explorer is gone.
fn start_app_runtime() {
    if unsafe { !GetShellWindow().is_null() } { return; }
    // without the marker ShellAppRuntime runs the Run keys itself, including the entries turned off in Task Manager
    winrust_common::settings::mark_autostart_done(); // whoever calls this has run the autostart
    let Some(root) = std::env::var_os("SystemRoot") else { return };
    let runtime = PathBuf::from(root).join(r"System32\ShellAppRuntime.exe");
    if !runtime.exists() || winrust_common::proc::list().iter().any(|(_, n)| n.eq_ignore_ascii_case("ShellAppRuntime.exe")) { return; }
    log(&format!("ShellAppRuntime spawn -> {:?}", quiet(runtime).spawn().map(|p| p.id())));
}

/// Gives the user Explorer back (with a normal, not elevated, token: the shell must never run elevated).
fn start_shell_explorer() -> bool {
    let r = winrust_common::proc::start_shell_explorer();
    log(&format!("explorer shell started -> {:?}", r.as_ref().map(|_| ())));
    r.is_ok()
}

/// Use the same desktop-session launcher as other WinRust programs: inheriting
/// an elevated overlay's token can break packaged shell experiences.
fn start_native_explorer() {
    let started = winrust_common::launch::program(r"C:\Windows\explorer.exe");
    log(&format!("native explorer start requested: {started}"));
}

fn overlay() {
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

/// Keeps the bar alive. With `replace` it also ends the shell Explorer once the bar and the desktop are up, and gives it
/// back (so the user is never left without a shell) if the bar will not stay up.
fn overlay_watch(policy: DesktopPolicy) {
    let replace = policy.replace;
    let mut native_retry = Instant::now();
    let (mut starts, mut since, mut misses, mut stable, mut killed, mut runtime, mut hung_since) = (0, Instant::now(), 0, 0, false, false, None);
    let began = Instant::now();
    // newer builds write no markers: watch for the autostart programs themselves instead of always waiting the full grace
    let (expected, untracked) = if replace { expected_autostart(&autostart()) } else { (vec![], 0) };
    if replace { log(&format!("autostart to wait for: {} exe(s) {:?}, {} other entr(ies)", expected.len(), expected, untracked)); }
    // what the shell Explorer has started so far, and when it last started something (Startup folder shortcuts and Store
    // apps' startup tasks are its children too, even though we cannot name them in advance)
    let (mut kids, mut last, mut ran) = (vec![], began, false);
    loop {
        thread::sleep(Duration::from_secs(3));
        if !policy.custom_desktop && native_retry.elapsed() >= Duration::from_secs(15) {
            native_retry = Instant::now();
            if winrust_common::proc::shell_explorers().is_empty() { start_native_explorer(); }
        }
        if replace && !killed {
            // both our surfaces must be on screen before the system's one goes away
            stable = if bar_up() && desk_up() { stable + 1 } else { 0 };
            let missing = missing_autostart(&expected, &winrust_common::proc::list());
            last = last_start(&mut kids, winrust_common::proc::children(&winrust_common::proc::shell_explorers()), last, Instant::now());
            ran |= !kids.is_empty();
            if stable >= 3 && may_end_explorer(startup_run(), began.elapsed(), missing.is_empty(), untracked, last.elapsed()) {
                log(&format!("autostart done (markers: {}, after {} s, last start {} s ago, not running: {:?})", startup_run(), began.elapsed().as_secs(), last.elapsed().as_secs(), missing));
                let ended = kill_shell_explorer();
                killed = true;
                // shortcut: entries without a recognisable exe are skipped here (could start twice); track them when one is missed
                if relaunch_autostart(ended, startup_run(), ran) {
                    let running = winrust_common::proc::list();
                    for c in autostart() {
                        let (exe, _) = expected_autostart(std::slice::from_ref(&c));
                        if !exe.is_empty() && !missing_autostart(&exe, &running).is_empty() { launch(&c); }
                    }
                }
            }
        }
        // once we ended Explorer and its shell window is really gone (TerminateProcess is asynchronous). Started earlier,
        // while Explorer has not made its desktop yet, ShellAppRuntime runs the autostart itself and ignores the Startup
        // apps the user turned off.
        if replace && killed && !runtime && unsafe { GetShellWindow().is_null() } {
            start_app_runtime();
            runtime = true;
        }
        let (h, hung) = bar_window();
        if !bar_down(!h.is_null(), hung, &mut hung_since, Instant::now()) { misses = 0; continue; }
        misses += 1;
        if misses < 2 { continue; }
        // a crash now and then over the days is no reason to give up: only a bar that keeps dying is
        if hand_over(too_many_starts(&mut starts, &mut since, Instant::now()), restart_bar, bar_up) {
            // the bar will not stay up: give Explorer back if we ended it, and stop
            if !replace || start_shell_explorer() {
                log("overlay: bar keeps dying, system shell restored");
                return;
            }
            // no Explorer either: the bar is the only shell left to try
            starts = 0;
        }
        misses = 0;
    }
}

/// Windows will not start a shell from a folder the user can write to (a boot from %LOCALAPPDATA% fell back to explorer),
/// so the copy in Program Files is only a loader: it runs the real rs-shell from %LOCALAPPDATA%\plugin-launcher\bin, which
/// can be updated without admin. true = the user-folder shell took over (the loader must not run the shell logic as well).
/// A missing copy or one that dies within 3 s (it started nothing yet) leaves false: the loader then does the job itself.
fn bootstrap() -> bool {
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

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    // a window program, so that Windows opens no console at sign-in: the commands below print to the caller's
    if !a.is_empty() && a[0] != "--overlay" {
        unsafe { windows_sys::Win32::System::Console::AttachConsole(windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS) };
    }
    let code = match a.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] => { if !bootstrap() { run_shell(); } 0 }
        ["--overlay"] => { overlay(); 0 }
        ["--dry-run"] => {
            println!("desktop policy: {:?}", DesktopPolicy::new(replace_on(), reg::get_dword(r"HKCU\Software\rs-shell", "NativeDesktop") == Some(1)));
            println!("wallpaper: {:?}", reg::get_text(r"HKCU\Control Panel\Desktop", "WallPaper"));
            autostart().iter().for_each(|c| println!("autostart: {c}"));
            println!("bar: {} ({})", find_exe(BAR).display(), if find_exe(BAR).exists() { "found" } else { "MISSING" });
            println!("explorer ran this session's autostart: {}", startup_run());
            0
        }
        ["--enable"] => {
            let exe = std::env::current_exe().unwrap_or_default();
            if !find_exe(BAR).exists() {
                eprintln!("refusing: {BAR} is not next to {} (no bar = no way to launch anything)", exe.display());
                1
            } else if reg(&["add", WINLOGON, "/v", "Shell", "/t", "REG_SZ", "/d", &exe.to_string_lossy(), "/f"]).is_some() {
                println!("done: you get rs-shell instead of explorer at the next sign-in.\nundo: rs-shell --disable   (or: reg delete \"{WINLOGON}\" /v Shell /f)");
                0
            } else { eprintln!("reg add failed"); 1 }
        }
        ["--disable"] => {
            // deleting a value that is not there is fine too
            let _ = reg(&["delete", WINLOGON, "/v", "Shell", "/f"]);
            println!("done: normal shell at the next sign-in");
            0
        }
        _ => { eprintln!("usage: rs-shell [--enable | --disable | --dry-run]"); 2 }
    };
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    #[test]
    fn native_desktop_overrides_replacement_and_prevents_desktop_respawn() {
        use super::DesktopPolicy;
        for replace in [false, true] {
            assert_eq!(DesktopPolicy::new(replace, true), DesktopPolicy { replace: false, custom_desktop: false });
        }
        assert_eq!(DesktopPolicy::new(true, false), DesktopPolicy { replace: true, custom_desktop: true });
        assert_eq!(DesktopPolicy::new(false, false), DesktopPolicy { replace: false, custom_desktop: true });
    }
    use super::{exe_path, may_end_explorer};
    use std::time::Duration;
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
        let h = unsafe { super::CreateWindowExW(0, class.as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null()) };
        assert!(!h.is_null());
        assert_eq!(super::window_of("Static", &std::env::current_exe().unwrap()), h);
        assert!(super::window_of("Static", std::path::Path::new(r"C:\elsewhere\arasaka-shell.exe")).is_null());
        unsafe { super::DestroyWindow(h) };
    }
    #[test]
    fn an_exe_renamed_by_an_update_is_still_ours() {
        let exe = r"C:\Apps\arasaka-shell.exe";
        assert!(super::same_exe(r"c:\apps\Arasaka-Shell.exe", exe));
        assert!(super::same_exe(r"C:\Apps\arasaka-shell.exe.80ce85f5.old", exe));
        assert!(!super::same_exe(r"C:\Apps\arasaka-shell.exe2", exe));
        assert!(!super::same_exe(r"C:\Bench\arasaka-shell.exe", exe));
    }
    #[test]
    fn explorer_comes_back_only_with_no_bar_answering() {
        use super::hand_over;
        assert!(hand_over(true, || panic!("no restart past the limit"), || false));
        assert!(hand_over(false, || false, || false));
        assert!(!hand_over(true, || false, || true));
        assert!(!hand_over(false, || false, || true));
        assert!(!hand_over(false, || true, || false));
    }
    #[test]
    fn gives_up_on_a_bar_that_keeps_failing() {
        let t0 = std::time::Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let (mut starts, mut last) = (0, t0);
        // a hung bar ended every ~40 s: the 4th restart in a row gives up
        assert!(!super::too_many_starts(&mut starts, &mut last, at(40)));
        assert!(!super::too_many_starts(&mut starts, &mut last, at(80)));
        assert!(!super::too_many_starts(&mut starts, &mut last, at(120)));
        assert!(super::too_many_starts(&mut starts, &mut last, at(160)));
        // a bar that stayed up more than 2 minutes starts a new count
        let (mut starts, mut last) = (3, t0);
        assert!(!super::too_many_starts(&mut starts, &mut last, at(121)));
    }
    #[test]
    fn autostart_is_started_again_only_when_explorer_started_nothing() {
        assert!(super::relaunch_autostart(true, false, false));
        assert!(!super::relaunch_autostart(true, false, true), "an entry that quit must not open again");
        assert!(!super::relaunch_autostart(true, true, false));
        assert!(!super::relaunch_autostart(false, false, false), "no Explorer was ended: not at sign-in");
    }

    #[test]
    fn ends_explorer_on_markers_or_after_grace() {
        let (s, q) = (Duration::from_secs, Duration::from_secs(8)); // q: Explorer has started nothing new for 8 s
        assert!(may_end_explorer(true, s(9), false, 0, q));
        assert!(!may_end_explorer(false, s(30), false, 0, q)); // something still missing
        assert!(may_end_explorer(false, s(90), false, 3, q)); // grace over, whatever is missing
        // everything we watch is running: after Explorer's startup delay, longer with shortcuts we cannot watch
        assert!(!may_end_explorer(false, s(9), true, 0, q));
        assert!(may_end_explorer(false, s(15), true, 0, q));
        assert!(!may_end_explorer(false, s(20), true, 1, q));
        assert!(may_end_explorer(false, s(30), true, 1, q));
    }
    #[test]
    fn waits_while_explorer_still_starts_programs() {
        // #159: the markers are written before Explorer starts the programs; ending it then lost the rest of the pass
        let recent = Duration::from_secs(2);
        assert!(!may_end_explorer(true, Duration::from_secs(20), true, 0, recent));
        assert!(!may_end_explorer(false, Duration::from_secs(90), false, 0, recent));
        assert!(!may_end_explorer(false, Duration::from_secs(30), true, 1, recent));
    }
    #[test]
    fn notices_each_program_explorer_starts() {
        let t0 = std::time::Instant::now();
        let (t1, t2, t3) = (t0 + Duration::from_secs(3), t0 + Duration::from_secs(6), t0 + Duration::from_secs(9));
        let mut seen = vec![];
        assert_eq!(super::last_start(&mut seen, vec![10, 11], t0, t1), t1); // the first look: everything is new
        assert_eq!(super::last_start(&mut seen, vec![10, 11], t1, t2), t1); // nothing new
        assert_eq!(super::last_start(&mut seen, vec![11], t1, t2), t1); // one quit: still nothing new
        assert_eq!(super::last_start(&mut seen, vec![11, 12], t1, t3), t3); // a new one
    }
    #[test]
    fn watches_the_autostart_exes() {
        let list = [r#""C:\a b\Steam.exe" -silent"#.to_string(), r"C:\d\y.exe /background".to_string(), r#""C:\Users\u\Startup\x.lnk""#.to_string()];
        let (exes, untracked) = super::expected_autostart(&list);
        assert_eq!((exes.clone(), untracked), (vec!["steam.exe".to_string(), "y.exe".to_string()], 1));
        let running = [(1, "STEAM.EXE".to_string()), (2, "explorer.exe".to_string())];
        assert_eq!(super::missing_autostart(&exes, &running), ["y.exe"]);
        assert!(super::missing_autostart(&exes, &[(1, "steam.exe".into()), (3, "y.exe".into())]).is_empty());
        // Squirrel: the app it starts, not Update.exe
        let sq = [r#"C:\Users\u\AppData\Local\Discord\Update.exe --processStart Discord.exe"#.to_string(), r#""C:\S\Update.exe" --processStart "slack.exe" --process-start-args "--startup""#.to_string()];
        assert_eq!(super::expected_autostart(&sq).0, ["discord.exe", "slack.exe"]);
        // script hosts and shells exit after their script: counted as untracked, not as apps that must keep running
        let scripts = [r#"wscript.exe "C:\x\a.vbs""#.to_string(), r#"powershell.exe -File C:\x\b.ps1"#.to_string(), r#""C:\Windows\System32\cmd.exe" /c C:\x\c.cmd"#.to_string()];
        assert_eq!(super::expected_autostart(&scripts), (vec![], 3));
    }
    #[test]
    fn finds_the_exe_in_run_commands() {
        assert_eq!(exe_path(r#""C:\a b\x.exe" --hidden"#).as_deref(), Some(r"C:\a b\x.exe"));
        assert_eq!(exe_path(r"C:\d\y.exe /background").as_deref(), Some(r"C:\d\y.exe"));
        // "İ" grows when lowercased: the cut must still fall on the original's ".exe"
        assert_eq!(exe_path(r"C:\İİ\y.exe /x").as_deref(), Some(r"C:\İİ\y.exe"));
        assert_eq!(exe_path("script.bat"), None);
        assert!(exe_path(r"%windir%\system32\z.exe").unwrap().to_lowercase().ends_with(r"system32\z.exe"));
    }
    #[test]
    fn reads_run_values() {
        let sz = |n: &str, ty: u32, s: &str| (n.to_string(), ty, s.encode_utf16().chain([0]).flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>());
        let vals = [sz("Foo", 1, "foo.exe --x"), sz("Bar", 2, "%APPDATA%\\bar.exe"), sz("Empty", 1, " "), ("Bin".into(), 3, vec![1, 2])];
        let named = super::parse_run_named(&vals);
        assert_eq!(named.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), ["foo.exe --x", "%APPDATA%\\bar.exe"]);
        assert_eq!(super::parse_run_named(&[sz("Steam Client", 1, "\"C:\\s\\steam.exe\" -silent")]), [("Steam Client".to_string(), "\"C:\\s\\steam.exe\" -silent".to_string())]);
    }
    #[test]
    fn reads_task_managers_disabled_entries() {
        let b = |n: &str, d: &[u8]| (n.to_string(), 3u32, d.to_vec());
        let out = [b("Discord", &[3, 0, 0, 0, 0x6A]), b("OneDrive", &[2, 0, 0, 0]), b("Spotify Web", &[7, 0, 0, 0, 0xFF]), b("Odd", &[6]), b("Junk", &[]), ("Sz".into(), 1, vec![3, 0])];
        let off = super::parse_disabled(&out);
        assert!(off.contains("discord") && off.contains("spotify web"));
        assert!(!off.contains("onedrive") && !off.contains("odd") && !off.contains("junk"));
    }
}
