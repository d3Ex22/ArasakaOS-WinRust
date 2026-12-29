//! arasaka-shell: every ArasakaOS surface in one process, sharing one GPU device.
//!   arasaka-shell                     runs the bars
//!   arasaka-shell --snapshot <dir>    writes the primary screen's dock and status bar as raw BGRA files and exits
#![windows_subsystem = "windows"]
mod anim;
mod apps;
mod arrange;
mod bar;
mod bench;
mod boot;
mod config;
mod cpu_temp;
mod desk;
mod dock;
mod doze;
mod flyout;
mod frames;
mod fx;
mod glass;
mod groups;
mod icons;
mod idle;
mod keys;
mod lang;
mod live;
mod marks;
mod media;
mod notif;
mod nvidia;
mod pace;
mod panel;
mod park;
mod radio;
mod rail;
mod rain;
mod script;
mod sizes;
mod shards;
mod skin;
mod slots;
mod snap;
mod start;
mod stats;
mod status;
mod tray;
mod wall;
mod widgets;
mod wifi;
mod winmenu;
mod wipe;

use pace::{KillTimer, SetTimer};
use arasaka_ui::{D2D_RECT_F, Gpu, Instant, Surface, motion, rect, rgba};
use live::Change;
use slots::Prim;
use winrust_common::{power::Action, style::Side, theme::{self, Element, Slot, Tok}};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicBool, AtomicIsize, Ordering::{Relaxed, SeqCst}},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Dwm::{DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE, DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties},
        Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromRect, MonitorFromWindow},
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
            LibraryLoader::GetModuleHandleW,
            Power::{HPOWERNOTIFY, POWERBROADCAST_SETTING, RegisterPowerSettingNotification, UnregisterPowerSettingNotification},
            RemoteDesktop::{
                NOTIFY_FOR_THIS_SESSION, WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTSFreeMemory, WTSINFOEXW, WTSQuerySessionInformationW,
                WTSRegisterSessionNotification, WTSSessionInfoEx, WTSUnRegisterSessionNotification,
            },
            SystemInformation::GetLocalTime,
            SystemServices::GUID_CONSOLE_DISPLAY_STATE,
            Threading::GetCurrentProcessId,
        },
        UI::{
            Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI, SetProcessDpiAwarenessContext},
            Input::{RAWINPUTDEVICE, RIDEV_INPUTSINK, RIDEV_REMOVE, RegisterRawInputDevices},
            Input::KeyboardAndMouse::{GetKeyboardLayout, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY, VK_D, VK_E, VK_ESCAPE, VK_LWIN, VK_S, VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP},
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, Result, w},
};

#[derive(Clone, PartialEq)]
struct Screen {
    rect: RECT,
    primary: bool,
    scale: f32,
}

/// The local time, frozen on the bench.
fn local_time() -> windows::Win32::Foundation::SYSTEMTIME {
    if bench::on() {
        return bench::TIME;
    }
    unsafe { GetLocalTime() }
}

fn screens() -> Vec<Screen> {
    if bench::on() {
        return bench::screens();
    }
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        let out = unsafe { &mut *(out.0 as *mut Vec<Screen>) };
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let (mut dx, mut dy) = (96, 96);
        unsafe {
            if GetMonitorInfoW(m, &mut info).as_bool() {
                let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
                out.push(Screen { rect: info.rcMonitor, primary: info.dwFlags & MONITORINFOF_PRIMARY != 0, scale: dx as f32 / 96.0 });
            }
        }
        true.into()
    }
    let mut out = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut out as *mut _ as isize));
    }
    out
}

fn now() -> (String, String) {
    let t = local_time();
    (lang::time(&t), lang::short_date(&t))
}

/// The keyboard layout of the window in front, as Windows names it in three letters (FRA, ENG...).
fn lang() -> String {
    if bench::on() {
        return "FRA".into();
    }
    let id = unsafe { GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), None)) }.0 as usize & 0xFFFF;
    let mut name = [0u16; 9];
    let n = unsafe { windows::Win32::Globalization::GetLocaleInfoW(id as u32, windows::Win32::Globalization::LOCALE_SABBREVLANGNAME, Some(&mut name)) };
    if n > 1 { String::from_utf16_lossy(&name[..n as usize - 1]).to_uppercase() } else { "FRA".into() }
}

/// An app of the dock: a pin with its open windows, or an open app that is not pinned.
struct Entry {
    key: String,
    pin: Option<usize>,
    path: String,
    name: String,
    process: String,
    windows: Vec<HWND>,
}

enum Part {
    Dock(dock::Dock),
    Tray(bar::Tray),
}

struct Win {
    hwnd: HWND,
    surface: Surface,
    part: Part,
    look: bar::Look,
    screen: RECT,
    /// Where the window stands on its own while it reaches out to the screen's edge for a slide.
    grown: std::cell::Cell<Option<RECT>>,
    /// When it started coming out, until it stands.
    came: std::cell::Cell<Option<Instant>>,
}

struct App {
    gpu: Gpu,
    wins: Vec<Win>,
    pins: Vec<config::Pin>,
    scanner: apps::Scanner,
    entries: Vec<Entry>,
    dock_key: String,
    art: HashMap<String, bar::Art>,
    bin: String,
    clock_key: String,
    anim_at: Instant,
    menu_win: HWND,
    menu_surface: Surface,
    menu: Option<OpenMenu>,
    /// Windows' rows of the desktop's menu as last listed: the next one opens with them.
    windows_rows: Rc<Vec<winmenu::Row>>,
    /// Start or Win+X is opening in place of the other: the bars they stand on stay out meanwhile.
    reopening: bool,
    hook: Option<HHOOK>,
    peek_win: HWND,
    peek_surface: Surface,
    peek: Option<OpenPeek>,
    /// The running app tile under the pointer, whose previews show after a short wait.
    peek_aim: Option<(HWND, usize)>,
    switch_win: HWND,
    switch_surface: Surface,
    switch: Option<Switch>,
    osd_win: HWND,
    osd_surface: Surface,
    /// A notification shows in the OSD: the next ones wait in `notif::FRESH` until it goes.
    toast: bool,
    /// At the bottom of a screen an app covers, while the pointer waits there: the bar filling up until the dock comes.
    hint_win: HWND,
    hint: Surface,
    hint_fill: Surface,
    covers: Vec<Cover>,
    show_ticks: u32,
    idle: bool,
    /// The last input when the idle began: any later one ends it.
    idle_input: u32,
    /// The session is locked, or the screens are off: nothing moves, as under a game.
    locked: bool,
    dark: bool,
    /// The watch timers running now, one bit per id: see `watches`.
    armed: u32,
    /// Where the pointer was at the last look at the edges, and for how many it has not moved.
    rest: (POINT, u32),
    /// When the pointer last moved.
    stirred: Instant,
    /// The pointer rests: its next move is heard instead of looked for.
    hearing: bool,
    /// After something held the idle off, it is not looked for again before this.
    idle_check: Instant,
    /// Smart idle's curtain: per screen, a window over the apps showing the desktop live (a DWM thumbnail of it).
    curtains: Vec<(HWND, isize)>,
    /// Its opacity, 0 to 1, and where it is going: (start, from, to).
    curtain_level: f32,
    curtain_fade: Option<(Instant, f32, f32)>,
    press: Option<Press>,
    reveal: std::time::Duration,
    /// The window in front, whether it is maximized and the edges of each screen it reaches, as last seen.
    zoom: (HWND, bool, Vec<u32>),
    start: panel::Start,
    fly: flyout::Fly,
    desk: desk::Desk,
    stats: stats::Stats,
    frames: frames::Frames,
    winfx: frames::WinFx,
    /// Where the window modules in other programs post, and the style they read; none in the benches.
    hub: Option<arasaka_winfx::hub::Hub>,
    /// The frame each window had before a maximize or restore the module holds, until it stands in its new one.
    placing: HashMap<isize, RECT>,
    /// The tiles of open apps that are not pinned, in the order they first appeared.
    order: Vec<String>,
    // WinRust's bar settings, read at start: the shell starts again when its settings window changes them
    /// The bar hides until the pointer rests on the bottom edge.
    autohide: bool,
    /// Each dock shows only the open apps of its own screen.
    own_screen: bool,
    places: bar::Places,
    /// The look every element was last drawn with, and what the bars were built from besides it.
    drawn: live::Keys,
    bars_key: String,
    /// The settings window's ▶: what puts back the animation played, and the next slot of a whole set.
    undo: Option<Undo>,
    next_play: Option<usize>,
}

/// What ends an animation played from the settings window, once it has been seen.
#[derive(Clone, Copy)]
enum Undo {
    CloseMenu,
    /// Start closes and the focus goes back to the window that had it.
    CloseStart(HWND),
    Wake,
    /// The bars of this screen, hidden, come back.
    Reveal(RECT),
    Sweep,
    Unhover(HWND),
    /// The switcher moves to the next card, then closes.
    MoveSwitch,
    CloseSwitch,
}

#[derive(Clone, Copy, PartialEq)]
enum Input {
    Move,
    Press,
}

/// Is window `h` on `screen`?
fn on_screen(h: HWND, screen: RECT) -> bool {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() && info.rcMonitor == screen }
}

/// A left press on a pinned tile: a click, or a drag once it moved 8 px.
struct Press {
    dock: HWND,
    app: usize,
    at: (f32, f32),
    /// The pointer's distance from the tile's left edge.
    grab: f32,
    moved: bool,
}

/// A screen and its bar: an app that takes the screen hides the bar; resting the pointer on the bottom edge brings it
/// back over the app until the pointer leaves it.
struct Cover {
    rect: RECT,
    /// The edge the bars stand on, and how deep they reach in from it.
    side: Side,
    depth: i32,
    state: apps::Cover,
    /// When a fullscreen app last left the screen, while the bar waits to be sure.
    free_since: Option<Instant>,
    /// The widgets keep off the screen: an app fills it.
    away: bool,
    over: bool,
    edge: Option<Instant>,
    /// Out over the app for Start or Win+X, which stand on the dock, until they close.
    held: bool,
}

impl Cover {
    /// Its bars show: no app takes the screen, the pointer called them back, or Start or Win+X stands on them.
    fn bars(&self, autohide: bool) -> bool {
        self.over || self.held || (!autohide && self.state == apps::Cover::Free)
    }

    /// Called back by the pointer, it goes once nothing `kept` it for `stay`.
    fn leaves(&mut self, now: Instant, kept: bool, stay: std::time::Duration) {
        if kept {
            self.edge = Some(now);
        }
        if self.edge.is_some_and(|t| now - t > stay) {
            (self.over, self.edge) = (false, None);
        }
    }

    /// The pointer is the user's, not the fullscreen app's: shown, and not left `still` where the app took the mouse.
    fn pointed(&self, hidden: bool, still: std::time::Duration) -> bool {
        self.state != apps::Cover::Full || (!hidden && still < ABANDONED)
    }

    /// Start or Win+X opens (`on`) or closes on this screen: whether its bars come out (`Some(true)`) or go back.
    fn hold(&mut self, on: bool, autohide: bool) -> Option<bool> {
        if on == self.held || (on && self.bars(autohide)) {
            return None;
        }
        self.held = on;
        Some(on).filter(|_| on || !self.bars(autohide))
    }

    /// An app takes the screen or leaves it (`state`), Start or Win+X standing on its bars (`stood`) or not: whether
    /// they come out (`Some(true)`) or go back.
    fn take(&mut self, state: apps::Cover, stood: bool, autohide: bool) -> Option<bool> {
        let (was_free, shown) = (self.state == apps::Cover::Free, self.bars(autohide));
        self.state = state;
        if was_free == (state == apps::Cover::Free) {
            return None;
        }
        if was_free && stood {
            self.held |= !autohide;
            return None;
        }
        (self.over, self.edge) = (false, None);
        Some(self.bars(autohide)).filter(|&on| on != shown)
    }
}

/// The Alt+Tab switcher: every open window, the last used first, in the dock previews' cards.
struct Switch {
    view: dock::Peek,
    windows: Vec<HWND>,
    thumbs: Thumbs,
    /// The pointer when the switcher opened: a window opening under a still pointer sends a move, which must not pick
    /// the card under it.
    still: Option<POINT>,
    /// The pointer picks the card it rests on.
    hover: bool,
}

struct OpenPeek {
    view: dock::Peek,
    entry: String,
    aim: (HWND, usize),
    windows: Vec<HWND>,
    thumbs: Thumbs,
}

/// The windows' live pictures over a preview window, by card: DWM draws them over our surface whatever its
/// animation does, so they come in once it opened, fading in from `from`.
#[derive(Default)]
struct Thumbs {
    all: Vec<(usize, isize)>,
    from: Option<Instant>,
    /// They were last placed still fading in.
    short: std::cell::Cell<bool>,
}

impl Thumbs {
    /// Registers the pictures of `windows` on `win` in `order` (the last on top), `after` ms from now, placed as
    /// `view` lays them out; a minimized window has none and keeps its icon.
    fn new(win: HWND, windows: &[HWND], order: impl Iterator<Item = usize>, view: &dock::Peek, after: f32) -> Self {
        let mut t = Thumbs { all: Vec::new(), from: Some(Instant::now() + std::time::Duration::from_millis(after as u64)), short: Default::default() };
        for k in order {
            let Some(&h) = windows.get(k).filter(|&&h| !unsafe { IsIconic(h) }.as_bool()) else { continue };
            if view.thumb(k).is_some()
                && let Ok(id) = unsafe { DwmRegisterThumbnail(win, h) }
            {
                t.all.push((k, id));
            }
        }
        t.place(view);
        t
    }

    /// How far they faded in, 0 to 1.
    fn shown(&self) -> f32 {
        self.from.map_or(1.0, |at| Instant::now().checked_duration_since(at).map_or(0.0, |d| (d.as_secs_f32() * 1000.0 / theme::of(Element::AltTab).get(Tok::Gone)).min(1.0)))
    }

    /// Last placed still fading in: placed again on the next frame.
    fn fading(&self) -> bool {
        self.short.get()
    }

    fn place(&self, view: &dock::Peek) {
        let k = self.shown();
        self.short.set(!self.all.is_empty() && k < 1.0);
        for &(i, t) in &self.all {
            place_thumb(t, view.thumb(i).map(|(r, a)| (r, a * k)));
        }
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        for &(_, t) in &self.all {
            unsafe {
                let _ = DwmUnregisterThumbnail(t);
            }
        }
    }
}

/// What a menu row does. App rows act on the entry the menu was opened on, found again by its key.
#[derive(Clone, Copy)]
enum Op {
    Window(HWND),
    New,
    Admin,
    /// The app's file, or its shortcut's target, in its folder.
    Folder,
    /// The shortcut itself in its folder.
    LinkFolder,
    /// A greyed row: nothing to do.
    Off,
    Minimize,
    Restore,
    Pin,
    Unpin,
    Close,
    Kill,
    OpenBin,
    EmptyBin,
    OpenDownloads,
    Launch(&'static str),
    LaunchAdmin(&'static str),
    Run(&'static str, &'static str),
    Keys(&'static [VIRTUAL_KEY]),
    RunBox,
    Power(Action),
    Sleep,
    NetConnect,
    NetDisconnect,
    NetForget,
    /// A notification-area icon, by its index.
    Tray(usize),
    /// Safe removal of the USB disk that holds this drive letter.
    Eject(char),
    /// An app group of the desktop menus, by its place in `groups::folders`.
    Group(usize),
    /// Takes an entry off the desktop menus.
    Hide,
    /// What the desktop rail offers on its groups and apps.
    Rail(arrange::Act),
    /// WinRust's settings window, in the style it sets.
    Look,
    NextWall,
    /// A row of Windows' desktop menu, by its place in the open menu's list: its submenu, or what it does.
    Windows(usize),
    /// The rows of Windows' desktop menu under one of them that the menu before had no room for.
    MoreWindows(Option<usize>, usize),
    Paste,
}

/// The Win+X menu of Windows, with its shutdown submenu laid out flat at the end.
const START_MENU: &[(lang::Tr, bool, Op)] = &[
    (lang::APPS_INSTALLED, false, Op::Launch("ms-settings:appsfeatures")),
    (lang::POWER_OPTIONS, false, Op::Launch("ms-settings:powersleep")),
    (lang::EVENT_VIEWER, false, Op::Launch("eventvwr.msc")),
    (lang::SYSTEM, false, Op::Launch("ms-settings:about")),
    (lang::DEVICE_MANAGER, false, Op::Launch("devmgmt.msc")),
    (lang::NETWORK_CONNECTIONS, false, Op::Launch("ms-settings:network")),
    (lang::DISK_MANAGEMENT, false, Op::Launch("diskmgmt.msc")),
    (lang::COMPUTER_MANAGEMENT, false, Op::Launch("compmgmt.msc")),
    (lang::TERMINAL, false, Op::Launch("wt.exe")),
    (lang::TERMINAL_ADMIN, false, Op::LaunchAdmin("wt.exe")),
    (lang::TASK_MANAGER, false, Op::Launch("taskmgr.exe")),
    (lang::SETTINGS, false, Op::Launch("ms-settings:")),
    (lang::ARASAKA_SETTINGS, false, Op::Look),
    (lang::FILE_EXPLORER, false, Op::Keys(&[VK_LWIN, VK_E])),
    (lang::SEARCH, false, Op::Keys(&[VK_LWIN, VK_S])),
    (lang::RUN, false, Op::RunBox),
    (lang::DESKTOP, false, Op::Keys(&[VK_LWIN, VK_D])),
    (lang::SIGN_OUT, true, Op::Power(Action::SignOut)),
    (lang::SLEEP, true, Op::Sleep),
    (lang::RESTART, true, Op::Power(Action::Restart)),
    (lang::SHUT_DOWN, true, Op::Power(Action::ShutDown)),
];

/// A right click on the desktop itself, off the rail, after the rows Windows and the apps add to it.
const DESK_MENU: &[(lang::Tr, bool, Op)] = &[
    (lang::WALLPAPER, false, Op::NextWall),
    (lang::DISPLAY_SETTINGS, false, Op::Launch("ms-settings:display")),
    (lang::PERSONALIZE, false, Op::Launch("ms-settings:personalization")),
    (lang::ARASAKA_SETTINGS, false, Op::Look),
];

/// What Windows offers on a right click on the same taskbar icons.
fn tray_menu(action: bar::TrayAction) -> (lang::Tr, &'static [(lang::Tr, bool, Op)]) {
    match action {
        bar::TrayAction::Hidden => (lang::HIDDEN_ICONS, &[(lang::ARASAKA_SETTINGS, false, Op::Look)]),
        bar::TrayAction::Network => (lang::NETWORK, &[
            (lang::TROUBLESHOOT, false, Op::Launch("ms-settings:troubleshoot")),
            (lang::NETWORK_INTERNET, false, Op::Launch("ms-settings:network")),
        ]),
        bar::TrayAction::Bluetooth => (lang::BLUETOOTH, &[
            (lang::ADD_BLUETOOTH, false, Op::Launch("ms-settings:bluetooth")),
            (lang::SEND_RECEIVE_FILE, false, Op::Run("fsquirt.exe", "")),
            (lang::BLUETOOTH_SETTINGS, false, Op::Launch("ms-settings:bluetooth")),
        ]),
        bar::TrayAction::Keyboard => (lang::TOUCH_KEYBOARD, &[(lang::KEYBOARD_SETTINGS, false, Op::Launch("ms-settings:typing"))]),
        bar::TrayAction::Volume => (lang::SOUND, &[
            (lang::VOLUME_MIXER, false, Op::Launch("ms-settings:apps-volume")),
            (lang::SOUND_SETTINGS, false, Op::Launch("ms-settings:sound")),
            (lang::SOUND_TROUBLESHOOT, false, Op::Launch("ms-settings:troubleshoot")),
        ]),
        bar::TrayAction::Lang => (lang::LANGUAGE, &[
            (lang::REGION_LANGUAGE, false, Op::Launch("ms-settings:regionlanguage")),
            (lang::KEYBOARD_SETTINGS, false, Op::Launch("ms-settings:typing")),
        ]),
        bar::TrayAction::Clock => (lang::DATE_TIME, &[
            (lang::DATE_TIME_SETTINGS, false, Op::Launch("ms-settings:dateandtime")),
            (lang::NOTIFICATION_SETTINGS, false, Op::Launch("ms-settings:notifications")),
        ]),
    }
}

fn rows_of(table: &[(lang::Tr, bool, Op)]) -> Vec<(String, bool, Op)> {
    table.iter().map(|&(s, warn, op)| (lang::tr(s).to_string(), warn, op)).collect()
}

/// "Open file location" for an app's file and, when it is a shortcut from another folder, "Open shortcut location".
fn place_rows(file: &str) -> Vec<(String, bool, Op)> {
    apps::places(file)
        .into_iter()
        .map(|p| match p {
            apps::Place::File => (lang::tr(lang::OPEN_LOCATION).into(), false, Op::Folder),
            apps::Place::Gone => (lang::tr(lang::TARGET_GONE).into(), false, Op::Off),
            apps::Place::Link => (lang::tr(lang::OPEN_LINK_LOCATION).into(), false, Op::LinkFolder),
        })
        .collect()
}

struct OpenMenu {
    menu: bar::Menu,
    ops: Vec<Op>,
    entry: String,
    /// The window it was opened over, and since when the pointer is off both.
    from: HWND,
    out: Option<Instant>,
    windows: Option<WindowsRows>,
}

/// Windows' part of the desktop's menu.
struct WindowsRows {
    rows: Rc<Vec<winmenu::Row>>,
    /// Ends with the menu that holds it.
    helper: winmenu::Helper,
    /// The desktop's menu itself, not one of its submenus.
    first: bool,
}

const T_CLOCK: usize = 1;
const T_STATS: usize = 31;
/// Waits for a screen change to settle before comparing the screens.
const T_SCREENS: usize = 19;
/// The screens the shell was built for.
static SCREENS: std::sync::Mutex<Vec<Screen>> = std::sync::Mutex::new(Vec::new());
/// `settings_key()` when the shell started.
static STARTED_WITH: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// What the shell is built from that it cannot take live: the bars' screens and hiding, the language, the widgets
/// turned on or off. look.txt, the bars' sizes and places and the animations are taken live.
fn settings_key() -> String {
    use winrust_common::style;
    let flags = (style::autohide(), style::start_left(), winrust_common::look::fr(), config::bar_opt("own-monitor"));
    format!("{flags:?} {}", theme_key(&config::theme()))
}

/// What of theme.json the shell only reads at start: the widgets' settings and the icon set, read once by icons.rs.
fn theme_key(theme: &str) -> String {
    format!("{} {:?}", config::widget_settings(theme).0, winrust_common::arasaka::theme_value(theme, Some("icons"), "set"))
}

/// What the bars are built from besides look.txt: their sizes, skins and places.
fn bars_key() -> String {
    // the widgets' spacing is laid out again on its own
    let unspaced = |l: bar::Look| bar::Look { edge: 0.0, gap: 0.0, ..l };
    let dock = bar::Look::new(1.0);
    format!("{:?} {:?} {:?} {}", unspaced(dock), unspaced(bar::Look::tray(1.0)), bar::Places::read(), dock.bars_gap())
}

const BARS: [Element; 3] = [Element::Dock, Element::StatusBar, Element::SecondBar];
const DESK: [Element; 5] = [Element::Clock, Element::Gauges, Element::Rail, Element::Player, Element::Actions];
/// Built anew each time they show: one open now is closed.
const POPUPS: [Element; 4] = [Element::Menus, Element::Toasts, Element::Osd, Element::AltTab];

/// Which bars each screen got: another arrangement takes other windows, so the shell starts again for it.
static ARRANGED: std::sync::Mutex<(bool, bool)> = std::sync::Mutex::new((false, false));

fn arranged(l: &winrust_common::theme::Layout) -> (bool, bool) {
    bar::bars_on(false, l)
}

/// The live widget settings the desktop was last laid out with.
static LAID_WITH: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// A broadcast of WinRust's settings window: each element takes what changed of its look live; a setting the shell
/// cannot take live is a new start.
fn restyle(hwnd: HWND) {
    look_again();
    unsafe { SetTimer(Some(hwnd), T_RESTYLE, 1100, None) };
}

fn look_again() {
    if STARTED_WITH.get().is_some_and(|k| *k != settings_key()) {
        return restart();
    }
    with_app(App::take_look);
    relay();
}

fn relay() {
    let live = config::widget_settings(&config::theme()).1;
    with_app(|a| {
        let mut laid = LAID_WITH.lock().unwrap();
        if *laid != live {
            a.respace()?;
            *laid = live;
        }
        Ok(())
    });
}

/// Looks at the settings again after a broadcast that seemed to change nothing.
const T_RESTYLE: usize = 29;

/// The single-instance mutex, let go of before a restart.
static SINGLE: AtomicIsize = AtomicIsize::new(0);

/// Starts the shell again, for new screens or an Explorer kept as the shell that went: every window is built for the screens and the desktop
/// window Explorer had when we started.
fn restart() {
    restart_with(false);
}

/// `soft`: the card did not hold, the processor draws.
fn restart_with(soft: bool) {
    // once: a failed start is not tried again on every message that finds the device still lost
    static TRIED: AtomicBool = AtomicBool::new(false);
    if TRIED.swap(true, Relaxed) {
        return;
    }
    // before the new shell starts: the two would share the screens and the keys meanwhile
    finish();
    let single = SINGLE.swap(0, Relaxed);
    if single != 0 {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(windows::Win32::Foundation::HANDLE(single as *mut _));
        }
    }
    let mut args = vec![winrust_common::arasaka::RESTART_ARG.to_string()];
    args.extend(soft.then(|| winrust_common::arasaka::SOFT_ARG.to_string()));
    args.extend(park::wait_arg(soft));
    // with no new shell started, this one stays: a broken surface beats no desktop at all
    if std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(args).spawn()).is_err() {
        return;
    }
    end();
}

/// Waits for the programs being started: the end of the process would take them with it.
fn finish() {
    apps::finish_starts(STARTS_END);
    arasaka_winfx::inject::settle();
}

/// Ends the process now. Not exit(): unloading the drivers' DLLs can hang it for good, its windows left on screen.
fn end() -> ! {
    unsafe {
        let _ = windows::Win32::System::Threading::TerminateProcess(windows::Win32::System::Threading::GetCurrentProcess(), 0);
    }
    unreachable!()
}

/// What the end of the process leaves to the programs asked for just before it.
const STARTS_END: std::time::Duration = std::time::Duration::from_secs(2);
/// Watches "Show desktop" put the windows down.
const T_SHOWDESK: usize = 15;
/// The curtain's fade, on the beat.
const T_CURTAIN: usize = 16;
/// Shell surfaces that may take the focus while the desktop is shown: the desktop stays up for them.
const SHELL_UI: [&str; 7] = ["Windows.UI.Core.CoreWindow", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "XamlExplorerHostIslandWindow", "TopLevelWindowForOverflowXamlIsland", "ForegroundStaging", "MultitaskingViewFrame"];
const T_ANIM: usize = 2;
const T_SCAN: usize = 3;
const T_BIN: usize = 4;
/// How long the bin's size waits while a game runs, before it is looked at again.
const BIN_LATER_MS: u32 = 60_000;
const WM_SIZES: u32 = WM_APP + 1;
/// Posted by notif::poll: new notifications wait in notif::FRESH.
const WM_TOAST: u32 = WM_APP + 17;
const WM_WINEVENT: u32 = WM_APP + 2;
const WM_BIN: u32 = WM_APP + 3;
const WM_CLOSEMENU: u32 = WM_APP + 4;
pub(crate) const WM_MOUSELEAVE: u32 = 0x02A3;
const T_PEEK: usize = 5;
const T_PEEK_HIDE: usize = 6;
const T_REPEEK: usize = 7;
const PEEK_MAX: usize = 8;
const T_OSD: usize = 8;
const T_OSD_GONE: usize = 24;
const T_MENU_GONE: usize = 25;
const T_BAR_GONE: usize = 27;
pub(crate) const T_RUB_OUT: usize = 61;
/// What an animation leaves goes this long after it.
pub(crate) const AFTER_MS: u32 = 20;
/// An open menu looks where the pointer is: off the menu and the window it came from for a while, it closes.
const T_MENU_LEAVE: usize = 30;
const MENU_LEAVE_MS: u128 = 400;
const WM_STARTREAD: u32 = WM_APP + 8;
/// The shell tells of a change in the recycle bin; the size is read once its burst is over, by T_BIN.
const WM_BINCHANGE: u32 = WM_APP + 18;
const T_EDGE: usize = 10;
const T_FORWARD: usize = 32;
/// The screens are looked at again when a fullscreen app's wait ends, whether the pointer moves or not.
const T_COVER: usize = T_FORWARD + 1;
/// How long a window brought forward has to come out from under a game by itself.
const FORWARD_MS: u32 = 250;
/// A pointer this still over a bar called back over a fullscreen app was left there by the app: many games read the mouse
/// without moving it.
const ABANDONED: std::time::Duration = std::time::Duration::from_secs(4);
const LOOK_MS: u32 = 100;
/// The glitches are rolled for each of these ticks.
const GLITCH_MS: u32 = 250;
/// When the desktop's first neon flicker and glitch surge come.
const NEON_FIRST_MS: u32 = 12_000;
const SURGE_FIRST_MS: u32 = 90_000;
/// Looks at the edges that find the pointer where it was before its next move is heard instead.
const REST_LOOKS: u32 = 20;
/// The generic desktop usages of raw input.
const MOUSE: u16 = 2;
const KEYBOARD: u16 = 6;

/// Hears the next inputs of these devices wherever they go (WM_INPUT), or no more.
fn raw_input(usages: &[u16], on: bool) {
    let (flags, target) = if on { (RIDEV_INPUTSINK, host()) } else { (RIDEV_REMOVE, HWND::default()) };
    let devices: Vec<_> = usages.iter().map(|&usage| RAWINPUTDEVICE { usUsagePage: 1, usUsage: usage, dwFlags: flags, hwndTarget: target }).collect();
    unsafe {
        let _ = RegisterRawInputDevices(&devices, size_of::<RAWINPUTDEVICE>() as u32);
    }
}

/// Whether a popup shows over the app that takes its screen: an exclusive fullscreen game would drop out of fullscreen
/// under it, so the popup waits or stays away; a borderless one it covers like any window.
fn shows_over(full: bool, exclusive: bool) -> bool {
    !(full && exclusive)
}

/// Whether the pointer picks the switcher's card under it. Not over a fullscreen game: it holds the pointer at the
/// screen's centre, under the switcher, and moves it there again and again, which would pick a card on its own.
fn switch_hovers(off: bool, full: bool) -> bool {
    !off && !full
}

/// Puts the window in front first on the switcher and gives the card it opens on: the window before it, the last one
/// `back`. A window always on top comes before the one in front in Z order, which would then be picked itself; with no
/// app in front, the first is the one to come back to. One that `floats` keeps its card but is never the one gone back
/// to, unless it is the only other.
fn switch_first<T>(open: &mut [T], front: impl Fn(&T) -> bool, floats: impl Fn(&T) -> bool, back: bool) -> usize {
    let at = open.iter().position(front);
    if let Some(i) = at {
        open[..=i].rotate_right(1);
    }
    let last = open.len().saturating_sub(1);
    let next = usize::from(at.is_some());
    if back { last } else { (next..open.len()).find(|&i| !floats(&open[i])).unwrap_or(next.min(last)) }
}

/// Whether the Windows key and Ctrl+Esc open Start: always outside a game, in one unless set to keep the game. Windows'
/// own Start never opens either way.
fn start_in_game(full: bool, keep_game: bool) -> bool {
    !(full && keep_game)
}

/// How long a screen a fullscreen app left stays free before its bar comes back.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(1500);

/// How long until the first of the fullscreen apps' waits that `since` began ends, at `now`.
fn next_settle(since: impl Iterator<Item = Instant>, now: Instant) -> Option<std::time::Duration> {
    since.map(|t| SETTLE.saturating_sub(now - t)).min()
}

/// The hidden window that hears about windows opening, closing and taking the focus.
static HOST: AtomicIsize = AtomicIsize::new(0);
static MENU: AtomicIsize = AtomicIsize::new(0);
static PEEK: AtomicIsize = AtomicIsize::new(0);
static START: AtomicIsize = AtomicIsize::new(0);
static FLY: AtomicIsize = AtomicIsize::new(0);
static SWITCHER: AtomicIsize = AtomicIsize::new(0);
thread_local! { static APP: RefCell<Option<App>> = const { RefCell::new(None) }; }

fn host() -> HWND {
    held(&HOST)
}

/// The window kept in `at`.
fn held(at: &AtomicIsize) -> HWND {
    HWND(at.load(Relaxed) as *mut _)
}

/// Where the pointer is on the screens.
fn cursor() -> Option<POINT> {
    let mut at = POINT::default();
    unsafe { GetCursorPos(&mut at) }.ok().map(|_| at)
}

/// Where window `h` stands; nowhere when it is gone.
fn window_rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(h, &mut r) };
    r
}

/// Asks for a WM_MOUSELEAVE once the pointer leaves `hwnd`.
fn track_leave(hwnd: HWND) {
    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
    unsafe {
        let _ = TrackMouseEvent(&mut t);
    }
}

/// Hides popup `win` and lets go of its surface.
fn put_away(gpu: &Gpu, win: HWND, s: &mut Surface) -> Result<()> {
    unsafe {
        let _ = ShowWindow(win, SW_HIDE);
    }
    gpu.release(s)
}

/// Puts a bar over every other window, those always on top too.
fn raise(bar: HWND) {
    unsafe {
        let _ = SetWindowPos(bar, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// Where `w`'s window stands on its own on the screens, for the glass under it.
fn origin(w: &Win) -> (f32, f32) {
    let r = stands(w);
    (r.left as f32, r.top as f32)
}

/// `w`'s window, without what it reaches out to while its bar comes out.
fn stands(w: &Win) -> RECT {
    w.grown.get().unwrap_or_else(|| window_rect(w.hwnd))
}

/// How far `w`'s bar stands from its window's corner.
fn reach(w: &Win) -> Option<(i32, i32)> {
    let rest = w.grown.get()?;
    let mut r = RECT::default();
    unsafe { GetWindowRect(w.hwnd, &mut r) }.ok()?;
    Some((rest.left - r.left, rest.top - r.top))
}

/// The point (`x`, `y`) of window `hwnd` in the bar it holds.
fn in_bar(hwnd: HWND, (x, y): (i32, i32)) -> (i32, i32) {
    let off = APP.with(|a| a.try_borrow().ok()?.as_ref()?.wins.iter().find(|w| w.hwnd == hwnd).and_then(reach));
    off.map_or((x, y), |(dx, dy)| (x - dx, y - dy))
}

impl App {
    fn paint(&self, w: &Win) -> Result<()> {
        let at = origin(w);
        self.gpu.frame(&w.surface, |dc| match &w.part {
            Part::Dock(d) => d.paint(&self.gpu, dc, at),
            Part::Tray(t) => t.paint(&self.gpu, dc, at),
        })
    }

    fn entries(&mut self) -> Vec<Entry> {
        let open = if bench::on() { Vec::new() } else { self.scanner.scan(unsafe { GetCurrentProcessId() }) };
        let mut out: Vec<Entry> = self
            .pins
            .iter()
            .enumerate()
            .map(|(i, p)| Entry { key: format!("p{i}|{}", p.target), pin: Some(i), path: p.target.clone(), name: p.name.clone(), process: p.process.clone(), windows: Vec::new() })
            .collect();
        let mut loose: Vec<Entry> = Vec::new();
        for w in &open {
            if let Some(i) = apps::pin_for(w, &self.pins) {
                out[i].windows.push(w.hwnd);
                continue;
            }
            if w.process.eq_ignore_ascii_case("explorer") {
                continue;
            }
            // windows of one app share a tile; a web app has its own, and so has each window of a host program
            let key = if apps::is_host(&w.process) { format!("w|{}|{}", w.path, w.hwnd.0 as isize) } else { format!("w|{}|{}", w.path, w.aumid) };
            match loose.iter_mut().find(|e| e.key == key) {
                Some(e) => e.windows.push(w.hwnd),
                None => loose.push(Entry { key, pin: None, path: w.path.clone(), name: apps::title_of(w.hwnd), process: w.process.clone(), windows: vec![w.hwnd] }),
            }
        }
        // windows come in Z order: a tile would jump each time its window comes forward
        self.order.retain(|k| loose.iter().any(|e| e.key == *k));
        for e in &loose {
            if !self.order.contains(&e.key) {
                self.order.push(e.key.clone());
            }
        }
        loose.sort_by_key(|e| self.order.iter().position(|k| *k == e.key));
        out.extend(loose);
        out
    }

    /// A drag reorders the tiles on its own; the next scan comes once it is dropped.
    fn dragging(&self) -> bool {
        self.press.as_ref().is_some_and(|p| p.moved)
    }

    /// Reads the open windows again and redraws the docks.
    fn refresh(&mut self) -> Result<()> {
        if self.dragging() {
            return Ok(());
        }
        self.entries = self.entries();
        // Windows takes back the right to come forward at the next move of the mouse, before most apps have a window
        if self.covers.iter().any(|c| c.state == apps::Cover::Full) {
            self.entries.iter().filter(|e| marks::launching(&e.key)).filter_map(|e| e.windows.first()).for_each(|&h| forward(h));
        }
        marks::greet(self.entries.iter().flat_map(|e| e.windows.iter().copied()));
        self.docks()?;
        self.cover();
        self.acts_beside_dock()?;
        self.marks()
    }

    /// Redraws the docks; rebuilds them when their tiles or what they are inked against change.
    fn docks(&mut self) -> Result<()> {
        let (fg, now) = (apps::foreground(), Instant::now());
        let downloads = sizes::DOWNLOADS.lock().unwrap().clone();
        let own = self.own_screen;
        let screen_of = |e: &Entry| if own { e.windows.first().map_or(0, |&h| unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) }.0 as isize) } else { 0 };
        let key = self.entries.iter().map(|e| format!("{}@{}", e.key, screen_of(e))).chain([self.bin.clone(), downloads.clone(), glass::wall_key().to_string()]).collect::<Vec<_>>().join("\n");
        let rebuild = key != self.dock_key;
        self.dock_key = key;
        for i in 0..self.wins.len() {
            if !matches!(self.wins[i].part, Part::Dock(_)) {
                continue;
            }
            if rebuild {
                let (look, screen) = (self.wins[i].look, self.wins[i].screen);
                let mut tiles = Vec::new();
                for (k, e) in self.entries.iter().enumerate() {
                    if own && e.pin.is_none() && !e.windows.iter().any(|&h| on_screen(h, screen)) {
                        continue;
                    }
                    let art = tile_art(&self.gpu, &mut self.art, &self.pins, look, e, dock::skin_on(look, screen).text())?;
                    tiles.push(dock::AppTile { art, process: e.process.clone(), run: false, on: false, first_extra: e.pin.is_none() && tiles.iter().all(|t: &dock::AppTile| !t.first_extra), entry: k, marks: Default::default(), badge: None });
                }
                let old = match &self.wins[i].part {
                    Part::Dock(d) => Some(d),
                    Part::Tray(_) => None,
                };
                let mut dock = dock::Dock::new(&self.gpu, look, tiles, [&self.bin, &downloads], old, screen)?;
                let side = look.bar_side;
                let lo = bar::ends(side, screen).0;
                let corner = lo + look.side.round() as i32;
                if self.places.split() {
                    let first = look.icon + look.pad * 2.0;
                    let (lo, hi) = bar::ends(side, screen);
                    dock.split((((lo + hi) as f32 - dock.rest_w()) / 2.0 - corner as f32 - first).max(0.0));
                }
                if let Part::Dock(old) = &self.wins[i].part {
                    dock.keep_motion(old);
                }
                let (dw, dh) = (dock.size().0.ceil() as i32, dock.size().1.ceil() as i32);
                if (dw as u32, dh as u32) != (self.wins[i].surface.w, self.wins[i].surface.h) {
                    let m = dock.margin as i32;
                    let a = self.place_tray(screen, bar::along(side, dw, dh) - 2 * m, corner - lo)?;
                    let a = if dock.parts().is_some() { corner } else { a } - m;
                    let w = &mut self.wins[i];
                    let (x, y) = bar::bar_at(side, screen, a, w.look.lift.round() as i32, dw, dh);
                    unsafe { SetWindowPos(w.hwnd, None, x, y, dw, dh, SWP_NOZORDER | SWP_NOACTIVATE)? };
                    self.gpu.resize(&mut w.surface, dw as u32, dh as u32)?;
                }
                self.wins[i].part = Part::Dock(dock);
                clip_dock(&self.wins[i], true);
            }
            let screen = self.wins[i].screen;
            let mut changed = rebuild;
            if let Part::Dock(d) = &mut self.wins[i].part {
                for t in d.apps.iter_mut() {
                    let Some(e) = self.entries.get(t.entry) else { continue };
                    let mine = |h: &HWND| !own || on_screen(*h, screen);
                    let (run, on) = (e.windows.iter().any(mine), e.windows.contains(&fg) && mine(&fg));
                    let (m, badge) = tile_marks(&self.gpu, e, |h| mine(&h), fg, now);
                    changed |= (run, on) != (t.run, t.on) || (&m, &badge) != (&t.marks, &t.badge);
                    (t.run, t.on, t.marks, t.badge) = (run, on, m, badge);
                }
            }
            // a hidden dock is painted whole when it shows again
            if changed && unsafe { IsWindowVisible(self.wins[i].hwnd) }.as_bool() {
                self.paint(&self.wins[i])?;
            }
        }
        // the icons of closed windows go; a pin keeps its own wherever it is dragged
        if rebuild {
            let shown: std::collections::HashSet<String> = self.wins.iter().flat_map(|w| self.entries.iter().map(move |e| (w.look, e, dock::skin_on(w.look, w.screen).text()))).map(|(l, e, ink)| art_key(l, e, &self.pins, ink)).collect();
            self.art.retain(|k, _| shown.contains(k));
        }
        Ok(())
    }

    /// The tiles take what apps last told of their windows. A dock in sight repaints the tiles that changed, and those
    /// that move on a beat, which stops once none moves; a hidden one is painted whole when it shows again.
    fn marks(&mut self) -> Result<()> {
        let (fg, now, own) = (apps::foreground(), Instant::now(), self.own_screen);
        let mut beat = false;
        for i in 0..self.wins.len() {
            let screen = self.wins[i].screen;
            let shown = !self.locked && !self.dark && self.bar_shown(screen);
            let w = &mut self.wins[i];
            let at = origin(w);
            let Part::Dock(d) = &mut w.part else { continue };
            let mut part = None;
            for k in 0..d.apps.len() {
                let Some(e) = self.entries.get(d.apps[k].entry) else { continue };
                let (m, badge) = tile_marks(&self.gpu, e, |h| !own || on_screen(h, screen), fg, now);
                part = [part, d.mark(k, m, badge)].into_iter().flatten().reduce(arasaka_ui::union);
            }
            let moving = d.moving(now).filter(|_| shown);
            beat |= moving.is_some();
            if let Some(r) = [part, moving].into_iter().flatten().reduce(arasaka_ui::union).filter(|_| shown) {
                self.gpu.frame_in(&w.surface, r, |dc| d.paint(&self.gpu, dc, at))?;
            }
        }
        unsafe {
            if beat {
                SetTimer(Some(host()), marks::T_MARKS, marks::BEAT_MS, None);
            } else {
                let _ = KillTimer(Some(host()), marks::T_MARKS);
            }
        }
        Ok(())
    }

    /// The search field's caret blinks while the field is in use.
    fn caret(&mut self) -> Result<()> {
        let mut typing = false;
        for w in &mut self.wins {
            let at = origin(w);
            if let Part::Dock(d) = &mut w.part
                && let Some(r) = d.blink()
            {
                typing = true;
                self.gpu.frame_in(&w.surface, r, |dc| d.paint(&self.gpu, dc, at))?;
            }
        }
        if !typing {
            unsafe {
                let _ = KillTimer(Some(host()), dock::T_CARET);
            }
        }
        Ok(())
    }

    /// The docks' glides run on the compositor's beat.
    fn glide(&mut self) {
        self.anim_at = Instant::now();
        pace::every(host(), T_ANIM, pace::FRAME_MS);
    }

    /// Puts the status bar of `screen` beside a dock `len` long and `side` in from the end of its edge, and gives where
    /// the dock starts along that edge.
    fn place_tray(&self, screen: RECT, len: i32, side: i32) -> Result<i32> {
        let Some(t) = self.wins.iter().find(|w| w.screen == screen && matches!(w.part, Part::Tray(_))) else {
            let (lo, hi) = bar::ends(self.side(screen), screen);
            return Ok((lo + hi - len) / 2);
        };
        let (l, (w, h)) = (t.look, (t.surface.w as i32, t.surface.h as i32));
        let (lo, hi) = bar::ends(l.bar_side, screen);
        let (da, ta) = self.places.xs(lo, hi, (side, l.side.round() as i32), l.bars_gap().round() as i32, len, bar::along(l.bar_side, w, h));
        let (x, y) = bar::bar_at(l.bar_side, screen, ta, l.lift.round() as i32, w, h);
        unsafe { SetWindowPos(t.hwnd, None, x, y, 0, 0, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE)? };
        Ok(da)
    }

    /// The edge the bars of `screen` stand on.
    fn side(&self, screen: RECT) -> Side {
        self.covers.iter().find(|c| c.rect == screen).map_or(Side::Bottom, |c| c.side)
    }

    /// A popup beside the bar in window `hwnd`, `at` along it (from the window's start), or at its start or end.
    fn anchor(&self, hwnd: HWND, at: bar::At, gap: f32) -> Option<bar::Anchor> {
        let w = self.wins.iter().find(|w| w.hwnd == hwnd)?;
        let r = stands(w);
        let side = w.look.bar_side;
        let depth = self.covers.iter().find(|c| c.rect == w.screen).map_or(0, |c| c.depth);
        // a window grown for a slide or a hidden bar leaves its popups at the bar's line or the screen's edge
        let shown = self.bar_shown(w.screen) && unsafe { IsWindowVisible(hwnd) }.as_bool();
        let bar = bar::band(side, w.screen, if shown { depth } else { 0 }, r);
        let at = match at {
            bar::At::Center(c) => bar::At::Center(bar::ends(side, r).0 + c),
            a => a,
        };
        Some(bar::Anchor { side, bar, screen: w.screen, gap: w.look.px(gap).round() as i32, at })
    }

    /// The widgets' settings changed: each look takes the new spacing and the desktop lays its widgets out again.
    fn respace(&mut self) -> Result<()> {
        for w in &mut self.wins {
            w.look = w.look.respaced();
        }
        self.desk.relayout(&self.gpu)?;
        self.acts_beside_dock()
    }

    /// The desktop's action buttons sit on the bars' line at the left: a bar there pushes them past its end, past
    /// Start when it stands alone in the corner.
    fn acts_beside_dock(&mut self) -> Result<()> {
        let Some(host) = self.desk.host_rect() else { return Ok(()) };
        let mut x = 0.0f32;
        for w in self.wins.iter().filter(|w| w.screen == host) {
            let r = window_rect(w.hwnd);
            let end = match &w.part {
                Part::Dock(d) => match d.parts() {
                    Some((start, _)) => Some((r.left - host.left) as f32 + start),
                    None => (self.places.dock == 1).then_some((r.right - host.left) as f32),
                },
                Part::Tray(_) => self.places.tray_left.then_some((r.right - host.left) as f32),
            };
            if let Some(e) = end {
                x = x.max(e + w.look.gap * 0.8);
            }
        }
        self.desk.acts_from(&self.gpu, x)
    }

    /// Draws the status bar button under a press as held down, or lets it go with `None`.
    fn tray_press(&mut self, hwnd: HWND, at: Option<(f32, f32)>) {
        let Some(w) = self.wins.iter_mut().find(|w| w.hwnd == hwnd) else { return };
        let Part::Tray(t) = &mut w.part else { return };
        let slot = at.and_then(|(x, y)| t.hit(x, y));
        if slot != t.pressed {
            t.pressed = slot;
            let w = self.wins.iter().find(|w| w.hwnd == hwnd).unwrap();
            let _ = self.paint(w);
        }
    }

    fn press(&mut self, hwnd: HWND, x: f32, y: f32) {
        self.tray_press(hwnd, Some((x, y)));
        let Some(d) = self.wins.iter().find(|w| w.hwnd == hwnd).and_then(|w| if let Part::Dock(d) = &w.part { Some(d) } else { None }) else { return };
        let Some(dock::Action::App(i)) = d.hit(x, y).and_then(|s| d.action(s)) else { return };
        if self.entries.get(i).is_some_and(|e| e.pin.is_some()) {
            self.press = Some(Press { dock: hwnd, app: i, at: (x, y), grab: d.along(x, y) - d.app_x(i), moved: false });
            unsafe { SetCapture(hwnd) };
        }
    }

    /// Drags the pressed tile with the pointer; over another pinned tile, the two trade places at once.
    fn drag(&mut self, x: f32, y: f32) -> Result<()> {
        let Some(p) = &mut self.press else { return Ok(()) };
        if !p.moved {
            if (x - p.at.0).abs() + (y - p.at.1).abs() < 8.0 {
                return Ok(());
            }
            p.moved = true;
        }
        let (hwnd, from, grab) = (p.dock, p.app, p.grab);
        let Some(w) = self.wins.iter_mut().find(|w| w.hwnd == hwnd) else { return Ok(()) };
        let Part::Dock(d) = &mut w.part else { return Ok(()) };
        let along = d.along(x, y);
        let to = d.hit_along(along).and_then(|s| d.action(s)).and_then(|a| if let dock::Action::App(k) = a { Some(k) } else { None });
        let mut app = from;
        if let Some(to) = to.filter(|&k| k != from && self.entries.get(k).is_some_and(|e| e.pin.is_some())) {
            d.move_app(from, to);
            let e = self.entries.remove(from);
            self.entries.insert(to, e);
            app = to;
        }
        d.drag_to(app, along - grab);
        let glide = d.gliding();
        if let Some(p) = &mut self.press {
            p.app = app;
        }
        let _ = self.close_peek();
        // while the others glide, the beat paints
        if glide {
            self.glide();
            return Ok(());
        }
        let w = self.wins.iter().find(|w| w.hwnd == hwnd).unwrap();
        self.paint(w)
    }

    /// The end of a press: a click, or the drop of a drag, which saves the order shown.
    fn release(&mut self, hwnd: HWND, x: f32, y: f32) -> Result<()> {
        self.tray_press(hwnd, None);
        let Some(p) = self.press.take() else { return Ok(self.click(hwnd, x, y, false)) };
        unsafe {
            let _ = ReleaseCapture();
        }
        if !p.moved {
            return Ok(self.click(hwnd, x, y, false));
        }
        self.put_tile(p.dock, true)
    }

    /// The capture went elsewhere mid-press (UAC, Ctrl+Alt+Del): no button-up will come, the tile goes back.
    fn lost_press(&mut self) -> Result<()> {
        match self.press.take() {
            Some(p) if p.moved => self.put_tile(p.dock, false),
            _ => Ok(()),
        }
    }

    /// The dragged tile lands in `dock`; with `save`, the order shown is kept.
    fn put_tile(&mut self, dock: HWND, save: bool) -> Result<()> {
        if let Some(d) = self.dock_at(dock) {
            d.drop_tile();
        }
        if save && config::reorder(&self.entries.iter().filter_map(|e| e.pin.map(|k| self.pins[k].target.clone())).collect::<Vec<_>>()).is_ok() {
            self.pins = config::pins();
        }
        self.dock_key.clear();
        self.refresh()?;
        self.glide();
        Ok(())
    }

    /// The bars of `screen` come out over an app or go back down, as the dock reveal plays.
    fn show_bar(&self, screen: RECT, on: bool) {
        let play = slots::of(Slot::DockReveal);
        let ms = play.map_or(0.0, |p| p.ms);
        let o = theme::global().opening();
        for w in self.wins.iter().filter(|w| w.screen == screen) {
            let side = w.look.bar_side;
            let upright = bar::vertical(side);
            let rest = stands(w);
            let (sw, sh) = (w.surface.w as i32, w.surface.h as i32);
            let lift = w.look.lift.round() as i32;
            let (dx, dy) = bar::toward(side);
            // the window reaches out to where the bar comes from, its content kept in place: to the nearer end of the
            // edge it slides along, or over the gap to the edge it rises from
            let (start, end) = if upright { (rest.bottom - screen.top, screen.bottom - rest.top) } else { (rest.right - screen.left, screen.right - rest.left) };
            let forward = start < end;
            let (long, deep) = if upright { (sh, sw) } else { (sw, sh) };
            let way = match play.map(|p| p.prim) {
                Some(Prim::Slide) => {
                    let off = if forward { start - long } else { 0 };
                    let (size, away) = (start.min(end), if forward { -long } else { end });
                    let turned = |along: i32, across: i32| if upright { (across, along) } else { (along, across) };
                    let away = turned(away, 0);
                    Some((turned(off, 0), turned(size, deep), (away.0 as f32, away.1 as f32)))
                }
                Some(Prim::Rise) => {
                    let off = match side {
                        Side::Top => (0, lift),
                        Side::Left => (lift, 0),
                        _ => (0, 0),
                    };
                    let far = (if upright { sw } else { sh } + lift) as f32;
                    Some((off, if upright { (sw + lift, sh) } else { (sw, sh + lift) }, (off.0 as f32 + dx * far, off.1 as f32 + dy * far)))
                }
                _ => None,
            };
            // what brings it out, in pixels from where it stands in the window grown for it
            let still = |(x, y): (i32, i32)| (x as f32, y as f32);
            let legs: Vec<(f32, (f32, f32), motion::Bezier)> = match (play, way) {
                (Some(p), Some((off, _, _))) if p.prim == Prim::Slide => vec![(ms / 1000.0, still(off), o.brakes)],
                (Some(_), Some((off, _, away))) => {
                    let (x, y) = still(off);
                    // up with all its weight onto the lock, then back off it and down
                    let curve = |to: f32| if to == 0.0 { motion::LEAVE } else { arasaka_ui::SMOOTH };
                    o.lifts.windows(2).map(|k| ((k[1].0 - k[0].0) * ms / 1000.0, (x + (away.0 - x) * k[1].1, y + (away.1 - y) * k[1].1), curve(k[1].1))).collect()
                }
                _ => Vec::new(),
            };
            unsafe {
                if let Some((off, size, _)) = way {
                    w.grown.set(Some(rest));
                    let _ = windows::Win32::Graphics::Gdi::SetWindowRgn(w.hwnd, None, false);
                    let _ = SetWindowPos(w.hwnd, None, rest.left - off.0, rest.top - off.1, size.0, size.1, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                if on {
                    w.came.set(Some(Instant::now()));
                    if let Part::Dock(d) = &w.part {
                        let moves = if play.is_some_and(|p| p.prim == Prim::Rise) { dock::Way::Rises { from: self.wave_from(d, upright, rest) } } else { dock::Way::Slides { forward } };
                        d.reveal.set(way.map(|_| dock::Reveal { at: Instant::now(), ms, way: moves }));
                        // the marks were not painted while it was away
                        let _ = self.paint(w);
                        marks::changed();
                        pace::every(host(), T_ANIM, pace::FRAME_MS);
                    }
                    let _ = match (play, way) {
                        (Some(_), Some((_, _, away))) => self.gpu.travel(&w.surface, away, &legs),
                        (Some(p), None) => {
                            let frames = match &w.part {
                                Part::Dock(d) => d.struck(),
                                Part::Tray(_) => vec![rect(0.0, 0.0, sw as f32, sh as f32)],
                            };
                            let half = if upright { sw } else { sh } as f32 / 2.0;
                            let from = skin::side_of(rect(0.0, 0.0, sw as f32, sh as f32), (dx, dy));
                            skin::Skin::of(Element::Dock).arrive(&self.gpu, &w.surface, p, (dx * half, dy * half), &frames, from, w.look.scale)
                        }
                        (None, _) => Ok(()),
                    };
                    // what left by fading comes back whole
                    if way.is_some() || play.is_none() {
                        let _ = self.gpu.fade(&w.surface, 1.0, 1.0, 1.0, 0.0);
                    }
                    let _ = SetWindowPos(w.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                    continue;
                }
                let gone = match (play, way) {
                    (Some(_), Some((off, _, away))) => {
                        // one still coming out leaves from where it is
                        let from = w.came.take().map_or(still(off), |at| motion::reached(away, &legs, at.elapsed().as_secs_f32()));
                        self.gpu.shift(&w.surface, from, away, ms, true)
                    }
                    (Some(_), None) => self.gpu.fade(&w.surface, 1.0, 0.0, ms, 0.0),
                    (None, _) => Err(windows::core::Error::empty()),
                };
                if gone.is_err() {
                    let _ = ShowWindow(w.hwnd, SW_HIDE);
                }
            }
        }
        if play.is_some() {
            unsafe { SetTimer(Some(host()), T_BAR_GONE, ms as u32 + AFTER_MS, None) };
        }
    }

    /// Where along dock `d`, standing at `r`, its tiles start rising: at the pointer, or in its middle when that is not
    /// over it.
    fn wave_from(&self, d: &dock::Dock, upright: bool, r: RECT) -> f32 {
        let at = cursor().unwrap_or_default();
        let mid = ((r.right - r.left) / 2, (r.bottom - r.top) / 2);
        let (x, y) = (at.x - r.left, at.y - r.top);
        let over = if upright { y >= 0 && y < 2 * mid.1 } else { x >= 0 && x < 2 * mid.0 };
        let (x, y) = if over && !bench::on() { (x, y) } else { mid };
        d.along(x as f32, y as f32)
    }

    /// The bars that slid off their screen go; those that slid in take back their own height.
    fn bars_gone(&self) {
        for w in &self.wins {
            let Some(r) = w.grown.take() else { continue };
            w.came.set(None);
            unsafe {
                let _ = SetWindowPos(w.hwnd, None, r.left, r.top, w.surface.w as i32, w.surface.h as i32, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            let _ = self.gpu.rest(&w.surface);
            clip_dock(w, true);
        }
        let all = self.autohide;
        for c in self.covers.iter().filter(|c| !c.bars(all)) {
            for w in self.wins.iter().filter(|w| w.screen == c.rect) {
                unsafe {
                    let _ = ShowWindow(w.hwnd, SW_HIDE);
                }
            }
        }
    }

    /// Gives each screen's bar to the app that takes the screen, and back when it goes.
    fn cover(&mut self) {
        self.hear_pointer(false);
        self.zoom = front(&self.covers);
        let (mut moved, mut back, mut taken) = (false, false, false);
        let rects: Vec<RECT> = self.covers.iter().map(|c| c.rect).collect();
        let (now, hidden) = apps::covered(&rects, unsafe { GetCurrentProcessId() }, self.winfx.staying());
        let (stand, all) = (self.panel_screen(), self.autohide);
        for (i, &state) in now.iter().enumerate() {
            let c = &mut self.covers[i];
            // a game switching to fullscreen leaves its screen for a moment, again and again until it settles: a bar
            // coming back then would knock it out of fullscreen, so it waits until the screen stayed free
            if state == apps::Cover::Free && c.state == apps::Cover::Full && c.free_since.get_or_insert_with(Instant::now).elapsed() < SETTLE {
                continue;
            }
            c.free_since = None;
            let away = state != apps::Cover::Free;
            moved |= away != c.away;
            c.away = away;
            taken |= (c.state == apps::Cover::Free) != (state == apps::Cover::Free);
            let rect = c.rect;
            if let Some(on) = c.take(state, stand == Some(rect), all) {
                self.show_bar(rect, on);
                back |= on;
            }
        }
        // the bars' glass would show the wallpaper over the app behind them: they take their plate without glass; a
        // hidden one is painted as it shows
        if taken && glass::cover(&self.covers.iter().filter(|c| c.state != apps::Cover::Free).map(|c| c.rect).collect::<Vec<_>>()) {
            if !self.dragging() {
                let _ = self.docks();
            }
            self.clock_key.clear();
            let _ = self.tick();
            for w in self.wins.iter().filter(|w| matches!(w.part, Part::Tray(_)) && !self.bar_shown(w.screen) && unsafe { IsWindowVisible(w.hwnd) }.as_bool()) {
                let _ = self.paint(w);
            }
        } else if back {
            let _ = self.tick();
        }
        if let Some(wait) = next_settle(self.covers.iter().filter_map(|c| c.free_since), Instant::now()) {
            unsafe { SetTimer(Some(host()), T_COVER, (wait.as_millis() as u32).max(1), None) };
        }
        if moved {
            let _ = park::dress(self);
            let away: Vec<RECT> = self.covers.iter().filter(|c| c.away).map(|c| c.rect).collect();
            if self.desk.place(&self.gpu, &away).unwrap_or(false) {
                pace::every(host(), desk::T_FX, pace::FRAME_MS);
            }
            // a notification held back while a game had the screen in exclusive fullscreen
            let _ = self.next_toast();
        }
        // the desktop's motions stop wherever windows hide most of it: DWM would still compose every frame; and
        // everywhere while a game runs, even windowed, or an app takes a whole screen, as most games no store installed
        let calm = self.gaming() || self.covers.iter().any(|c| c.state == apps::Cover::Full);
        let still = self.locked || self.dark;
        let busy = self.covers.iter().zip(&hidden).filter(|(c, h)| still || **h || c.state != apps::Cover::Free).map(|(c, _)| c.rect).collect();
        if self.desk.set_busy(&self.gpu, busy, calm).unwrap_or(false) {
            pace::every(host(), desk::T_FX, pace::FRAME_MS);
        }
        // a bar in view is over the apps, whatever put one of them above it
        let bars: Vec<HWND> = self.wins.iter().filter(|w| self.bar_shown(w.screen)).map(|w| w.hwnd).collect();
        if !bars.is_empty() && !bench::on() {
            apps::buried(&bars, &rects).into_iter().for_each(raise);
        }
        self.sync_watches();
    }

    /// Starts and stops the timers that watch the screens, the gauges and the glitches, as `watches` wants them.
    fn sync_watches(&mut self) {
        let want = watches(Calm {
            asleep: self.locked || self.dark,
            idle: self.idle,
            covered: self.desk.host_busy(),
            calm: self.desk.calm(),
            edges: !self.hearing && (self.autohide || self.covers.iter().any(|c| c.state != apps::Cover::Free)),
            glitch: config::animation("glitch"),
            gauges: config::widget("gauges"),
        });
        for id in [T_EDGE, desk::T_GLITCH, T_STATS] {
            let bit = 1 << id;
            unsafe {
                match (want & bit != 0, self.armed & bit != 0) {
                    (true, false) => {
                        let ms = match id {
                            T_EDGE => LOOK_MS,
                            desk::T_GLITCH => self.desk.next_glitch(),
                            _ => self.gauge_ms(),
                        };
                        SetTimer(Some(host()), id, ms, None);
                    }
                    (false, true) => {
                        let _ = KillTimer(Some(host()), id);
                    }
                    _ => {}
                }
            }
        }
        self.armed = want;
    }

    /// Draws when the next glitch comes, and waits for it.
    fn wait_glitch(&mut self) {
        if self.armed & (1 << desk::T_GLITCH) != 0 {
            unsafe { SetTimer(Some(host()), desk::T_GLITCH, self.desk.next_glitch(), None) };
        }
    }

    /// The session locked or unlocked (`locked`), or the screens went off or on (`dark`): the desktop's motions, the
    /// player and the watches stop until both are back.
    fn set_asleep(&mut self, locked: Option<bool>, dark: Option<bool>) {
        let was = self.locked || self.dark;
        if self.locked && locked == Some(false) {
            let _ = self.desk.unlocked(&self.gpu);
            arm_motion(&self.desk);
        }
        self.locked = locked.unwrap_or(self.locked);
        self.dark = dark.unwrap_or(self.dark);
        if self.locked || self.dark {
            media::AWAY.store(true, Relaxed);
            media::NEEDLESS.store(true, Relaxed);
        } else if was {
            // the clock may have jumped hours while nothing was drawn
            let _ = self.desk.redraw(&self.gpu);
        }
        self.cover();
    }

    /// Maximizing, snapping or restoring a window changes no focus: the moves of the window in front are heard so the bar steps
    /// aside at once.
    fn watch_zoom(&mut self) {
        if front(&self.covers) != self.zoom {
            self.cover();
        }
    }

    /// Trades looking where the pointer is for one message at its next move: hearing every move would cost more than
    /// looking, so it ends with the first.
    fn hear_pointer(&mut self, on: bool) {
        if self.hearing == on {
            return;
        }
        (self.hearing, self.rest.1) = (on, 0);
        raw_input(&[MOUSE], on);
        self.sync_watches();
    }

    /// The pointer moved, or was moved, after a rest.
    fn pointer_moved(&mut self) {
        if self.hearing {
            self.hear_pointer(false);
            self.edge_tick();
        }
    }

    fn edge_tick(&mut self) {
        let Some(at) = cursor() else { return };
        let now = Instant::now();
        if at != self.rest.0 {
            self.stirred = now;
        }
        let (hidden, still) = (self.covers.iter().any(|c| c.state == apps::Cover::Full) && pointer_hidden(), now - self.stirred);
        if self.covers.iter().any(|c| c.free_since.is_some()) {
            self.cover();
        }
        // what opened from a bar, or a tile held by the pointer, keeps it
        let busy_ui = self.menu.is_some() || self.start.shown || self.reopening || self.fly.kind.is_some() || self.press.is_some();
        let peek = self.peek.is_some();
        let mut changes = Vec::new();
        let mut hint = None;
        let all = self.autohide;
        for c in self.covers.iter_mut().filter(|c| all || c.state != apps::Cover::Free) {
            let (pointed, shown) = (c.pointed(hidden, still), c.bars(all));
            if c.over {
                let bars = || self.wins.iter().filter(|w| w.screen == c.rect);
                let margin = bars().next().map_or(0, |w| w.look.px(w.look.dims.near).round() as i32);
                let kept = busy_ui || pointed && (peek || bar::near_bars(c.side, c.rect, bars().map(stands), margin, at.x, at.y));
                let stay = if pointed { winrust_common::style::hide_delay(config::bar_opt("hide-delay"), all) } else { 0 };
                c.leaves(now, kept, std::time::Duration::from_millis(stay.into()));
            } else if shown || !pointed || !bar::at_edge(c.side, c.rect, at.x, at.y) {
                if c.edge.take().is_some() {
                    hint = Some(None);
                }
            } else if c.edge.is_none() {
                c.edge = Some(now);
                hint = Some(Some(c.rect));
            } else if c.edge.is_some_and(|t| now - t >= self.reveal) {
                (c.over, c.edge) = (true, Some(now));
                hint = Some(None);
            }
            if c.bars(all) != shown {
                changes.push((c.rect, !shown));
            }
        }
        if let Some(on) = hint {
            let _ = self.show_hint(on);
        }
        let back = changes.iter().any(|c| c.1);
        if peek && changes.iter().any(|c| !c.1) {
            let _ = self.close_peek();
        }
        for (rect, on) in changes {
            self.show_bar(rect, on);
        }
        if back {
            let _ = self.tick();
        }
        let waits = self.covers.iter().any(|c| c.over || c.edge.is_some() || c.free_since.is_some());
        self.rest = (at, if waits || at != self.rest.0 { 0 } else { self.rest.1 + 1 });
        if self.rest.1 >= REST_LOOKS {
            self.hear_pointer(true);
        }
    }

    /// Every dock's window and scale, for the reveal hint.
    fn dock_rects(&self) -> Vec<(RECT, f32)> {
        self.wins.iter().filter(|w| matches!(w.part, Part::Dock(_))).map(|w| (window_rect(w.hwnd), w.look.scale)).collect()
    }

    /// The bar along the dock of `screen`, as long as the dock at 100 %, fills up over the reveal delay; `None` takes it
    /// away.
    fn show_hint(&mut self, screen: Option<RECT>) -> Result<()> {
        let Some(r) = screen else {
            unsafe {
                let _ = ShowWindow(self.hint_win, SW_HIDE);
            }
            return Ok(());
        };
        let side = self.side(r);
        let Some(((lo, hi), scale)) = hint_ends(side, r, &self.dock_rects(), winrust_common::theme::layout().reveal_hint) else { return Ok(()) };
        let art = Hint::new(&self.gpu, side, scale)?;
        let th = art.across().round() as i32;
        let (w, h) = if bar::vertical(side) { (th, hi - lo) } else { (hi - lo, th) };
        let (x, y) = bar::bar_at(side, r, lo, 0, w, h);
        let (w, h) = (w as u32, h as u32);
        self.gpu.resize(&mut self.hint, w, h)?;
        self.gpu.resize(&mut self.hint_fill, w, h)?;
        let len = (hi - lo) as f32;
        self.gpu.frame(&self.hint, |dc| unsafe {
            dc.Clear(Some(&rgba(0, 0.0)));
            art.paint(&self.gpu, dc, len, 0.3)
        })?;
        self.gpu.frame(&self.hint_fill, |dc| unsafe {
            dc.Clear(Some(&rgba(0, 0.0)));
            art.paint(&self.gpu, dc, len, 1.0)
        })?;
        self.gpu.wipe(&self.hint_fill, self.reveal.as_secs_f32() * 1000.0)?;
        self.gpu.fade(&self.hint, 0.0, 0.85, 200.0, 0.0)?;
        unsafe { SetWindowPos(self.hint_win, Some(HWND_TOPMOST), x, y, w as i32, h as i32, SWP_NOACTIVATE | SWP_SHOWWINDOW) }
    }

    /// Once a second: the status bars are redrawn when the minute or the keyboard layout changes. A bar an app hides
    /// is left as it is, and caught up once it shows.
    fn tick(&mut self) -> Result<()> {
        if self.locked || self.dark {
            return Ok(());
        }
        let (time, date) = now();
        let lang = lang();
        // a fullscreen app gets the machine: the network and sound outputs are not asked under it
        if !self.covers.iter().any(|c| c.state == apps::Cover::Full) {
            status::ask();
        }
        let st = status::last();
        let shown: Vec<bool> = self.wins.iter().map(|w| matches!(w.part, Part::Tray(_)) && self.bar_shown(w.screen)).collect();
        let key = format!("{time} {lang} {} {} {} {shown:?}", st.net, st.bt, st.mute);
        if key == self.clock_key {
            return Ok(());
        }
        self.clock_key = key;
        for i in 0..self.wins.len() {
            if shown[i] {
                let mut tray = bar::Tray::new(&self.gpu, self.wins[i].look, self.wins[i].screen, st, &lang, &time, &date)?;
                if let Part::Tray(old) = &self.wins[i].part {
                    tray.hover = old.hover;
                }
                self.wins[i].part = Part::Tray(tray);
                self.paint(&self.wins[i])?;
            }
        }
        Ok(())
    }

    /// The bar of `screen` shows: no app hides it, or the pointer called it back over one.
    fn bar_shown(&self, screen: RECT) -> bool {
        self.covers.iter().find(|c| c.rect == screen).is_none_or(|c| c.bars(self.autohide))
    }

    /// The screen whose bars Start or Win+X stands on, while one is open.
    fn panel_screen(&self) -> Option<RECT> {
        let hwnd = if self.start.shown { self.start.win } else { self.menu.as_ref()?.from };
        let r = window_rect(hwnd);
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        self.covers.iter().map(|c| c.rect).find(|s| apps::holds(s, x, y))
    }

    /// The volume level above the sound button of the screen under the pointer, for a moment.
    fn show_osd(&mut self) -> Result<()> {
        self.tick()?;
        let Some((level, mute)) = status::sound().level else { return Ok(()) };
        self.pop_osd(bar::TrayAction::Volume, Slot::Osd, 1500, |gpu, look| bar::Osd::new(gpu, look, level, mute))
    }

    /// A fullscreen app holds the screen under the pointer or the one in front: nothing pops up over it.
    fn under_full(&self) -> bool {
        let (at, fg) = (cursor().unwrap_or_default(), unsafe { GetForegroundWindow() });
        self.covers.iter().any(|c| c.state == apps::Cover::Full && (apps::holds(&c.rect, at.x, at.y) || on_screen(fg, c.rect)))
    }

    /// An OSD above the `over` button of the screen under the pointer, coming in as `slot` plays, for `ms`.
    fn pop_osd(&mut self, over: bar::TrayAction, slot: Slot, ms: u32, make: impl FnOnce(&Gpu, bar::Look) -> Result<bar::Osd>) -> Result<()> {
        let Some(w) = self.bar_here(false) else { return Ok(()) };
        let Part::Tray(t) = &w.part else { return Ok(()) };
        let (look, side) = (w.look, w.look.bar_side);
        let Some(anchor) = self.anchor(w.hwnd, bar::At::Center(t.center(t.slot(over)) as i32), 10.0) else { return Ok(()) };
        let mut osd = make(&self.gpu, look)?;
        let (ow, oh) = (osd.w.ceil() as i32, osd.h.ceil() as i32);
        let (x, y) = anchor.place(ow, oh, look.px(8.0) as i32);
        (osd.point, osd.at) = (anchor.pointer(x, y), (x as f32, y as f32));
        self.gpu.resize(&mut self.osd_surface, ow as u32, oh as u32)?;
        self.osd_surface.stands(rect(0.0, 0.0, ow as f32, oh as f32));
        self.gpu.frame(&self.osd_surface, |dc| osd.paint(&self.gpu, dc))?;
        unsafe {
            if KillTimer(Some(host()), T_OSD_GONE).is_ok() {
                self.gpu.fade(&self.osd_surface, 1.0, 1.0, 1.0, 0.0)?;
            } else if !IsWindowVisible(self.osd_win).as_bool() {
                let (dx, dy) = bar::toward(side);
                let half = oh as f32 / 2.0;
                osd.skin.pop_in(&self.gpu, &self.osd_surface, slot, (dx * half, dy * half), look.scale)?;
            }
            SetWindowPos(self.osd_win, Some(HWND_TOPMOST), x, y, ow, oh, SWP_NOACTIVATE | SWP_SHOWWINDOW)?;
            SetTimer(Some(host()), T_OSD, ms, None);
        }
        Ok(())
    }

    /// The oldest notification waiting, once the one showing is gone.
    fn next_toast(&mut self) -> Result<()> {
        if self.toast || !shows_over(self.under_full(), apps::exclusive()) {
            return Ok(());
        }
        let n = {
            let mut fresh = notif::FRESH.lock().unwrap();
            if fresh.is_empty() {
                return Ok(());
            }
            fresh.remove(0)
        };
        let shown = self.pop_osd(bar::TrayAction::Clock, Slot::ToastIn, 6000, |gpu, look| bar::Osd::note(gpu, look, bar::Sign::App(n.icon.as_deref()), &n.app, &n.text));
        // with no status bar to show it over, nothing waits for its end
        self.toast = shown.is_ok() && unsafe { IsWindowVisible(self.osd_win) }.as_bool();
        shown
    }

    /// The dock (`dock`) or status bar of the screen under the pointer, else of the first screen.
    fn bar_here(&self, dock: bool) -> Option<&Win> {
        let at = cursor().unwrap_or_default();
        let bars = || self.wins.iter().filter(|w| matches!(w.part, Part::Dock(_)) == dock);
        bars().find(|w| apps::holds(&w.screen, at.x, at.y)).or_else(|| bars().next())
    }

    /// Opens Start above the dock of the screen under the pointer, or closes it.
    fn toggle_start(&mut self) -> Result<()> {
        if !self.start.shown && !start_in_game(self.under_full(), config::bar_opt("game-win-off") != 0) {
            return Ok(());
        }
        self.toggle_panel(false)
    }

    /// Start, or the search box alone above the dock's Search button; the other one's button switches to it.
    fn toggle_panel(&mut self, search_only: bool) -> Result<()> {
        self.reopening = true;
        let opened = self.open_panel(search_only);
        self.reopening = false;
        self.release_bars();
        opened
    }

    fn open_panel(&mut self, search_only: bool) -> Result<()> {
        self.end_switch()?;
        self.keep_open();
        if self.start.shown {
            self.close_menu();
            self.close_start();
            if self.start.search_only == search_only {
                return Ok(());
            }
        }
        self.start.search_only = search_only;
        self.start.pill = search_only && self.bar_here(true).is_some_and(|w| matches!(&w.part, Part::Dock(d) if d.search_pill()));
        self.close_menu();
        self.close_peek()?;
        self.fly.close(&self.gpu);
        self.start.read_soon(host(), WM_STARTREAD);
        let Some(w) = self.bar_here(true) else { return Ok(()) };
        let at = match (&w.part, search_only) {
            (Part::Dock(d), true) => d.slot_of(dock::Action::Search).map_or(bar::At::Start, |s| bar::At::Center(d.center(s) as i32)),
            _ if self.places.dock == 2 => bar::At::End,
            _ => bar::At::Start,
        };
        let (hwnd, look, screen) = (w.hwnd, w.look, w.screen);
        // out first: Start stands on the bars where they show, not on the screen's edge they were hidden at
        self.hold_bars(screen, true);
        if let Some(a) = self.anchor(hwnd, at, 10.0) {
            self.start.open(&self.gpu, look, a)?;
        }
        self.sync_pill()
    }

    fn close_start(&mut self) {
        self.start.close(&self.gpu);
        let _ = self.sync_pill();
        self.release_bars();
    }

    /// The bars of `screen` come out over a fullscreen or maximized app while Start or Win+X stands on them, or go back.
    fn hold_bars(&mut self, screen: RECT, on: bool) {
        let all = self.autohide;
        let Some(show) = self.covers.iter_mut().find(|c| c.rect == screen).and_then(|c| c.hold(on, all)) else { return };
        self.show_bar(screen, show);
        if show {
            let _ = self.tick();
        }
    }

    /// The bars held out go back once neither Start nor Win+X is open.
    fn release_bars(&mut self) {
        if self.reopening || self.start.shown || self.menu.is_some() {
            return;
        }
        let held: Vec<RECT> = self.covers.iter().filter(|c| c.held).map(|c| c.rect).collect();
        for r in held {
            self.hold_bars(r, false);
        }
    }

    /// A click on one of the shell's own windows: they never take the focus, so Start or a status bar panel would keep
    /// it and stay open. The buttons that open them toggle them on their own.
    fn click_away(&mut self, hwnd: HWND) -> Result<()> {
        if self.wins.iter().any(|w| w.hwnd == hwnd) {
            raise(hwnd);
        }
        if !self.start.shown && self.fly.kind.is_none() {
            return Ok(());
        }
        let (x, y) = self.bar_point(hwnd, cursor().unwrap_or_default());
        let part = self.wins.iter().find(|w| w.hwnd == hwnd).map(|w| &w.part);
        let start_button = matches!(part, Some(Part::Dock(d)) if matches!(d.hit(x, y).and_then(|s| d.action(s)), Some(dock::Action::Start | dock::Action::Search)));
        let fly_button = matches!(part, Some(Part::Tray(t)) if t.hit(x, y).is_some_and(|s| t.opens_panel(s)));
        if self.start.shown && !start_button {
            self.close_menu();
            self.close_start();
        }
        if self.fly.kind.is_some() && !fly_button {
            self.close_menu();
            self.fly.close(&self.gpu);
        }
        Ok(())
    }

    /// The point `p` of the screens in the bar of window `hwnd`.
    fn bar_point(&self, hwnd: HWND, mut p: POINT) -> (f32, f32) {
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut p);
        }
        let (dx, dy) = self.wins.iter().find(|w| w.hwnd == hwnd).and_then(reach).unwrap_or_default();
        ((p.x - dx) as f32, (p.y - dy) as f32)
    }

    /// The dock's wide search field shows what the search window has typed while that window is open from it.
    fn sync_pill(&mut self) -> Result<()> {
        let query = self.start.query().filter(|_| self.start.pill).map(str::to_string);
        for i in 0..self.wins.len() {
            if let Part::Dock(d) = &mut self.wins[i].part
                && d.type_in(&self.gpu, query.as_deref())?
            {
                self.paint(&self.wins[i])?;
            }
        }
        unsafe {
            if query.is_some() {
                SetTimer(Some(host()), dock::T_CARET, dock::caret_ms(), None);
            } else {
                let _ = KillTimer(Some(host()), dock::T_CARET);
            }
        }
        Ok(())
    }

    /// Win+X: the Start button's menu.
    fn win_x(&mut self) -> Result<()> {
        self.reopening = true;
        let shown = self.open_win_x();
        self.reopening = false;
        self.release_bars();
        shown
    }

    fn open_win_x(&mut self) -> Result<()> {
        self.close_start();
        let Some(w) = self.bar_here(true) else { return Ok(()) };
        let Part::Dock(d) = &w.part else { return Ok(()) };
        let Some(slot) = (0..64).find(|&s| d.action(s) == Some(dock::Action::Start)) else { return Ok(()) };
        let (hwnd, center, look, screen) = (w.hwnd, d.center(slot), w.look, w.screen);
        self.hold_bars(screen, true);
        self.show_menu(hwnd, center, look, "ArasakaOS", rows_of(START_MENU), String::new())
    }

    /// The right-click menu of a Start row, at the pointer.
    fn start_item_menu(&mut self, x: f32, y: f32) -> Result<()> {
        let Some(k) = self.start.item_at(x, y) else { return Ok(()) };
        let it = &self.start.items[k];
        let mut rows = vec![(lang::tr(lang::OPEN).to_string(), false, Op::New)];
        if let Some(f) = it.file() {
            rows.push((lang::tr(lang::RUN_AS_ADMIN).into(), false, Op::Admin));
            rows.extend(place_rows(f));
        }
        if it.kind == start::Kind::App {
            let pinned = self.pins.iter().any(|p| p.target.eq_ignore_ascii_case(start_pin_target(&it.target)));
            rows.push(if pinned { (lang::tr(lang::UNPIN).into(), false, Op::Unpin) } else { (lang::tr(lang::PIN).into(), false, Op::Pin) });
            for (i, (label, _)) in groups::folders().iter().enumerate() {
                rows.push((format!("{} {label}", lang::tr(lang::ADD_TO)), false, Op::Group(i)));
            }
        }
        let (title, target) = (it.name.clone(), it.target.clone());
        // by its target: the list may be read again while the menu is open, and the rows move
        self.menu_at_pointer(&title, rows, format!("start:{target}"))
    }

    fn bin(&mut self) -> Result<()> {
        self.bin = sizes::BIN.lock().unwrap().clone();
        self.refresh()
    }

    fn dock_at(&mut self, hwnd: HWND) -> Option<&mut dock::Dock> {
        self.wins.iter_mut().find(|w| w.hwnd == hwnd).and_then(|w| match &mut w.part {
            Part::Dock(d) => Some(d),
            Part::Tray(_) => None,
        })
    }

    fn hover(&mut self, hwnd: HWND, at: Option<(f32, f32)>) {
        if let Some(w) = self.wins.iter_mut().find(|w| w.hwnd == hwnd) {
            if let Part::Tray(t) = &mut w.part {
                let slot = at.and_then(|(x, y)| t.hit(x, y));
                // a button held while the pointer leaves the bar is let go
                let pressed = t.pressed.filter(|_| at.is_some());
                if slot != t.hover || pressed != t.pressed {
                    (t.hover, t.pressed) = (slot, pressed);
                    let w = self.wins.iter().find(|w| w.hwnd == hwnd).unwrap();
                    let _ = self.paint(w);
                }
                return;
            }
        }
        let Some(d) = self.dock_at(hwnd) else { return };
        let slot = at.and_then(|(x, y)| d.hit(x, y));
        let (glide, action) = (d.hover(slot, at), slot.and_then(|s| d.action(s)));
        if glide {
            self.glide();
        }
        if let Some(w) = self.wins.iter().find(|w| w.hwnd == hwnd) {
            clip_dock(w, false);
        }
        let running = match action {
            Some(dock::Action::App(i)) if self.entries.get(i).is_some_and(|e| !e.windows.is_empty()) => slot.map(|s| (hwnd, s)),
            _ => None,
        };
        self.aim_peek(running.filter(|_| self.menu.is_none()));
    }

    /// The previews follow the pointer from tile to tile at once, but wait a moment before the first one shows and
    /// before they go, so the pointer can travel from the tile to them.
    fn aim_peek(&mut self, aim: Option<(HWND, usize)>) {
        if aim == self.peek_aim {
            return;
        }
        self.peek_aim = aim;
        unsafe {
            match aim {
                Some(a) if self.peek.is_some() => {
                    let _ = KillTimer(Some(host()), T_PEEK_HIDE);
                    let _ = self.show_peek(a);
                }
                Some(_) => {
                    SetTimer(Some(host()), T_PEEK, 350, None);
                }
                None => {
                    let _ = KillTimer(Some(host()), T_PEEK);
                    if self.peek.is_some() {
                        SetTimer(Some(host()), T_PEEK_HIDE, 300, None);
                    }
                }
            }
        }
    }

    fn show_peek(&mut self, aim: (HWND, usize)) -> Result<()> {
        let Some(w) = self.wins.iter().find(|w| w.hwnd == aim.0) else { return Ok(()) };
        let Part::Dock(d) = &w.part else { return Ok(()) };
        let Some(dock::Action::App(i)) = d.action(aim.1) else { return Ok(()) };
        let Some(e) = self.entries.get(i).filter(|e| !e.windows.is_empty()) else { return self.close_peek() };
        let (look, center) = (w.look, d.center(aim.1));
        let Some(anchor) = self.anchor(aim.0, bar::At::Center(center as i32), 10.0) else { return Ok(()) };
        let windows: Vec<HWND> = e.windows.iter().take(PEEK_MAX).copied().collect();
        let titles: Vec<String> = windows.iter().map(|&h| apps::title_of(h)).collect();
        let art = tile_art(&self.gpu, &mut self.art, &self.pins, look, e, skin::Skin::of(Element::Dock).text())?;
        let mut view = dock::Peek::new(&self.gpu, look, Element::Dock, anchor.side, vec![art; titles.len()], &titles, dock::peek_w(look, 4), f32::MAX)?;
        let entry = e.key.clone();
        let (pw, ph) = (view.w.ceil() as i32, view.h.ceil() as i32);
        let (x, y) = anchor.place(pw, ph, (8.0 * look.scale) as i32);
        view.anchor = Some(anchor.pointer(x, y).1);
        let opening = self.peek.is_none();
        // the old pictures stay until the new ones are in: none at all would show an empty frame
        let old = self.peek.as_mut().map(|p| std::mem::take(&mut p.thumbs));
        self.gpu.resize(&mut self.peek_surface, pw as u32, ph as u32)?;
        // the pictures come in once the frame has opened: DWM draws them whatever the surface's animation does
        let after = if opening {
            let frame = rect(0.0, 0.0, pw as f32, ph as f32);
            let skin = skin::Skin::of(Element::Dock);
            skin.open(&self.gpu, &self.peek_surface, frame, anchor.unfold((x, y), (pw, ph)), &[], |_| Ok(0.0), Slot::MenuOpen, look.scale)?;
            skin.opening_ms(Slot::MenuOpen)
        } else {
            0.0
        };
        self.gpu.frame(&self.peek_surface, |dc| view.paint(&self.gpu, dc))?;
        unsafe { SetWindowPos(self.peek_win, Some(HWND_TOPMOST), x, y, pw, ph, SWP_NOACTIVATE | SWP_SHOWWINDOW)? };
        let thumbs = Thumbs::new(self.peek_win, &windows, 0..windows.len(), &view, after);
        drop(old);
        let fading = thumbs.fading();
        self.peek = Some(OpenPeek { view, entry, aim, windows, thumbs });
        if fading {
            self.glide();
        }
        Ok(())
    }

    fn close_peek(&mut self) -> Result<()> {
        unsafe {
            let _ = KillTimer(Some(host()), T_PEEK);
            let _ = KillTimer(Some(host()), T_PEEK_HIDE);
        }
        if self.peek.take().is_some() {
            put_away(&self.gpu, self.peek_win, &mut self.peek_surface)?;
        }
        Ok(())
    }

    fn peek_hover(&mut self, at: Option<(f32, f32)>) -> Result<()> {
        unsafe {
            if at.is_some() {
                let _ = KillTimer(Some(host()), T_PEEK_HIDE);
            } else if self.peek_aim.is_none() {
                SetTimer(Some(host()), T_PEEK_HIDE, 300, None);
            }
        }
        let Some(p) = &mut self.peek else { return Ok(()) };
        let hover = at.and_then(|(x, y)| p.view.hit(x, y));
        if hover != p.view.hover {
            p.view.hover = hover;
            self.gpu.frame(&self.peek_surface, |dc| p.view.paint(&self.gpu, dc))?;
        }
        Ok(())
    }

    /// A click on a preview brings its window forward; on its close button, closes the window and lets the previews
    /// follow once the app had time to react.
    fn peek_click(&mut self, x: f32, y: f32) -> Result<()> {
        let Some((i, close)) = self.peek.as_ref().and_then(|p| p.view.hit(x, y)) else { return Ok(()) };
        let h = self.peek.as_ref().map(|p| p.windows[i]).unwrap_or_default();
        if close {
            apps::close(h);
            unsafe { SetTimer(Some(host()), T_REPEEK, 350, None) };
            return Ok(());
        }
        self.close_peek()?;
        forward(h);
        Ok(())
    }

    fn repeek(&mut self) -> Result<()> {
        unsafe { KillTimer(Some(host()), T_REPEEK)? };
        self.refresh()?;
        let Some((aim, entry)) = self.peek.as_ref().map(|p| (p.aim, p.entry.clone())) else { return Ok(()) };
        if self.entries.iter().any(|e| e.key == entry && !e.windows.is_empty()) { self.show_peek(aim) } else { self.close_peek() }
    }

    /// The icon of an open window: its dock tile's, else its program's.
    fn art_of(&mut self, look: bar::Look, w: &apps::AppWin) -> Result<bar::Art> {
        match self.entries.iter().find(|e| e.windows.contains(&w.hwnd)) {
            Some(e) => tile_art(&self.gpu, &mut self.art, &self.pins, look, e, skin::Skin::of(Element::AltTab).text()),
            None => bar::Art::new(&self.gpu, look, &w.process, &w.path, &apps::title_of(w.hwnd), skin::Skin::of(Element::AltTab).text()),
        }
    }

    /// Alt+Tab: opens the switcher on the screen of the window in front with the window before it selected, or steps.
    fn alt_tab(&mut self, back: bool) -> Result<()> {
        self.keep_open();
        if let Some(s) = &mut self.switch {
            let n = s.windows.len();
            let i = s.view.selected().unwrap_or(0);
            return self.switch_to(if back { (i + n - 1) % n } else { (i + 1) % n });
        }
        self.close_menu();
        self.close_peek()?;
        self.close_start();
        self.fly.close(&self.gpu);
        let mut open = self.scanner.scan(unsafe { GetCurrentProcessId() });
        if winrust_common::style::alttab_per_monitor() {
            let here = unsafe { MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY) };
            open.retain(|w| unsafe { MonitorFromWindow(w.hwnd, MONITOR_DEFAULTTONEAREST) } == here);
        }
        let front = apps::front_app(|h| open.iter().any(|w| w.hwnd == h));
        let sel = switch_first(&mut open, |w| w.hwnd == front, |w| apps::floats(w.hwnd), back);
        if open.is_empty() {
            keys::switching().store(false, Relaxed);
            keys::viewing().store(false, Relaxed);
            return Ok(());
        }
        self.show_switch(open, sel, cursor())
    }

    fn show_switch(&mut self, open: Vec<apps::AppWin>, sel: usize, still: Option<POINT>) -> Result<()> {
        self.clear_switch();
        let fg = unsafe { GetForegroundWindow() };
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            let _ = GetMonitorInfoW(MonitorFromWindow(fg, MONITOR_DEFAULTTOPRIMARY), &mut info);
        }
        let Some((look, screen)) = self.wins.iter().find(|w| w.screen == info.rcMonitor).or(self.wins.first()).map(|w| (w.look, w.screen)) else { return Ok(()) };
        let look = if config::bar_opt("big-alttab") != 0 { bar::Look { scale: look.scale * 1.35, ..look } } else { look };
        let (sw, sh) = ((screen.right - screen.left) as f32 * 0.9, (screen.bottom - screen.top) as f32 * 0.85);
        let windows: Vec<HWND> = open.iter().map(|w| w.hwnd).collect();
        let titles: Vec<String> = if bench::on() { bench::TITLES.map(str::to_string).to_vec() } else { windows.iter().map(|&h| apps::title_of(h)).collect() };
        let arts = open.iter().map(|w| self.art_of(look, w)).collect::<Result<Vec<_>>>()?;
        let mut view = dock::Peek::new(&self.gpu, look, Element::AltTab, Side::Bottom, arts, &titles, sw, sh)?;
        view.select(sel.min(windows.len() - 1));
        let (pw, ph) = (view.w.ceil() as i32, view.h.ceil() as i32);
        let (x, y) = (screen.left + (screen.right - screen.left - pw) / 2, screen.top + (screen.bottom - screen.top - ph) / 2);
        self.gpu.resize(&mut self.switch_surface, pw as u32, ph as u32)?;
        self.switch_surface.stands(view.plate());
        let mut after = 0.0;
        if self.switch.is_none() {
            unsafe {
                let _ = KillTimer(Some(host()), T_SWITCH_GONE);
            }
            let frame = view.plate();
            let skin = skin::Skin::of(Element::AltTab);
            skin.open(&self.gpu, &self.switch_surface, frame, arasaka_ui::Unfold::Up { from: (frame.left + frame.right) / 2.0 }, &[], |_| Ok(0.0), Slot::AltOpen, look.scale)?;
            after = skin.opening_ms(Slot::AltOpen);
        }
        self.gpu.frame(&self.switch_surface, |dc| view.paint(&self.gpu, dc))?;
        unsafe { SetWindowPos(self.switch_win, Some(HWND_TOPMOST), x, y, pw, ph, SWP_NOACTIVATE | SWP_SHOWWINDOW)? };
        let thumbs = Thumbs::new(self.switch_win, &windows, view.back_to_front(), &view, after);
        self.switch = Some(Switch { view, windows, thumbs, still, hover: switch_hovers(config::bar_opt("no-alttab-hover") != 0, self.under_full()) });
        self.glide();
        Ok(())
    }

    /// The keys or the pointer chose card `i`: the selection glides to it, the pictures following; where they stack
    /// or only the chosen one shows, they are registered again, the new ones in before the old go.
    fn switch_to(&mut self, i: usize) -> Result<()> {
        let Some(s) = &mut self.switch else { return Ok(()) };
        s.view.select(i);
        if s.view.single() || s.view.stacked() {
            let mut fresh = Thumbs::new(self.switch_win, &s.windows, s.view.back_to_front(), &s.view, 0.0);
            fresh.from = None;
            fresh.place(&s.view);
            s.thumbs = fresh;
        } else {
            s.thumbs.place(&s.view);
        }
        self.gpu.frame(&self.switch_surface, |dc| s.view.paint(&self.gpu, dc))?;
        if s.view.gliding() {
            self.glide();
        }
        Ok(())
    }

    fn clear_switch(&mut self) {
        if let Some(s) = &mut self.switch {
            s.thumbs = Thumbs::default();
        }
    }

    /// Alt released or Enter: brings the selected window forward. Esc: only closes.
    fn alt_done(&mut self, how: usize) -> Result<()> {
        if how == keys::CLOSE {
            return self.alt_close();
        }
        // the hook let its keys go as it sent this: the user may already hold Alt for the next switch
        keys::viewing().store(false, Relaxed);
        self.clear_switch();
        let Some(s) = self.switch.take() else { return Ok(()) };
        match self.fade_away(&self.switch_surface, Slot::AltClose, (0.0, self.switch_surface.h as f32 / 4.0)) {
            Some(ms) => unsafe {
                SetTimer(Some(host()), T_SWITCH_GONE, ms, None);
            },
            None => put_away(&self.gpu, self.switch_win, &mut self.switch_surface)?,
        }
        if how == keys::SWITCH {
            if let Some(&h) = s.view.selected().and_then(|i| s.windows.get(i)) {
                apps::focus(h);
            }
        }
        Ok(())
    }

    /// Delete or a card's close button: closes the selected window and takes it off the switcher.
    fn alt_close(&mut self) -> Result<()> {
        let Some(s) = &self.switch else { return Ok(()) };
        let i = s.view.selected().unwrap_or(0);
        let Some(&h) = s.windows.get(i) else { return Ok(()) };
        let (rest, still) = (s.windows.iter().copied().filter(|&w| w != h).collect::<Vec<_>>(), s.still);
        apps::close(h);
        let open: Vec<apps::AppWin> = self.scanner.scan(unsafe { GetCurrentProcessId() }).into_iter().filter(|w| rest.contains(&w.hwnd)).collect();
        // the others may have closed meanwhile
        if open.is_empty() {
            keys::switching().store(false, Relaxed);
            return self.alt_done(keys::CANCEL);
        }
        let sel = i.min(open.len().saturating_sub(1));
        self.show_switch(open, sel, still)
    }

    fn switch_hover(&mut self, x: f32, y: f32) -> Result<()> {
        let Some(s) = self.switch.as_mut().filter(|s| s.hover) else { return Ok(()) };
        let Some(at) = cursor() else { return Ok(()) };
        if s.still.is_some_and(|p| p == at) {
            return Ok(());
        }
        s.still = None;
        let hit = s.view.hit(x, y);
        if let Some(h) = hit.filter(|_| hit != s.view.hover) {
            s.view.hover = hit;
            return self.switch_to(h.0);
        }
        Ok(())
    }

    fn switch_click(&mut self, x: f32, y: f32) -> Result<()> {
        let Some(s) = &mut self.switch else { return Ok(()) };
        let Some(hit) = s.view.hit(x, y) else { return Ok(()) };
        s.view.select(hit.0);
        if hit.1 {
            return self.alt_close();
        }
        if keys::switching().swap(false, Relaxed) {
            keys::no_start();
        }
        self.alt_done(keys::SWITCH)
    }

    fn animate(&mut self) -> Result<()> {
        let ms = self.anim_at.elapsed().as_secs_f32() * 1000.0;
        self.anim_at = Instant::now();
        let mut more = false;
        let mut moved = Vec::new();
        for (i, w) in self.wins.iter_mut().enumerate() {
            if let Part::Dock(d) = &mut w.part {
                if d.gliding() {
                    d.step(ms);
                    more |= d.gliding();
                    moved.push(i);
                }
            }
        }
        for &i in &moved {
            self.paint(&self.wins[i])?;
            clip_dock(&self.wins[i], false);
        }
        if let Some(p) = &self.peek
            && p.thumbs.fading()
        {
            p.thumbs.place(&p.view);
            more |= p.thumbs.fading();
        }
        if let Some(s) = &self.switch
            && (s.view.gliding() || s.thumbs.fading())
        {
            self.gpu.frame(&self.switch_surface, |dc| s.view.paint(&self.gpu, dc))?;
            s.thumbs.place(&s.view);
            more |= s.view.gliding() || s.thumbs.fading();
        }
        if !more {
            pace::end(host(), T_ANIM);
            bar::settled();
            // the entrance follows the clock: its last frame fell short of the tiles' places
            for w in self.wins.iter().filter(|w| moved.is_empty() && matches!(w.part, Part::Dock(_))) {
                self.paint(w)?;
            }
        }
        Ok(())
    }

    /// The rows of an app tile's menu: its windows first (three at most, the menu has to fit above the dock), then
    /// what can be done with the app.
    fn app_rows(&self, e: &Entry) -> Vec<(String, bool, Op)> {
        let run = !e.windows.is_empty();
        let explorer = e.process.eq_ignore_ascii_case("explorer");
        let file = std::path::Path::new(&e.path).is_file() && !explorer;
        let mut rows = Vec::new();
        for &h in e.windows.iter().take(3) {
            let title: String = apps::title_of(h).chars().take(48).collect();
            rows.push((title, false, Op::Window(h)));
        }
        rows.push((lang::tr(if run { lang::NEW_WINDOW } else { lang::OPEN }).to_string(), false, Op::New));
        if file {
            rows.push((lang::tr(lang::RUN_AS_ADMIN).into(), false, Op::Admin));
        }
        if !explorer {
            rows.extend(place_rows(&e.path));
        }
        if run {
            rows.push((lang::tr(lang::MINIMIZE).into(), false, Op::Minimize));
            rows.push((lang::tr(lang::RESTORE).into(), false, Op::Restore));
        }
        rows.push(if e.pin.is_some() { (lang::tr(lang::UNPIN).into(), false, Op::Unpin) } else { (lang::tr(lang::PIN).into(), false, Op::Pin) });
        if run {
            let close = if e.windows.len() > 1 { lang::fill(lang::CLOSE_WINDOWS, e.windows.len()) } else { lang::tr(lang::CLOSE_WINDOW).into() };
            rows.push((close, true, Op::Close));
            if file {
                rows.push((lang::tr(lang::END_TASK).into(), true, Op::Kill));
            }
        }
        rows
    }

    /// Opens the menu of the tile under a right click, above the dock.
    fn open_menu(&mut self, hwnd: HWND, x: f32, y: f32) -> Result<()> {
        self.close_menu();
        self.close_peek()?;
        let Some(w) = self.wins.iter().find(|w| w.hwnd == hwnd) else { return Ok(()) };
        let look = w.look;
        let d = match &w.part {
            Part::Dock(d) => d,
            Part::Tray(t) => {
                let Some(slot) = t.hit(x, y) else { return Ok(()) };
                let (title, table) = tray_menu(t.action(slot));
                return self.show_menu(hwnd, t.center(slot), look, lang::tr(title), rows_of(table), String::new());
            }
        };
        let Some(slot) = d.hit(x, y) else { return Ok(()) };
        let center = d.center(slot);
        let (title, rows, entry) = match d.action(slot) {
            Some(dock::Action::Start) => ("ArasakaOS".to_string(), rows_of(START_MENU), String::new()),
            Some(dock::Action::Bin) => (lang::tr(lang::RECYCLE_BIN).to_string(), vec![(lang::tr(lang::OPEN).into(), false, Op::OpenBin), (lang::tr(lang::EMPTY_BIN).into(), true, Op::EmptyBin)], String::new()),
            Some(dock::Action::Downloads) => (lang::tr(lang::DOWNLOADS).to_string(), vec![(lang::tr(lang::OPEN_FOLDER).into(), false, Op::OpenDownloads)], String::new()),
            Some(dock::Action::App(i)) => {
                let Some(e) = self.entries.get(i) else { return Ok(()) };
                let title = if e.pin.is_some() { e.name.clone() } else { apps::describe(&e.path).unwrap_or_else(|| e.name.clone()) };
                (title, self.app_rows(e), e.key.clone())
            }
            Some(dock::Action::Search) => (lang::tr(lang::SEARCH).to_string(), rows_of(&[(lang::ARASAKA_SETTINGS, false, Op::Look)]), String::new()),
            Some(dock::Action::TaskView) => (lang::tr(lang::TASK_VIEW).to_string(), rows_of(&[(lang::ARASAKA_SETTINGS, false, Op::Look)]), String::new()),
            None => return Ok(()),
        };
        self.show_menu(hwnd, center, look, &title, rows, entry)
    }

    /// Shows a menu above the point `center` (from the left of window `over`), kept inside the screen.
    fn show_menu(&mut self, over: HWND, center: f32, look: bar::Look, title: &str, rows: Vec<(String, bool, Op)>, entry: String) -> Result<()> {
        let Some(anchor) = self.anchor(over, bar::At::Center(center as i32), 8.0) else { return Ok(()) };
        self.place_menu(anchor, look, title, rows, entry)
    }

    fn menu_at_pointer(&mut self, title: &str, rows: Vec<(String, bool, Op)>, entry: String) -> Result<()> {
        let Some((screen, look)) = self.bar_here(true).map(|w| (w.screen, w.look)) else { return Ok(()) };
        let Some(at) = cursor() else { return Ok(()) };
        self.place_menu(bar::Anchor::point(at.x, at.y, screen), look, title, rows, entry)
    }

    /// Shows a menu beside its bar as `anchor` says, kept inside the screen.
    fn place_menu(&mut self, anchor: bar::Anchor, look: bar::Look, title: &str, rows: Vec<(String, bool, Op)>, entry: String) -> Result<()> {
        self.end_switch()?;
        self.keep_open();
        let labels: Vec<(&str, bool)> = rows.iter().map(|r| (r.0.as_str(), r.1)).collect();
        let mut menu = bar::Menu::new(&self.gpu, look, title, &labels)?;
        menu.off = rows.iter().map(|r| matches!(r.2, Op::Off)).collect();
        let (mw, mh) = (menu.w.ceil() as i32, menu.h.ceil() as i32);
        let (x, y) = anchor.place(mw, mh, menu_margin(look) as i32);
        menu.at = (x as f32, y as f32);
        self.gpu.resize(&mut self.menu_surface, mw as u32, mh as u32)?;
        // the clip before the drawing: a menu replacing one on screen would show whole for a frame first
        menu.skin.open(&self.gpu, &self.menu_surface, rect(0.0, 0.0, menu.w, menu.h), anchor.unfold((x, y), (mw, mh)), &menu.rows(), |dc| menu.skin.glass_frame(&self.gpu, dc, rect(0.0, 0.0, menu.w, menu.h), look.scale, menu.at), Slot::MenuOpen, look.scale)?;
        self.gpu.frame(&self.menu_surface, |dc| menu.paint(&self.gpu, dc))?;
        unsafe {
            let _ = KillTimer(Some(host()), T_MENU_GONE);
            SetWindowPos(self.menu_win, Some(HWND_TOPMOST), x, y, mw, mh, SWP_NOACTIVATE | SWP_SHOWWINDOW)?;
            // a menu opened over another keeps its hook: a second one would never be taken off
            if self.hook.is_none() {
                self.hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_ll), None, 0).ok();
            }
            SetTimer(Some(host()), T_MENU_LEAVE, 100, None);
        }
        let from = cursor().map(|at| unsafe { WindowFromPoint(at) }).unwrap_or_default();
        self.menu = Some(OpenMenu { menu, ops: rows.into_iter().map(|r| r.2).collect(), entry, from, out: None, windows: None });
        Ok(())
    }

    /// How many rows a menu titled `title` holds on the pointer's screen.
    fn menu_room(&self, title: &str) -> Result<usize> {
        let Some((screen, look)) = self.bar_here(true).map(|w| (w.screen, w.look)) else { return Ok(0) };
        let margin = menu_margin(look);
        Ok(bar::Menu::new(&self.gpu, look, title, &[(title, false)])?.holds((screen.bottom - screen.top) as f32 - margin - margin))
    }

    /// The desktop's own menu, with the rows Windows had the last time, while a helper lists them again.
    fn open_desktop_menu(&mut self) -> Result<()> {
        let rows = self.windows_rows.clone();
        let title = lang::tr(lang::DESKTOP);
        let shown = desktop_rows(&rows, self.menu_room(title)?, true);
        self.menu_at_pointer(title, shown, String::new())?;
        if let Some(m) = &mut self.menu {
            m.windows = winmenu::Helper::start(host()).map(|helper| WindowsRows { rows, helper, first: true });
        }
        Ok(())
    }

    /// The helper has listed Windows' rows: the desktop's menu takes those it does not show yet, its own staying in place.
    fn take_windows_rows(&mut self) -> Result<()> {
        let Some(rows) = winmenu::take().filter(|r| *r != *self.windows_rows).map(Rc::new) else { return Ok(()) };
        self.windows_rows = rows.clone();
        if !self.menu.as_ref().is_some_and(|m| m.windows.as_ref().is_some_and(|w| w.first)) {
            return Ok(());
        }
        let title = lang::tr(lang::DESKTOP);
        let room = self.menu_room(title)?;
        let Some((screen, look)) = self.bar_here(true).map(|w| (w.screen, w.look)) else { return Ok(()) };
        let build = |above| {
            let shown = desktop_rows(&rows, room, above);
            bar::Menu::new(&self.gpu, look, title, &shown.iter().map(|r| (r.0.as_str(), r.1)).collect::<Vec<_>>()).map(|m| (m, shown))
        };
        let (mut menu, mut shown) = build(true)?;
        let (mw, mh) = (menu.w.ceil() as i32, menu.h.ceil() as i32);
        let ((x, y), above) = bar::Anchor::grown(window_rect(self.menu_win), (mw, mh), screen, menu_margin(look) as i32);
        if !above {
            (menu, shown) = build(false)?;
        }
        menu.off = shown.iter().map(|r| matches!(r.2, Op::Off)).collect();
        menu.at = (x as f32, y as f32);
        menu.hover = cursor().and_then(|at| menu.hit((at.x - x) as f32, (at.y - y) as f32));
        self.gpu.whole(&self.menu_surface)?;
        if let Some((_, way, scale)) = self.menu_surface.opened.get() {
            self.menu_surface.opened.set(Some((rect(0.0, 0.0, menu.w, menu.h), way, scale)));
        }
        self.gpu.resize(&mut self.menu_surface, mw as u32, mh as u32)?;
        self.gpu.frame(&self.menu_surface, |dc| menu.paint(&self.gpu, dc))?;
        unsafe { SetWindowPos(self.menu_win, None, x, y, mw, mh, SWP_NOACTIVATE | SWP_NOZORDER)? };
        if let Some(m) = &mut self.menu {
            (m.menu, m.ops) = (menu, shown.into_iter().map(|r| r.2).collect());
            if let Some(w) = &mut m.windows {
                w.rows = rows;
            }
        }
        Ok(())
    }

    /// Windows' rows under `parent` from the one at `from`, in place of the menu they were asked from.
    fn open_windows_rows(&mut self, windows: WindowsRows, parent: Option<usize>, from: usize) -> Result<()> {
        let title = parent.map_or(lang::tr(lang::DESKTOP), |p| windows.rows[p].label.as_str()).to_string();
        let shown = windows_page(&windows.rows, parent, from, self.menu_room(&title)?);
        self.menu_at_pointer(&title, shown, String::new())?;
        if let Some(m) = &mut self.menu {
            m.windows = Some(WindowsRows { first: false, ..windows });
        }
        Ok(())
    }

    fn close_menu(&mut self) {
        let Some(m) = self.menu.take() else { return };
        unsafe {
            let _ = KillTimer(Some(host()), T_MENU_LEAVE);
            match m.menu.skin.leave(&self.gpu, &self.menu_surface, Slot::MenuClose, (0.0, self.menu_surface.h as f32 / 4.0)) {
                0 => {
                    let _ = put_away(&self.gpu, self.menu_win, &mut self.menu_surface);
                }
                ms => {
                    SetTimer(Some(host()), T_MENU_GONE, ms + 10, None);
                }
            }
            if let Some(h) = self.hook.take() {
                let _ = UnhookWindowsHookEx(h);
            }
        }
        self.release_bars();
    }

    fn menu_leave_tick(&mut self) {
        let played = matches!(self.undo, Some(Undo::CloseMenu));
        let Some(m) = self.menu.as_mut().filter(|_| !played) else { return };
        let at = cursor();
        let inside = |h: HWND| at.is_some_and(|at| apps::holds(&window_rect(h), at.x, at.y));
        if at.is_none() || inside(self.menu_win) || inside(m.from) {
            m.out = None;
        } else if m.out.get_or_insert_with(Instant::now).elapsed().as_millis() >= MENU_LEAVE_MS {
            self.close_menu();
        }
    }

    /// Task View: the switcher, open until a card is picked, Esc, or a click on another window.
    fn task_view(&mut self) -> Result<()> {
        if self.switch.is_some() {
            keys::switching().store(false, Relaxed);
            return self.alt_done(keys::CANCEL);
        }
        keys::viewing().store(true, Relaxed);
        keys::switching().store(true, Relaxed);
        self.alt_tab(false)
    }

    /// Another app came in front: what we had open over it goes.
    fn foreground(&mut self) -> Result<()> {
        let fg = unsafe { GetForegroundWindow() };
        if keys::viewing().load(Relaxed) && fg != self.switch_win {
            keys::switching().store(false, Relaxed);
            self.alt_done(keys::CANCEL)?;
        }
        if apps::pid_of(fg) == std::process::id() {
            return Ok(());
        }
        // the click that plays a menu's slot brings the settings window forward
        if !matches!(self.undo, Some(Undo::CloseMenu)) {
            self.close_menu();
        }
        self.close_peek()?;
        // back in a fullscreen app: the pointer may stay where it was, on the bar, for as long as the app has the mouse
        let (_, zoomed, edges) = front(&self.covers);
        if !zoomed && !self.start.shown && self.fly.kind.is_none() {
            let left: Vec<RECT> = self.covers.iter_mut().zip(edges).filter(|(c, e)| c.over && c.state == apps::Cover::Full && *e == 0b1111).map(|(c, _)| {
                (c.over, c.edge) = (false, None);
                c.rect
            }).collect();
            left.into_iter().for_each(|r| self.show_bar(r, false));
        }
        self.desk.close_rail(&self.gpu)
    }

    fn menu_hover(&mut self, at: Option<(f32, f32)>) -> Result<()> {
        let Some(m) = &mut self.menu else { return Ok(()) };
        let row = at.and_then(|(x, y)| m.menu.hit(x, y));
        if row != m.menu.hover {
            m.menu.hover = row;
            self.gpu.frame(&self.menu_surface, |dc| m.menu.paint(&self.gpu, dc))?;
        }
        Ok(())
    }

    fn menu_click(&mut self, x: f32, y: f32, left: bool) -> Result<()> {
        let Some(op) = self.menu.as_ref().and_then(|m| m.menu.hit(x, y).map(|i| m.ops[i])) else { return Ok(()) };
        if !left && !matches!(op, Op::Tray(_)) {
            return Ok(());
        }
        let key = self.menu.as_ref().map(|m| m.entry.clone()).unwrap_or_default();
        let windows = self.menu.as_mut().and_then(|m| m.windows.take());
        self.close_menu();
        match op {
            Op::Windows(i) => {
                let Some(w) = windows else { return Ok(()) };
                if winmenu::under(&w.rows, Some(i)).is_empty() {
                    return Ok(w.helper.run(&w.rows, i));
                }
                return self.open_windows_rows(w, Some(i), 0);
            }
            Op::MoreWindows(parent, from) => return windows.map_or(Ok(()), |w| self.open_windows_rows(w, parent, from)),
            Op::Paste => return Ok(winmenu::paste()),
            Op::Launch(t) => return Ok(apps::open(t)),
            Op::LaunchAdmin(t) => return Ok(apps::run_as_admin(t)),
            Op::Run(exe, args) => return Ok(apps::run(exe, args)),
            Op::Power(a) => return Ok(apps::power(a)),
            Op::Look => return Ok(apps::arasaka_settings()),
            Op::NextWall => return Ok(self.next_wallpaper()),
            Op::Keys(k) => return Ok(apps::keys(k)),
            Op::RunBox => return Ok(apps::run_box()),
            Op::Sleep => {
                // blocks until the PC wakes up
                std::thread::spawn(winrust_common::power::sleep_now);
                return Ok(());
            }
            Op::OpenBin => return Ok(apps::open("shell:RecycleBinFolder")),
            Op::Eject(letter) => return Ok(eject(letter)),
            Op::EmptyBin => return Ok(sizes::empty_bin(host(), WM_BIN)),
            Op::OpenDownloads => return Ok(apps::open(&sizes::downloads_dir())),
            Op::Tray(i) => return Ok(tray::click(i, left)),
            _ => {}
        }
        if let Op::Rail(act) = op {
            return match arrange::act(&self.gpu, act, &key) {
                Some((title, rows, entry)) => self.menu_at_pointer(&title, rail_rows(rows), entry),
                None => Ok(()),
            };
        }
        if let Some(f) = key.strip_prefix("app:") {
            match op {
                Op::New => apps::open(f),
                Op::Admin => apps::run_as_admin(f),
                Op::Folder => apps::reveal_target(f),
                Op::LinkFolder => apps::reveal(f),
                Op::Pin => {
                    let name = std::path::Path::new(f).file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    self.pin_entry(&name, f)?;
                }
                Op::Hide => {
                    if groups::set_hidden(Some(std::path::Path::new(f)), &[]).is_ok() {
                        groups::reload();
                    }
                }
                _ => {}
            }
            return Ok(());
        }
        if let Some(ssid) = key.strip_prefix("net:") {
            let net = wifi::STATE.lock().unwrap().as_ref().and_then(|w| w.nets.iter().find(|n| n.ssid == ssid).cloned());
            if let Some(n) = net {
                match op {
                    Op::NetConnect => wifi::connect(&n),
                    Op::NetDisconnect => wifi::disconnect(),
                    Op::NetForget => wifi::forget(&n),
                    _ => {}
                }
            }
            return self.fly.refresh(&self.gpu);
        }
        if let Some(k) = key.strip_prefix("start:").and_then(|t| self.start.items.iter().position(|it| it.target == t)) {
            let file = self.start.items[k].file().map(str::to_string);
            let (name, target) = (self.start.items[k].name.clone(), self.start.items[k].target.clone());
            match (op, file) {
                (Op::New, _) => {
                    self.start.run(&self.gpu, k)?;
                    return self.sync_pill();
                }
                (Op::Admin, Some(f)) => apps::run_as_admin(&f),
                (Op::Folder, Some(f)) => apps::reveal_target(&f),
                (Op::LinkFolder, Some(f)) => apps::reveal(&f),
                (Op::Pin, _) => self.pin_entry(&name, &target)?,
                (Op::Unpin, _) => {
                    if config::remove_pin(start_pin_target(&target)).is_ok() {
                        self.reload_pins()?;
                    }
                }
                (Op::Group(g), _) => {
                    if let Some((_, dir)) = groups::folders().get(g) {
                        match groups::add_to(&target, &name, dir) {
                            Ok(_) => groups::reload(),
                            Err(_) => arrange::refuse(),
                        }
                    }
                }
                _ => {}
            }
            self.close_start();
            return Ok(());
        }
        let Some(e) = self.entries.iter().find(|e| e.key == key) else { return Ok(()) };
        match op {
            Op::Window(h) => forward(h),
            Op::New => match e.pin {
                Some(p) => apps::start(&self.pins[p]),
                None => apps::open(&e.path),
            },
            Op::Admin => apps::run_as_admin(&e.path),
            Op::Folder => apps::reveal_target(&e.path),
            Op::LinkFolder => apps::reveal(&e.path),
            Op::Minimize => e.windows.iter().for_each(|&h| apps::minimize(h)),
            Op::Restore => e.windows.iter().filter(|&&h| unsafe { IsIconic(h) }.as_bool()).for_each(|&h| apps::restore(h)),
            Op::Close => e.windows.iter().for_each(|&h| apps::close(h)),
            Op::Kill => apps::kill(&e.windows),
            Op::Pin | Op::Unpin => {
                let saved = if let (Op::Unpin, Some(p)) = (op, e.pin) {
                    config::remove_pin(&self.pins[p].target)
                } else {
                    let name = apps::describe(&e.path).unwrap_or_else(|| e.process.clone());
                    let target = e.windows.first().and_then(|&h| apps::app_id(h)).unwrap_or_else(|| e.path.clone());
                    config::add_pin(&name, &target, &e.process)
                };
                if saved.is_ok() {
                    self.pins = config::pins();
                    return self.refresh();
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Click on a tile: start the app, bring its window forward, or minimize it when it already has the focus;
    /// with several windows each click goes to the next one. `new`: always start another instance.
    fn click(&mut self, hwnd: HWND, x: f32, y: f32, new: bool) {
        let _ = self.close_peek();
        if let Some(Part::Tray(t)) = self.wins.iter().find(|w| w.hwnd == hwnd).map(|w| &w.part) {
            return if let Some(slot) = t.hit(x, y).filter(|_| !new) {
                let _ = self.tray_click(hwnd, t.action(slot));
            };
        }
        let Some(d) = self.dock_at(hwnd) else { return };
        let Some(slot) = d.hit(x, y) else { return };
        let Some(action) = d.action(slot) else { return };
        if d.press(slot) {
            self.glide();
        }
        match action {
            dock::Action::Start => {
                let _ = self.toggle_start();
            }
            dock::Action::Search => {
                let _ = self.toggle_panel(true);
            }
            dock::Action::TaskView => {
                let _ = self.task_view();
            }
            dock::Action::Bin => apps::open("shell:RecycleBinFolder"),
            dock::Action::Downloads => apps::open(&sizes::downloads_dir()),
            dock::Action::App(i) => {
                let Some(e) = self.entries.get(i) else { return };
                if e.windows.len() > 1 && !new && config::bar_opt("menu-click") == 0 {
                    let _ = self.show_peek((hwnd, slot));
                    return;
                }
                if e.windows.is_empty() || new {
                    if e.windows.is_empty() {
                        marks::launch(&e.key);
                    }
                    return match e.pin {
                        Some(p) => apps::start(&self.pins[p]),
                        None => apps::open(&e.path),
                    };
                }
                match apps::tile_click(&e.windows, apps::front_app(|h| e.windows.contains(&h))) {
                    (w, true) if !apps::behind(w) => apps::minimize(w),
                    (w, _) => forward(w),
                }
            }
        }
    }
}

/// The key of a tile's icon: a pin's by its target, as its place in the dock changes when it is dragged.
fn art_key(look: bar::Look, e: &Entry, pins: &[config::Pin], ink: u32) -> String {
    match e.pin {
        Some(p) => format!("{}|{ink}|pin|{}", look.scale, pins[p].target),
        None => format!("{}|{ink}|{}", look.scale, e.key),
    }
}

/// A tile's icon from `cache`, made and kept the first time: a pin's from its target.
fn tile_art(gpu: &Gpu, cache: &mut HashMap<String, bar::Art>, pins: &[config::Pin], look: bar::Look, e: &Entry, ink: u32) -> Result<bar::Art> {
    let key = art_key(look, e, pins, ink);
    if let Some(a) = cache.get(&key) {
        return Ok(a.clone());
    }
    let target = e.pin.map_or(e.path.as_str(), |p| pins[p].target.as_str());
    let a = bar::Art::new(gpu, look, &e.process, target, &e.name, ink)?;
    cache.insert(key, a.clone());
    Ok(a)
}

/// What `e`'s tile shows besides its app: its windows that `mine` keeps, what their app told the taskbar of them,
/// and its launch.
fn tile_marks(gpu: &Gpu, e: &Entry, mine: impl Fn(HWND) -> bool, fg: HWND, now: Instant) -> (marks::Tile, Option<arasaka_ui::ID2D1Bitmap1>) {
    let windows: Vec<isize> = e.windows.iter().filter(|&&h| mine(h)).map(|h| h.0 as isize).collect();
    let m = marks::tile(&e.key, &windows, !e.windows.is_empty(), fg.0 as isize, now);
    let badge = marks::badge(gpu, m.icon);
    (m, badge)
}

/// The curtain's thumbnail over its whole window, at `level` opacity.
fn curtain_show(t: isize, r: RECT, level: f32) {
    let p = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY | DWM_TNP_VISIBLE,
        rcDestination: RECT { left: 0, top: 0, right: r.right - r.left, bottom: r.bottom - r.top },
        opacity: (level.clamp(0.0, 1.0) * 255.0).round() as u8,
        fVisible: true.into(),
        ..Default::default()
    };
    unsafe {
        let _ = DwmUpdateThumbnailProperties(t, &p);
    }
}

/// "Label (E: F:)", or "USB drive (E:)" for a drive with no label.
fn usb_name(d: &winrust_common::usb::Drive) -> String {
    let letters: Vec<String> = d.letters.iter().map(|l| format!("{l}:")).collect();
    let name = if d.label.is_empty() { lang::tr(lang::USB_DRIVE) } else { &d.label };
    format!("{name} ({})", letters.join(" "))
}

/// The USB drives, as last read on a thread: a failing key can take seconds to give its label.
static USB: std::sync::Mutex<Vec<winrust_common::usb::Drive>> = std::sync::Mutex::new(Vec::new());
static USB_READING: AtomicBool = AtomicBool::new(false);
static USB_AGAIN: AtomicBool = AtomicBool::new(false);

fn read_usb() {
    one_at_a_time(&USB_READING, &USB_AGAIN, || {
        let drives = winrust_common::usb::drives();
        *USB.lock().unwrap() = drives;
    });
}

/// Runs `read` on a thread, one at a time while `busy`: asked again during a read, it reads once more after it. The
/// thread, when one was started.
fn one_at_a_time(busy: &'static AtomicBool, again: &'static AtomicBool, read: impl Fn() + Send + 'static) -> Option<std::thread::JoinHandle<()>> {
    // SeqCst: the caller's store-then-swap and the thread's store-then-load must not pass each other, or both see the
    // other busy and the request is lost
    again.store(true, SeqCst);
    if busy.swap(true, SeqCst) {
        return None;
    }
    Some(std::thread::spawn(move || loop {
        while again.swap(false, SeqCst) {
            read();
        }
        busy.store(false, SeqCst);
        // asked again as it ended: it goes on, unless that asking started a thread of its own
        if !again.load(SeqCst) || busy.swap(true, SeqCst) {
            break;
        }
    }))
}

/// Posted by an ejection: wp = Box<(removed, what to say)>.
const WM_EJECTED: u32 = WM_APP + 16;

/// Removes a USB device on a thread, as Windows may take a few seconds; the note comes back as WM_EJECTED.
fn eject(letter: char) {
    let name = USB.lock().unwrap().iter().find(|d| d.letters.contains(&letter)).map_or_else(|| format!("{letter}:"), usb_name);
    let to = host().0 as isize;
    std::thread::spawn(move || {
        use winrust_common::usb::Kept;
        let r = winrust_common::usb::eject(letter);
        let text = match r {
            Ok(()) => lang::SAFE_TO_REMOVE,
            Err(Kept::Gone) => lang::UNPLUGGED,
            Err(Kept::InUse) => lang::IN_USE,
        };
        let note = Box::new((r.is_ok(), lang::fill(text, &name)));
        unsafe {
            let _ = PostMessageW(Some(HWND(to as *mut _)), WM_EJECTED, WPARAM(Box::into_raw(note) as usize), LPARAM(0));
        }
    });
}

impl App {
    /// The status bar buttons open our panels above the bar, right-aligned with it.
    fn tray_click(&mut self, tray: HWND, action: bar::TrayAction) -> Result<()> {
        let kind = match action {
            // shortcut: Windows' hidden icons and input switcher, which need explorer running; ours come with tray hosting
            bar::TrayAction::Hidden => {
                let Some(t) = self.wins.iter().find(|w| w.hwnd == tray) else { return Ok(()) };
                let Part::Tray(bar) = &t.part else { return Ok(()) };
                let center = bar.center(bar.slot(action));
                let mut rows: Vec<(String, bool, Op)> = tray::list().into_iter().map(|(i, s)| (s, false, Op::Tray(i))).collect();
                // Windows' Safely Remove Hardware icon lives in Explorer, which does not run
                for d in USB.lock().unwrap().iter() {
                    rows.push((lang::fill(lang::EJECT, usb_name(&d)), false, Op::Eject(d.letters[0])));
                }
                return self.show_menu(tray, center, t.look, lang::tr(lang::HIDDEN_ICONS), rows, String::new());
            }
            bar::TrayAction::Keyboard => return Ok(apps::touch_keyboard()),
            bar::TrayAction::Lang => flyout::Kind::Lang,
            bar::TrayAction::Network => flyout::Kind::Net,
            bar::TrayAction::Bluetooth => flyout::Kind::Bt,
            bar::TrayAction::Volume => flyout::Kind::Sound,
            bar::TrayAction::Clock => flyout::Kind::Cal,
        };
        let Some(look) = self.wins.iter().find(|w| w.hwnd == tray).map(|w| w.look) else { return Ok(()) };
        // a status bar at the start of its edge holds its panels' start, as one at the end holds their end
        let Some(anchor) = self.anchor(tray, if self.places.tray_left { bar::At::Start } else { bar::At::End }, 10.0) else { return Ok(()) };
        self.close_menu();
        self.close_start();
        self.fly.toggle(&self.gpu, look, kind, anchor)
    }

    /// The right-click menu of a network in the panel, at the pointer.
    fn net_menu(&mut self, x: f32, y: f32) -> Result<()> {
        let Some(n) = self.fly.net_at(x, y) else { return Ok(()) };
        let mut rows = Vec::new();
        if n.connected {
            rows.push((lang::tr(lang::DISCONNECT).to_string(), false, Op::NetDisconnect));
        } else if n.profile.is_some() {
            rows.push((lang::tr(lang::CONNECT).to_string(), false, Op::NetConnect));
        }
        if n.profile.is_some() {
            rows.push((lang::tr(lang::FORGET).to_string(), true, Op::NetForget));
        }
        rows.push((lang::tr(lang::WIFI_SETTINGS).to_string(), false, Op::Launch("ms-settings:network-wifi")));
        self.menu_at_pointer(&n.ssid, rows, format!("net:{}", n.ssid))
    }
}

impl App {
    /// A look broadcast: each element takes as much of the new look as changed for it.
    fn take_look(&mut self) -> Result<()> {
        config::take_motions();
        self.module_look();
        // their rate may have changed
        self.wait_glitch();
        self.reveal = std::time::Duration::from_millis(config::reveal_ms());
        let now = live::Keys::now();
        let mut todo = self.drawn.todo(&now);
        let bars = bars_key();
        if bars != self.bars_key {
            for e in BARS {
                todo[e as usize] = Some(Change::Shape);
            }
        }
        (self.drawn, self.bars_key) = (now, bars);
        if todo.iter().all(Option::is_none) {
            return Ok(());
        }
        if todo[Element::Apps as usize].is_some() {
            files_look();
        }
        // any change may turn glass on or off, or ask for another blur
        self.desk.sync_glass(host());
        self.gpu.set_look(bar::pal::red(), bar::shape().cut);
        if let Some(c) = live::most(&todo, &BARS) {
            self.rebuild_bars(c == Change::Shape)?;
        }
        if live::most(&todo, &POPUPS).is_some() {
            self.close_menu();
            self.close_peek()?;
        }
        live::apply(&mut self.desk, &self.gpu, &todo, &DESK)?;
        live::apply(&mut self.start, &self.gpu, &todo, &[Element::Start])?;
        live::apply(&mut self.fly, &self.gpu, &todo, &[Element::Flyouts])?;
        live::apply(&mut self.frames, &self.gpu, &todo, &[Element::Frame])
    }

    /// The bars built again for the look: new brushes and pictures, and with `reshape` new sizes and places too.
    fn rebuild_bars(&mut self, reshape: bool) -> Result<()> {
        if reshape && *ARRANGED.lock().unwrap() != arranged(&winrust_common::theme::layout()) {
            restart();
            return Ok(());
        }
        if reshape {
            self.places = bar::Places::read();
            let (time, date) = now();
            let (lang, st) = (lang(), status::last());
            for w in &mut self.wins {
                let scale = w.look.scale;
                if matches!(w.part, Part::Dock(_)) {
                    w.look = bar::Look::new(scale);
                    // a dock of another size is placed again, the status bar beside it
                    self.gpu.release(&mut w.surface)?;
                    continue;
                }
                w.look = bar::Look::tray(scale).on(!w.look.second);
                let tray = bar::Tray::new(&self.gpu, w.look, w.screen, st, &lang, &time, &date)?;
                let (tw, th) = (tray.w.ceil() as i32, tray.h.ceil() as i32);
                self.gpu.resize(&mut w.surface, tw as u32, th as u32)?;
                unsafe { SetWindowPos(w.hwnd, None, 0, 0, tw, th, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE)? };
                w.part = Part::Tray(tray);
            }
            let look = bar::Look::new(1.0);
            for c in &mut self.covers {
                let scale = self.wins.iter().find(|w| w.screen == c.rect).map_or(1.0, |w| w.look.scale);
                (c.side, c.depth) = (look.bar_side, ((look.lift + look.bar_h()) * scale).round() as i32);
            }
            // a status bar with no dock beside it is placed on its own
            let lone: Vec<RECT> = self.wins.iter().filter(|w| matches!(w.part, Part::Tray(_)) && !self.wins.iter().any(|d| d.screen == w.screen && matches!(d.part, Part::Dock(_)))).map(|w| w.screen).collect();
            for s in lone {
                self.place_tray(s, 0, 0)?;
            }
        }
        self.dock_key.clear();
        self.clock_key.clear();
        self.art.clear();
        self.refresh()?;
        self.tick()?;
        for w in &self.wins {
            self.paint(w)?;
        }
        Ok(())
    }

    /// `s` leaves as `slot` plays, `away` pixels toward where it goes: the ms until it is gone, `None` when it goes at
    /// once.
    fn fade_away(&self, s: &Surface, slot: Slot, away: (f32, f32)) -> Option<u32> {
        let ms = skin::Skin::of(slot.element()).leave(&self.gpu, s, slot, away);
        (ms > 0).then_some(ms + 10)
    }

    /// Where the docks (`true`) and the status bars show on the screens.
    fn bars(&self) -> Vec<(bool, RECT)> {
        self.wins.iter().filter(|w| unsafe { IsWindowVisible(w.hwnd) }.as_bool()).map(|w| (matches!(w.part, Part::Dock(_)), window_rect(w.hwnd))).collect()
    }

    /// The bars come in as the black leaves the desktop; in a cascade the dock's tiles rise one after the other.
    fn boot_bars(&mut self) -> Result<()> {
        bar::enter();
        for w in &self.wins {
            if matches!(w.part, Part::Dock(_)) {
                self.paint(w)?;
            }
            let dock = matches!(w.part, Part::Dock(_));
            anim::uncover(&self.gpu, &w.surface, |c| if dock { c.dock } else { c.parts.tray })?;
        }
        self.anim_at = Instant::now();
        pace::every(host(), T_ANIM, pace::FRAME_MS);
        Ok(())
    }

    /// The settings window's ▶ on slot `i` of `Slot::ALL`, or on the whole set (`usize::MAX`): plays it on the real
    /// element. Nothing is opened for good, closed, switched to or written; nothing plays over a fullscreen app.
    fn play(&mut self, i: usize) -> Result<()> {
        self.next_play = None;
        unsafe {
            let _ = KillTimer(Some(host()), T_PLAY);
        }
        if i == usize::MAX {
            self.next_play = Some(0);
            return self.play_next();
        }
        match Slot::ALL.get(i) {
            Some(&slot) => self.play_slot(slot).map(|_| ()),
            None => Ok(()),
        }
    }

    /// The next slot of a whole set, once the one before had its time.
    fn play_next(&mut self) -> Result<()> {
        let Some(k) = self.next_play else { return Ok(()) };
        let mut played = false;
        let mut k = k;
        let mut gap = PLAY_GAP_MS;
        while let Some(&slot) = Slot::ALL.get(k) {
            k += 1;
            if self.play_slot(slot)? {
                played = true;
                // a staged start-up lasts longer than the others
                gap = gap.max(slots::of(slot).map_or(0, |p| p.ms as u32));
                break;
            }
        }
        self.next_play = (played && k < Slot::ALL.len()).then_some(k);
        unsafe {
            if self.next_play.is_some() {
                SetTimer(Some(host()), T_PLAY, gap, None);
            } else {
                let _ = KillTimer(Some(host()), T_PLAY);
            }
        }
        Ok(())
    }

    /// Plays `slot` now; false when it has nothing of its own to show here.
    fn play_slot(&mut self, slot: Slot) -> Result<bool> {
        self.end_switch()?;
        self.end_play()?;
        if self.under_full() || self.locked || self.dark || self.idle {
            return Ok(false);
        }
        // behind a window: nothing of it would show
        if self.desk.host_busy() && matches!(slot, Slot::Wallpaper | Slot::Gauge | Slot::HoverSweep) {
            return Ok(false);
        }
        let primary = self.covers.iter().find(|c| c.state == apps::Cover::Free).map(|c| c.rect);
        let (undo, ms) = match slot {
            Slot::Boot => {
                let again = config::RESTARTED.swap(false, Relaxed);
                let shown = self.desk.boot(&self.gpu, &self.bars()).and_then(|_| self.boot_bars());
                config::RESTARTED.store(again, Relaxed);
                shown?;
                arm_motion(&self.desk);
                (None, 0)
            }
            Slot::Wake => {
                self.set_idle(true)?;
                self.desk.skip_doze(&self.gpu)?;
                self.set_idle(false)?;
                (None, 0)
            }
            Slot::Idle => {
                self.curtain(true);
                self.set_idle(true)?;
                // the idle plays out, then stays a moment
                (Some(Undo::Wake), slots::of(Slot::Idle).map_or(0, |p| p.ms as u32) + SHOWN_MS)
            }
            Slot::MenuOpen => {
                self.win_x()?;
                (Some(Undo::CloseMenu), 1500)
            }
            Slot::Rows => {
                slots::still(&[Slot::MenuOpen], || self.win_x())?;
                (Some(Undo::CloseMenu), 1500)
            }
            Slot::MenuClose => {
                slots::still(&[Slot::MenuOpen, Slot::Rows], || self.win_x())?;
                (Some(Undo::CloseMenu), SHOWN_MS)
            }
            Slot::StartOpen => {
                let had = unsafe { GetForegroundWindow() };
                if !self.start.shown {
                    self.toggle_start()?;
                }
                (Some(Undo::CloseStart(had)), 1500)
            }
            Slot::DockReveal => {
                // an autohidden bar leaves by itself, as after the pointer called it
                if let Some(c) = self.covers.first_mut().filter(|_| self.autohide) {
                    (c.over, c.edge) = (true, Some(Instant::now()));
                    let r = c.rect;
                    self.show_bar(r, true);
                    return Ok(true);
                }
                let Some(r) = primary else { return Ok(false) };
                for w in self.wins.iter().filter(|w| w.screen == r) {
                    unsafe {
                        let _ = ShowWindow(w.hwnd, SW_HIDE);
                    }
                }
                (Some(Undo::Reveal(r)), SHOWN_MS)
            }
            Slot::DockHover | Slot::DockPress => {
                let Some((hwnd, slot_at)) = self.first_tile() else { return Ok(false) };
                if let Some(d) = self.dock_at(hwnd) {
                    // off its middle: a tile tilts toward the pointer
                    let (x, y) = d.middle(slot_at);
                    if slot == Slot::DockHover { d.hover(Some(slot_at), Some((x + d.reach(), y - d.reach()))) } else { d.press(slot_at) };
                }
                self.glide();
                (Some(Undo::Unhover(hwnd)), 700)
            }
            Slot::DockLaunch | Slot::DockAttention => {
                let Some(hwnd) = self.first_tile().map(|t| t.0) else { return Ok(false) };
                if let Some(d) = self.dock_at(hwnd) {
                    d.show_off(slot);
                }
                self.marks()?;
                (None, 0)
            }
            Slot::AltOpen | Slot::AltMove | Slot::AltClose => {
                let open = if bench::on() { bench::windows(&self.pins) } else { self.scanner.scan(unsafe { GetCurrentProcessId() }) };
                if open.is_empty() {
                    return Ok(false);
                }
                if slot == Slot::AltOpen {
                    self.show_switch(open, 0, None)?;
                    (Some(Undo::CloseSwitch), 1200)
                } else {
                    slots::still(&[Slot::AltOpen], || self.show_switch(open, 0, None))?;
                    (Some(if slot == Slot::AltMove { Undo::MoveSwitch } else { Undo::CloseSwitch }), SHOWN_MS)
                }
            }
            Slot::ToastIn | Slot::ToastOut => {
                let (ms, still): (u32, &[Slot]) = if slot == Slot::ToastOut { (SHOWN_MS, &[Slot::ToastIn]) } else { (2500, &[]) };
                slots::still(still, || self.pop_osd(bar::TrayAction::Clock, Slot::ToastIn, ms, |gpu, look| bar::Osd::note(gpu, look, bar::Sign::Done, "", lang::tr(lang::ARASAKA_SETTINGS))))?;
                (None, 0)
            }
            Slot::Osd => {
                self.show_osd()?;
                (None, 0)
            }
            Slot::Wallpaper => {
                self.desk.replay_wall(host());
                (None, 0)
            }
            // the window in front plays it on itself: nothing of ours to film
            Slot::Focus => {
                let fg = unsafe { GetForegroundWindow() };
                if bench::on() || fg.is_invalid() || matches!(apps::class_of(fg).as_str(), "Progman" | "WorkerW") {
                    return Ok(false);
                }
                if self.module_holds(fg) {
                    self.tell(fg.0 as isize, arasaka_winfx::control::FOCUS);
                } else if self.frames.replay(fg, unsafe { GetCurrentProcessId() }) {
                    unsafe { SetTimer(Some(host()), frames::T_FRAME, frames::STEP_MS, None) };
                }
                (None, 0)
            }
            Slot::WinOpen | Slot::WinClose | Slot::WinMinimize | Slot::WinMaximize => {
                let (over, r) = if bench::on() {
                    (HWND::default(), bench::window())
                } else {
                    let fg = unsafe { GetForegroundWindow() };
                    if fg.is_invalid() || matches!(apps::class_of(fg).as_str(), "Progman" | "WorkerW") {
                        return Ok(false);
                    }
                    (fg, snap::frame(fg))
                };
                let way = match slot {
                    Slot::WinOpen => frames::Way::Open(r),
                    Slot::WinClose => frames::Way::Close(r),
                    Slot::WinMinimize => frames::Way::Minimize(r, self.tile_of(over, r)),
                    _ => frames::Way::Maximize(r, work_area(r)),
                };
                self.win_fx(way, over)?;
                (None, 0)
            }
            Slot::Gauge => {
                if !self.desk.show_gauges() {
                    return Ok(false);
                }
                arm_motion(&self.desk);
                (None, 0)
            }
            Slot::HoverSweep => {
                if !self.desk.show_sweep(&self.gpu, true)? {
                    return Ok(false);
                }
                arm_motion(&self.desk);
                (Some(Undo::Sweep), 1200)
            }
        };
        self.undo = undo;
        if undo.is_some() {
            unsafe { SetTimer(Some(host()), T_PLAY_END, ms.max(1), None) };
        }
        Ok(true)
    }

    /// A slot played from the settings window shows on window `h`, which `input` would cut short or act on: the release
    /// of the very click that started it, the pointer passing.
    fn ignores(&self, h: HWND, input: Input) -> bool {
        match self.undo {
            Some(Undo::CloseMenu) => h == self.menu_win,
            Some(Undo::CloseStart(_)) => h == self.start.win,
            Some(Undo::MoveSwitch | Undo::CloseSwitch) => h == self.switch_win,
            Some(Undo::Unhover(dock)) => h == dock && input == Input::Move,
            Some(Undo::Sweep) => input == Input::Move && self.desk.windows().iter().any(|w| w.0 == h),
            Some(Undo::Wake | Undo::Reveal(_)) | None => false,
        }
    }

    /// The user opens for good what a slot played from the settings window had opened: it is not put back.
    fn keep_open(&mut self) {
        if matches!(self.undo, Some(Undo::CloseMenu | Undo::CloseStart(_) | Undo::MoveSwitch | Undo::CloseSwitch)) {
            self.undo = None;
        }
    }

    /// Something else comes while a slot plays: a switcher it opened goes, as nothing else would close it.
    fn end_switch(&mut self) -> Result<()> {
        if !matches!(self.undo, Some(Undo::MoveSwitch | Undo::CloseSwitch)) {
            return Ok(());
        }
        self.undo = None;
        self.alt_done(keys::CANCEL)
    }

    /// The dock under the pointer and its first app tile.
    fn first_tile(&self) -> Option<(HWND, usize)> {
        let w = self.bar_here(true)?;
        let Part::Dock(d) = &w.part else { return None };
        (0..64).find(|&s| matches!(d.action(s), Some(dock::Action::App(_)))).map(|s| (w.hwnd, s))
    }

    /// Puts back what the last animation played opened.
    fn end_play(&mut self) -> Result<()> {
        unsafe {
            let _ = KillTimer(Some(host()), T_PLAY_END);
        }
        match self.undo.take() {
            None => Ok(()),
            Some(Undo::CloseMenu) => Ok(self.close_menu()),
            Some(Undo::CloseStart(had)) => {
                if self.start.shown {
                    self.close_start();
                    apps::focus(had);
                }
                Ok(())
            }
            Some(Undo::Wake) => if self.idle { self.set_idle(false) } else { Ok(()) },
            Some(Undo::Reveal(r)) => Ok(self.show_bar(r, true)),
            Some(Undo::Sweep) => self.desk.show_sweep(&self.gpu, false).map(|_| ()),
            Some(Undo::Unhover(hwnd)) => {
                if self.dock_at(hwnd).is_some_and(|d| d.hover(None, None)) {
                    self.glide();
                }
                Ok(())
            }
            Some(Undo::MoveSwitch) if self.switch.is_some() => {
                self.alt_tab(false)?;
                self.undo = Some(Undo::CloseSwitch);
                unsafe { SetTimer(Some(host()), T_PLAY_END, 900, None) };
                Ok(())
            }
            Some(Undo::MoveSwitch | Undo::CloseSwitch) => self.alt_done(keys::CANCEL),
        }
    }
}

/// Between two slots of a whole set played from the settings window.
const PLAY_GAP_MS: u32 = 2400;
/// What a motion played from there takes away, moves or brings back is seen still this long first.
const SHOWN_MS: u32 = 400;
const T_PLAY: usize = 50;
const T_PLAY_END: usize = 51;
/// The switcher, faded out, hides.
const T_SWITCH_GONE: usize = 52;

/// `--idle` started again: the running shell enters its smart idle now.
fn idle_msg() -> u32 {
    static MSG: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w!("ArasakaIdleNow")) })
}

/// The settings window's ▶ (topbar's studio): wParam is a slot's index in `Slot::ALL`, or usize::MAX for the set.
fn play_msg() -> u32 {
    static MSG: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w!("ArasakaPlayAnim")) })
}

thread_local! {
    /// The messages that came while the app was busy or being built, in order.
    static WAITING: RefCell<Vec<(u32, usize, isize)>> = const { RefCell::new(Vec::new()) };
}

/// Message `msg` for the app, now or once it is free: dropped, an Alt release would leave the switcher open, screens
/// turned on would leave the desktop still. The keys and ejections all come, in order; of the other messages, which
/// tell a state, the last alone.
fn queue(msg: u32, wp: usize, lp: isize) {
    WAITING.with_borrow_mut(|k| {
        if !matches!(msg, keys::WM_ALTTAB | keys::WM_ALTUP | keys::WM_START | WM_EJECTED) && msg != arasaka_winfx::hub::event_msg() {
            k.retain(|m| m.0 != msg);
        }
        k.push((msg, wp, lp));
    });
    with_app(|_| Ok(()));
}

/// The next message that waited for the app, now that it is free.
fn next_waiting() -> Option<(u32, usize, isize)> {
    WAITING.with_borrow_mut(|k| (!k.is_empty()).then(|| k.remove(0)))
}

// ShellExecute and COM calls pump messages: a message that arrives while the app is busy is dropped, not nested,
// unless it went through `queue`.
fn with_app(f: impl FnOnce(&mut App) -> Result<()>) {
    run_app(f);
    while APP.with(|a| a.try_borrow_mut().is_ok_and(|a| a.is_some()))
        && let Some((msg, wp, lp)) = next_waiting()
    {
        run_app(|a| match msg {
            keys::WM_ALTTAB => a.alt_tab(wp == 1),
            keys::WM_ALTUP => a.alt_done(wp),
            keys::WM_START => a.toggle_start(),
            WM_WTSSESSION_CHANGE => Ok(a.set_asleep(Some(wp == 1), None)),
            WM_POWERBROADCAST => Ok(a.set_asleep(None, Some(wp == 1))),
            WM_EJECTED => {
                let (ok, text) = *unsafe { Box::from_raw(wp as *mut (bool, String)) };
                a.pop_osd(bar::TrayAction::Hidden, Slot::ToastIn, 4000, |gpu, look| bar::Osd::note(gpu, look, if ok { bar::Sign::Done } else { bar::Sign::Warn }, "", &text))
            }
            desk::WM_WALL => {
                if a.desk.take(&a.gpu, true)? {
                    pace::every(host(), desk::T_WIPE, pace::FRAME_MS);
                }
                // the bars' glass shows the new pictures, and a dock with no plate takes the ink they ask for
                a.refresh()?;
                if glass::made() {
                    for w in &a.wins {
                        a.paint(w)?;
                    }
                }
                pace::every(host(), desk::T_FX, pace::FRAME_MS);
                park::pictured();
                Ok(())
            }
            // the desktop came back empty: they wait for `park::dress`
            desk::WM_GROUPS | desk::WM_MEDIA if park::bare() => Ok(()),
            desk::WM_GROUPS => a.desk.take_groups(&a.gpu),
            desk::WM_MEDIA => a.desk.media(&a.gpu),
            _ if msg == arasaka_winfx::hub::event_msg() => a.module_event(wp, HWND(lp as *mut _)),
            _ => a.play(wp),
        });
    }
}

/// A driver update or reset took the graphics device: every surface is gone with it.
fn device_lost(e: &windows::core::Error) -> bool {
    use windows::Win32::{Foundation::D2DERR_RECREATE_TARGET, Graphics::Dxgi::{DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET}};
    [D2DERR_RECREATE_TARGET, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET].contains(&e.code())
}

fn run_app(f: impl FnOnce(&mut App) -> Result<()>) {
    park::wake();
    APP.with(|a| {
        if let Ok(mut a) = a.try_borrow_mut() {
            if let Some(a) = a.as_mut()
                && let Err(e) = f(a)
                && device_lost(&e)
            {
                restart();
            }
        }
    });
}

fn point(lp: LPARAM) -> (f32, f32) {
    ((lp.0 & 0xFFFF) as i16 as f32, ((lp.0 >> 16) & 0xFFFF) as i16 as f32)
}

/// Gives window `h` the keyboard; the bench leaves it to the user, who is at work beside it.
pub fn take_keyboard(h: HWND) {
    if !bench::on() {
        winrust_common::fg::force(h.0);
    }
}

/// Input message `msg` says nothing to window `hwnd`: the settings window plays a slot on it.
fn deaf(hwnd: HWND, msg: u32, wp: WPARAM) -> bool {
    let input = match msg {
        WM_MOUSEMOVE | WM_MOUSELEAVE => Input::Move,
        WM_MOUSEACTIVATE | WM_MOUSEWHEEL | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_CHAR => Input::Press,
        WM_KEYDOWN if wp.0 != VK_ESCAPE.0 as usize => Input::Press,
        _ => return false,
    };
    APP.with(|a| a.try_borrow().is_ok_and(|a| a.as_ref().is_some_and(|a| a.ignores(hwnd, input))))
}

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let shellhook = tray::shell_hook();
    if msg == WM_TIMER {
        pace::took(wp.0);
    }
    if hwnd == host() && park::quiet(msg, wp, lp) {
        return LRESULT(0);
    }
    if msg == winrust_common::fg::WM_FORCE {
        winrust_common::fg::take_foreground(hwnd.0);
        return LRESULT(0);
    }
    if deaf(hwnd, msg, wp) {
        return if msg == WM_MOUSEACTIVATE { LRESULT(MA_NOACTIVATE as isize) } else { LRESULT(0) };
    }
    let lp = match msg {
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            let (x, y) = point(lp);
            let (x, y) = in_bar(hwnd, (x as i32, y as i32));
            LPARAM((y as u16 as isize) << 16 | x as u16 as isize)
        }
        _ => lp,
    };
    match msg {
        WM_DEVICECHANGE if hwnd == host() => {
            read_usb();
            // a volume came or went
            if matches!(wp.0, 0x8000 | 0x8004) {
                winrust_common::recycle::rescan();
                stats::VOLUMES.fetch_add(1, Relaxed);
            }
        }
        _ if msg == winrust_common::style::msg() && hwnd == host() => {
            winrust_common::style::reload();
            restyle(hwnd);
        }
        _ if (msg == play_msg() || msg == arasaka_winfx::hub::event_msg()) && hwnd == host() => queue(msg, wp.0, lp.0),
        _ if msg == idle_msg() && hwnd == host() => with_app(App::idle_now),
        _ if msg == groups::changed_msg() && hwnd == host() => {
            groups::reload();
            with_app(|a| a.desk.relist_acts(&a.gpu));
        }
        _ if msg == winrust_common::usb::eject_message() && hwnd == host() => {
            if let Some(letter) = char::from_u32(wp.0 as u32).filter(char::is_ascii_uppercase) {
                eject(letter);
            }
        }
        // Windows went light or dark: a "Follow Windows" pair shows its other template, in every WinRust window
        WM_THEMECHANGED | WM_SETTINGCHANGE if hwnd == host() && (msg == WM_THEMECHANGED || wp.0 == 0) => {
            if winrust_common::style::refresh_windows_look() {
                winrust_common::style::broadcast();
            }
        }
        WM_SETTINGCHANGE if hwnd == host() && wp.0 == SPI_SETWORKAREA.0 as usize => snap::reclaim_work_areas(hwnd),
        WM_SETTINGCHANGE if hwnd == host() && wp.0 == SPI_SETCLIENTAREAANIMATION.0 as usize => config::system_animations_changed(),
        WM_TIMECHANGE if hwnd == host() => with_app(|a| {
            a.desk.redraw(&a.gpu)?;
            a.tick()
        }),
        WM_DISPLAYCHANGE | WM_DPICHANGED if hwnd == host() => unsafe {
            SetTimer(Some(hwnd), T_SCREENS, 1500, None);
        },
        WM_SETCURSOR if hand(hwnd, lp) => return LRESULT(1),
        WM_MOUSEACTIVATE if hwnd != held(&START) && hwnd != held(&FLY) => {
            if hwnd != held(&MENU) {
                with_app(|a| a.click_away(hwnd));
            }
            return LRESULT(MA_NOACTIVATE as isize);
        }
        WM_ACTIVATE if hwnd == held(&FLY) && wp.0 & 0xFFFF == WA_INACTIVE as usize => with_app(|a| {
            a.close_menu();
            Ok(a.fly.close(&a.gpu))
        }),
        WM_CHAR if hwnd == held(&FLY) => with_app(|a| a.fly.char(&a.gpu, wp.0 as u32)),
        WM_LBUTTONDOWN if hwnd == held(&FLY) => with_app(|a| a.fly.press(&a.gpu, point(lp).0, point(lp).1)),
        WM_LBUTTONUP if hwnd == held(&FLY) => with_app(|a| a.fly.release(&a.gpu, point(lp).0, point(lp).1)),
        WM_RBUTTONUP if hwnd == held(&FLY) => with_app(|a| a.net_menu(point(lp).0, point(lp).1)),
        WM_MOUSEWHEEL if hwnd == held(&FLY) => with_app(|a| a.fly.wheel(&a.gpu, (wp.0 >> 16) as i16 as f32 / 120.0)),
        flyout::WM_FLYREAD => with_app(|a| a.fly.refresh(&a.gpu)),
        WM_ACTIVATE if hwnd == held(&START) && wp.0 & 0xFFFF == WA_INACTIVE as usize => with_app(|a| {
            a.close_menu();
            Ok(a.close_start())
        }),
        WM_KEYDOWN if hwnd == held(&START) => with_app(|a| {
            a.start.key(&a.gpu, VIRTUAL_KEY(wp.0 as u16))?;
            a.sync_pill()
        }),
        WM_CHAR if hwnd == held(&START) => with_app(|a| {
            a.start.char(&a.gpu, wp.0 as u32)?;
            a.sync_pill()
        }),
        keys::WM_WINX => with_app(App::win_x),
        keys::WM_SHELLKEY => match wp.0 {
            keys::RUN => apps::run_box(),
            keys::SNIP => apps::open("ms-screenclip:"),
            k => apps::next_layout(k == keys::LANG_BACK),
        },
        WM_STARTREAD => with_app(|a| a.start.take_read(&a.gpu)),
        WM_MOUSEMOVE => {
            track_leave(hwnd);
            with_app(|a| match hwnd {
                h if h == a.menu_win => a.menu_hover(Some(point(lp))),
                h if h == a.peek_win => a.peek_hover(Some(point(lp))),
                h if h == a.switch_win => a.switch_hover(point(lp).0, point(lp).1),
                h if h == a.start.win => a.start.hover(&a.gpu, Some(point(lp))),
                h if h == a.fly.win => a.fly.hover(&a.gpu, Some(point(lp))),
                _ if a.press.is_some() => a.drag(point(lp).0, point(lp).1),
                _ => Ok(a.hover(hwnd, Some(point(lp)))),
            });
        }
        WM_LBUTTONUP if hwnd == held(&SWITCHER) => with_app(|a| a.switch_click(point(lp).0, point(lp).1)),
        WM_MOUSEWHEEL if hwnd == held(&SWITCHER) => with_app(|a| a.alt_tab((wp.0 >> 16) as i16 > 0)),
        WM_MOUSEWHEEL if hwnd == held(&START) => with_app(|a| a.start.wheel(&a.gpu, (wp.0 >> 16) as i16 as f32 / 120.0)),
        WM_MOUSEWHEEL => with_app(|a| {
            let (x, y) = a.bar_point(hwnd, POINT { x: point(lp).0 as i32, y: point(lp).1 as i32 });
            if let Some(Part::Tray(t)) = a.wins.iter().find(|w| w.hwnd == hwnd).map(|w| &w.part) {
                if t.hit(x, y).map(|s| t.action(s)) == Some(bar::TrayAction::Volume) {
                    apps::keys(&[if (wp.0 >> 16) as i16 > 0 { VK_VOLUME_UP } else { VK_VOLUME_DOWN }]);
                }
            }
            Ok(())
        }),
        WM_MOUSELEAVE => with_app(|a| match hwnd {
            h if h == a.menu_win => a.menu_hover(None),
            h if h == a.peek_win => a.peek_hover(None),
            h if h == a.start.win => a.start.hover(&a.gpu, None),
            h if h == a.fly.win => a.fly.hover(&a.gpu, None),
            _ => Ok(a.hover(hwnd, None)),
        }),
        keys::WM_START | keys::WM_ALTTAB | keys::WM_ALTUP | WM_EJECTED | desk::WM_WALL | desk::WM_GROUPS | desk::WM_MEDIA => queue(msg, wp.0, lp.0),
        WM_LBUTTONUP if hwnd == held(&PEEK) => with_app(|a| a.peek_click(point(lp).0, point(lp).1)),
        WM_LBUTTONUP if hwnd == held(&MENU) => with_app(|a| a.menu_click(point(lp).0, point(lp).1, true)),
        WM_RBUTTONUP if hwnd == held(&MENU) => with_app(|a| a.menu_click(point(lp).0, point(lp).1, false)),
        WM_LBUTTONUP if hwnd == held(&START) => with_app(|a| {
            a.start.click(&a.gpu, point(lp).0, point(lp).1)?;
            if let Some((look, anchor)) = a.start.power.take() {
                a.close_start();
                return a.fly.toggle(&a.gpu, look, flyout::Kind::Power, anchor);
            }
            a.sync_pill()
        }),
        WM_RBUTTONUP if hwnd == held(&START) => with_app(|a| a.start_item_menu(point(lp).0, point(lp).1)),
        WM_LBUTTONDOWN => with_app(|a| Ok(a.press(hwnd, point(lp).0, point(lp).1))),
        WM_LBUTTONUP => with_app(|a| a.release(hwnd, point(lp).0, point(lp).1)),
        // the one `release` causes comes while the app is borrowed, and is left out
        WM_CAPTURECHANGED => with_app(App::lost_press),
        WM_MBUTTONUP => with_app(|a| Ok(a.click(hwnd, point(lp).0, point(lp).1, true))),
        WM_RBUTTONUP => with_app(|a| a.open_menu(hwnd, point(lp).0, point(lp).1)),
        WM_CLOSEMENU => with_app(|a| Ok(a.close_menu())),
        WM_TIMER => match wp.0 {
            bench::T_SOAK => with_app(bench::soak_tick),
            // every step runs each second, whatever an earlier one ran into; the first error still reaches with_app
            T_CLOCK => with_app(|a| {
                if desk::orphaned() || park::card_back() {
                    restart();
                }
                let desk = a.desk.tick(&a.gpu);
                arm_motion(&a.desk);
                watch_session();
                a.gpu.settle();
                // a program that moves the pointer itself makes no input
                if cursor().is_some_and(|at| at != a.rest.0) {
                    a.pointer_moved();
                }
                let pins = if config::pins_stale() { a.reload_pins() } else { Ok(()) };
                a.keep_watcher();
                let done = [desk, a.read_stats(), a.idle_tick(), pins, a.tick()].into_iter().collect();
                a.rest_gpu();
                done
            }),
            park::T_STILL => park::drop_stills(),
            park::T_DRESS => with_app(park::dress),
            T_STATS => with_app(App::read_gauges),
            desk::T_ARM => with_app(|a| {
                unsafe { KillTimer(Some(hwnd), desk::T_ARM)? };
                a.desk.disarm(&a.gpu)
            }),
            desk::T_WALL => with_app(|a| {
                if !a.desk.calm() && !a.desk.all_busy() {
                    a.desk.load(true, true, hwnd);
                }
                Ok(next_wall(hwnd))
            }),
            desk::T_WIPE => with_app(|a| {
                match a.desk.wipe_tick(&a.gpu)? {
                    Some(ms) => pace::every(hwnd, desk::T_WIPE, ms),
                    None => {
                        pace::end(hwnd, desk::T_WIPE);
                        pace::every(hwnd, desk::T_FX, pace::FRAME_MS);
                    }
                }
                Ok(())
            }),
            desk::T_NEON => with_app(|a| {
                let ms = a.desk.neon(&a.gpu)?;
                unsafe { SetTimer(Some(hwnd), desk::T_NEON, ms, None) };
                Ok(())
            }),
            desk::T_FX => with_app(|a| {
                match a.desk.fx_tick(&a.gpu)? {
                    Some(ms) => pace::every(hwnd, desk::T_FX, ms),
                    None => pace::end(hwnd, desk::T_FX),
                }
                Ok(())
            }),
            T_ANIM => with_app(App::animate),
            marks::T_MARKS => with_app(App::marks),
            dock::T_CARET => with_app(App::caret),
            desk::T_MOTION => with_app(|a| {
                match a.desk.motion_tick(&a.gpu)? {
                    Some(ms) => pace::every(hwnd, desk::T_MOTION, ms),
                    None => {
                        MOTION.store(false, Relaxed);
                        pace::end(hwnd, desk::T_MOTION);
                    }
                }
                Ok(())
            }),
            desk::T_GLITCH => with_app(|a| {
                if a.desk.glitch(&a.gpu) {
                    arm_motion(&a.desk);
                }
                Ok(a.wait_glitch())
            }),
            desk::T_SURGE => with_app(|a| {
                let (started, next) = a.desk.surge(&a.gpu);
                if started {
                    arm_motion(&a.desk);
                }
                unsafe { SetTimer(Some(hwnd), desk::T_SURGE, next, None) };
                Ok(())
            }),
            T_SCAN => with_app(|a| {
                unsafe { KillTimer(Some(hwnd), T_SCAN)? };
                SCAN.store(false, Relaxed);
                a.watch_desktop();
                a.refresh()?;
                a.frame_windows();
                Ok(())
            }),
            frames::T_WINFX => with_app(|a| {
                unsafe { KillTimer(Some(hwnd), frames::T_WINFX)? };
                pace::end(hwnd, frames::T_FLIGHT);
                // the window takes its picture's place before the picture goes: two frames later
                if let Some((h, then)) = a.winfx.settle() {
                    a.tell(h, then);
                    a.cover();
                    unsafe { SetTimer(Some(hwnd), frames::T_WINFX, pace::FRAME_MS * 2, None) };
                    return Ok(());
                }
                a.winfx.hide(&a.gpu)
            }),
            frames::T_FLIGHT => with_app(|a| {
                if !a.winfx.fly() {
                    pace::end(hwnd, frames::T_FLIGHT);
                }
                Ok(())
            }),
            frames::T_FRAME => with_app(|a| {
                if !a.frames.tick() {
                    unsafe { KillTimer(Some(hwnd), frames::T_FRAME)? };
                }
                Ok(())
            }),
            T_SHOWDESK => with_app(|a| Ok(a.show_desk_tick())),
            T_CURTAIN => with_app(|a| Ok(a.curtain_tick())),
            T_BIN => with_app(App::bin_changed),
            flyout::T_HOLD => with_app(|a| a.fly.held(&a.gpu)),
            panel::T_SCROLL => with_app(|a| a.start.glide(&a.gpu)),
            flyout::T_FLY => with_app(|a| a.fly.tick(&a.gpu)),
            T_PEEK => with_app(|a| {
                unsafe { KillTimer(Some(hwnd), T_PEEK)? };
                match a.peek_aim {
                    Some(aim) => a.show_peek(aim),
                    None => Ok(()),
                }
            }),
            T_PEEK_HIDE => with_app(|a| if a.peek_aim.is_none() { a.close_peek() } else { Ok(()) }),
            T_REPEEK => with_app(App::repeek),
            T_COVER => with_app(|a| {
                unsafe { KillTimer(Some(hwnd), T_COVER)? };
                a.cover();
                Ok(())
            }),
            T_FORWARD => {
                let _ = unsafe { KillTimer(Some(hwnd), T_FORWARD) };
                apps::insist(held(&FORWARD));
            }
            T_EDGE => with_app(|a| Ok(a.edge_tick())),
            // the language is read again a second after the last read at most: a switch shows by then
            T_RESTYLE => {
                unsafe {
                    let _ = KillTimer(Some(hwnd), T_RESTYLE);
                }
                look_again();
            }
            T_PLAY => with_app(App::play_next),
            T_PLAY_END => with_app(|a| {
                unsafe { KillTimer(Some(hwnd), T_PLAY_END)? };
                a.end_play()
            }),
            T_SWITCH_GONE => with_app(|a| unsafe {
                KillTimer(Some(hwnd), T_SWITCH_GONE)?;
                if a.switch.is_none() {
                    put_away(&a.gpu, a.switch_win, &mut a.switch_surface)?;
                }
                Ok(())
            }),
            T_SCREENS => {
                unsafe {
                    let _ = KillTimer(Some(hwnd), T_SCREENS);
                }
                if *SCREENS.lock().unwrap() != screens() {
                    restart();
                }
            }
            T_OSD => with_app(|a| unsafe {
                KillTimer(Some(hwnd), T_OSD)?;
                a.toast = false;
                a.next_toast()?;
                // none came: nothing waits, or a fullscreen app holds it back
                if a.toast {
                    return Ok(());
                }
                // back into the bar it came from
                let (dx, dy) = bar::toward(bar::Look::new(1.0).bar_side);
                let half = a.osd_surface.h as f32 / 2.0;
                if let Some(ms) = a.fade_away(&a.osd_surface, Slot::ToastOut, (dx * half, dy * half)) {
                    SetTimer(Some(hwnd), T_OSD_GONE, ms, None);
                } else {
                    put_away(&a.gpu, a.osd_win, &mut a.osd_surface)?;
                }
                Ok(())
            }),
            T_OSD_GONE => with_app(|a| unsafe {
                KillTimer(Some(hwnd), T_OSD_GONE)?;
                let _ = ShowWindow(a.osd_win, SW_HIDE);
                a.gpu.fade(&a.osd_surface, 1.0, 1.0, 1.0, 0.0)?;
                a.gpu.release(&mut a.osd_surface)
            }),
            T_MENU_LEAVE => with_app(|a| Ok(a.menu_leave_tick())),
            T_RUB_OUT => with_app(|a| unsafe {
                KillTimer(Some(hwnd), T_RUB_OUT)?;
                if let Some(ms) = a.gpu.rub_out()? {
                    SetTimer(Some(hwnd), T_RUB_OUT, ms + AFTER_MS, None);
                }
                Ok(())
            }),
            T_BAR_GONE => with_app(|a| unsafe {
                KillTimer(Some(hwnd), T_BAR_GONE)?;
                a.bars_gone();
                Ok(())
            }),
            T_MENU_GONE => with_app(|a| unsafe {
                KillTimer(Some(hwnd), T_MENU_GONE)?;
                if a.menu.is_none() {
                    put_away(&a.gpu, a.menu_win, &mut a.menu_surface)?;
                }
                Ok(())
            }),
            _ => {}
        },
        // 1: the size just read; 0: the bin was emptied, read it again
        WM_BIN if wp.0 == 1 => with_app(App::bin),
        WM_BIN => drop(sizes::read_bin(hwnd, WM_BIN)),
        WM_BINCHANGE => with_app(App::bin_changed),
        WM_INPUT if hwnd == host() => with_app(|a| {
            a.pointer_moved();
            a.stirred()
        }),
        WM_WTSSESSION_CHANGE if hwnd == host() && matches!(wp.0 as u32, WTS_SESSION_LOCK | WTS_SESSION_UNLOCK) => queue(msg, (wp.0 as u32 == WTS_SESSION_LOCK) as usize, 0),
        WM_POWERBROADCAST if hwnd == host() && wp.0 as u32 == PBT_POWERSETTINGCHANGE => {
            let p = unsafe { &*(lp.0 as *const POWERBROADCAST_SETTING) };
            if p.PowerSetting == GUID_CONSOLE_DISPLAY_STATE {
                // 0: off, 1: on, 2: dimmed
                queue(msg, (p.Data[0] == 0) as usize, 0);
            }
            return LRESULT(1);
        }
        park::WM_STILL => park::park(),
        keys::WM_VOLKEY => turn_volume(wp),
        status::WM_STATUS => with_app(App::tick),
        status::WM_LEVEL => with_app(|a| {
            if a.fly.kind == Some(flyout::Kind::Sound) {
                return a.fly.refresh(&a.gpu);
            }
            if shows_over(a.under_full(), apps::exclusive()) { a.show_osd() } else { Ok(()) }
        }),
        WM_SIZES => with_app(App::refresh),
        marks::WM_MARKS => {
            marks::taken();
            with_app(App::marks);
        }
        WM_TOAST => with_app(App::next_toast),
        winmenu::WM_WINROWS => with_app(App::take_windows_rows),
        WM_HOTKEY if hwnd == host() => with_app(|a| {
            snap::tile(&a.scanner.scan(unsafe { GetCurrentProcessId() }).iter().map(|w| w.hwnd).collect::<Vec<_>>());
            Ok(())
        }),
        // windows open, close and take the focus in bursts: one scan once the burst is over
        WM_WINEVENT if wp.0 == EVENT_OBJECT_LOCATIONCHANGE as usize => {
            let mut heard = false;
            with_app(|a| {
                heard = true;
                a.watch_zoom();
                a.zoomed(HWND(lp.0 as *mut _))
            });
            // dropped by a busy app, the move that takes a screen would leave its bars over the window: no other event
            // comes after it
            if !heard {
                scan_soon(hwnd);
            }
        }
        WM_WINEVENT => {
            if wp.0 == EVENT_SYSTEM_FOREGROUND as usize {
                // whether the app is busy or not: the moves of the window in front are heard from its process alone
                follow_moves(apps::pid_of(unsafe { GetForegroundWindow() }));
                with_app(App::foreground);
            }
            with_app(|a| a.window_event(wp.0 as u32, HWND(lp.0 as *mut _)));
            scan_soon(hwnd);
        }
        // created, destroyed, activated, replaced, moved to another screen: a scan; a flash marks its tile, a title
        // redrawn is not shown
        m if m == shellhook => {
            let h = HWND(lp.0 as *mut _);
            marks::shell(wp.0, h);
            match (wp.0 & 0x7FFF) as u32 {
                HSHELL_WINDOWCREATED => with_app(|a| a.opened(h)),
                HSHELL_WINDOWDESTROYED => with_app(|a| a.closed(h)),
                _ => {}
            }
            if matches!(wp.0 & 0x7FFF, 1 | 2 | 4 | 13 | 16) {
                scan_soon(hwnd);
            }
        }
        WM_DESTROY if hwnd == host() => unsafe { PostQuitMessage(0) },
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// The volume key of a WM_VOLKEY.
fn turn_volume(key: WPARAM) {
    match VIRTUAL_KEY(key.0 as u16) {
        VK_VOLUME_MUTE => status::toggle_mute(true),
        VK_VOLUME_UP => status::step(true, true),
        _ => status::step(false, true),
    }
}

/// Each second, with the graphics device or without: the tray, the key helper, and without Explorer the new
/// notifications, which pop up by the clock as on WinRust's bar.
fn watch_session() {
    static TOASTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    tray::tick();
    keys::follow();
    if TOASTS.fetch_add(1, Relaxed) % 4 == 0 && !keys::explorer_up().load(Relaxed) && config::bar_opt("no-toasts") == 0 {
        notif::poll(host(), WM_TOAST);
    }
}

/// The scan of the open windows is armed.
static SCAN: AtomicBool = AtomicBool::new(false);

/// Scans the open windows 40 ms from the first of a burst of events: a later one does not push the scan back, so a
/// steady stream of them cannot hold it off.
fn scan_soon(hwnd: HWND) {
    if !SCAN.swap(true, Relaxed) {
        unsafe { SetTimer(Some(hwnd), T_SCAN, 40, None) };
    }
}

/// The desktop's motion timer runs.
static MOTION: AtomicBool = AtomicBool::new(false);

/// Starts the desktop's motion timer when something there moves and it is not running yet.
fn arm_motion(desk: &desk::Desk) {
    if desk.moving() && !MOTION.swap(true, Relaxed) {
        pace::every(host(), desk::T_MOTION, 16);
    }
}

pub fn desk_input(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) {
    if deaf(hwnd, msg, wp) {
        return;
    }
    let (x, y) = point(lp);
    if matches!(msg, WM_LBUTTONUP | WM_RBUTTONUP) {
        with_app(|a| a.click_away(hwnd));
    }
    match msg {
        WM_MOUSEWHEEL => with_app(|a| a.desk.wheel(&a.gpu, hwnd, x as i32, y as i32, ((wp.0 >> 16) as i16) < 0).map(|_| arm_motion(&a.desk))),
        WM_RBUTTONUP => with_app(|a| a.desk_menu(hwnd, x, y)),
        WM_LBUTTONDOWN => with_app(|a| Ok(a.desk.press(hwnd, x, y))),
        // the one `click` causes comes while the app is borrowed, and is left out
        WM_CAPTURECHANGED => with_app(|a| a.desk.lost_press(&a.gpu)),
        WM_MOUSEMOVE => {
            track_leave(hwnd);
            with_app(|a| a.desk.hover(&a.gpu, hwnd, Some((x, y))).map(|_| arm_motion(&a.desk)));
        }
        WM_MOUSELEAVE => with_app(|a| a.desk.hover(&a.gpu, hwnd, None).map(|_| arm_motion(&a.desk))),
        _ => with_app(|a| {
            let todo = a.desk.click(&a.gpu, hwnd, x, y, || unsafe {
                SetTimer(Some(host()), desk::T_ARM, 3000, None);
            })?;
            match todo {
                Some(widgets::Do::NextWall) => a.next_wallpaper(),
                Some(widgets::Do::Open(p)) => apps::open(&p.to_string_lossy()),
                Some(widgets::Do::NewGroup(entry)) => drop(arrange::act(&a.gpu, arrange::Act::NewGroup, &entry)),
                Some(widgets::Do::Pin(p)) => {
                    let under = cursor().map(|at| unsafe { WindowFromPoint(at) }).unwrap_or_default();
                    let target = p.to_string_lossy();
                    let pinned = a.pins.iter().any(|q| q.target.eq_ignore_ascii_case(&target));
                    if !pinned && a.wins.iter().any(|w| w.hwnd == under && matches!(w.part, Part::Dock(_))) {
                        a.pin_entry(&p.file_stem().unwrap_or_default().to_string_lossy(), &target)?;
                    }
                }
                None => {}
            }
            arm_motion(&a.desk);
            Ok(())
        }),
    }
}

impl App {
    /// The desktop window took the focus: "Show desktop" may be putting the windows down. Any app coming forward
    /// sends the desktop back under the windows.
    fn watch_desktop(&mut self) {
        let fg = unsafe { GetForegroundWindow() };
        let cls = apps::class_of(fg);
        if cls == "Progman" || cls == "WorkerW" {
            self.show_ticks = 0;
            unsafe { SetTimer(Some(host()), T_SHOWDESK, 50, None) };
        } else if self.desk.raised() && !fg.is_invalid() && apps::pid_of(fg) != unsafe { GetCurrentProcessId() } && !SHELL_UI.contains(&cls.as_str()) {
            self.desk.lower();
        }
    }

    /// Raises the desktop once every app window is down; a restarted Explorer also takes the focus but leaves them.
    fn show_desk_tick(&mut self) {
        self.show_ticks += 1;
        let cls = apps::class_of(unsafe { GetForegroundWindow() });
        let on_desk = cls == "Progman" || cls == "WorkerW";
        if on_desk && apps::shown(unsafe { GetCurrentProcessId() }).is_empty() {
            self.desk.raise();
            for w in self.wins.iter().filter(|w| unsafe { IsWindowVisible(w.hwnd) }.as_bool()) {
                raise(w.hwnd);
            }
        } else if on_desk && self.show_ticks <= 20 {
            return;
        }
        unsafe {
            let _ = KillTimer(Some(host()), T_SHOWDESK);
        }
    }

    /// Smart idle, checked once a second.
    fn idle_tick(&mut self) -> Result<()> {
        let ms = idle::idle_ms();
        if self.idle {
            return if idle::last_input() != self.idle_input { self.stirred() } else { Ok(()) };
        }
        // theme.json is read only once the shortest delay it allows has passed; no one sees the dimming when locked or dark
        if self.locked || self.dark || ms < 30_000 || Instant::now() < self.idle_check {
            return Ok(());
        }
        let rules = idle::Rules::load();
        if !rules.on || ms < rules.seconds * 1000 || self.covers.iter().any(|c| c.state == apps::Cover::Full) {
            return Ok(());
        }
        // a game, a video or a call keeps going for a while: no use asking again every second
        self.idle_check = Instant::now() + std::time::Duration::from_secs(10);
        if rules.game && self.gaming() {
            return Ok(());
        }
        if rules.video {
            let playing = media::PLAYING.lock().unwrap().clone();
            // Firefox-family browsers play under a hash of their install, which their windows carry too
            let plays = |e: &Entry, h: HWND| playing.iter().any(|id| (!e.process.is_empty() && id.contains(&e.process.to_lowercase())) || *id == apps::aumid_of(h));
            if self.entries.iter().any(|e| e.windows.iter().any(|&h| !unsafe { IsIconic(h) }.as_bool() && plays(e, h))) {
                return Ok(());
            }
        }
        if rules.voice && idle::mic_in_use() {
            return Ok(());
        }
        if rules.cover {
            self.curtain(true);
        }
        self.set_idle(true)
    }

    /// A hand on the mouse or the keyboard wakes the screen, but not from an idle the settings window plays: the
    /// release of the click that started it would, and its own end does.
    fn stirred(&mut self) -> Result<()> {
        if self.idle && !matches!(self.undo, Some(Undo::Wake)) { self.set_idle(false) } else { Ok(()) }
    }

    /// Asked for at once, by the "Veille" action: whatever plays, until the next input.
    fn idle_now(&mut self) -> Result<()> {
        if self.idle {
            // one only played becomes the real one
            if matches!(self.undo, Some(Undo::Wake)) {
                (self.undo, self.idle_input) = (None, idle::last_input());
            }
            return Ok(());
        }
        if idle::Rules::load().cover {
            self.curtain(true);
        }
        self.set_idle(true)
    }

    fn set_idle(&mut self, on: bool) -> Result<()> {
        self.idle = on;
        self.idle_input = idle::last_input();
        // while idle, the first move of the mouse or key pressed anywhere wakes the screen at once (WM_INPUT)
        self.hearing = false;
        raw_input(&[MOUSE, KEYBOARD], on);
        self.sync_watches();
        if !on {
            self.curtain(false);
        }
        self.desk.set_dim(&self.gpu, on)?;
        // the bars dim with the widgets and strike back on like them: the dock's icons first, one after the other
        let strike = !on && config::animation("idle");
        if strike {
            bar::wake();
            for w in &self.wins {
                self.paint(w)?;
            }
            pace::every(host(), T_ANIM, pace::FRAME_MS);
        }
        for w in &self.wins {
            match (on, strike, &w.part) {
                (true, _, _) if let Some(keys) = anim::doze_keys(&anim::Part::Tray) => self.gpu.flicker(&w.surface, &keys, 0.0)?,
                (true, _, _) => self.gpu.fade(&w.surface, 1.0, anim::IDLE_DIM, theme::global().get(Tok::Scene), 0.0)?,
                (false, true, Part::Dock(_)) => self.gpu.fade(&w.surface, 1.0, 1.0, 1.0, 0.0)?,
                (false, true, Part::Tray(_)) => {
                    let r = stands(w);
                    let (keys, delay) = anim::wake_flicker(&anim::Part::Tray, anim::on_widgets(((r.left + r.right) as f32 / 2.0, (r.top + r.bottom) as f32 / 2.0)));
                    self.gpu.flicker(&w.surface, &keys, delay)?
                }
                (false, false, _) => self.gpu.fade(&w.surface, anim::IDLE_DIM, 1.0, anim::wake_ms(), 0.0)?,
            }
        }
        // the wake strikes the widgets on: the motion timer may be asleep
        arm_motion(&self.desk);
        Ok(())
    }

    /// Fades the curtain in over the apps, or out. The apps are never touched: whatever they were, maximized,
    /// always on top or in the middle of something, they are as they were when it lifts.
    fn curtain(&mut self, on: bool) {
        if on && self.curtains.is_empty() {
            for (desk, r) in self.desk.windows() {
                let Ok(c) = window(r.left, r.top, r.right - r.left, r.bottom - r.top, false) else { continue };
                let Ok(t) = (unsafe { DwmRegisterThumbnail(c, desk) }) else {
                    unsafe {
                        let _ = DestroyWindow(c);
                    }
                    continue;
                };
                curtain_show(t, r, 0.0);
                unsafe {
                    let _ = SetWindowPos(c, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                }
                self.curtains.push((c, t));
            }
            // over the apps, those always on top too, but under the bars, which dim with the rest
            for w in self.wins.iter().filter(|w| unsafe { IsWindowVisible(w.hwnd) }.as_bool()) {
                raise(w.hwnd);
            }
        }
        if self.curtains.is_empty() {
            return;
        }
        // from where it stands: a wake in the middle of the fade in turns it back from there
        self.curtain_fade = Some((Instant::now(), self.curtain_level, if on { 1.0 } else { 0.0 }));
        pace::every(host(), T_CURTAIN, 16);
    }

    fn curtain_tick(&mut self) {
        let Some((at, from, to)) = self.curtain_fade else { return pace::end(host(), T_CURTAIN) };
        // the apps go slowly, and come back quickly once a hand is on the mouse
        let ms = (to - from).abs() * theme::global().get(if to > from { Tok::Scene } else { Tok::Sweep });
        let p = anim::progress(at, ms.max(1.0));
        self.curtain_level = from + (to - from) * motion::ease(if to > from { motion::ARRIVE } else { motion::LEAVE }, p);
        let rects = self.desk.windows();
        for (&(_, t), (_, r)) in self.curtains.iter().zip(&rects) {
            curtain_show(t, *r, self.curtain_level);
        }
        if p < 1.0 {
            return;
        }
        self.curtain_fade = None;
        pace::end(host(), T_CURTAIN);
        if to == 0.0 {
            for (c, t) in self.curtains.drain(..) {
                unsafe {
                    let _ = DwmUnregisterThumbnail(t);
                    let _ = DestroyWindow(c);
                }
            }
        }
    }

    /// The right-click menu of an app in the rail's menu, of a group's button or of the desktop, at the pointer.
    fn desk_menu(&mut self, hwnd: HWND, x: f32, y: f32) -> Result<()> {
        let (title, rows, entry) = if let Some((name, path)) = self.desk.app_at(hwnd, x, y) {
            let mut rows = vec![(lang::tr(lang::OPEN).to_string(), false, Op::New)];
            if path.is_file() {
                rows.push((lang::tr(lang::RUN_AS_ADMIN).into(), false, Op::Admin));
            }
            rows.extend(place_rows(&path.to_string_lossy()));
            let pinned = self.pins.iter().any(|p| p.target.eq_ignore_ascii_case(&path.to_string_lossy()));
            if !pinned {
                rows.push((lang::tr(lang::PIN).into(), false, Op::Pin));
            }
            rows.push((lang::tr(lang::HIDE_ENTRY).into(), false, Op::Hide));
            rows.extend(rail_rows(arrange::app_rows(&path)));
            (name, rows, format!("app:{}", path.display()))
        } else if let Some((title, rows, entry)) = self.desk.group_menu(hwnd, x, y) {
            (title, rail_rows(rows), entry)
        } else {
            return self.open_desktop_menu();
        };
        self.menu_at_pointer(&title, rows, entry)
    }

    /// The next wallpaper now, the one after it in the usual time.
    fn next_wallpaper(&mut self) {
        self.desk.load(true, true, host());
        next_wall(host());
    }

    /// A game is open, even windowed.
    fn gaming(&self) -> bool {
        self.entries.iter().any(|e| !e.windows.is_empty() && idle::is_game(&e.path))
    }

    /// Something that clicks under a point of one of our windows.
    fn hot(&self, hwnd: HWND, x: f32, y: f32) -> bool {
        match hwnd {
            h if h == self.menu_win => self.menu.as_ref().is_some_and(|m| m.menu.hit(x, y).is_some()),
            h if h == self.peek_win => self.peek.as_ref().is_some_and(|p| p.view.hit(x, y).is_some()),
            h if h == self.start.win => self.start.hit(x, y).is_some(),
            h if h == self.fly.win => self.fly.hot(x, y),
            _ => match self.wins.iter().find(|w| w.hwnd == hwnd).map(|w| &w.part) {
                Some(Part::Dock(d)) => d.hit(x, y).is_some(),
                Some(Part::Tray(t)) => t.hit(x, y).is_some(),
                None => self.desk.hot(hwnd, x, y),
            },
        }
    }

    /// Pins an app to the dock from a menu entry: a shortcut, a program or a Store app.
    fn pin_entry(&mut self, name: &str, target: &str) -> Result<()> {
        let program = if target.to_ascii_lowercase().ends_with(".lnk") { apps::link_target(target) } else { Some(target.to_string()) };
        // shortcut: a Store app pinned here has no process name, so its windows get a tile of their own
        // until it is pinned from its running window instead
        let process = program.filter(|p| p.to_ascii_lowercase().ends_with(".exe")).and_then(|p| std::path::Path::new(&p).file_stem().map(|s| s.to_string_lossy().into_owned())).unwrap_or_default();
        if config::add_pin(name, start_pin_target(target), &process).is_ok() {
            self.reload_pins()?;
        }
        Ok(())
    }

    /// Pins written by another program, the file manager's "Pin to the dock".
    fn reload_pins(&mut self) -> Result<()> {
        let pins = config::pins();
        if pins == self.pins {
            return Ok(());
        }
        self.pins = pins;
        self.dock_key.clear();
        self.refresh()
    }

    /// Another program's window plays `way` under the overlay, unless a game holds its screen or nothing of ours may show.
    fn win_fx(&mut self, way: frames::Way, over: HWND) -> Result<()> {
        let r = way.window();
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let gamed = self.covers.iter().any(|c| c.state == apps::Cover::Full && apps::holds(&c.rect, x, y));
        if gamed || apps::exclusive() || self.locked || self.dark || self.idle {
            return Ok(());
        }
        if let Some((was, told)) = self.winfx.settle() {
            self.tell(was, told);
        }
        let scale = self.wins.iter().find(|w| apps::holds(&w.screen, x, y)).or(self.wins.first()).map_or(1.0, |w| w.look.scale);
        if let Some(ms) = self.winfx.play(&self.gpu, way, over, scale)? {
            unsafe { SetTimer(Some(host()), frames::T_WINFX, ms.max(1), None) };
            if self.winfx.flying() {
                pace::every(host(), frames::T_FLIGHT, pace::FRAME_MS);
            }
        }
        Ok(())
    }

    /// The window modules take the theme's frame and motions, or let go when they are off; the watcher that loads them
    /// into the programs the shell does not start is started when they turn on.
    fn module_look(&mut self) {
        if let Some(hub) = self.hub.as_mut() {
            if hub.set(frames::module_style()) {
                keys::run_task(arasaka_winfx::hub::TASK);
            }
            // the family's shapes are not in the style: the pictures follow every change of look
            if hub.style().has(arasaka_winfx::flag::BUTTONS) {
                buttons::draw(hub, screens().iter().map(|s| s.scale));
            }
        }
        self.frames.module = self.module_on();
    }

    /// Everything drawn once, as the shell starts, and its boot scene set going.
    fn first_draw(&mut self) -> Result<()> {
        self.refresh()?;
        for w in &self.wins {
            self.paint(w)?;
        }
        self.desk.paint(&self.gpu)?;
        // the bars that hide are not part of the scene
        let bars = if self.autohide { Vec::new() } else { self.bars() };
        self.desk.boot(&self.gpu, &bars)?;
        arm_motion(&self.desk);
        if self.autohide {
            for w in &self.wins {
                unsafe {
                    let _ = ShowWindow(w.hwnd, SW_HIDE);
                }
            }
        } else if config::animation("boot") {
            self.boot_bars()?;
        }
        Ok(())
    }

    /// The watcher that died is started again, looked for now and then: not during a game.
    fn keep_watcher(&mut self) {
        if self.hub.as_mut().is_some_and(|h| h.due())
            && !self.gaming()
            && !self.covers.iter().any(|c| c.state == apps::Cover::Full)
            && self.hub.as_mut().is_some_and(|h| h.lost())
        {
            keys::run_task(arasaka_winfx::hub::TASK);
        }
    }

    fn module_on(&self) -> bool {
        self.hub.as_ref().is_some_and(|h| h.watching())
    }

    /// Window `h` is in a program that holds the module, which tells us what it does.
    fn module_holds(&self, h: HWND) -> bool {
        self.module_on() && apps::held(h)
    }

    /// The module plays window `h`'s command on its pixels: it cloaked the window for it. A command the program gives
    /// itself without the system's menu (`ShowWindow`, snapping) is the overlay's to play.
    fn module_plays(&self, h: HWND) -> bool {
        self.module_holds(h) && apps::cloaked(h)
    }

    fn tell(&self, h: isize, what: usize) {
        if let Some(hub) = &self.hub {
            hub.tell(h, what);
        }
    }

    /// What a window module says of window `h`. A command it holds plays on the window's own pixels, cloaked, then goes
    /// on; a window that stands cloaked in its place plays in, then shows. Whatever cannot play goes on at once.
    fn module_event(&mut self, what: usize, h: HWND) -> Result<()> {
        use arasaka_winfx::{control, event};
        if h.is_invalid() || !self.module_holds(h) {
            return Ok(());
        }
        let key = h.0 as isize;
        let frame = snap::frame(h);
        let (way, then) = match what {
            event::OPEN => {
                self.frames.note(h, unsafe { GetCurrentProcessId() });
                (Some(frames::Way::Open(frame)), control::REVEAL)
            }
            event::CLOSE => (Some(frames::Way::Close(frame)), control::PROCEED),
            event::MINIMIZE => (Some(frames::Way::Minimize(frame, self.tile_of(h, frame))), control::PROCEED),
            event::MAXIMIZE => {
                self.placing.insert(key, frame);
                self.tell(key, control::HIDE);
                (None, control::PROCEED)
            }
            event::PLACED => (self.placing.remove(&key).map(|was| frames::Way::Maximize(was, frame)), control::REVEAL),
            event::RESTORE => (Some(frames::Way::Restore(self.tile_of(h, frame), frame)), control::REVEAL),
            event::LATE => {
                self.frames.held(h);
                self.frames.note(h, unsafe { GetCurrentProcessId() });
                return Ok(());
            }
            _ => return Ok(()),
        };
        let played = match way {
            Some(way) => self.real_fx(way, h, then).inspect_err(|_| self.tell(key, then))?,
            None => false,
        };
        if !played {
            self.tell(key, then);
        } else if matches!(what, event::CLOSE | event::MINIMIZE) {
            self.tell(key, control::HIDE);
        }
        // the widgets go or come as the window starts to move
        self.cover();
        Ok(())
    }

    /// Window `h` plays `way` on its own pixels, then is told `then`: false when it plays nothing.
    fn real_fx(&mut self, way: frames::Way, h: HWND, then: usize) -> Result<bool> {
        let r = way.window();
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let gamed = self.covers.iter().any(|c| c.state == apps::Cover::Full && apps::holds(&c.rect, x, y));
        if gamed || apps::exclusive() || self.locked || self.dark || self.idle {
            return Ok(false);
        }
        if let Some((was, told)) = self.winfx.settle() {
            self.tell(was, told);
        }
        let scale = self.wins.iter().find(|w| apps::holds(&w.screen, x, y)).or(self.wins.first()).map_or(1.0, |w| w.look.scale);
        let Some(ms) = self.winfx.play_real(&self.gpu, way, h, scale, then)? else { return Ok(false) };
        unsafe { SetTimer(Some(host()), frames::T_WINFX, ms.max(1), None) };
        pace::every(host(), frames::T_FLIGHT, pace::FRAME_MS);
        Ok(true)
    }

    /// An app window opened: it comes in now, or once it shows when it opened cloaked.
    fn opened(&mut self, h: HWND) -> Result<()> {
        if self.module_holds(h) {
            return Ok(());
        }
        if apps::cloaked(h) {
            self.frames.wait(h);
            return Ok(());
        }
        match self.frames.note(h, unsafe { GetCurrentProcessId() }) {
            Some((now, _)) => self.win_fx(frames::Way::Open(now.frame), h),
            None => Ok(()),
        }
    }

    /// An app window went, closed or hidden: its ghost goes from where it last stood.
    fn closed(&mut self, h: HWND) -> Result<()> {
        self.placing.remove(&(h.0 as isize));
        // a window the module played is cloaked by then, and its close was played on its pixels
        self.cover();
        match self.frames.forget(h).filter(|k| k.shown) {
            Some(k) => self.win_fx(frames::Way::Close(k.frame), h),
            None => Ok(()),
        }
    }

    /// What the overlay plays of the window events: a window minimized or restored, shown once it opened cloaked, gone to
    /// another desktop and back, and where one stands once it took the front or was moved by hand.
    fn window_event(&mut self, event: u32, h: HWND) -> Result<()> {
        if h.is_invalid() {
            return Ok(());
        }
        let ours = unsafe { GetCurrentProcessId() };
        match event {
            EVENT_SYSTEM_MINIMIZESTART => {
                self.cover();
                let Some(k) = self.frames.known(h).filter(|k| k.shown) else { return Ok(()) };
                self.frames.shown(h, false);
                let tile = self.tile_of(h, k.frame);
                self.win_fx(frames::Way::Minimize(k.frame, tile), h)
            }
            EVENT_SYSTEM_MINIMIZEEND => {
                self.cover();
                let Some((now, _)) = self.frames.note(h, ours) else { return Ok(()) };
                if self.module_plays(h) {
                    return Ok(());
                }
                let tile = self.tile_of(h, now.frame);
                self.win_fx(frames::Way::Restore(tile, now.frame), h)
            }
            EVENT_OBJECT_UNCLOAKED if self.frames.waited(h) && !self.module_holds(h) => self.opened(h),
            EVENT_OBJECT_CLOAKED | EVENT_OBJECT_UNCLOAKED => Ok(self.frames.shown(h, event == EVENT_OBJECT_UNCLOAKED)),
            EVENT_SYSTEM_FOREGROUND | EVENT_SYSTEM_MOVESIZEEND => {
                self.frames.note(h, ours);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// A window of the app in front moved: maximized or back from it, its frame goes from where it was to where it is.
    fn zoomed(&mut self, h: HWND) -> Result<()> {
        if h.is_invalid() || frames::dragging() || unsafe { IsIconic(h) }.as_bool() {
            return Ok(());
        }
        let Some(was) = self.frames.known(h).filter(|k| k.shown && k.zoomed != unsafe { IsZoomed(h) }.as_bool()) else { return Ok(()) };
        match self.frames.note(h, unsafe { GetCurrentProcessId() }).filter(|_| !self.module_plays(h)) {
            Some((now, _)) => self.win_fx(frames::Way::Maximize(was.frame, now.frame), h),
            None => Ok(()),
        }
    }

    /// Where window `h`, framed `at`, has its tile: in a dock of its own screen first; on the screen's edge it comes out
    /// of while that dock hides.
    fn tile_of(&self, h: HWND, at: RECT) -> RECT {
        let (x, y) = ((at.left + at.right) / 2, (at.top + at.bottom) / 2);
        let app = self.entries.iter().position(|e| e.windows.contains(&h)).map(dock::Action::App);
        let mut docks: Vec<(&Win, &dock::Dock)> = self.wins.iter().filter_map(|w| if let Part::Dock(d) = &w.part { Some((w, d)) } else { None }).collect();
        docks.sort_by_key(|(w, _)| !apps::holds(&w.screen, x, y));
        let tile = docks.iter().find_map(|&(w, d)| Some((w, Some(d.middle(d.slot_of(app?)?))))).or(docks.first().map(|&(w, _)| (w, None)));
        let Some((w, middle)) = tile else { return RECT { left: x, top: y, right: x, bottom: y } };
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(w.hwnd, &mut r);
        }
        let (mx, my) = middle.unwrap_or(((r.right - r.left) as f32 / 2.0, (r.bottom - r.top) as f32 / 2.0));
        let s = w.screen;
        let (cx, cy) = ((r.left + mx as i32).clamp(s.left, s.right), (r.top + my as i32).clamp(s.top, s.bottom));
        if !unsafe { IsWindowVisible(w.hwnd) }.as_bool() {
            let (cx, cy) = match w.look.bar_side {
                Side::Bottom => (cx, s.bottom),
                Side::Top => (cx, s.top),
                Side::Left => (s.left, cy),
                Side::Right => (s.right, cy),
            };
            return RECT { left: cx, top: cy, right: cx, bottom: cy };
        }
        let half = (w.look.icon / 2.0) as i32;
        RECT { left: cx - half, top: cy - half, right: cx + half, bottom: cy + half }
    }

    /// The theme on the app windows' frames, and the edge of the one in front.
    fn frame_windows(&mut self) {
        let ours = unsafe { GetCurrentProcessId() };
        for &h in self.entries.iter().flat_map(|e| &e.windows) {
            self.frames.themed(h, ours);
            self.frames.note(h, ours);
        }
        if self.frames.focus(apps::foreground(), ours) {
            unsafe { SetTimer(Some(host()), frames::T_FRAME, frames::STEP_MS, None) };
        }
    }

    /// Each second, whether a window covers the main screen, and the player while none does.
    fn read_stats(&mut self) -> Result<()> {
        let host = self.desk.host_rect();
        let away = self.locked || self.dark || self.covers.iter().any(|c| Some(c.rect) == host && c.state != apps::Cover::Free);
        // the player is read again as the desktop shows
        let back = media::AWAY.swap(away, Relaxed) && !away;
        let needless = self.locked || self.dark || self.covers.iter().any(|c| c.state == apps::Cover::Full);
        if (media::NEEDLESS.swap(needless, Relaxed) && !needless) || back {
            media::soon();
        }
        if away {
            return Ok(());
        }
        arm_motion(&self.desk);
        self.desk.media_tick(&self.gpu)
    }

    /// Reads the bin's size, once no game runs: it may spin up every drive.
    fn bin_changed(&mut self) -> Result<()> {
        unsafe {
            if self.gaming() {
                SetTimer(Some(host()), T_BIN, BIN_LATER_MS, None);
            } else {
                let _ = KillTimer(Some(host()), T_BIN);
                sizes::read_bin(host(), WM_BIN);
            }
        }
        Ok(())
    }

    /// How often the gauges read now: slower while the screen idles or a game runs.
    fn gauge_ms(&self) -> u32 {
        if self.idle || self.desk.calm() { stats::IDLE_PERIOD } else { stats::period() }
    }

    /// The gauges, read every `gauge_ms` while the main screen shows: `sync_watches` stops their timer otherwise.
    fn read_gauges(&mut self) -> Result<()> {
        // a tick already queued when the timer was stopped
        if self.armed & 1 << T_STATS == 0 {
            return Ok(());
        }
        // the rate is set in the settings window, and may have changed
        unsafe { SetTimer(Some(host()), T_STATS, self.gauge_ms(), None) };
        if !config::widget("gauges") {
            return Ok(());
        }
        let r = self.stats.read();
        self.desk.stats(&self.gpu, r)?;
        arm_motion(&self.desk);
        Ok(())
    }
}

/// The window last brought forward from the dock.
static FORWARD: AtomicIsize = AtomicIsize::new(0);

/// Brings `h` forward, and looks a moment later that no fullscreen game kept it below.
fn forward(h: HWND) {
    apps::focus(h);
    FORWARD.store(h.0 as isize, Relaxed);
    unsafe { SetTimer(Some(host()), T_FORWARD, FORWARD_MS, None) };
}

/// The app under the pointer hides it, as games do while they read the mouse; a touch screen's is only put off.
fn pointer_hidden() -> bool {
    let mut c = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
    unsafe { GetCursorInfo(&mut c) }.is_ok() && c.flags.0 == 0
}

/// The window in front, whether it is maximized and the edges of each screen it reaches.
fn front(covers: &[Cover]) -> (HWND, bool, Vec<u32>) {
    let fg = unsafe { GetForegroundWindow() };
    let r = window_rect(fg);
    (fg, unsafe { IsZoomed(fg) }.as_bool(), covers.iter().map(|c| apps::edges(r, c.rect)).collect())
}

/// What the watch timers depend on.
struct Calm {
    /// Locked or the screens off: no one looks.
    asleep: bool,
    /// The screen idles: only the gauges are still watched, slowly.
    idle: bool,
    /// An app hides the main screen, where the gauges and the glitches are.
    covered: bool,
    /// A game runs: only the gauges are still watched beside it, slowly.
    calm: bool,
    /// A bar waits for the pointer on a screen edge: autohide, or an app over it.
    edges: bool,
    glitch: bool,
    gauges: bool,
}

/// The watch timers that run, one bit per id: the screen edges, the glitches and the gauges. The pointer reaching an
/// edge is polled while it moves: the events that tell it come at every move of the mouse, or from a sliver of window
/// over the edge that would take the bottom row of the app under it and drop a fullscreen game out of its direct flip.
fn watches(c: Calm) -> u32 {
    let on = |id: usize, run: bool| if run { 1u32 << id } else { 0 };
    let quiet = c.asleep || c.idle;
    on(T_EDGE, !quiet && c.edges) | on(desk::T_GLITCH, !quiet && !c.covered && !c.calm && c.glitch) | on(T_STATS, !c.asleep && !c.covered && c.gauges)
}

/// The least a menu keeps from the edges of its screen.
fn menu_margin(look: bar::Look) -> f32 {
    look.px(8.0)
}

/// The desktop's menu in `room` rows: Windows' rows above ours, or under them.
fn desktop_rows(windows: &[winmenu::Row], room: usize, above: bool) -> Vec<(String, bool, Op)> {
    let mut ours = vec![(lang::tr(lang::PASTE).to_string(), false, if winmenu::can_paste() { Op::Paste } else { Op::Off })];
    ours.extend(rows_of(DESK_MENU));
    let theirs = windows_page(windows, None, 0, room.saturating_sub(ours.len()));
    let (first, last) = if above { (theirs, ours) } else { (ours, theirs) };
    first.into_iter().chain(last).collect()
}

/// What `room` rows show of Windows' rows under `parent`, from the one at `from`.
fn windows_page(rows: &[winmenu::Row], parent: Option<usize>, from: usize, room: usize) -> Vec<(String, bool, Op)> {
    let under = winmenu::under(rows, parent);
    let (shown, rest) = winmenu::page(&under, from, room);
    let shown = shown.iter().map(|&i| (rows[i].label.clone(), false, if rows[i].off { Op::Off } else { Op::Windows(i) }));
    shown.chain(rest.map(|r| (lang::tr(lang::MORE).to_string(), false, Op::MoreWindows(parent, r)))).collect()
}

fn rail_rows(rows: Vec<arrange::Row>) -> Vec<(String, bool, Op)> {
    rows.into_iter().map(|(label, warn, act)| (label, warn, Op::Rail(act))).collect()
}

/// The session is locked now: a shell started at the lock screen gets no WTS_SESSION_LOCK.
// Windows 7 swapped LOCK and UNLOCK in SessionFlags; the shell needs Windows 10 (GetDpiForWindow), where they hold.
fn session_locked() -> bool {
    let (mut buf, mut n) = (windows::core::PWSTR::null(), 0);
    unsafe {
        if WTSQuerySessionInformationW(Some(WTS_CURRENT_SERVER_HANDLE), WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut buf, &mut n).is_err() {
            return false;
        }
        let info = &*(buf.0 as *const WTSINFOEXW);
        let locked = info.Level == 1 && info.Data.WTSInfoExLevel1.SessionFlags as u32 == WTS_SESSIONSTATE_LOCK;
        WTSFreeMemory(buf.0.cast());
        locked
    }
}

/// How the dock keeps a Start menu app: a Store app by its id alone, as its windows report it.
fn start_pin_target(target: &str) -> &str {
    target.strip_prefix(r"shell:AppsFolder\").filter(|id| id.contains('!')).unwrap_or(target)
}

/// Arms the next wallpaper draw, at a random time in the range of theme.json.
fn next_wall(host: HWND) {
    let (lo, hi) = config::wall_minutes();
    let spread = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos()) % (hi - lo + 1);
    unsafe { SetTimer(Some(host), desk::T_WALL, (lo + spread) * 60_000, None) };
}

/// Cuts a dock's window to what of it takes the pointer, when that changed or `all`; a window reaching out for a slide
/// keeps all of it.
fn clip_dock(w: &Win, all: bool) {
    use windows::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, RGN_OR, SetWindowRgn};
    let Part::Dock(d) = &w.part else { return };
    if w.grown.get().is_some() {
        return;
    }
    let Some(parts) = d.region(all) else { return };
    unsafe {
        let rgn = CreateRectRgn(0, 0, 0, 0);
        for r in parts {
            let p = CreateRectRgn(r.left.floor() as i32, r.top.floor() as i32, r.right.ceil() as i32, r.bottom.ceil() as i32);
            CombineRgn(Some(rgn), Some(rgn), Some(p), RGN_OR);
            let _ = DeleteObject(p.into());
        }
        SetWindowRgn(w.hwnd, Some(rgn), true);
    }
}

/// Fits a window's picture inside `slot`, keeping its proportions, at its opacity; `None` hides it.
fn place_thumb(t: isize, slot: Option<(D2D_RECT_F, f32)>) {
    let Some((slot, alpha)) = slot.filter(|s| s.1 > 0.0) else {
        let hide = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_VISIBLE, fVisible: false.into(), ..Default::default() };
        unsafe {
            let _ = DwmUpdateThumbnailProperties(t, &hide);
        }
        return;
    };
    let Ok(size) = (unsafe { DwmQueryThumbnailSourceSize(t) }) else { return };
    let (sw, sh) = (slot.right - slot.left, slot.bottom - slot.top);
    let k = if size.cx > 0 && size.cy > 0 { (sw / size.cx as f32).min(sh / size.cy as f32) } else { 1.0 };
    let (w, h) = (size.cx as f32 * k, size.cy as f32 * k);
    let (x, y) = (slot.left + (sw - w) / 2.0, slot.top + (sh - h) / 2.0);
    let props = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
        rcDestination: RECT { left: x as i32, top: y as i32, right: (x + w) as i32, bottom: (y + h) as i32 },
        opacity: (alpha.min(1.0) * 255.0) as u8,
        fVisible: true.into(),
        ..Default::default()
    };
    unsafe {
        let _ = DwmUpdateThumbnailProperties(t, &props);
    }
}

/// A press anywhere but on the menu closes it, as with Windows menus.
unsafe extern "system" fn mouse_ll(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wp.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
        let at = unsafe { (*(lp.0 as *const MSLLHOOKSTRUCT)).pt };
        if unsafe { WindowFromPoint(at) }.0 as isize != MENU.load(Relaxed) {
            unsafe {
                let _ = PostMessageW(Some(host()), WM_CLOSEMENU, WPARAM(0), LPARAM(0));
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

/// A window's move or resize starts or ends: WinRust's snapping to the screen edges and its magnet.
unsafe extern "system" fn snap_event(_: HWINEVENTHOOK, event: u32, hwnd: HWND, id: i32, _: i32, _: u32, _: u32) {
    if id != 0 || hwnd.is_invalid() {
        return;
    }
    frames::set_dragging(event == EVENT_SYSTEM_MOVESIZESTART);
    snap::moved(hwnd, event == EVENT_SYSTEM_MOVESIZESTART, || {
        APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(|a| a.scanner.scan(unsafe { GetCurrentProcessId() }).iter().map(|w| w.hwnd).collect())).unwrap_or_default())
    });
}

thread_local! {
    /// The process whose windows' moves are heard, and the hook that hears them.
    static MOVES: std::cell::Cell<(u32, HWINEVENTHOOK)> = std::cell::Cell::new((0, HWINEVENTHOOK::default()));
}

/// Hears the moves of the windows of process `pid`, the one in front; none of ours.
fn follow_moves(pid: u32) {
    let pid = if pid == std::process::id() { 0 } else { pid };
    let (was, hook) = MOVES.get();
    if pid == was {
        return;
    }
    unsafe {
        if !hook.is_invalid() {
            let _ = UnhookWinEvent(hook);
        }
        let hook = if pid == 0 { HWINEVENTHOOK::default() } else { SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(moved), pid, 0, 0) };
        MOVES.set((pid, hook));
    }
}

/// A window of the process in front moved or changed size: the window in front itself is looked at again. The
/// pointer's moves come here too, and stop here.
unsafe extern "system" fn moved(_: HWINEVENTHOOK, event: u32, hwnd: HWND, id: i32, child: i32, _: u32, _: u32) {
    unsafe {
        if id == OBJID_WINDOW.0 && child == 0 && hwnd == GetForegroundWindow() {
            let _ = PostMessageW(Some(host()), WM_WINEVENT, WPARAM(event as usize), LPARAM(hwnd.0 as isize));
        }
    }
}

/// Focus changes and minimize/restore: the shell hook does not tell those. The window they are about comes with them.
unsafe extern "system" fn win_event(_: HWINEVENTHOOK, event: u32, hwnd: HWND, id: i32, child: i32, _: u32, _: u32) {
    let window = if id == OBJID_WINDOW.0 && child == CHILDID_SELF as i32 { hwnd.0 as isize } else { 0 };
    unsafe {
        let _ = PostMessageW(Some(host()), WM_WINEVENT, WPARAM(event as usize), LPARAM(window));
    }
}

/// A dialog Windows shows for us (emptying the bin, the Run box, a file that does not open) comes to the front: it is asked
/// for from the bars and menus, which never take the foreground, and would open behind the app in front.
unsafe extern "system" fn dialog_event(_: HWINEVENTHOOK, _: u32, h: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object == OBJID_WINDOW.0 && apps::class_of(h) == "#32770" && unsafe { GetAncestor(h, GA_ROOT) == h && IsWindowVisible(h).as_bool() } {
        take_keyboard(h);
    }
}

/// RustyFiles takes the apps' look, our fonts with it.
fn files_look() {
    static BUSY: AtomicBool = AtomicBool::new(false);
    static AGAIN: AtomicBool = AtomicBool::new(false);
    if !bench::on() {
        one_at_a_time(&BUSY, &AGAIN, || _ = winrust_common::rustyfiles::sync(fonts_dir().as_deref()));
    }
}

fn fonts_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join("fonts"), dir.join(r"..\..\arasaka\fonts")].into_iter().find(|p| p.is_dir())
}

/// The hand over anything that clicks, as the previous theme's `cursor: pointer`; false leaves the arrow.
pub fn hand(hwnd: HWND, lp: LPARAM) -> bool {
    if (lp.0 & 0xFFFF) as u32 != HTCLIENT {
        return false;
    }
    let Some(p) = cursor() else { return false };
    let hot = APP.with(|a| a.try_borrow().ok().is_some_and(|a| a.as_ref().is_some_and(|a| {
        let (x, y) = a.bar_point(hwnd, p);
        a.hot(hwnd, x, y)
    })));
    if hot {
        unsafe { SetCursor(LoadCursorW(None, IDC_HAND).ok()) };
    }
    hot
}

/// The work area of the screen `r` is on, or, when `r` fills it, `r`'s middle: a window maximized, or back from it.
fn work_area(r: RECT) -> RECT {
    let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let full = if bench::on() { bench::screens()[0].rect } else if unsafe { GetMonitorInfoW(MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST), &mut m) }.as_bool() { m.rcWork } else { r };
    if full != r {
        return full;
    }
    let (cx, cy) = ((full.left + full.right) / 2, (full.top + full.bottom) / 2);
    RECT { left: (full.left + cx) / 2, top: (full.top + cy) / 2, right: (cx + full.right) / 2, bottom: (cy + full.bottom) / 2 }
}

fn window(x: i32, y: i32, w: i32, h: i32, visible: bool) -> Result<HWND> {
    unsafe {
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            w!("ArasakaBar"), w!("ArasakaOS"), if visible { WS_POPUP | WS_VISIBLE } else { WS_POPUP },
            x, y, w, h, None, None, Some(GetModuleHandleW(None)?.into()), None,
        )
    }
}

/// Start and the panels take the keyboard, so unlike the bars they can be activated.
fn active_window(title: windows::core::PCWSTR) -> Result<HWND> {
    unsafe {
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            w!("ArasakaBar"), title, WS_POPUP,
            0, 0, 1, 1, None, None, Some(GetModuleHandleW(None)?.into()), None,
        )
    }
}

fn io(e: std::io::Error) -> windows::core::Error {
    windows::core::Error::new(windows::core::HRESULT(-1), e.to_string())
}

/// Writes a picture, and beside it the texts its snapshot drew: box, colour as RRGGBBAA or `-`, text, tab separated.
fn save_raw(dir: &str, name: &str, w: u32, h: u32, pixels: Vec<u8>) -> Result<()> {
    std::fs::write(format!(r"{dir}\{name}-{w}x{h}.raw"), pixels).map_err(io)?;
    let texts: String = arasaka_ui::snapshot_texts()
        .into_iter()
        .map(|t| {
            let c: String = t.color.map_or("-".into(), |c| [c.r, c.g, c.b, c.a].iter().map(|v| format!("{:02X}", (v.clamp(0.0, 1.0) * 255.0).round() as u8)).collect());
            format!("{:.1}\t{:.1}\t{:.1}\t{:.1}\t{c}\t{}\n", t.at.left, t.at.top, t.at.right, t.at.bottom, t.text.replace(['\t', '\n'], " "))
        })
        .collect();
    if texts.is_empty() { Ok(()) } else { std::fs::write(format!(r"{dir}\{name}.texts"), texts).map_err(io) }
}

fn snapshot(app: &mut App, dir: &str) -> Result<()> {
    if bench::on() {
        bench::sizes(app);
    }
    app.refresh()?;
    // the glass of every popup needs the blurred wallpaper first
    app.desk.load(false, false, host());
    app.desk.load_groups(host());
    app.stats.read();
    std::thread::sleep(std::time::Duration::from_millis(500));
    wait_ready(app)?;
    app.refresh()?;
    if bench::on()
        && let Some((w, h, pixels)) = crate::glass::copy(&app.gpu)?
    {
        save_raw(dir, "under-glass", w, h, pixels)?;
    }
    for w in &app.wins {
        let (name, pw, ph) = match &w.part {
            Part::Dock(d) => ("dock", d.size().0.ceil() as u32, d.size().1.ceil() as u32),
            Part::Tray(t) => ("tray", t.w.ceil() as u32, t.h.ceil() as u32),
        };
        // the main screen's bars, then the others'
        let name = &if w.screen.left == 0 && w.screen.top == 0 { name.to_string() } else { format!("{name}-{}", w.screen.left) };
        let at = origin(w);
        let pixels = app.gpu.snapshot(pw, ph, |dc| match &w.part {
            Part::Dock(d) => d.paint(&app.gpu, dc, at),
            Part::Tray(t) => t.paint(&app.gpu, dc, at),
        })?;
        save_raw(dir, name, pw, ph, pixels)?;
    }
    // the reveal hint at its place along the main screen's bar edge: a strip as long as that edge
    if let Some(screen) = app.wins.iter().map(|w| w.screen).find(|s| s.left == 0 && s.top == 0) {
        let side = app.side(screen);
        if let Some(((lo, hi), scale)) = hint_ends(side, screen, &app.dock_rects(), winrust_common::theme::layout().reveal_hint) {
            let (e0, e1) = bar::ends(side, screen);
            let art = Hint::new(&app.gpu, side, scale)?;
            let th = art.across().round();
            let (along, across) = ((e1 - e0) as u32, th as u32);
            let (pw, ph) = if bar::vertical(side) { (across, along) } else { (along, across) };
            let a = (lo - e0) as f32;
            let at = if bar::vertical(side) { (0.0, a) } else { (a, 0.0) };
            let pixels = app.gpu.snapshot(pw, ph, |dc| unsafe {
                dc.SetTransform(&windows_numerics::Matrix3x2::translation(at.0, at.1));
                art.paint(&app.gpu, dc, (hi - lo) as f32, 1.0)?;
                dc.SetTransform(&windows_numerics::Matrix3x2::identity());
                Ok(())
            })?;
            save_raw(dir, "hint", pw, ph, pixels)?;
        }
    }
    let shown = if bench::on() { app.entries.first().map(|e| (e, bench::TITLES[..3].iter().map(|t| t.to_string()).collect())) } else { app.entries.iter().find(|e| !e.windows.is_empty()).map(|e| (e, e.windows.iter().map(|&h| apps::title_of(h)).collect())) };
    if let (Some((e, titles)), Some(w)) = (shown, app.wins.first()) {
        let titles: Vec<String> = titles;
        let rows = app.app_rows(e);
        let labels: Vec<(&str, bool)> = titles.iter().filter(|_| bench::on()).map(|t| (t.as_str(), false)).chain(rows.iter().map(|r| (r.0.as_str(), r.1))).collect();
        let mut menu = bar::Menu::new(&app.gpu, w.look, &e.name, &labels)?;
        menu.off = titles.iter().filter(|_| bench::on()).map(|_| false).chain(rows.iter().map(|r| matches!(r.2, Op::Off))).collect();
        menu.hover = Some(0);
        let (pw, ph) = (menu.w.ceil() as u32, menu.h.ceil() as u32);
        if bench::on() {
            let at = bench::popup_at(menu.w, menu.h);
            menu.at = (at.0 as f32, at.1 as f32);
        }
        save_raw(dir, "menu", pw, ph, app.gpu.snapshot(pw, ph, |dc| menu.paint(&app.gpu, dc))?)?;
        let art = bar::Art::new(&app.gpu, w.look, &e.process, &e.path, &e.name, skin::Skin::of(Element::Dock).text())?;
        let mut peek = dock::Peek::new(&app.gpu, w.look, Element::Dock, w.look.bar_side, vec![art; titles.len()], &titles, dock::peek_w(w.look, 4), f32::MAX)?;
        (peek.hover, peek.anchor) = (Some((0, false)), Some(peek.w / 2.0));
        let (pw, ph) = (peek.w.ceil() as u32, peek.h.ceil() as u32);
        save_raw(dir, "peek", pw, ph, app.gpu.snapshot(pw, ph, |dc| peek.paint(&app.gpu, dc))?)?;
        let mut osd = bar::Osd::new(&app.gpu, w.look, 64, false)?;
        if bench::on() {
            let at = bench::popup_at(osd.w, osd.h);
            osd.at = (at.0 as f32, at.1 as f32);
        }
        let (pw, ph) = (osd.w.ceil() as u32, osd.h.ceil() as u32);
        save_raw(dir, "osd", pw, ph, app.gpu.snapshot(pw, ph, |dc| osd.paint(&app.gpu, dc))?)?;
    }
    if let Some(look) = app.wins.first().map(|w| w.look) {
        let (titles, arts): (Vec<String>, Vec<bar::Art>) = if bench::on() {
            let mut arts = Vec::new();
            for e in app.entries.iter().take(bench::TITLES.len()) {
                arts.push(tile_art(&app.gpu, &mut app.art, &app.pins, look, e, skin::Skin::of(Element::AltTab).text())?);
            }
            (bench::TITLES[..arts.len()].iter().map(|t| t.to_string()).collect(), arts)
        } else {
            let open = app.scanner.scan(unsafe { GetCurrentProcessId() });
            (open.iter().map(|o| apps::title_of(o.hwnd)).collect(), open.iter().map(|o| app.art_of(look, o)).collect::<Result<Vec<_>>>()?)
        };
        let (sw, sh) = (look.px(1600.0), look.px(900.0));
        let mut switch = dock::Peek::new(&app.gpu, look, Element::AltTab, Side::Bottom, arts, &titles, sw, sh)?;
        switch.select(1.min(titles.len().saturating_sub(1)));
        let (pw, ph) = (switch.w.ceil() as u32, switch.h.ceil() as u32);
        save_raw(dir, "switch", pw, ph, app.gpu.snapshot(pw, ph, |dc| switch.paint(&app.gpu, dc))?)?;
        let r = if bench::on() { bench::reading() } else { app.stats.read() };
        if let Some((pw, ph, pixels)) = app.desk.snapshot(&app.gpu, r)? {
            save_raw(dir, "desk", pw, ph, pixels)?;
            let placed: String = app.desk.placed().iter().map(|(n, r)| format!("{n} {} {} {} {}\n", r.left, r.top, r.right, r.bottom)).collect();
            std::fs::write(format!(r"{dir}\placed.txt"), placed).map_err(io)?;
        }
        // a scene the look leaves empty is named for the bench: absent on purpose, not lost
        let mut absent = String::new();
        for (name, place) in [("boot", script::Place::Boot), ("lock", script::Place::Lock)] {
            match app.desk.scene_snapshot(&app.gpu, place)? {
                Some((pw, ph, pixels)) => save_raw(dir, name, pw, ph, pixels)?,
                None => absent.push_str(&format!("{name}\n")),
            }
        }
        std::fs::write(format!(r"{dir}\absent.txt"), absent).map_err(io)?;
        if bench::on() {
            // where the bars stand on the screens, for the bench's overlap checks
            let bars: String = app
                .wins
                .iter()
                .map(|w| {
                    let r = window_rect(w.hwnd);
                    let name = if matches!(w.part, Part::Dock(_)) { "dock" } else { "tray" };
                    format!("{name} {} {} {} {} {}\n", r.left, r.top, r.right, r.bottom, w.screen.left)
                })
                .collect();
            std::fs::write(format!(r"{dir}\bars.txt"), bars).map_err(io)?;
            bench::popups(app, look, dir)?;
            bench::dock(app, dir)?;
        }
        for (name, query) in [("start", ""), ("start-search", "libre")] {
            let (pw, ph, pixels) = app.start.snapshot(&app.gpu, look, query)?;
            save_raw(dir, name, pw, ph, pixels)?;
        }
        let kinds = [("net", flyout::Kind::Net), ("sound", flyout::Kind::Sound), ("bt", flyout::Kind::Bt), ("cal", flyout::Kind::Cal), ("lang", flyout::Kind::Lang), ("power", flyout::Kind::Power)];
        for (name, kind) in kinds.map(|(n, k)| (format!("fly-{n}"), k)) {
            let name = name.as_str();
            let (pw, ph, pixels) = app.fly.snapshot(&app.gpu, look, kind)?;
            save_raw(dir, name, pw, ph, pixels)?;
        }
    }
    Ok(())
}

/// The snapshot waits for the wallpaper and app group threads.
fn wait_ready(app: &mut App) -> Result<()> {
    for _ in 0..300 {
        if wall::READY.lock().unwrap().is_some() && groups::READY.lock().unwrap().is_some() {
            app.desk.take(&app.gpu, false)?;
            return app.desk.take_groups(&app.gpu);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Ok(())
}

/// What outlives the graphics device when the shell lets go of it.
struct Kept {
    st: status::Status,
    bin: String,
    covers: Vec<Cover>,
    scanner: apps::Scanner,
    order: Vec<String>,
    frames: frames::Frames,
    stats: stats::Stats,
    locked: bool,
    dark: bool,
}

/// Everything that holds the graphics device, and its windows: at start, and again once the device was let go of.
/// `shown`: the bars are in view at once.
fn build(kept: Kept, shown: bool) -> Result<App> {
    config::take_motions();
    *LAID_WITH.lock().unwrap() = config::widget_settings(&config::theme()).1;
    let gpu = Gpu::new(fonts_dir().as_deref(), bar::pal::red(), bar::shape().cut)?;
    let (time, date) = now();
    let mut wins = Vec::new();
    let mut covers = Vec::new();
    let mut desks = Vec::new();
    let mut all = screens();
    *SCREENS.lock().unwrap() = all.clone();
    all.sort_by_key(|s| s.rect.left);
    let layout = winrust_common::theme::layout();
    *ARRANGED.lock().unwrap() = arranged(&layout);
    let places = bar::Places::read();
    for s in all {
        let look = bar::Look::new(s.scale);
        desks.push((s.rect, s.primary, look));
        let state = kept.covers.iter().find(|c| c.rect == s.rect).map_or(apps::Cover::Free, |c| c.state);
        covers.push(Cover { rect: s.rect, side: look.bar_side, depth: (look.lift + look.bar_h()).round() as i32, state, free_since: None, away: false, over: false, edge: None, held: false });
        let (with_dock, with_tray) = bar::bars_on(s.primary, &layout);
        if with_dock {
            // the dock is sized at its first refresh, which places the status bar beside it
            let (x, y) = bar::bar_at(look.bar_side, s.rect, bar::ends(look.bar_side, s.rect).0, look.lift.round() as i32, 1, 1);
            let hwnd = window(x, y, 1, 1, shown)?;
            wins.push(Win { hwnd, surface: gpu.surface(hwnd, 1, 1)?, part: Part::Dock(dock::Dock::new(&gpu, look, Vec::new(), ["", ""], None, s.rect)?), look, screen: s.rect, grown: Default::default(), came: Default::default() });
        }
        if !with_tray {
            continue;
        }
        let tray_look = bar::Look::tray(s.scale).on(s.primary);
        let tray = bar::Tray::new(&gpu, tray_look, s.rect, kept.st, &lang(), &time, &date)?;
        let (tw, th) = (tray.w.ceil() as i32, tray.h.ceil() as i32);
        let side = tray_look.bar_side;
        let (lo, hi) = bar::ends(side, s.rect);
        let ta = places.xs(lo, hi, (0, tray_look.side.round() as i32), 0, 0, bar::along(side, tw, th)).1;
        let (tx, ty) = bar::bar_at(side, s.rect, ta, tray_look.lift.round() as i32, tw, th);
        let hwnd = window(tx, ty, tw, th, shown)?;
        wins.push(Win { hwnd, surface: gpu.surface(hwnd, tw as u32, th as u32)?, part: Part::Tray(tray), look: tray_look, screen: s.rect, grown: Default::default(), came: Default::default() });
    }
    let menu_win = window(0, 0, 1, 1, false)?;
    MENU.store(menu_win.0 as isize, Relaxed);
    let menu_surface = gpu.surface(menu_win, 1, 1)?;
    let peek_win = window(0, 0, 1, 1, false)?;
    PEEK.store(peek_win.0 as isize, Relaxed);
    let peek_surface = gpu.surface(peek_win, 1, 1)?;
    let switch_win = window(0, 0, 1, 1, false)?;
    SWITCHER.store(switch_win.0 as isize, Relaxed);
    let switch_surface = gpu.surface(switch_win, 1, 1)?;
    let osd_win = window(0, 0, 1, 1, false)?;
    let osd_surface = gpu.surface(osd_win, 1, 1)?;
    let (hint_win, fx_win) = (window(0, 0, 1, 1, false)?, window(0, 0, 1, 1, false)?);
    // the hint takes no input: a click on it reaches the app under it
    unsafe {
        for w in [hint_win, fx_win] {
            SetWindowLongPtrW(w, GWL_EXSTYLE, GetWindowLongPtrW(w, GWL_EXSTYLE) | (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize);
            SetLayeredWindowAttributes(w, windows::Win32::Foundation::COLORREF(0), 255, LWA_ALPHA)?;
        }
    }
    let hint = gpu.surface(hint_win, 1, 1)?;
    let winfx = frames::WinFx::new(&gpu, fx_win)?;
    let hint_fill = gpu.layer(&hint, 1, 1, false, None)?;
    let start_hwnd = active_window(w!("ArasakaOS Start"))?;
    START.store(start_hwnd.0 as isize, Relaxed);
    let start = panel::Start::new(&gpu, start_hwnd)?;
    let fly_hwnd = active_window(w!("ArasakaOS Panel"))?;
    FLY.store(fly_hwnd.0 as isize, Relaxed);
    let fly = flyout::Fly::new(&gpu, fly_hwnd, host())?;
    let desk = desk::Desk::new(&gpu, &desks)?;
    Ok(App {
        gpu,
        wins,
        pins: config::pins(),
        scanner: kept.scanner,
        entries: Vec::new(),
        dock_key: String::new(),
        art: HashMap::new(),
        bin: kept.bin,
        clock_key: String::new(),
        anim_at: Instant::now(),
        menu_win,
        menu_surface,
        menu: None,
        windows_rows: Rc::default(),
        reopening: false,
        hook: None,
        press: None,
        peek_win,
        peek_surface,
        peek: None,
        peek_aim: None,
        switch_win,
        switch_surface,
        switch: None,
        osd_win,
        osd_surface,
        toast: false,
        hint_win,
        hint,
        hint_fill,
        covers,
        show_ticks: 0,
        idle: false,
        locked: kept.locked,
        dark: kept.dark,
        armed: 0,
        rest: Default::default(),
        stirred: Instant::now(),
        hearing: false,
        idle_check: Instant::now(),
        idle_input: 0,
        curtains: Vec::new(),
        curtain_level: 0.0,
        curtain_fade: None,
        reveal: std::time::Duration::from_millis(config::reveal_ms()),
        zoom: Default::default(),
        start,
        fly,
        desk,
        stats: kept.stats,
        frames: kept.frames,
        winfx,
        hub: if bench::on() { None } else { arasaka_winfx::hub::Hub::new(host().0 as isize) },
        placing: HashMap::new(),
        order: kept.order,
        autohide: winrust_common::style::autohide(),
        own_screen: config::bar_opt("own-monitor") != 0,
        places,
        drawn: live::Keys::now(),
        bars_key: bars_key(),
        undo: None,
        next_play: None,
    })
}

fn main() -> Result<()> {
    // DLLs only from System32: a DLL dropped beside the exe never loads, into the elevated helpers least of all
    unsafe {
        let _ = windows::Win32::System::LibraryLoader::SetDefaultDllDirectories(windows::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
    if std::env::args().any(|a| a == keys::HELPER_ARG) {
        return keys::helper();
    }
    if std::env::args().any(|a| a == winmenu::HELPER_ARG) {
        return winmenu::helper();
    }
    // a panic aborts the process: the programs it was starting are resumed first
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(info);
        arasaka_winfx::inject::settle();
    }));
    if std::env::args().any(|a| a == cpu_temp::HELPER_ARG) {
        return cpu_temp::helper();
    }
    if std::env::args().any(|a| a == winrust_common::rustyfiles::SETUP_ARG) {
        std::process::exit(if winrust_common::rustyfiles::sync(fonts_dir().as_deref()) { 0 } else { 1 });
    }
    let snapshot_dir = std::env::args().skip_while(|a| a != "--snapshot").nth(1);
    let (soak, film) = (bench::soak(), bench::film());
    // what runs for the user: the bench's runs take nothing of the session
    let live = snapshot_dir.is_none() && soak.is_none() && film.is_none();
    if live {
        winrust_common::arasaka::migrate(groups::recycle);
    }
    arasaka_ui::read_fonts_soon(fonts_dir());
    icons::preload();
    config::watch_lang();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: GetModuleHandleW(None)?.into(), lpszClassName: w!("ArasakaBar"), hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() });
    }
    if soak.is_some() || film.is_some() {
        bench::hide_windows();
    }
    if film.is_some() {
        arasaka_ui::film::start();
    }
    config::RESTARTED.store(std::env::args().any(|a| a == winrust_common::arasaka::RESTART_ARG), Relaxed);
    if std::env::args().any(|a| a == winrust_common::arasaka::SOFT_ARG) {
        arasaka_ui::draw_soft();
    }
    park::take_wait(std::env::args());
    let shown = snapshot_dir.is_none();
    if live {
        // held until exit: a second start would double every window and hook
        let one = unsafe { windows::Win32::System::Threading::CreateMutexW(None, false, w!("Local\\arasaka-shell-single")) };
        let idle = std::env::args().any(|a| a == winrust_common::actions::IDLE_ARG);
        if one.is_err() || unsafe { windows::Win32::Foundation::GetLastError() } == windows::Win32::Foundation::ERROR_ALREADY_EXISTS {
            if idle {
                unsafe { PostMessageW(Some(HWND_BROADCAST), idle_msg(), WPARAM(0), LPARAM(0))? };
            }
            return Ok(());
        }
        // the idle asked with no shell running: there is no desktop to show
        if idle {
            return Ok(());
        }
        let _ = arasaka_ui::PATIENCE.set(park::CARD_WAIT);
        SINGLE.store(one.map_or(0, |h| h.0 as isize), Relaxed);
        apps::preload();
        // the old theme's "Veille" action put Windows to sleep: it asks for the smart idle now
        if let Ok(me) = std::env::current_exe() {
            winrust_common::actions::sleep_to_idle(&winrust_common::actions::folder(), &me);
        }
    }
    let _ = STARTED_WITH.set(settings_key());
    let host_hwnd = window(0, 0, 1, 1, false)?;
    HOST.store(host_hwnd.0 as isize, Relaxed);
    if live {
        snap::reclaim_work_areas(host_hwnd);
    }
    read_usb();
    let read = status::start(host_hwnd);
    let st = if bench::on() { bench::STATUS } else { read };
    let kept = Kept { st, bin: sizes::first_bin(host_hwnd, WM_BIN), covers: Vec::new(), scanner: apps::Scanner::default(), order: Vec::new(), frames: frames::Frames::default(), stats: stats::Stats::new(), locked: session_locked(), dark: false };
    // the card went again as the shell started, as during a driver's update: rs-shell would start it over and over with no
    // desktop up
    let softer = |e: &windows::core::Error| {
        if live && device_lost(e) {
            restart_with(true);
        }
    };
    let mut app = build(kept, shown).inspect_err(softer)?;
    if let Some(dir) = snapshot_dir {
        snapshot(&mut app, &dir)?;
        // the thread's cached brushes would be the last to let go of the graphics device, as the process ends: Direct2D
        // fails there
        std::mem::forget(app);
        return Ok(());
    }
    if let Some((dir, slot)) = film {
        return bench::shoot(app, &dir, slot);
    }
    app.first_draw().inspect_err(softer)?;
    unsafe {
        SetTimer(Some(host_hwnd), desk::T_NEON, NEON_FIRST_MS, None);
        SetTimer(Some(host_hwnd), desk::T_SURGE, SURGE_FIRST_MS, None);
    }
    app.desk.show();
    app.desk.load(false, true, host_hwnd);
    app.desk.load_groups(host_hwnd);
    app.desk.watch_media(host_hwnd);
    next_wall(host_hwnd);
    APP.with_borrow_mut(|a| *a = Some(app));
    with_app(|a| Ok(a.module_look()));
    if soak.is_some() {
        unsafe { SetTimer(Some(host_hwnd), bench::T_SOAK, bench::soak_step(), None) };
    }
    let display = live.then(|| session(host_hwnd)).flatten();
    with_app(|a| Ok(a.sync_watches()));
    sizes::watch_bin(host_hwnd, WM_BINCHANGE);
    sizes::watch_downloads(host_hwnd, WM_SIZES);
    with_app(|a| Ok(a.start.read_soon(host_hwnd, WM_STARTREAD)));
    unsafe {
        SetTimer(Some(host_hwnd), T_CLOCK, 1000, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if let Some(d) = display {
            let _ = WTSUnRegisterSessionNotification(host_hwnd);
            let _ = UnregisterPowerSettingNotification(d);
        }
    }
    finish();
    end()
}

/// What the shell takes of the session: the tray, the window and key hooks, the hotkey, the session and display
/// notices; the display's, to let go of at the end.
fn session(host_hwnd: HWND) -> Option<HPOWERNOTIFY> {
    tray::start();
    unsafe {
        let _ = RegisterShellHookWindow(host_hwnd);
        const WINEVENT_OUTOFCONTEXT: u32 = 0;
        const WINEVENT_SKIPOWNPROCESS: u32 = 2;
        SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(win_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        SetWinEventHook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND, None, Some(win_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        SetWinEventHook(EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND, None, Some(win_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        SetWinEventHook(EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND, None, Some(snap_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        // WinRust's Ctrl+Alt+T: the open windows side by side
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::RegisterHotKey(Some(host_hwnd), 1, windows::Win32::UI::Input::KeyboardAndMouse::MOD_CONTROL | windows::Win32::UI::Input::KeyboardAndMouse::MOD_ALT | windows::Win32::UI::Input::KeyboardAndMouse::MOD_NOREPEAT, b'T' as u32);
        SetWinEventHook(EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED, None, Some(win_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(dialog_event), GetCurrentProcessId(), 0, WINEVENT_OUTOFCONTEXT);
    }
    follow_moves(apps::pid_of(unsafe { GetForegroundWindow() }));
    keys::install(host_hwnd);
    cpu_temp::start();
    files_look();
    unsafe {
        let _ = WTSRegisterSessionNotification(host_hwnd, NOTIFY_FOR_THIS_SESSION);
        RegisterPowerSettingNotification(HANDLE(host_hwnd.0), &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE).ok()
    }
}

/// The reveal hint across its edge: a strip, and the dock's Japanese accent when it is on, on a tab or alone.
struct Hint {
    side: Side,
    strip: f32,
    mark: Option<(script::Mark, &'static str)>,
    gap: f32,
}

impl Hint {
    fn new(gpu: &Gpu, side: Side, scale: f32) -> Result<Self> {
        let mark = script::mark(gpu, script::Place::Dock, scale, |_| ("body", "plate", bar::vertical(side), false))?;
        let bare = mark.as_ref().is_some_and(|m| m.1 == "bare");
        let l = winrust_common::theme::of(Element::Dock);
        Ok(Self { side, strip: if bare { 0.0 } else { (6.0 * scale).round().max(2.0) }, mark, gap: l.px(Tok::Space3, scale) })
    }

    /// How far it reaches from the edge.
    fn across(&self) -> f32 {
        self.strip.max(1.0) + self.mark.as_ref().map_or(0.0, |(m, how)| self.gap * if *how == "tab" { 2.0 } else { 1.0 } + if bar::vertical(self.side) { m.w } else { m.h })
    }

    /// On a surface `len` px along the edge, at `o` of its opacity.
    fn paint(&self, gpu: &Gpu, dc: &arasaka_ui::Dc, len: f32, o: f32) -> Result<()> {
        let skin = skin::Skin::of(Element::Dock);
        let (across, vertical) = (self.across(), bar::vertical(self.side));
        // the edge is at the far end of `across` for the bottom and the right
        let far = matches!(self.side, Side::Bottom | Side::Right);
        let band = |from: f32, thick: f32, lo: f32, long: f32| {
            let a = if far { across - from - thick } else { from };
            if vertical { rect(a, lo, thick, long) } else { rect(lo, a, long, thick) }
        };
        unsafe {
            if self.strip > 0.0 {
                dc.FillRectangle(&band(0.0, self.strip, 0.0, len), &bar::solid(gpu, rgba(skin.accent(), o))?);
            }
            if let Some((m, how)) = &self.mark {
                let (along, thick) = if vertical { (m.h, m.w) } else { (m.w, m.h) };
                let lo = (len - along) / 2.0;
                if *how == "tab" {
                    let plate = band(self.strip, thick + self.gap * 2.0, lo - self.gap, along + self.gap * 2.0);
                    dc.FillRectangle(&plate, &bar::solid(gpu, rgba(skin.surface(), skin.look.get(Tok::Plate) * o))?);
                }
                let r = band(self.strip + self.gap, thick, lo, along);
                m.draw(dc, r.left, r.top, o, 1.0);
            }
        }
        Ok(())
    }
}

/// Where the reveal hint runs along the edge `side` of `screen`: under the dock of that screen nearest its middle, the
/// share `k` of its length, centred on it; never past the screen. `docks`: every dock window and its scale.
fn hint_ends(side: Side, screen: RECT, docks: &[(RECT, f32)], k: f32) -> Option<((i32, i32), f32)> {
    let (e0, e1) = bar::ends(side, screen);
    let mid = (e0 + e1) / 2;
    let ((lo, hi), scale) = docks.iter().map(|&(d, s)| (bar::ends(side, d), s)).map(|((lo, hi), s)| ((lo.max(e0), hi.min(e1)), s)).filter(|((lo, hi), _)| hi > lo).min_by_key(|((lo, hi), _)| ((lo + hi) / 2 - mid).abs())?;
    let cut = ((hi - lo) as f32 * (1.0 - k) / 2.0).round() as i32;
    Some(((lo + cut, hi - cut), scale))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fullscreen_apps_wait_ends_on_time_without_the_pointer() {
        let t = Instant::now();
        assert_eq!(next_settle(std::iter::empty(), t), None);
        assert_eq!(next_settle([t].into_iter(), t), Some(SETTLE));
        assert_eq!(next_settle([t, t + SETTLE / 2].into_iter(), t + SETTLE / 2), Some(SETTLE / 2));
        assert_eq!(next_settle([t].into_iter(), t + SETTLE * 2), Some(std::time::Duration::ZERO));
    }

    #[test]
    fn a_bar_called_back_goes_a_moment_after_the_last_thing_that_kept_it() {
        let t = Instant::now();
        let mut c = Cover { rect: RECT::default(), side: Side::Bottom, depth: 0, state: apps::Cover::Zoomed, free_since: None, away: false, over: true, edge: Some(t), held: false };
        let mut at = |ms: u64, kept| {
            c.leaves(t + std::time::Duration::from_millis(ms), kept, std::time::Duration::from_millis(1500));
            !c.over
        };
        assert!(!at(60_000, true), "the pointer stays on it: no limit");
        assert!(!at(61_400, false), "it left: not yet");
        assert!(!at(61_450, true), "it came back before the end");
        assert!(!at(62_900, false), "left again: counted from then");
        assert!(!at(70_000, true) && !at(71_500, false), "a menu stood open, then closed: the whole time again");
        assert!(at(71_501, false), "and it goes");
        assert!(!c.over && c.edge.is_none());
        let delay = winrust_common::style::hide_delay;
        assert_eq!([delay(0, false), delay(0, true), delay(5000, false), delay(5000, true)], [1500, 2000, 5000, 5000]);
    }

    #[test]
    fn a_pointer_a_game_took_calls_and_keeps_no_bar() {
        let s = std::time::Duration::from_secs;
        let mut c = Cover { rect: RECT::default(), side: Side::Bottom, depth: 0, state: apps::Cover::Full, free_since: None, away: false, over: true, edge: None, held: false };
        assert!(c.pointed(false, s(1)), "the user's, shown and moving");
        assert!(!c.pointed(true, s(0)), "hidden by the game");
        assert!(!c.pointed(false, ABANDONED), "left on the bar, where it shows");
        c.state = apps::Cover::Zoomed;
        assert!(c.pointed(true, s(60)), "a maximized app takes no mouse");
    }

    #[test]
    fn start_over_a_fullscreen_app_brings_its_bars_and_takes_them_back() {
        let mut c = Cover { rect: RECT::default(), side: Side::Bottom, depth: 0, state: apps::Cover::Full, free_since: None, away: false, over: false, edge: None, held: false };
        assert!(!c.bars(false), "a fullscreen app hides them");
        assert_eq!(c.hold(true, false), Some(true), "Start opens: they come out");
        assert!(c.bars(false));
        assert_eq!(c.hold(true, false), None, "Win+X over Start changes nothing");
        assert_eq!(c.hold(false, false), Some(false), "Start closes: they go back over the game");
        assert!(!c.bars(false));
        c.over = true;
        assert_eq!(c.hold(true, false), None, "called back by the pointer: already out");
        assert_eq!(c.hold(false, false), None, "and they stay for the pointer");
        let mut free = Cover { state: apps::Cover::Free, over: false, ..c };
        assert_eq!((free.hold(true, false), free.hold(false, false)), (None, None), "a free screen keeps its bars");
        free.held = true;
        assert_eq!(free.hold(false, false), None, "the app left meanwhile: they stay");
    }

    #[test]
    fn an_app_taking_or_leaving_a_screen_moves_its_bars_only_when_they_change() {
        use apps::Cover::{Free, Full, Zoomed};
        let free = Cover { rect: RECT::default(), side: Side::Bottom, depth: 0, state: Free, free_since: None, away: false, over: false, edge: None, held: false };
        let mut c = Cover { ..free };
        assert_eq!(c.take(Zoomed, false, false), Some(false), "an app takes the screen: they go");
        assert_eq!(c.take(Full, false, false), None, "it goes fullscreen: still hidden");
        c.over = true;
        assert_eq!(c.take(Free, false, false), None, "called back, then the app closes: already out");
        let mut c = Cover { ..free };
        assert_eq!(c.take(Full, true, false), None, "Start stands on them: they stay");
        assert!(c.held && c.bars(false));
        assert_eq!(c.take(Free, true, false), None, "the app closes under Start: already out");
        let mut c = Cover { ..free };
        assert_eq!(c.take(Full, true, true), None, "autohide: Start brought them out already");
        assert!(!c.held, "and a hidden bar is not held");
        let mut c = Cover { over: true, ..free };
        assert_eq!(c.take(Zoomed, false, true), Some(false), "autohide: the app sends a called bar away");
    }

    #[test]
    fn start_over_a_fullscreen_app_stands_on_its_dock_as_on_the_desktop() {
        let screen = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let (depth, lift, gap, (w, h)) = (60, 8, 10, (640, 720));
        let gaps = |a: RECT, b: RECT| [b.left - a.right, a.left - b.right, b.top - a.bottom, a.top - b.bottom].into_iter().max().unwrap();
        for side in [Side::Bottom, Side::Top, Side::Left, Side::Right] {
            let dock = match side {
                Side::Bottom => RECT { left: 600, right: 1320, top: screen.bottom - depth, bottom: screen.bottom - lift },
                Side::Top => RECT { left: 600, right: 1320, top: lift, bottom: depth },
                Side::Left => RECT { left: lift, right: depth, top: 200, bottom: 880 },
                Side::Right => RECT { left: screen.right - depth, right: screen.right - lift, top: 200, bottom: 880 },
            };
            for at in [bar::At::Start, bar::At::End, bar::At::Center(360)] {
                let mut c = Cover { rect: screen, side, depth, state: apps::Cover::Full, free_since: None, away: false, over: false, edge: None, held: false };
                c.hold(true, false);
                let line = bar::band(side, screen, if c.bars(false) { depth } else { 0 }, dock);
                let anchor = bar::Anchor { side, bar: line, screen, gap, at };
                let (x, y) = anchor.place(w, h, 8);
                let start = RECT { left: x, top: y, right: x + w, bottom: y + h };
                assert_eq!(gaps(start, dock), gap, "{side:?} {at:?}: Start keeps its gap above the dock, as on the desktop");
            }
        }
    }

    #[test]
    fn popups_wait_only_for_an_exclusive_fullscreen_game() {
        assert!(shows_over(false, false) && shows_over(false, true), "no game on that screen");
        assert!(shows_over(true, false), "borderless: over it");
        assert!(!shows_over(true, true), "exclusive: it would drop out of fullscreen");
    }

    #[test]
    fn a_game_holding_the_pointer_under_the_switcher_picks_no_card() {
        assert!(switch_hovers(false, false), "the desktop: the pointer picks");
        assert!(!switch_hovers(false, true), "over a game: only the keys pick");
        assert!(!switch_hovers(true, false), "turned off");
    }

    #[test]
    fn a_fast_alt_tab_goes_to_the_window_before_the_one_in_front() {
        let pick = |open: &[&'static str], front: &str, back: bool| {
            let mut v = open.to_vec();
            let i = switch_first(&mut v, |w| *w == front, |w| *w == "video", back);
            v.get(i).copied()
        };
        assert_eq!(pick(&["browser", "editor", "mail"], "browser", false), Some("editor"));
        assert_eq!(pick(&["browser", "editor", "mail"], "browser", true), Some("mail"));
        assert_eq!(pick(&["video", "browser", "editor"], "browser", false), Some("editor"), "not the video kept on top");
        assert_eq!(pick(&["video", "browser"], "browser", false), Some("video"), "the only other window");
        assert_eq!(pick(&["video", "editor"], "none", false), Some("editor"));
        assert_eq!(pick(&["video", "browser", "editor"], "video", false), Some("browser"));
        assert_eq!(pick(&["editor", "mail"], "none", false), Some("editor"), "from the desktop, or a game put down");
        assert_eq!(pick(&["browser"], "browser", false), Some("browser"));
        assert_eq!(pick(&[], "browser", true), None);
    }

    #[test]
    fn what_comes_while_the_app_is_busy_waits_for_it() {
        APP.with(|a| {
            let _busy = a.borrow_mut();
            queue(play_msg(), 1, 0);
            queue(keys::WM_ALTTAB, 0, 0);
            queue(WM_POWERBROADCAST, 1, 0);
            queue(keys::WM_ALTUP, keys::SWITCH, 0);
            queue(play_msg(), 2, 0);
            queue(WM_POWERBROADCAST, 0, 0);
        });
        let waited: Vec<_> = std::iter::from_fn(next_waiting).collect();
        assert_eq!(waited, [(keys::WM_ALTTAB, 0, 0), (keys::WM_ALTUP, keys::SWITCH, 0), (play_msg(), 2, 0), (WM_POWERBROADCAST, 0, 0)], "every key in order, the last of each state");
    }

    #[test]
    fn a_widgets_shortcut_offers_its_app_and_its_own_place() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let dir = config::dir().join("Apps").join("Night Market");
        std::fs::create_dir_all(&dir).unwrap();
        let link = dir.join("Shell.lnk");
        let app = std::env::current_exe().unwrap();
        winrust_common::groups::make_link(&link, &app.to_string_lossy(), "").unwrap();
        let ops: Vec<Op> = place_rows(&link.to_string_lossy()).into_iter().map(|r| r.2).collect();
        assert!(matches!(ops[..], [Op::Folder, Op::LinkFolder]));
    }

    #[test]
    fn a_window_that_moves_while_the_app_is_busy_is_looked_at_once_it_is_free() {
        SCAN.store(false, Relaxed);
        APP.with(|a| {
            let _busy = a.borrow_mut();
            proc(HWND::default(), WM_WINEVENT, WPARAM(EVENT_OBJECT_LOCATIONCHANGE as usize), LPARAM(0));
        });
        assert!(SCAN.load(Relaxed));
    }

    #[test]
    fn the_power_rows_leave_shutdown_to_the_shared_actions() {
        let asked: Vec<Action> = START_MENU.iter().filter_map(|r| if let Op::Power(a) = r.2 { Some(a) } else { None }).collect();
        assert_eq!(asked, [Action::SignOut, Action::Restart, Action::ShutDown]);
        assert!(!START_MENU.iter().any(|r| matches!(r.2, Op::Run("shutdown.exe", _))));
    }

    #[test]
    fn reads_asked_during_a_read_make_one_more_after_it() {
        static BUSY: AtomicBool = AtomicBool::new(false);
        static AGAIN: AtomicBool = AtomicBool::new(false);
        static READS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        static GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let read = || {
            READS.fetch_add(1, Relaxed);
            drop(GATE.lock().unwrap());
        };
        let gate = GATE.lock().unwrap();
        let first = one_at_a_time(&BUSY, &AGAIN, read).unwrap();
        while READS.load(Relaxed) == 0 {
            std::thread::yield_now();
        }
        assert!(one_at_a_time(&BUSY, &AGAIN, read).is_none() && one_at_a_time(&BUSY, &AGAIN, read).is_none(), "none beside it");
        drop(gate);
        first.join().unwrap();
        assert_eq!(READS.load(Relaxed), 2);
        assert!(one_at_a_time(&BUSY, &AGAIN, || {}).unwrap().join().is_ok(), "and the next one starts again");
    }

    #[test]
    fn the_windows_key_opens_start_in_a_game_unless_set_to_keep_it() {
        assert!(start_in_game(false, true) && start_in_game(true, false));
        assert!(!start_in_game(true, true));
    }

    #[test]
    fn another_icon_set_starts_the_shell_again() {
        let (none, set) = (r#"{ "widgets": { "clock": true } }"#, r#"{ "widgets": { "clock": true }, "icons": { "set": "lucide" } }"#);
        assert_ne!(theme_key(none), theme_key(set));
        assert_eq!(theme_key(set), theme_key(r#"{ "icons": { "set": "lucide" }, "widgets": { "clock": true } }"#));
    }

    fn calm() -> Calm {
        Calm { asleep: false, idle: false, covered: false, calm: false, edges: false, glitch: true, gauges: true }
    }

    #[test]
    fn nothing_watches_while_no_one_looks() {
        assert_eq!(watches(Calm { asleep: true, edges: true, ..calm() }), 0);
        assert_eq!(watches(Calm { idle: true, edges: true, ..calm() }), 1 << T_STATS, "the gauges go on while the screen idles");
        assert_eq!(watches(calm()), 1 << desk::T_GLITCH | 1 << T_STATS);
        assert_eq!(watches(Calm { calm: true, ..calm() }), 1 << T_STATS, "a game beside the desktop leaves it its gauges");
        assert_eq!(watches(Calm { covered: true, edges: true, ..calm() }), 1 << T_EDGE);
        assert_eq!(watches(Calm { glitch: false, gauges: false, ..calm() }), 0);
    }

    #[test]
    fn the_reveal_hint_stays_under_its_own_dock() {
        let r = |l, t, rt, b| RECT { left: l, top: t, right: rt, bottom: b };
        let (one, two) = (r(0, 0, 2560, 1440), r(2560, 0, 5120, 1440));
        let main = (r(980, 1360, 1580, 1430), 1.0);
        let beside = (r(1600, 1360, 2000, 1430), 1.0);
        assert_eq!(hint_ends(Side::Bottom, one, &[beside, main], 1.0), Some(((980, 1580), 1.0)), "side by side on one screen");
        assert_eq!(hint_ends(Side::Bottom, one, &[main, beside], 0.5), Some(((1130, 1430), 1.0)));
        let other = (r(3540, 1360, 4140, 1430), 1.5);
        assert_eq!(hint_ends(Side::Bottom, one, &[other, main], 1.0), Some(((980, 1580), 1.0)), "two screens");
        assert_eq!(hint_ends(Side::Bottom, two, &[main, other], 1.0), Some(((3540, 4140), 1.5)));
        let wide = (r(2400, 1360, 2700, 1430), 1.0);
        assert_eq!(hint_ends(Side::Bottom, one, &[wide], 1.0), Some(((2400, 2560), 1.0)), "never past its screen");
        assert_eq!(hint_ends(Side::Left, one, &[(r(0, 400, 70, 1000), 1.0)], 1.0), Some(((400, 1000), 1.0)));
        assert_eq!(hint_ends(Side::Bottom, one, &[], 1.0), None);
    }
}

/// The caption buttons the window modules show on other programs' windows, in the frame's family: on the caption of
/// the classic windows, and in place of those the Windows App SDK draws on an app's own bar, dark or light. Drawn at the
/// scales of the screens only.
mod buttons {
    use arasaka_winfx::{
        buttons::{self as b, SCALES},
        hub::{Hub, caption_height},
    };
    use windows::Win32::UI::{HiDpi::GetDpiForSystem, WindowsAndMessaging::USER_DEFAULT_SCREEN_DPI};
    use winrust_common::{
        caption as cap,
        theme::{self, Element},
    };

    fn scaled(px: u32, at: f32) -> u32 {
        (px as f32 * at).round() as u32
    }

    /// The pictures for screens at `scales` (1 for 100 %), and for the system's, at which programs unaware of the screens'
    /// draw.
    pub fn draw(hub: &mut Hub, scales: impl IntoIterator<Item = f32>) {
        let dpi = USER_DEFAULT_SCREEN_DPI;
        let system = unsafe { GetDpiForSystem() };
        let used: Vec<usize> = scales.into_iter().map(|s| b::scale_index((s * dpi as f32).round() as u32)).chain(Some(b::scale_index(system))).collect();
        let f = theme::of(Element::Frame).family;
        let sizes = std::array::from_fn(|set| {
            std::array::from_fn(|i| {
                if !used.contains(&i) {
                    return (0, 0, 0);
                }
                let at = SCALES[i] as f32 / SCALES[0] as f32;
                match set {
                    b::CLASSIC => {
                        let (button, title) = cap::other_bar(f, at);
                        (button.max(1) as u32, caption_height(SCALES[i] * dpi / SCALES[0]), title.max(0) as u32)
                    }
                    _ => (scaled(b::APP_CELL.0, at), scaled(b::APP_CELL.1, at), 0),
                }
            })
        });
        let (fade, dim) = cap::other_fade(f);
        hub.draw_buttons(sizes, (fade.round() as u32, dim.round() as u32), |dc, r, set, kind, state, at, under| {
            let bg = match set {
                b::CLASSIC => cap::bg(),
                b::DARK => cap::other_tone(false),
                _ => cap::other_tone(true),
            };
            let (button, restore) = match kind {
                b::MINIMIZE => (cap::MIN_BUTTON, false),
                b::MAXIMIZE => (cap::MAX_BUTTON, false),
                b::RESTORE => (cap::MAX_BUTTON, true),
                _ => (cap::CLOSE_BUTTON, false),
            };
            let lit = if state < b::LIT { state as f32 / b::HOT as f32 } else { 0.0 };
            unsafe { cap::other_button(dc, f, bg, under, r, button, restore, lit, state == b::DOWN, state != b::INACTIVE, at) };
        });
    }
}
