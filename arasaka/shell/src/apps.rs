//! The open app windows and what the dock does with them: start an app, bring a window forward, minimize it.
use crate::config::Pin;
use winrust_common::launch::shell_run;
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, MAX_PATH, PROPERTYKEY, RECT, WPARAM},
        Graphics::{Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute}, Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow}},
        Storage::{
            FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
            Packaging::Appx::GetApplicationUserModelId,
        },
        System::{
            Com::{CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, STGM_READ, StructuredStorage::PropVariantToStringAlloc},
            Environment::ExpandEnvironmentStringsW,
            Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, TerminateProcess},
        },
        UI::{
            Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardLayoutList, HKL, INPUT, IsWindowEnabled, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_E, VK_LWIN},
            Shell::{
                ACTIVATEOPTIONS, ApplicationActivationManager, IApplicationActivationManager, IShellLinkW, PropertiesSystem::SHGetPropertyStoreForWindow, QUNS_RUNNING_D3D_FULL_SCREEN,
                SHQueryUserNotificationState, ShellLink,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, GUID, HSTRING, Interface, PWSTR, w},
};

pub struct AppWin {
    pub hwnd: HWND,
    pub path: String,
    /// The exe name without extension, as dock.txt names processes.
    pub process: String,
    /// The window's AppUserModelID, lower case: tells a web app or a browser profile from the browser itself.
    pub aumid: String,
}

/// Programs that host many unrelated apps: their windows are never grouped by exe alone.
const HOSTS: [&str; 8] = ["applicationframehost", "javaw", "java", "pythonw", "python", "mmc", "rundll32", "dllhost"];

pub fn is_host(process: &str) -> bool {
    HOSTS.iter().any(|h| h.eq_ignore_ascii_case(process))
}

/// Windows shell parts that are top-level windows but never apps.
const SHELL_CLASSES: [&str; 6] = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Windows.UI.Core.CoreWindow", "XamlExplorerHostIslandWindow"];

pub fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn title_of(h: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// The full path of the exe behind a window.
pub fn exe_of(h: HWND) -> String {
    process_path(pid_of(h))
}

fn process_path(pid: u32) -> String {
    winrust_common::proc::exe_path(pid).unwrap_or_default()
}

pub fn cloaked(h: HWND) -> bool {
    let mut v = 0u32;
    unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&mut v as *mut u32).cast(), 4) }.is_ok() && v != 0
}

/// Keeps what a scan learns between scans: process paths, and the app behind each Store app frame (Windows takes the
/// app's window out of its frame while it is minimized).
#[derive(Default)]
pub struct Scanner {
    paths: HashMap<u32, String>,
    frames: HashMap<isize, String>,
    /// The AppUserModelID is a COM call: read again only after a few seconds, as apps set it shortly after they start.
    aumids: HashMap<isize, (u32, Instant, String)>,
}

/// PKEY_AppUserModel_ID.
const AUMID_KEY: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 5 };

pub fn aumid_of(h: HWND) -> String {
    let read = || -> Option<String> {
        unsafe {
            let store: windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore = SHGetPropertyStoreForWindow(h).ok()?;
            let p = PropVariantToStringAlloc(&store.GetValue(&AUMID_KEY).ok()?).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const _));
            s
        }
    };
    read().unwrap_or_default().to_lowercase()
}

/// Every top-level window, in Z order.
fn top_windows() -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        unsafe { (*(out.0 as *mut Vec<HWND>)).push(h) };
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
    }
    all
}

impl Scanner {
    /// The top-level windows a taskbar would show, in Z order. `ours`: our own windows' process id.
    pub fn scan(&mut self, ours: u32) -> Vec<AppWin> {
        let all = top_windows();
        let (old_paths, old_frames, old_aumids) = (std::mem::take(&mut self.paths), std::mem::take(&mut self.frames), std::mem::take(&mut self.aumids));
        let mut out = Vec::new();
        for h in all {
            unsafe {
                if !IsWindowVisible(h).as_bool() {
                    continue;
                }
                let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
                if !app_style(ex) || (ex & WS_EX_APPWINDOW.0 == 0 && GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid())) {
                    continue;
                }
                if GetWindowTextLengthW(h) == 0 || cloaked(h) || crate::tray::skipped(h) {
                    continue;
                }
            }
            let cls = class_of(h);
            if SHELL_CLASSES.contains(&cls.as_str()) {
                continue;
            }
            let mut pid = 0u32;
            let path = if cls == "ApplicationFrameWindow" {
                match unsafe { FindWindowExW(Some(h), None, w!("Windows.UI.Core.CoreWindow"), None) } {
                    Ok(core) if !core.is_invalid() => {
                        pid = pid_of(core);
                        self.path(pid, &old_paths)
                    }
                    _ => old_frames.get(&(h.0 as isize)).cloned().unwrap_or_default(),
                }
            } else {
                pid = pid_of(h);
                if pid == ours {
                    continue;
                }
                self.path(pid, &old_paths)
            };
            if path.is_empty() {
                continue;
            }
            if cls == "ApplicationFrameWindow" {
                self.frames.insert(h.0 as isize, path.clone());
            }
            let process = std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let aumid = match old_aumids.get(&(h.0 as isize)) {
                Some((p, at, id)) if *p == pid && at.elapsed() < Duration::from_secs(4) => (pid, *at, id.clone()),
                _ => (pid, Instant::now(), aumid_of(h)),
            };
            let id = aumid.2.clone();
            self.aumids.insert(h.0 as isize, aumid);
            out.push(AppWin { hwnd: h, path, process, aumid: id });
        }
        out
    }

    // A dead process id can be reused at once: paths are kept only for the processes of the last scan.
    fn path(&mut self, pid: u32, old: &HashMap<u32, String>) -> String {
        self.paths.entry(pid).or_insert_with(|| old.get(&pid).cloned().unwrap_or_else(|| process_path(pid))).clone()
    }
}

fn matches(w: &AppWin, p: &Pin) -> bool {
    // Explorer is also the desktop: only its folder windows belong to the pin
    w.process.eq_ignore_ascii_case(&p.process) && (!p.process.eq_ignore_ascii_case("explorer") || class_of(w.hwnd) == "CabinetWClass")
}

/// The pin a window belongs to: among the pins of its program, the one whose target is the window's AppUserModelID (a
/// web app, a second browser profile), else the first.
pub fn pin_for(w: &AppWin, pins: &[Pin]) -> Option<usize> {
    let mine = || (0..pins.len()).filter(|&i| matches(w, &pins[i]));
    mine().find(|&i| !w.aumid.is_empty() && pins[i].target.eq_ignore_ascii_case(&w.aumid)).or_else(|| mine().next())
}

/// The window in front, unless it is minimized: an exclusive fullscreen game sent down keeps the foreground.
pub fn foreground() -> HWND {
    let fg = unsafe { GetForegroundWindow() };
    if unsafe { IsIconic(fg) }.as_bool() { HWND::default() } else { fg }
}

/// The app window in front: the very one when `listed`, else a dialog's owner, so the app's tile knows it.
pub fn front_app(listed: impl Fn(HWND) -> bool) -> HWND {
    let fg = foreground();
    if fg.is_invalid() || listed(fg) { fg } else { unsafe { GetAncestor(fg, GA_ROOTOWNER) } }
}

/// A window kept above the others without taking its screen: a picture-in-picture video.
pub fn floats(h: HWND) -> bool {
    unsafe {
        let (mut r, mut m) = (RECT::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() });
        let known = GetWindowRect(h, &mut r).is_ok() && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool();
        let caption = GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
        GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 && !IsZoomed(h).as_bool() && !(known && whole(r, m.rcMonitor, caption))
    }
}

/// Restored by the system command as the Windows taskbar does: exclusive fullscreen games ignore SW_RESTORE.
pub fn restore(h: HWND) {
    unsafe {
        let _ = AllowSetForegroundWindow(pid_of(h)); // it activates itself as it restores
        let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(SC_RESTORE as usize), LPARAM(0));
    }
}

/// What is started from here may come to the front, or bring its running copy there. The dock and the desktop never
/// take the foreground, so without this Windows' foreground lock leaves a new or second-launched app behind, flashing;
/// only a process that just got the user's input can hand that right on.
pub fn let_forward() {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

/// The starts under way.
static STARTING: AtomicUsize = AtomicUsize::new(0);

/// A start under way until dropped, by a panic too.
struct Starting;

impl Starting {
    fn new() -> Self {
        STARTING.fetch_add(1, SeqCst);
        Self
    }
}

impl Drop for Starting {
    fn drop(&mut self) {
        STARTING.fetch_sub(1, SeqCst);
    }
}

/// Runs `start` on a thread of its own: it waits on disks and other programs, and handles the thread's messages
/// meanwhile, which would find the shell busy. Two starts asked one after the other have no order.
pub fn begin(start: impl FnOnce() + Send + 'static) {
    let starting = Starting::new();
    aside(move || {
        let _starting = starting;
        start();
    });
}

/// `begin`, for a start the end of the process does not wait for: it asks the user for admin rights.
fn aside(start: impl FnOnce() + Send + 'static) {
    let_forward();
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        start();
    });
}

/// Waits for the starts under way, no longer than `most`: the end of the process would take them with it.
pub fn finish_starts(most: Duration) {
    let since = std::time::Instant::now();
    while STARTING.load(SeqCst) > 0 && since.elapsed() < most {
        std::thread::sleep(Duration::from_millis(1));
    }
}

thread_local! {
    /// Windows we minimized while maximized: some lose that flag, and must still come back maximized.
    static WAS_MAX: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
}

/// How a window comes forward: shown maximized in one step, switched to (restored and activated in one call), or only
/// activated.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bring {
    Maximized,
    Switch,
    Activate,
}

/// `place` shown maximized, by the window's own thread when it can: a program that does not answer must not hold the shell.
fn maximized(place: WINDOWPLACEMENT) -> WINDOWPLACEMENT {
    WINDOWPLACEMENT { flags: place.flags | WPF_ASYNCWINDOWPLACEMENT, showCmd: SW_SHOWMAXIMIZED.0 as u32, ..place }
}

fn bring_how(iconic: bool, placed: bool, was_max: bool) -> Bring {
    match (iconic, placed && was_max) {
        (false, _) => Bring::Activate,
        (true, true) => Bring::Maximized,
        (true, false) => Bring::Switch,
    }
}

/// Brings a window forward the way WinRust does: a minimized one through SwitchToThisWindow, the call Windows' own
/// Alt+Tab makes, which activates and restores in one step; restoring first and activating after knocks a fullscreen
/// game out of fullscreen. One that was maximized comes back maximized in a single step. The focus goes to the window's
/// open dialog, as with Windows' Alt+Tab.
pub fn focus(h: HWND) {
    unsafe {
        let mut place = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let placed = GetWindowPlacement(h, &mut place).is_ok();
        let remembered = WAS_MAX.with_borrow_mut(|v| v.iter().position(|&x| x == h.0 as isize).map(|i| v.swap_remove(i)).is_some());
        let how = bring_how(IsIconic(h).as_bool(), placed, remembered || place.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0);
        match how {
            Bring::Maximized => {
                if SetWindowPlacement(h, &maximized(place)).is_err() {
                    SwitchToThisWindow(h, true);
                }
            }
            Bring::Switch if held(h) => {
                let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(SC_RESTORE as usize), LPARAM(0));
            }
            Bring::Switch => SwitchToThisWindow(h, true),
            Bring::Activate => {}
        }
        // the foreground lock can leave it minimized, as WinRust's bar found; async, as a hung app must not hang the shell.
        // One on its way to maximized may still be minimized, and would come back at its normal size
        if how != Bring::Maximized && IsIconic(h).as_bool() && !held(h) {
            let _ = ShowWindowAsync(h, SW_RESTORE);
        }
        let top = dialog_of(h);
        if GetForegroundWindow() != top {
            crate::take_keyboard(top);
        }
    }
}

/// Another app's window stands over part of `h`; one always on top does not count.
pub fn behind(h: HWND) -> bool {
    let rect = |w| {
        let mut r = RECT::default();
        unsafe { GetWindowRect(w, &mut r) }.is_ok().then_some(r)
    };
    let (Some(r), app) = (rect(h), pid_of(h)) else { return false };
    let other = |w: HWND| pid_of(w) != app && unsafe { GetWindowLongPtrW(w, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 == 0 && stands(w, std::process::id()) && !snipping(w);
    !under(top_windows().into_iter().take_while(|&w| w != h).filter(|&w| other(w)).filter_map(|w| Some((rect(w)?, None))).chain([(r, Some(()))])).is_empty()
}

/// Puts `h` over the other apps' windows. Windows leaves a window asked for by an app that is not in front below the one
/// that is, even at the top: only passing by the always-on-top ones gets it over.
fn lift(h: HWND) {
    for place in [HWND_TOPMOST, HWND_NOTOPMOST] {
        let _ = unsafe { SetWindowPos(h, Some(place), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS) };
    }
}

/// A window brought forward a moment ago that a fullscreen game still covers: lifted over it, with the keyboard.
pub fn insist(h: HWND) {
    let h = dialog_of(h);
    if unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() } && behind(h) {
        lift(h);
        crate::take_keyboard(h);
    }
}

/// The window's own dialog in use, else the window: a window waiting on a modal dialog cannot take the keyboard.
fn dialog_of(h: HWND) -> HWND {
    unsafe {
        let p = GetLastActivePopup(h);
        if p != h && IsWindowVisible(p).as_bool() && IsWindowEnabled(p).as_bool() { p } else { h }
    }
}

/// One of our popups closed while it had the focus: when Windows handed it to no app (the desktop, a bar), it goes
/// back to `prev`, the window in front before the popup took the focus, if that is an app still showing.
pub fn give_back(prev: HWND) {
    let ours = |h| pid_of(h) == std::process::id();
    let fg = unsafe { GetForegroundWindow() };
    if (fg.is_invalid() || ours(fg)) && !ours(prev) && unsafe { IsWindowVisible(prev).as_bool() && !IsIconic(prev).as_bool() } {
        focus(prev);
    }
}

/// What a click on the tile of an app with `windows` (not empty) does, `front` being the app window in front: the only
/// window in front goes down, else the next one comes forward.
pub fn tile_click(windows: &[HWND], front: HWND) -> (HWND, bool) {
    match windows.iter().position(|&w| w == front) {
        Some(k) if windows.len() == 1 => (windows[k], true),
        Some(k) => (windows[(k + 1) % windows.len()], false),
        None => (windows[0], false),
    }
}

pub fn minimize(h: HWND) {
    unsafe {
        WAS_MAX.with_borrow_mut(|v| {
            v.retain(|&x| x != h.0 as isize && IsWindow(Some(HWND(x as *mut _))).as_bool());
            if IsZoomed(h).as_bool() {
                v.push(h.0 as isize);
            }
        });
        // through the window module, which plays it, when the program holds it
        if held(h) {
            let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0));
        } else {
            let _ = ShowWindowAsync(h, SW_MINIMIZE);
        }
    }
}

/// Whether the window module lives in `h`'s program: its commands go through it, to be played on the window.
pub fn held(h: HWND) -> bool {
    arasaka_winfx::hub::held(pid_of(h))
}

static GAMES: LazyLock<Mutex<arasaka_winfx::games::Filter>> = LazyLock::new(|| Mutex::new(arasaka_winfx::games::Filter::unblocking()));

/// Starts reading the game stores' libraries, so that the first program started finds them read.
pub fn preload() {
    LazyLock::force(&GAMES);
}

/// Starts program `exe` held until the window module is in it, so that its first window opens played: false when the
/// module is off, the shell is elevated, the watcher would leave `exe` alone or the stores' libraries are not read yet,
/// or it does not start this way (one that asks for admin rights). `show` is a shortcut's window state.
fn start_held(exe: &str, args: &str, dir: Option<&str>, show: Option<u16>) -> bool {
    if crate::bench::on() || winrust_common::proc::elevated() || !winrust_common::theme::setup().window_module() || !exe.to_ascii_lowercase().ends_with(".exe") {
        return false;
    }
    let Some(modules) = arasaka_winfx::trust::program_folder() else { return false };
    // a program on a share that is gone is waited for here, not with the libraries held from the other starts
    if std::fs::File::open(exe).is_err() {
        return false;
    }
    if GAMES.lock().unwrap_or_else(PoisonError::into_inner).leave_start(std::path::Path::new(exe), args, &arasaka_winfx::games::windir()).is_some() {
        return false;
    }
    arasaka_winfx::inject::start(exe, args, dir, show, modules).is_ok()
}

/// Opens a file, folder or `shell:` location the way Explorer would. Folders and the Recycle Bin go to rust-explorer:
/// Windows' own folder handler starts a hidden Explorer to show them. Programs go through WinRust's launcher, which
/// starts them with the user's own token, also without Explorer.
pub fn open(target: &str) {
    let target = target.to_string();
    begin(move || open_now(&target));
}

fn open_now(target: &str) {
    if target.to_ascii_lowercase().starts_with("ms-settings:") {
        winrust_common::settings::open(target);
    } else if let Some(rx) = winrust_common::file_manager().filter(|_| target.eq_ignore_ascii_case("shell:RecycleBinFolder") || std::path::Path::new(target).is_dir()) {
        let _ = std::process::Command::new(rx).arg(target).spawn();
    } else if winrust_common::launch::is_program(target) {
        if !start_held(target.trim().trim_matches('"'), "", None, None) {
            winrust_common::launch::program(target);
        }
    } else if target.to_ascii_lowercase().ends_with(".lnk") && link(target).is_some_and(|(exe, args, dir, show)| start_held(&exe, &args, Some(&dir), show)) {
    } else {
        shell_run("open", target, "", "", SW_SHOWNORMAL.0);
    }
}

/// ArasakaOS's settings: WinRust's settings window on its own, in our look.
pub fn arasaka_settings() {
    if let Some(exe) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("topbar.exe"))) {
        run(&exe.to_string_lossy(), "--settings");
    }
}

/// The touch keyboard, else the classic on-screen one: Windows opens it by itself only under Explorer.
pub fn touch_keyboard() {
    let tip = std::env::var_os("CommonProgramFiles").map(|p| std::path::PathBuf::from(p).join(r"microsoft shared\ink\TabTip.exe")).filter(|p| p.is_file());
    run(&tip.map_or("osk.exe".into(), |p| p.to_string_lossy().into_owned()), "");
}

pub fn start(p: &Pin) {
    if p.process.eq_ignore_ascii_case("explorer") {
        // Win+E: WinRust's file manager once Explorer is ended; a bare explorer.exe would become the shell again
        return keys(&[VK_LWIN, VK_E]);
    }
    launch(&p.target)
}

/// Starts a Store app (`Family!App`, alone or after `shell:AppsFolder\`) through Windows' activation manager: Explorer
/// fails on some of them with "Class not registered". Anything else opens as Explorer would.
pub fn launch(target: &str) {
    let target = target.to_string();
    begin(move || launch_now(&target));
}

/// `launch`, done when it returns.
pub fn launch_now(target: &str) {
    let id = target.strip_prefix(r"shell:AppsFolder\").unwrap_or(target);
    // Windows' own Settings, listed among the apps: ours, unless the user picked Windows' one
    if id.starts_with("windows.immersivecontrolpanel_") {
        return open_now("ms-settings:");
    }
    if id.contains('!') && !id.contains('\\') {
        let started = unsafe { CoCreateInstance::<_, IApplicationActivationManager>(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER) }
            .and_then(|m| unsafe { m.ActivateApplication(&HSTRING::from(id), None, ACTIVATEOPTIONS(0)) });
        if started.is_ok() {
            return;
        }
        return open_now(&format!(r"shell:AppsFolder\{id}"));
    }
    open_now(target)
}

/// Windows' Run box. Explorer shows it for Win+R; without Explorer, shell32's RunFileDlg (ordinal 61) does. It runs a
/// modal loop until closed, so on a thread of its own.
pub fn run_box() {
    std::thread::spawn(|| unsafe {
        use windows::{Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW}, core::PCWSTR};
        let Ok(sh) = LoadLibraryW(w!("shell32.dll")) else { return };
        if let Some(f) = GetProcAddress(sh, windows::core::PCSTR(61 as *const u8)) {
            type RunFileDlg = unsafe extern "system" fn(HWND, HICON, PCWSTR, PCWSTR, PCWSTR, u32);
            std::mem::transmute::<_, RunFileDlg>(f)(HWND::default(), HICON::default(), PCWSTR::null(), PCWSTR::null(), PCWSTR::null(), 0);
        }
    });
}

/// The keyboard layouts installed, in Windows' order.
pub fn layouts() -> Vec<HKL> {
    unsafe {
        let mut list = vec![HKL::default(); GetKeyboardLayoutList(None).max(0) as usize];
        let n = GetKeyboardLayoutList(Some(&mut list)).max(0) as usize;
        list.truncate(n);
        list
    }
}

/// The keyboard layout of `w`'s thread.
pub fn layout_of(w: HWND) -> HKL {
    unsafe { GetKeyboardLayout(GetWindowThreadProcessId(w, None)) }
}

/// Asks `w`'s focused window to switch to `layout`, as the language switcher does.
pub fn set_layout(w: HWND, layout: HKL) {
    unsafe {
        let mut gi = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let target = if GetGUIThreadInfo(GetWindowThreadProcessId(w, None), &mut gi).is_ok() && !gi.hwndFocus.is_invalid() { gi.hwndFocus } else { w };
        let _ = PostMessageW(Some(target), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(layout.0 as isize));
    }
}

/// The next keyboard layout (`back`: the previous one) for the app in front, as Win+Space does under Explorer.
pub fn next_layout(back: bool) {
    let list = layouts();
    let n = list.len();
    if n < 2 {
        return;
    }
    let fg = unsafe { GetForegroundWindow() };
    let at = list.iter().position(|&k| k == layout_of(fg));
    let next = list[match (at, back) {
        (Some(i), false) => (i + 1) % n,
        (Some(i), true) => (i + n - 1) % n,
        (None, _) => 0,
    }];
    set_layout(fg, next);
}

/// Presses the keys together, then lets them go: the way to call Windows flyouts that have no API.
pub fn keys(vk: &[VIRTUAL_KEY]) {
    if crate::bench::on() {
        return; // the user is at work beside it
    }
    let key = |k: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: k, dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() }, ..Default::default() } },
    };
    let all: Vec<INPUT> = vk.iter().map(|&k| key(k, false)).chain(vk.iter().rev().map(|&k| key(k, true))).collect();
    unsafe { SendInput(&all, size_of::<INPUT>() as i32) };
}

/// The app windows on screen, top first: visible, not minimized, not topmost, not part of the shell, not ours.
pub fn shown(ours: u32) -> Vec<HWND> {
    let all = top_windows();
    all.into_iter()
        .filter(|&h| unsafe {
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || cloaked(h) || pid_of(h) == ours {
                return false;
            }
            if GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & (WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TRANSPARENT.0) != 0 || SHELL_CLASSES.contains(&class_of(h).as_str()) {
                return false;
            }
            let mut r = RECT::default();
            GetWindowRect(h, &mut r).is_ok() && r.left > -30000 && r.right - r.left >= 64 && r.bottom - r.top >= 64
        })
        .collect()
}

pub fn pid_of(h: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

/// The process of the app behind a window. A Store app's window belongs to ApplicationFrameHost, which holds every
/// Store app: the app is the process of its CoreWindow inside, gone (`None`) while the app is suspended or the window closed.
fn app_pid(h: HWND) -> Option<u32> {
    let h = if class_of(h) == "ApplicationFrameWindow" { unsafe { FindWindowExW(Some(h), None, w!("Windows.UI.Core.CoreWindow"), None) }.ok().filter(|c| !c.is_invalid())? } else { h };
    // 0: the window is gone; taskkill would get /PID 0 and ask for UAC for nothing
    Some(pid_of(h)).filter(|&p| p != 0)
}

/// As the window's own close button: the app may still ask to save.
/// An elevated app's window ignores a close request from our normal rights: then an elevated taskkill asks it, after UAC.
pub fn close(h: HWND) {
    if unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_err() {
        if let Some(pid) = app_pid(h) {
            elevated_taskkill(&format!("/PID {pid}"));
        }
    }
}

fn elevated_taskkill(args: &str) {
    let args = args.to_string();
    aside(move || _ = shell_run("runas", "taskkill.exe", &args, "", SW_HIDE.0));
}

pub fn kill(windows: &[HWND]) {
    let mut pids: Vec<u32> = windows.iter().filter_map(|&h| app_pid(h)).collect();
    pids.sort_unstable();
    pids.dedup();
    for pid in pids {
        unsafe {
            match OpenProcess(PROCESS_TERMINATE, false, pid) {
                Ok(p) => {
                    let _ = TerminateProcess(p, 1);
                    let _ = CloseHandle(p);
                }
                Err(_) => elevated_taskkill(&format!("/F /PID {pid}")),
            }
        }
    }
}

pub fn run_as_admin(path: &str) {
    let path = path.to_string();
    aside(move || {
        let dir = std::path::Path::new(&path).parent().map(|d| d.to_string_lossy()).unwrap_or_default();
        shell_run("runas", &path, "", &dir, SW_SHOWNORMAL.0);
    });
}

pub fn reveal(path: &str) {
    let path = path.to_string();
    begin(move || winrust_common::reveal(&path));
}

fn is_link(file: &str) -> bool {
    file.to_ascii_lowercase().ends_with(".lnk")
}

/// "Open file location": a shortcut's target in its folder, else the file itself.
pub fn reveal_target(file: &str) {
    let file = file.to_string();
    begin(move || {
        let target = is_link(&file).then(|| link_target(&file)).flatten();
        winrust_common::reveal(target.as_deref().unwrap_or(&file));
    });
}

/// What "open file location" offers for an app's file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    /// The file, or a shortcut's target, selected in its folder.
    File,
    /// That file is gone: the row stays greyed, with the reason.
    Gone,
    /// The shortcut itself, when it lives in another folder than its target.
    Link,
}

/// The places of `file` as Windows offers them. A shortcut without a file behind it (a Store app's) offers its own place
/// only, and a Store app's install folder, which only its package may list, none.
pub fn places(file: &str) -> Vec<Place> {
    let target = is_link(file).then(|| link_target(file)).flatten();
    places_of(file, target.as_deref(), |p| std::path::Path::new(p).exists(), |d| std::fs::read_dir(d).is_ok())
}

fn places_of(file: &str, target: Option<&str>, exists: impl Fn(&str) -> bool, listable: impl Fn(&str) -> bool) -> Vec<Place> {
    let folder = |p: &str| p.rsplit_once('\\').map_or(String::new(), |(d, _)| d.to_ascii_lowercase());
    let shown = if is_link(file) { target } else { Some(file) }.filter(|t| t.contains(":\\"));
    let mut places = Vec::new();
    match shown {
        Some(t) if !exists(t) => places.push(Place::Gone),
        Some(t) if listable(&folder(t)) => places.push(Place::File),
        _ => {}
    }
    if is_link(file) && exists(file) && shown.is_none_or(|t| folder(t) != folder(file)) {
        places.push(Place::Link);
    }
    places
}

/// What a shortcut points at.
pub fn link_target(lnk: &str) -> Option<String> {
    link(lnk).map(|l| l.0)
}

/// What a shortcut points at, with its arguments and the folder it starts in, their variables expanded as Windows does,
/// and its window state when not the normal one.
fn link(lnk: &str) -> Option<(String, String, String, Option<u16>)> {
    let text = |buf: &[u16]| String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]);
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(lnk), STGM_READ).ok()?;
        let (mut path, mut dir) = ([0u16; MAX_PATH as usize], [0u16; MAX_PATH as usize]);
        // as long as a command line may be
        let mut args = vec![0u16; i16::MAX as usize];
        link.GetPath(&mut path, std::ptr::null_mut(), 0).ok()?;
        let _ = link.GetArguments(&mut args);
        let _ = link.GetWorkingDirectory(&mut dir);
        let show = link.GetShowCmd().ok().filter(|&s| s != SW_SHOWNORMAL).map(|s| s.0 as u16);
        let p = text(&path);
        (!p.is_empty()).then(|| (p, expand(&text(&args)), expand(&text(&dir)), show))
    }
}

/// `s` with its `%NAME%` variables expanded.
fn expand(s: &str) -> String {
    let src = HSTRING::from(s);
    unsafe {
        let mut buf = vec![0u16; ExpandEnvironmentStringsW(&src, None) as usize];
        match ExpandEnvironmentStringsW(&src, Some(&mut buf)) as usize {
            n if n > 0 && n <= buf.len() => String::from_utf16_lossy(&buf[..n - 1]),
            _ => s.to_owned(),
        }
    }
}

/// The name an exe gives itself (its file description), as the Task Manager shows it.
pub fn describe(path: &str) -> Option<String> {
    let file = HSTRING::from(path);
    unsafe {
        let n = GetFileVersionInfoSizeW(&file, None);
        let mut buf = vec![0u8; n as usize];
        GetFileVersionInfoW(&file, None, n, buf.as_mut_ptr().cast()).ok()?;
        let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
        VerQueryValueW(buf.as_ptr().cast(), w!("\\VarFileInfo\\Translation"), &mut p, &mut len).as_bool().then_some(())?;
        let lang = *(p as *const [u16; 2]);
        let key = HSTRING::from(format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", lang[0], lang[1]));
        VerQueryValueW(buf.as_ptr().cast(), &key, &mut p, &mut len).as_bool().then_some(())?;
        let name = String::from_utf16_lossy(std::slice::from_raw_parts(p as *const u16, len.saturating_sub(1) as usize)).trim().to_string();
        (!name.is_empty()).then_some(name)
    }
}

/// The Store app id of the process behind a window, or None for a classic app.
pub fn app_id(h: HWND) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, app_pid(h)?).ok()?;
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let ok = GetApplicationUserModelId(p, &mut len, Some(PWSTR(buf.as_mut_ptr()))).0 == 0;
        let _ = CloseHandle(p);
        ok.then(|| String::from_utf16_lossy(&buf[..len.saturating_sub(1) as usize]))
    }
}

/// Runs a program with arguments, as the Run box would.
pub fn run(exe: &str, args: &str) {
    let (exe, args) = (exe.to_string(), args.to_string());
    begin(move || _ = shell_run("open", &exe, &args, "", SW_SHOWNORMAL.0));
}

/// Signs out, restarts or shuts down as Windows does; not for sleep, which blocks until the PC wakes up.
pub fn power(action: winrust_common::power::Action) {
    begin(move || _ = action.run());
}

/// What takes a screen, in rising order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Cover {
    Free,
    /// A maximized window, or windows side by side that fill the screen.
    Zoomed,
    /// A window over the whole screen: a game or a video.
    Full,
}

/// A Direct3D game holds a screen in exclusive fullscreen, as Windows itself reports it: a window over it would knock the
/// game out of fullscreen. A borderless one is only a window over the whole screen.
pub fn exclusive() -> bool {
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN)
}

/// A window over a whole screen. A framed one whose border overhangs is a window sized like a maximized one, not
/// fullscreen; a borderless game that keeps its caption style can sit a pixel past the edge.
fn whole(r: RECT, m: RECT, caption: bool) -> bool {
    if caption && (r.left < m.left - 1 || r.top < m.top - 1) {
        return false;
    }
    r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
}

/// A window the taskbar would show, in view and not over a whole screen: an app window the shell may play over. A game
/// or a video that takes its screen is left alone.
pub fn windowed(h: HWND, ours: u32) -> bool {
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let owned = ex & WS_EX_APPWINDOW.0 == 0 && GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid());
        if !app_style(ex) || owned || GetAncestor(h, GA_ROOT) != h || !stands(h, ours) {
            return false;
        }
        let (mut r, mut m) = (RECT::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() });
        let caption = GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
        GetWindowRect(h, &mut r).is_ok() && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() && !whole(r, m.rcMonitor, caption)
    }
}

/// The edges of `m` that `r` reaches, one bit each.
pub fn edges(r: RECT, m: RECT) -> u32 {
    [r.left <= m.left, r.top <= m.top, r.right >= m.right, r.bottom >= m.bottom].iter().fold(0, |k, &on| k << 1 | on as u32)
}

/// A window as it takes a screen.
#[derive(Clone, Copy)]
struct Shape {
    r: RECT,
    zoomed: bool,
    caption: bool,
}

/// What takes the screen `m` among `wins`. Windows snapped side by side, or in the corners, take it as a maximized one
/// does once no part of it is left between them.
fn cover_of(m: RECT, wins: &[Shape]) -> Cover {
    let one = |w: &Shape| {
        if !w.zoomed && whole(w.r, m, w.caption) {
            Cover::Full
        } else if w.zoomed && holds(&m, (w.r.left + w.r.right) / 2, (w.r.top + w.r.bottom) / 2) {
            Cover::Zoomed
        } else {
            Cover::Free
        }
    };
    let snapped: Vec<RECT> = wins.iter().map(|w| w.r).filter(|&r| edges(r, m).count_ones() >= 2).collect();
    let split = if hidden_share(m, &snapped) >= 1.0 { Cover::Zoomed } else { Cover::Free };
    wins.iter().map(one).fold(split, Cover::max)
}

/// The share of `m` that `wins` hide, sampled on a 16 x 9 grid: enough to tell a desktop left in view from one
/// under windows, for a few rectangles.
fn hidden_share(m: RECT, wins: &[RECT]) -> f32 {
    let (cols, rows) = (16, 9);
    let mut n = 0;
    for i in 0..cols {
        for j in 0..rows {
            let x = m.left + (m.right - m.left) * (2 * i + 1) / (2 * cols);
            let y = m.top + (m.bottom - m.top) * (2 * j + 1) / (2 * rows);
            if wins.iter().any(|r| holds(r, x, y)) {
                n += 1;
            }
        }
    }
    n as f32 / (cols * rows) as f32
}

/// An app's window in view: not minimized or cloaked, no overlay, no part of the shell, not ours.
fn stands(h: HWND, ours: u32) -> bool {
    let seen = unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() } && !cloaked(h) && pid_of(h) != ours;
    let overlay = unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32 & (WS_EX_TRANSPARENT.0 | WS_EX_TOOLWINDOW.0) != 0;
    seen && !overlay && !SHELL_CLASSES.contains(&class_of(h).as_str())
}

/// What takes each screen, and whether app windows hide most of it: a window covering it whole, a maximized window,
/// windows side by side, and any Direct3D game Windows itself reports fullscreen. Click-through and tool windows are
/// overlays (recording frames, Discord, Steam, NVIDIA), and the snipping overlay is a moment, not an app.
/// The window `staying` plays on its own pixels toward a place it keeps: the window module cloaks it meanwhile, and it
/// takes its screen already.
pub fn covered(screens: &[RECT], ours: u32, staying: Option<HWND>) -> (Vec<Cover>, Vec<bool>) {
    // the render bench's screens are its own: the machine's windows say nothing of them
    if crate::bench::on() {
        return (vec![Cover::Free; screens.len()], vec![false; screens.len()]);
    }
    let all = top_windows();
    let mut busy = vec![Cover::Free; screens.len()];
    let mut wins: Vec<Shape> = Vec::new();
    let fg = unsafe { GetForegroundWindow() };
    if exclusive() {
        let mut r = RECT::default();
        if unsafe { GetWindowRect(fg, &mut r) }.is_ok() {
            if let Some(k) = screens.iter().position(|m| holds(m, (r.left + r.right) / 2, (r.top + r.bottom) / 2)) {
                busy[k] = Cover::Full;
            }
        }
    }
    for h in all {
        if !stands(h, ours) && Some(h) != staying {
            continue;
        }
        let mut r = RECT::default();
        if unsafe { GetWindowRect(h, &mut r) }.is_err() {
            continue;
        }
        let caption = unsafe { GetWindowLongPtrW(h, GWL_STYLE) } as u32 & WS_CAPTION.0 == WS_CAPTION.0;
        let w = Shape { r, zoomed: unsafe { IsZoomed(h) }.as_bool(), caption };
        if screens.iter().any(|&m| cover_of(m, &[w]) == Cover::Full) && snipping(h) {
            continue;
        }
        wins.push(w);
    }
    for (b, &m) in busy.iter_mut().zip(screens) {
        *b = (*b).max(cover_of(m, &wins));
    }
    let rects: Vec<RECT> = wins.iter().map(|w| w.r).collect();
    let hidden = screens.iter().map(|&m| hidden_share(m, &rects) >= 0.7).collect();
    (busy, hidden)
}

/// The windows of `bars` that an app window stands over. The snipping overlay keeps its place: a selection may start on
/// a bar.
pub fn buried(bars: &[HWND], screens: &[RECT]) -> Vec<HWND> {
    // the bars are always on top: what comes after the last one can bury none
    let all = top_windows();
    let last = all.iter().rposition(|h| bars.contains(h)).map_or(0, |i| i + 1);
    let wins = all.into_iter().take(last).filter_map(|h| unsafe {
        let mut r = RECT::default();
        GetWindowRect(h, &mut r).ok()?;
        if bars.contains(&h) {
            return Some((r, Some(h)));
        }
        (stands(h, std::process::id()) && (GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0 || screens.iter().any(|&m| edges(r, m).count_ones() >= 2))).then_some((r, None)).filter(|_| !snipping(h))
    });
    under(wins)
}

/// The point (`x`, `y`) is in `r`.
pub fn holds(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// The bars of `wins`, the windows from the top down with the bar each one is, that a window above them overlaps. One
/// always on top keeps its place over a bar unless it is snapped or maximized, and is left out of `wins`.
fn under<T>(wins: impl Iterator<Item = (RECT, Option<T>)>) -> Vec<T> {
    let mut above: Vec<RECT> = Vec::new();
    let mut out = Vec::new();
    for (r, bar) in wins {
        match bar {
            Some(b) if above.iter().any(|a| a.left < r.right && a.right > r.left && a.top < r.bottom && a.bottom > r.top) => out.push(b),
            Some(_) => {}
            None => above.push(r),
        }
    }
    out
}

fn snipping(h: HWND) -> bool {
    let p = process_path(pid_of(h)).to_lowercase();
    p.ends_with(r"\snippingtool.exe") || p.ends_with(r"\screenclippinghost.exe")
}

/// Extended styles of a window that gets a button: not a tool window unless it asks for one (WS_EX_APPWINDOW), and never
/// a tool window that cannot be activated: that is a tray app's full-screen overlay, even with WS_EX_APPWINDOW.
fn app_style(ex: u32) -> bool {
    let overlay = ex & WS_EX_TOOLWINDOW.0 != 0 && ex & WS_EX_NOACTIVATE.0 != 0;
    (ex & WS_EX_TOOLWINDOW.0 == 0 || ex & WS_EX_APPWINDOW.0 != 0) && !overlay
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: RECT = RECT { left: 0, top: 0, right: 2560, bottom: 1440 };

    #[test]
    fn a_start_that_blocks_holds_neither_the_shell_nor_the_next_one() {
        let long = Duration::from_secs(10);
        let (free, blocked) = std::sync::mpsc::channel::<()>();
        let (tell, told) = std::sync::mpsc::channel();
        begin(move || _ = blocked.recv());
        begin(move || tell.send(()).unwrap());
        assert_eq!(told.recv_timeout(long), Ok(()), "the next one runs beside it");
        let since = std::time::Instant::now();
        finish_starts(Duration::from_millis(100));
        assert!((Duration::from_millis(100)..long).contains(&since.elapsed()), "waited for, then given up");
        drop(free);
        finish_starts(long);
        assert_eq!(STARTING.load(SeqCst), 0);
        begin(|| panic!("a start that fails"));
        finish_starts(long);
        assert_eq!(STARTING.load(SeqCst), 0, "a panic ends it");
    }

    #[test]
    fn a_window_comes_back_maximized_on_its_own_thread() {
        let place = maximized(WINDOWPLACEMENT { flags: WPF_RESTORETOMAXIMIZED, showCmd: SW_SHOWMINIMIZED.0 as u32, ..Default::default() });
        assert_eq!((place.flags, place.showCmd), (WPF_RESTORETOMAXIMIZED | WPF_ASYNCWINDOWPLACEMENT, SW_SHOWMAXIMIZED.0 as u32));
    }

    #[test]
    fn a_shortcut_s_variables_are_expanded() {
        let temp = std::env::var("TEMP").unwrap();
        assert_eq!(expand(r"--log %TEMP%\x"), format!(r"--log {temp}\x"));
        assert_eq!(expand("%ARASAKA_UNSET_VARIABLE% 100%"), "%ARASAKA_UNSET_VARIABLE% 100%", "an unknown one stays");
        assert_eq!(expand(""), "");
    }

    fn at(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    #[test]
    fn windows_side_by_side_take_the_screen_as_a_maximized_one() {
        let w = |r| Shape { r, zoomed: false, caption: true };
        let (left, right) = (w(at(-7, 0, 1287, 1447)), w(at(1273, 0, 2567, 1447)));
        let top_right = w(at(1273, 0, 2567, 727));
        let bottom_right = w(at(1273, 713, 2567, 1447));
        let free = w(at(428, 21, 2080, 1087));
        assert_eq!(cover_of(M, &[]), Cover::Free);
        assert_eq!(cover_of(M, &[free]), Cover::Free);
        assert_eq!(cover_of(M, &[left]), Cover::Free, "half the desktop is in view");
        assert_eq!(cover_of(M, &[left, free]), Cover::Free, "a loose window fills no half");
        assert_eq!(cover_of(M, &[left, right]), Cover::Zoomed);
        assert_eq!(cover_of(M, &[left, top_right]), Cover::Free);
        assert_eq!(cover_of(M, &[left, top_right, bottom_right]), Cover::Zoomed);
        assert_eq!(cover_of(M, &[Shape { r: at(-8, -8, 2568, 1448), zoomed: true, caption: true }]), Cover::Zoomed);
        assert_eq!(cover_of(M, &[left, right, Shape { r: M, zoomed: false, caption: false }]), Cover::Full);
        let beside = at(-1920, 0, 0, 1080);
        assert_eq!(cover_of(beside, &[left, right]), Cover::Free, "the frames that reach into the next screen do not take it");
    }

    #[test]
    fn a_bar_under_a_window_is_found_on_every_edge() {
        let half = (at(-7, 0, 1287, 1447), None);
        for bar in [at(979, 1383, 1581, 1435), at(979, 5, 1581, 57), at(5, 400, 57, 1000)] {
            assert_eq!(under([half, (bar, Some(1))].into_iter()), [1]);
            assert!(under([(bar, Some(1)), half].into_iter()).is_empty(), "above it");
        }
        assert!(under([half, (at(2282, 1390, 2550, 1430), Some(1))].into_iter()).is_empty(), "beside it");
    }

    #[test]
    fn an_overlay_of_a_tray_app_gets_no_button() {
        let (tool, app, noact) = (WS_EX_TOOLWINDOW.0, WS_EX_APPWINDOW.0, WS_EX_NOACTIVATE.0);
        assert!(app_style(0), "an ordinary window");
        assert!(app_style(app));
        assert!(app_style(tool | app), "a tool window that asks for a button");
        assert!(!app_style(tool), "a plain tool window");
        assert!(!app_style(tool | app | noact), "a full-screen layer that cannot be activated");
        assert!(app_style(noact), "no-activate alone is not a tool window");
    }

    fn win(process: &str, aumid: &str) -> AppWin {
        AppWin { hwnd: HWND::default(), path: String::new(), process: process.into(), aumid: aumid.into() }
    }

    fn pin(target: &str, process: &str) -> Pin {
        Pin { name: String::new(), target: target.into(), process: process.into() }
    }

    #[test]
    fn a_window_comes_forward_restored_as_it_was() {
        assert_eq!(bring_how(false, true, true), Bring::Activate, "showing: only activated");
        assert_eq!(bring_how(true, true, true), Bring::Maximized, "minimized from maximized: back maximized in one step");
        assert_eq!(bring_how(true, false, true), Bring::Switch, "no placement to set: switched to");
        assert_eq!(bring_how(true, true, false), Bring::Switch);
    }

    #[test]
    fn a_tile_click_minimizes_only_its_lone_window_in_front() {
        let w = |n: usize| HWND(n as *mut _);
        assert_eq!(tile_click(&[w(1)], w(1)), (w(1), true), "its only window in front goes down");
        assert_eq!(tile_click(&[w(1)], w(9)), (w(1), false), "another app in front: it comes forward");
        assert_eq!(tile_click(&[w(1)], HWND::default()), (w(1), false), "nothing in front");
        assert_eq!(tile_click(&[w(1), w(2), w(3)], w(3)), (w(1), false), "several: the next one, round");
        assert_eq!(tile_click(&[w(1), w(2)], w(9)), (w(1), false));
    }

    #[test]
    fn open_file_location_follows_shortcuts_and_greys_a_missing_target() {
        let disk = [r"C:\Apps\Tool\tool.exe", r"C:\Menu\Tool.lnk", r"C:\Apps\Tool\Here.lnk", r"C:\Menu\Gone.lnk", r"C:\Menu\Store.lnk", r"C:\Program Files\WindowsApps\Pkg\app.exe"];
        let exists = |p: &str| disk.iter().any(|d| d.eq_ignore_ascii_case(p));
        let listable = |d: &str| !d.contains("windowsapps");
        let of = |file: &str, target: Option<&str>| places_of(file, target, exists, listable);
        assert_eq!(of(r"C:\Apps\Tool\tool.exe", None), [Place::File]);
        assert_eq!(of(r"C:\Menu\Tool.lnk", Some(r"C:\Apps\Tool\tool.exe")), [Place::File, Place::Link]);
        assert_eq!(of(r"C:\Apps\Tool\Here.lnk", Some(r"C:\Apps\Tool\tool.exe")), [Place::File]);
        assert_eq!(of(r"C:\Menu\Gone.lnk", Some(r"C:\Apps\Old\old.exe")), [Place::Gone, Place::Link]);
        assert_eq!(of(r"C:\Apps\Old\old.exe", None), [Place::Gone]);
        assert_eq!(of(r"C:\Menu\Store.lnk", None), [Place::Link]);
        assert_eq!(of(r"C:\Program Files\WindowsApps\Pkg\app.exe", None), []);
        assert_eq!(of(r"Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", None), []);
    }

    #[test]
    fn a_window_goes_to_the_pin_of_its_aumid_else_the_first_of_its_program() {
        let pins = [pin(r"C:\opera\opera.exe", "opera"), pin("opera.webapp.music", "opera"), pin("wt", "WindowsTerminal")];
        assert_eq!(pin_for(&win("opera", "opera.webapp.music"), &pins), Some(1));
        assert_eq!(pin_for(&win("opera", "operasoftware.profile2"), &pins), Some(0));
        assert_eq!(pin_for(&win("opera", ""), &pins), Some(0));
        assert_eq!(pin_for(&win("notepad", ""), &pins), None);
    }

    #[test]
    fn the_hidden_share_counts_the_grid_under_windows() {
        let m = RECT { left: 0, top: 0, right: 1600, bottom: 900 };
        assert_eq!(hidden_share(m, &[]), 0.0);
        assert_eq!(hidden_share(m, &[RECT { left: 0, top: 0, right: 800, bottom: 900 }]), 0.5);
        assert_eq!(hidden_share(m, &[RECT { left: -10, top: -10, right: 2000, bottom: 1000 }]), 1.0);
    }

    #[test]
    fn a_framed_window_overhanging_the_screen_is_not_fullscreen() {
        let m = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert!(whole(RECT { left: 0, top: 0, right: 1921, bottom: 1080 }, m, true));
        assert!(!whole(RECT { left: -8, top: -8, right: 1928, bottom: 1088 }, m, true));
        assert!(whole(RECT { left: -8, top: -8, right: 1928, bottom: 1088 }, m, false));
        assert!(!whole(RECT { left: 0, top: 0, right: 1900, bottom: 1080 }, m, false));
    }
}
