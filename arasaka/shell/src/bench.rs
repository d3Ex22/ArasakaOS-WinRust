//! The render bench's fixed data (tools/render-bench): its screens, time, readings and window titles, and the dock
//! states and popups it shoots, so that two runs of one build give the same pixels; and the soak, which measures
//! the memory over a fixed sequence of uses. Not drawing code.
use crate::{APP, App, Part, Screen, apps, arrange, bar, config, desk, dock, flyout, frames, host, io, lang, marks, origin, pace, panel, save_raw, sizes, stats, status};
use arasaka_ui::{Instant, film};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use winrust_common::{style::Side, theme::Slot};
use windows::{
    Win32::{
        Foundation::{CloseHandle, FILETIME, HWND, LPARAM, LRESULT, RECT, SYSTEMTIME, WPARAM},
        Graphics::Dwm::{DWMWA_CLOAK, DWMWA_CLOAKED, DwmGetWindowAttribute, DwmSetWindowAttribute},
        System::{
            Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next},
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
            Threading::{GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, GetGuiResources, GetProcessHandleCount, GetProcessTimes},
        },
        UI::WindowsAndMessaging::{
            CallNextHookEx, EnumWindows, GetWindowRect, GetWindowThreadProcessId, SendMessageW, CWPRETSTRUCT, HCBT_ACTIVATE, HCBT_SETFOCUS, IsWindowVisible, MSG, PM_NOREMOVE, PM_QS_PAINT, PeekMessageW, PostQuitMessage, SetTimer, SetWindowsHookExW, WH_CALLWNDPROCRET, WH_CBT, WM_CREATE, WM_INPUT, WM_LBUTTONUP, WM_MOUSEMOVE,
        },
    },
    core::{BOOL, Result},
};

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("ARASAKA_BENCH").is_some())
}

pub const TIME: SYSTEMTIME = SYSTEMTIME { wYear: 2026, wMonth: 12, wDayOfWeek: 6, wDay: 12, wHour: 22, wMinute: 25, wSecond: 0, wMilliseconds: 0 };

/// How long the rail's long names have been scrolling when the snapshot shoots them.
pub const SCROLLED_S: f32 = 1.5;

pub const STATUS: status::Status = status::Status { net: true, bt: true, mute: false };

/// The screens from `ARASAKA_SCREENS`: `x,y,w,h,scale` per screen, `;` between them, the first one primary.
/// The bench has no app window: one in the middle of the first screen, half its size, stands in for it.
pub fn window() -> RECT {
    let s = screens()[0].rect;
    let (w, h) = ((s.right - s.left) / 4, (s.bottom - s.top) / 4);
    RECT { left: s.left + w, top: s.top + h, right: s.right - w, bottom: s.bottom - h }
}

pub fn screens() -> Vec<Screen> {
    let spec = std::env::var("ARASAKA_SCREENS").unwrap_or_else(|_| "0,0,2560,1440,1".into());
    spec.split(';')
        .enumerate()
        .filter_map(|(i, s)| {
            let v: Vec<f32> = s.split(',').filter_map(|n| n.trim().parse().ok()).collect();
            let [x, y, w, h, scale] = v[..] else { return None };
            Some(Screen { rect: RECT { left: x as i32, top: y as i32, right: (x + w) as i32, bottom: (y + h) as i32 }, primary: i == 0, scale })
        })
        .collect()
}

/// Where the bench lays a popup over its wallpaper to judge it: centred on the first screen, a dock's room above its
/// bottom (tools/render-bench, `backdrop_at`).
pub fn popup_at(w: f32, h: f32) -> (i32, i32) {
    const ROOM: i32 = 90;
    let s = screens()[0].rect;
    ((s.left + s.right - w as i32) / 2, (s.bottom - h as i32 - ROOM).max(s.top))
}

/// The recycle bin's and the downloads' sizes.
pub fn sizes(app: &mut App) {
    app.bin = sizes::human(5_272_000_000);
    *sizes::DOWNLOADS.lock().unwrap() = sizes::human(9_062_000_000);
}

/// The titles for the windows the snapshot shows: no window of the machine is read there.
pub const TITLES: [&str; 4] = ["Rapport trimestriel 2077 - Notes", "Night City Wire, édition du soir - Navigateur", "Terminal", "Contrat de maintenance Arasaka, version finale relue"];

/// The gauges: the readings of a busy evening, the same at each run.
pub fn reading() -> stats::Reading {
    let g = |pct: f32, text: &str, value: &str| stats::Gauge { pct, text: text.into(), value: value.into() };
    const GB: u64 = 1 << 30;
    let disk = |label: &str, used: u64, total: u64| stats::Disk { label: label.into(), pct: used as f32 * 100.0 / total as f32, text: format!("{} / {}", lang::size(used), lang::size(total)) };
    stats::Reading {
        cpu: g(37.0, "Ryzen 7 7700X · 58 °C", "37%"),
        cores: (0..16).map(|i| (i * 37 % 100) as f32).collect(),
        gpu: Some(g(62.0, &format!("GeForce RTX 4070 · 64 °C · VRAM {} / {}", lang::size(6 * GB), lang::size(12 * GB)), "62%")),
        ram: g(48.0, &format!("{} · 48%", lang::size(32 * GB)), &lang::size(15 * GB + GB / 2)),
        net: g(0.0, &format!("↑ {} · 18 ms", lang::rate(310_000)), &lang::rate(2_400_000)),
        net_hist: (0..stats::NET_SECONDS).map(|i| (((i * 7919) % 97) as f32 * 30_000.0, ((i * 104_729) % 89) as f32 * 4_000.0)).collect(),
        disks: vec![disk("C: SSD", 1_130 * GB, 2_000 * GB), disk("D: DATA", 3_400 * GB, 4_000 * GB)],
    }
}

/// The states and filmstrips of the main screen's dock: hover, press, drag, marks, launch and attention.
pub fn dock(app: &mut App, dir: &str) -> Result<()> {
    let Some(i) = app.wins.iter().position(|w| matches!(w.part, Part::Dock(_)) && w.screen.left == 0 && w.screen.top == 0) else { return Ok(()) };
    let at = origin(&app.wins[i]);
    let gpu = &app.gpu;
    let Part::Dock(d) = &mut app.wins[i].part else { return Ok(()) };
    if d.apps.len() < 4 {
        return Ok(());
    }
    let shot = |d: &dock::Dock, name: &str| {
        let (w, h) = (d.size().0.ceil() as u32, d.size().1.ceil() as u32);
        save_raw(dir, name, w, h, gpu.snapshot(w, h, |dc| d.paint(gpu, dc, at))?)
    };
    let rest = |d: &mut dock::Dock| {
        d.hover(None, None);
        d.step(60_000.0);
    };
    let frames = [0.0, 0.25, 0.5, 0.75, 1.0];
    let slot = d.hit_along(d.app_x(1) + 1.0).unwrap_or(0);
    let (hover_ms, press_ms) = d.motion_ms();
    for f in frames {
        rest(d);
        d.hover(Some(slot), Some(d.middle(slot)));
        d.step(f * hover_ms);
        shot(d, &format!("anim-dock-hover-{:03}", (f * 100.0) as u32))?;
    }
    shot(d, "dock-hover")?;
    for f in frames {
        d.press(slot);
        d.step(f * press_ms);
        shot(d, &format!("anim-dock-press-{:03}", (f * 100.0) as u32))?;
    }
    d.press(slot);
    d.step(press_ms / 2.0);
    shot(d, "dock-press")?;
    rest(d);
    d.drag_to(1, d.app_x(2) + d.app_x(2) - d.app_x(1));
    shot(d, "dock-drag")?;
    d.drag = None;
    rest(d);
    let badge: Vec<u8> = (0..32 * 32).flat_map(|p| if ((p % 32) as f32 - 15.5).hypot((p / 32) as f32 - 15.5) < 15.0 { [40, 40, 230, 255] } else { [0; 4] }).collect();
    let badge = gpu.bitmap(32, 32, &badge)?;
    let now = Instant::now();
    let marks = |progress, attention, launching| marks::Tile { windows: 2, progress, icon: 0, attention, launching };
    let all = [
        marks(marks::Progress::Normal(0x8000), None, None),
        marks(marks::Progress::Paused(0x5000), None, None),
        marks(marks::Progress::Error(0xC000), None, None),
        // an indeterminate progress moves with the clock: it would differ at each run
        marks(marks::Progress::Off, Some(now - marks::BLINK * 2), None),
    ];
    for (k, m) in all.into_iter().enumerate() {
        d.apps[k].run = true;
        d.apps[k].on = k == 0;
        d.mark(k, m, (k == 1).then(|| badge.clone()));
    }
    shot(d, "dock-marks")?;
    for k in 0..4 {
        d.mark(k, marks::Tile::default(), None);
    }
    // the launch and the attention play on their own clock: the frames are taken at those times since they began
    for (name, span) in [("launch", 1000.0), ("attention", marks::BLINK.as_millis() as f32)] {
        for f in frames {
            let since = Some(Instant::now() - std::time::Duration::from_secs_f32(f * span / 1000.0));
            let m = if name == "launch" { marks(marks::Progress::Off, None, since) } else { marks(marks::Progress::Off, since, None) };
            d.mark(1, m, None);
            shot(d, &format!("anim-dock-{name}-{:03}", (f * 100.0) as u32))?;
        }
    }
    d.mark(1, marks::Tile::default(), None);
    Ok(())
}

/// The other popups: a toast, the rename prompt (as opened and refused) and the rail's right-click menu.
pub fn popups(app: &App, look: bar::Look, dir: &str) -> Result<()> {
    let gpu = &app.gpu;
    for (name, sign, who, text) in [
        ("toast", bar::Sign::App(None), "Messagerie", "Nouveau message de l'équipe de nuit, trois pièces jointes et une note vocale"),
        ("toast-done", bar::Sign::Done, "ArasakaOS", "Thème appliqué"),
    ] {
        let toast = bar::Osd::note(gpu, look, sign, who, text)?;
        let (w, h) = (toast.w.ceil() as u32, toast.h.ceil() as u32);
        save_raw(dir, name, w, h, gpu.snapshot(w, h, |dc| toast.paint(gpu, dc))?)?;
    }
    for (name, refused) in [("rename", false), ("rename-refused", true)] {
        let (w, h, pixels) = arrange::snapshot(gpu, lang::tr(lang::RENAME), "Jeux de simulation et de gestion", refused, look.scale)?;
        save_raw(dir, name, w, h, pixels)?;
    }
    let rows = [("Ouvrir le groupe", false), ("Nouveau groupe", false), (lang::tr(lang::RENAME), false), ("Masquer", false), ("Supprimer", true)];
    let mut menu = bar::Menu::new(gpu, look, "Jeux de simulation", &rows)?;
    menu.hover = Some(2);
    save_menu(gpu, dir, "rail-context", menu)?;
    // an app whose shortcut's target is gone: that row greyed, the shortcut's own place still offered
    let rows = [lang::OPEN, lang::RUN_AS_ADMIN, lang::TARGET_GONE, lang::OPEN_LINK_LOCATION, lang::PIN].map(|t| (lang::tr(t), false));
    let mut menu = bar::Menu::new(gpu, look, "Night Market", &rows)?;
    menu.off = vec![false, false, true, false, false];
    menu.hover = Some(3);
    save_menu(gpu, dir, "app-location", menu)
}

fn save_menu(gpu: &arasaka_ui::Gpu, dir: &str, name: &str, mut menu: bar::Menu) -> Result<()> {
    let (w, h) = (menu.w.ceil() as u32, menu.h.ceil() as u32);
    // where the bench lays it over the wallpaper: its glass must be the part beneath it
    let at = popup_at(menu.w, menu.h);
    menu.at = (at.0 as f32, at.1 as f32);
    save_raw(dir, name, w, h, gpu.snapshot(w, h, |dc| menu.paint(gpu, dc))?)
}

/// `--soak <file> [cycles]`, on the bench only: a shell beside the user's, without the single-instance lock, its windows
/// cloaked and never activated, that takes nothing of the session (keys, tray, hooks, work area). It plays a fixed
/// cycle of what wears on memory and writes the process's memory before the first and after each cycle.
pub fn soak() -> Option<(String, usize)> {
    let args = apart("--soak")?;
    Some((args.first()?.clone(), args.get(1).and_then(|n| n.parse().ok()).unwrap_or(SOAK_CYCLES)))
}

/// What follows `name` on the command line, on the bench and with settings of its own only, never the user's.
fn apart(name: &str) -> Option<Vec<String>> {
    let system = std::env::var("SystemDrive").map(|d| format!(r"{d}\ProgramData")).unwrap_or_default();
    let own = std::env::var("ProgramData").is_ok_and(|p| !p.eq_ignore_ascii_case(&system));
    let mut args = std::env::args().skip_while(|a| a != name);
    args.next().filter(|_| on() && own)?;
    Some(args.collect())
}

/// `--film <dir> <n> [stirred]`, on the bench only: films slot `n` of `Slot::ALL` as look.txt picks it, its windows
/// cloaked and never activated like the soak's; `stirred`, with what comes meanwhile when a hand clicks it (`stir`).
pub fn film() -> Option<(String, Slot)> {
    let args = apart("--film")?;
    Some((args.first()?.clone(), *Slot::ALL.get(args.get(1)?.parse::<usize>().ok()?)?))
}

fn stirred() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| apart("--film").is_some_and(|a| a.get(2).is_some_and(|s| s == "stirred")))
}

/// The moments filmed, spread evenly over the time `span` gives the slot: the same for all its choices. A start-up is a
/// scene whose rhythm has to be seen.
fn moments(slot: Slot) -> usize {
    match slot {
        Slot::Boot => 32,
        Slot::Idle | Slot::Wallpaper => 24,
        Slot::Wake => 16,
        Slot::MenuOpen | Slot::StartOpen | Slot::DockReveal => 12,
        Slot::WinOpen | Slot::WinMinimize => 10,
        _ => 8,
    }
}

/// Before filming: the start-up's and the wallpaper's own motions have played out.
const SETTLE_MS: f32 = 6000.0;
/// The timers the bench fires: those that play a motion. The others read the machine or come by chance.
const PLAYING: [usize; 17] = [crate::T_RUB_OUT, frames::T_WINFX, frames::T_FLIGHT, crate::T_ANIM, crate::T_CURTAIN, crate::T_OSD, crate::T_OSD_GONE, crate::T_MENU_GONE, crate::T_BAR_GONE, crate::T_PLAY_END, crate::T_SWITCH_GONE, desk::T_WIPE, desk::T_MOTION, marks::T_MARKS, frames::T_FRAME, flyout::T_FLY, panel::T_SCROLL];

/// Those that fire too when a hand plays the slot.
const STIRRING: [usize; 2] = [crate::T_RESTYLE, crate::T_MENU_LEAVE];
/// The button that started the slot comes up this long after, then the pointer moves and the clock ticks at that pace.
const CLICK_MS: f32 = 100.0;

/// How long `slot` is filmed, ms: its longest choice.
fn span(slot: Slot) -> f32 {
    match slot {
        Slot::Boot => 5000.0,
        Slot::Idle => 7000.0,
        Slot::Wake => 1600.0,
        Slot::Wallpaper => 3200.0,
        Slot::DockAttention => 1600.0,
        Slot::Gauge => 1200.0,
        Slot::DockLaunch => 1100.0,
        Slot::Rows => 750.0,
        Slot::MenuOpen | Slot::StartOpen | Slot::HoverSweep | Slot::Focus => 600.0,
        Slot::DockReveal => 900.0,
        Slot::AltOpen => 440.0,
        Slot::ToastIn | Slot::Osd => 500.0,
        Slot::DockHover | Slot::DockPress | Slot::AltMove => 400.0,
        Slot::MenuClose | Slot::AltClose | Slot::ToastOut => 260.0,
        Slot::WinOpen => 300.0,
        Slot::WinMinimize => 340.0,
        Slot::WinClose | Slot::WinMaximize => 260.0,
    }
}

/// The bench's windows for the switcher: an app each, with no window behind.
pub fn windows(pins: &[config::Pin]) -> Vec<apps::AppWin> {
    pins.iter().zip(1..=TITLES.len()).map(|(p, i)| apps::AppWin { hwnd: HWND(i as *mut _), path: p.target.clone(), process: p.process.clone(), aumid: String::new() }).collect()
}

/// Runs `f` on the shell's app, once it has one.
fn on_app(f: &mut dyn FnMut(&mut App) -> Result<()>) -> Result<()> {
    APP.with_borrow_mut(|a| a.as_mut().map_or(Ok(()), f))
}

fn wrong<T>(said: impl AsRef<str>) -> Result<T> {
    Err(windows::core::Error::new(windows::Win32::Foundation::E_FAIL, said))
}

/// Plays `slot` as the settings window does: its style broadcast, then its message.
fn click(slot: Slot) {
    winrust_common::style::reload();
    crate::restyle(host());
    unsafe { SendMessageW(host(), crate::play_msg(), Some(WPARAM(slot as usize)), None) };
}

/// What reaches the shell while `slot` plays, sent to its own windows and never as real input: the button coming up and
/// the pointer moving on what the slot opened, the raw input of both, the window in front told again, the clock's steps.
fn stir(slot: Slot) -> Result<()> {
    let (mut on, mut at, mut presses) = (HWND::default(), LPARAM(0), false);
    on_app(&mut |a| {
        let popup = match slot {
            Slot::MenuOpen | Slot::MenuClose | Slot::Rows => a.menu_win,
            Slot::StartOpen => crate::held(&crate::START),
            Slot::AltOpen | Slot::AltMove | Slot::AltClose => a.switch_win,
            Slot::HoverSweep => a.desk.windows()[0].0,
            // these leave the dock its hover, which would be filmed too: the pointer is on the settings window
            Slot::DockLaunch | Slot::DockAttention => host(),
            _ => a.first_tile().map_or(a.osd_win, |t| t.0),
        };
        // a press is sent only where it is ignored: it would start a program of this machine
        (on, presses) = (popup, a.ignores(popup, crate::Input::Press));
        if let Some(r) = shown_at(popup) {
            // the middle of the switcher's second card, a row of a menu
            at = LPARAM((((r.bottom - r.top) / 2) << 16 | (r.right - r.left) * 3 / 8) as isize);
        }
        a.read_stats()?;
        a.idle_tick()?;
        a.desk.tick(&a.gpu)?;
        a.desk.stats(&a.gpu, reading())?;
        a.foreground()?;
        a.refresh()
    })?;
    unsafe {
        SendMessageW(on, WM_MOUSEMOVE, None, Some(at));
        if presses {
            SendMessageW(on, WM_LBUTTONUP, None, Some(at));
        }
        SendMessageW(host(), WM_INPUT, None, None);
    }
    Ok(())
}

/// An idle played leaves nothing dimmed, whatever comes meanwhile: the screen locked, then off, a second one, the real
/// one asked for, which then waits for a hand.
fn idle_ends() -> Result<()> {
    let asleep = |locked, dark| on_app(&mut |a| Ok(a.set_asleep(locked, dark)));
    let idle = || APP.with_borrow(|a| a.as_ref().is_some_and(|a| a.idle));
    for (locked, dark) in [(Some(true), None), (None, Some(true)), (None, None)] {
        click(Slot::Idle);
        roll(CLICK_MS);
        asleep(locked, dark)?;
        if locked.is_none() && dark.is_none() {
            click(Slot::Idle);
        }
        roll(span(Slot::Idle) + crate::SHOWN_MS as f32 + SETTLE_MS);
        if idle() {
            return wrong("an idle played never ended");
        }
        asleep(Some(false), Some(false))?;
    }
    click(Slot::Idle);
    roll(CLICK_MS);
    unsafe { SendMessageW(host(), crate::idle_msg(), None, None) };
    roll(span(Slot::Idle) + crate::SHOWN_MS as f32 + SETTLE_MS);
    if !idle() {
        return wrong("the idle asked for ended by itself");
    }
    unsafe { SendMessageW(host(), WM_INPUT, None, None) };
    if idle() { wrong("a hand did not wake the screen") } else { Ok(()) }
}

/// The first screen as the compositor shows it now.
fn composed(a: &App) -> Result<Vec<u8>> {
    let screen = screens()[0].rect;
    a.gpu.snapshot((screen.right - screen.left) as u32, (screen.bottom - screen.top) as u32, |dc| {
        for (win, r) in front_last() {
            film::draw(dc, win, RECT { left: r.left - screen.left, top: r.top - screen.top, right: r.right - screen.left, bottom: r.bottom - screen.top });
        }
        Ok(())
    })
}

fn seen() -> Result<Vec<u8>> {
    APP.with_borrow(|a| a.as_ref().map_or(Ok(Vec::new()), composed))
}

/// How `slot` is played and what cuts it short, when.
fn cuts(slot: Slot) -> Option<(Step, &'static [f32], &'static [(&'static str, Step)])> {
    const POPUP: [f32; 4] = [20.0, 90.0, 180.0, 330.0];
    let asleep: Step = |a| a.set_idle(true);
    Some(match slot {
        Slot::Boot => (
            |a| a.play_slot(Slot::Boot).map(drop),
            &[900.0, 2000.0, 3100.0],
            &[
                ("another start-up", |a| a.play_slot(Slot::Boot).map(drop)),
                ("the idle", |a| a.set_idle(true)),
                ("the lock", |a| Ok(a.set_asleep(Some(true), None))),
                ("a game", |a| a.desk.place(&a.gpu, &[screens()[0].rect]).map(drop)),
            ],
        ),
        Slot::Idle => (asleep, &[200.0, 900.0, 2100.0, 3600.0, 5200.0, 6900.0], &[("the wake", |a| a.set_idle(false)), ("the lock", |a| Ok(a.set_asleep(Some(true), None))), ("a game", |a| a.desk.place(&a.gpu, &[screens()[0].rect]).map(drop))]),
        Slot::Wake => (|a| a.play_slot(Slot::Wake).map(drop), &[60.0, 400.0, 900.0], &[("another idle", |a| a.set_idle(true))]),
        Slot::MenuOpen => (App::win_x, &POPUP, &[("its closing", |a| Ok(a.close_menu()))]),
        Slot::StartOpen => (App::toggle_start, &POPUP, &[("its closing", |a| Ok(a.close_start()))]),
        Slot::DockReveal => (|a| Ok(a.show_bar(screens()[0].rect, true)), &[20.0, 150.0, 300.0, 500.0], &[("going back", |a| Ok(a.show_bar(screens()[0].rect, false))), ("coming again", |a| Ok(a.show_bar(screens()[0].rect, true)))]),
        _ => return None,
    })
}

/// `slot` leaves the desktop as it was `before`, played whole or cut short at any of its moments.
fn ends(slot: Slot, before: &[u8]) -> Result<()> {
    let Some((start, moments, cuts)) = cuts(slot) else { return Ok(()) };
    let ended = |what: &str| -> Result<()> {
        let now = seen()?;
        let s = screens()[0].rect;
        let w = (s.right - s.left) as usize;
        // the track's time and the long names go on by themselves
        let lively: Vec<_> = APP.with_borrow(|a| a.as_ref().map_or(Vec::new(), |a| a.desk.placed().into_iter().filter(|p| matches!(p.0, "player" | "rail")).map(|p| p.1).collect()));
        let still = |i: usize| !lively.iter().any(|r| (r.left..r.right).contains(&((i % w) as f32)) && (r.top..r.bottom).contains(&((i / w) as f32)));
        let off: Vec<usize> = before.chunks_exact(4).zip(now.chunks_exact(4)).enumerate().filter(|(_, (a, b))| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 2)).map(|p| p.0).filter(|&i| still(i)).collect();
        let left = APP.with_borrow(|a| a.as_ref().is_some_and(|a| a.desk.starting()));
        if !off.is_empty() || left {
            return wrong(format!("{what} leaves {} pixels changed, columns {:?} to {:?}, rows {:?} to {:?}, still starting: {left}", off.len(), off.iter().map(|i| i % w).min(), off.iter().map(|i| i % w).max(), off.first().map(|i| i / w), off.last().map(|i| i / w)));
        }
        Ok(())
    };
    if slot == Slot::Boot {
        ended("a start-up")?;
    }
    for &(what, cut) in cuts {
        for &at in moments {
            on_app(&mut |a| start(a))?;
            roll(at);
            on_app(&mut |a| cut(a))?;
            roll(CLICK_MS);
            on_app(&mut |a| {
                a.set_asleep(Some(false), Some(false));
                a.desk.place(&a.gpu, &[])?;
                if slot == Slot::DockReveal {
                    a.show_bar(screens()[0].rect, true);
                }
                if a.idle { a.set_idle(false) } else { Ok(()) }
            })?;
            roll(SETTLE_MS);
            ended(&format!("{what} {at} ms into {}", slot.name()))?;
        }
    }
    Ok(())
}

/// What the user opens while `slot` plays stays, and the switcher it played goes; so it does for another slot played.
fn opened_over(slot: Slot) -> Result<()> {
    let opens: [(&str, Step); 4] = [
        ("Start", App::toggle_start),
        ("the search", |a| a.toggle_panel(true)),
        ("a menu", |a| a.menu_at_pointer("ArasakaOS", crate::rows_of(crate::START_MENU), String::new())),
        ("another slot", |a| a.play_slot(Slot::Osd).map(drop)),
    ];
    for (what, open) in opens {
        // Start's own key closes the one played
        if slot == Slot::StartOpen && what == "Start" {
            continue;
        }
        click(slot);
        roll(CLICK_MS);
        on_app(&mut |a| open(a))?;
        roll(SETTLE_MS);
        let (switch, start) = APP.with_borrow_mut(|a| {
            a.as_mut().map_or((false, false), |a| {
                let seen = (a.switch.is_some(), a.start.shown);
                a.close_menu();
                a.close_start();
                seen
            })
        });
        if switch {
            return wrong(format!("{what} opened over {} leaves the switcher on screen", slot.name()));
        }
        if !start && matches!(what, "Start" | "the search") {
            return wrong(format!("{what} opened over {} closed by itself", slot.name()));
        }
        roll(SETTLE_MS);
    }
    Ok(())
}

/// Lets `ms` of the bench's clock pass.
fn roll(ms: f32) {
    let mut m = MSG::default();
    let mut left = ms;
    while left > 0.0 {
        // looked at, not handled: Windows takes a program that looks at no message for hung, and a watchdog may end it
        let _ = unsafe { PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE | PM_QS_PAINT) };
        let step = left.min(pace::FRAME_MS as f32);
        film::turn(std::time::Duration::from_secs_f32(step / 1000.0));
        pace::fire(&PLAYING);
        if stirred() {
            pace::fire(&STIRRING);
        }
        left -= step;
    }
}

/// Plays `slot` on the bench's desktop as the settings window's button does, and writes the first screen as the
/// compositor shows it at each moment, cropped to what the slot plays on.
pub fn shoot(mut app: App, dir: &str, slot: Slot) -> Result<()> {
    app.locked = false;
    sizes(&mut app);
    app.refresh()?;
    app.desk.paint(&app.gpu)?;
    // the desktop windows of the runs going on share an owner: one of them dying makes the showing fail
    while app.desk.windows().iter().any(|w| shown_at(w.0).is_none()) {
        app.desk.show();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    app.desk.load(false, false, host());
    app.desk.load_groups(host());
    crate::wait_ready(&mut app)?;
    // the pictures' blur may have come alone, before them
    while !app.desk.pictured() {
        std::thread::sleep(std::time::Duration::from_millis(20));
        app.desk.take(&app.gpu, false)?;
    }
    app.refresh()?;
    app.desk.fill(&app.gpu, reading())?;
    if let Some(w) = app.wins.first() {
        app.start.snapshot(&app.gpu, w.look, "")?;
    }
    for w in &app.wins {
        app.paint(w)?;
    }
    APP.with_borrow_mut(|a| *a = Some(app));
    roll(SETTLE_MS);
    name(slot, dir)?;
    let mut played = true;
    let mut before = Vec::new();
    if slot == Slot::Boot {
        // the clock's inks were chosen before the picture came
        on_app(&mut |a| a.desk.redraw(&a.gpu))?;
        before = seen()?;
    }
    if stirred() {
        click(slot);
    } else {
        on_app(&mut |a| {
            played = a.play_slot(slot)?;
            Ok(())
        })?;
    }
    if !played {
        return std::fs::write(format!(r"{dir}\nothing.txt"), "").map_err(io);
    }
    if slot == Slot::Wallpaper {
        while crate::wall::READY.lock().unwrap().is_none() {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        unsafe { SendMessageW(host(), desk::WM_WALL, None, None) };
    }
    let mut area = RECT::default();
    on_app(&mut |a| Ok(area = stage(a, slot).unwrap_or(area)))?;
    // what it takes away, moves or brings back is seen first
    if matches!(slot, Slot::MenuClose | Slot::AltMove | Slot::AltClose | Slot::ToastOut | Slot::DockReveal) {
        watch(slot, crate::SHOWN_MS as f32)?;
    }
    let screen = screens()[0].rect;
    let (w, h) = ((screen.right - screen.left) as u32, (screen.bottom - screen.top) as u32);
    let mut shots = Vec::new();
    // the idles last from a moment to a whole scene: filmed closer together at first
    let at = |i: usize| span(slot) * ((i as f32 + 0.5) / moments(slot) as f32).powf(if slot == Slot::Idle { 1.7 } else { 1.0 });
    for i in 0..moments(slot) {
        watch(slot, if i == 0 { at(0) } else { at(i) - at(i - 1) })?;
        on_app(&mut |a| {
            let r = stage(a, slot).unwrap_or(area);
            area = if area.right > area.left { RECT { left: area.left.min(r.left), top: area.top.min(r.top), right: area.right.max(r.right), bottom: area.bottom.max(r.bottom) } } else { r };
            shots.push(composed(a)?);
            Ok(())
        })?;
    }
    // some room around, for what reaches past it
    let room = 24;
    let (x0, y0) = ((area.left - screen.left - room).max(0) as usize, (area.top - screen.top - room).max(0) as usize);
    let (x1, y1) = (((area.right - screen.left + room).max(0) as usize).min(w as usize), ((area.bottom - screen.top + room).max(0) as usize).min(h as usize));
    for (i, shot) in shots.iter().enumerate() {
        let part: Vec<u8> = (y0..y1).flat_map(|y| &shot[(y * w as usize + x0) * 4..(y * w as usize + x1) * 4]).copied().collect();
        std::fs::write(format!(r"{dir}\shot{i:02}-{}x{}.raw", x1 - x0, y1 - y0), part).map_err(io)?;
    }
    if slot == Slot::Boot {
        roll(SETTLE_MS);
        // the pointer left its hover on the dock
        ends(slot, &if stirred() { seen()? } else { before })?;
    }
    if stirred() && slot != Slot::Boot {
        roll(SETTLE_MS + crate::SHOWN_MS as f32);
        ends(slot, &seen()?)?;
    }
    if stirred() && slot == Slot::Idle {
        roll(SETTLE_MS);
        idle_ends()?;
    }
    if stirred() && matches!(slot, Slot::StartOpen | Slot::AltOpen | Slot::AltMove | Slot::AltClose) {
        roll(SETTLE_MS);
        opened_over(slot)?;
    }
    Ok(())
}

/// `ms` of `slot` playing, stirred each `CLICK_MS` when it is.
fn watch(slot: Slot, ms: f32) -> Result<()> {
    thread_local!(static SINCE: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) });
    let mut left = ms;
    while stirred() && SINCE.get() + left >= CLICK_MS {
        let step = CLICK_MS - SINCE.replace(0.0);
        roll(step);
        stir(slot)?;
        left -= step;
    }
    SINCE.set(SINCE.get() + left);
    Ok(roll(left))
}

/// The choice filmed, written for its row on the contact sheet.
fn name(slot: Slot, dir: &str) -> Result<()> {
    let picked = crate::slots::of(slot).map_or("off", |p| p.variant);
    let family = winrust_common::theme::of(slot.element()).family;
    let (w, h) = (190, 48);
    APP.with_borrow(|a| {
        let Some(a) = a else { return Ok(()) };
        let line = |s: &str, size: f32| a.gpu.text(s, bar::BODY, size, arasaka_ui::DWRITE_FONT_WEIGHT_MEDIUM, 0.0);
        let (variant, usual) = (line(picked, 22.0)?, line(if slot.default_for(family) == picked { "default" } else { "" }, 14.0)?);
        let pixels = a.gpu.snapshot(w, h, |dc| {
            let ink = bar::solid(&a.gpu, arasaka_ui::rgba(0xFFFFFF, 1.0))?;
            unsafe { dc.Clear(Some(&arasaka_ui::rgba(0x26262C, 1.0))) };
            variant.draw(dc, 4.0, 0.0, &ink);
            usual.draw(dc, 4.0, variant.h, &ink);
            Ok(())
        })?;
        std::fs::write(format!(r"{dir}\label-{w}x{h}.raw"), pixels).map_err(io)
    })
}

/// The part of the screen `slot` plays on; `None` while it is not shown yet.
fn stage(a: &App, slot: Slot) -> Option<RECT> {
    let win = match slot {
        Slot::Boot | Slot::Wake | Slot::Idle | Slot::Wallpaper => return Some(screens()[0].rect),
        Slot::Focus => return None,
        Slot::WinOpen | Slot::WinClose | Slot::WinMinimize | Slot::WinMaximize => a.winfx.win,
        Slot::Gauge => return on_desk(a, "gauges"),
        Slot::HoverSweep => return on_desk(a, "rail"),
        Slot::MenuOpen | Slot::MenuClose | Slot::Rows => a.menu_win,
        Slot::StartOpen => crate::held(&crate::START),
        Slot::DockHover | Slot::DockPress | Slot::DockLaunch | Slot::DockAttention => {
            // the tile it plays on, with the room it grows and rises in
            let (hwnd, tile) = a.first_tile()?;
            let w = a.wins.iter().find(|w| w.hwnd == hwnd)?;
            let Part::Dock(d) = &w.part else { return None };
            let ((x, y), at, half) = (d.middle(tile), shown_at(hwnd)?, w.look.icon as i32);
            let (x, y) = (at.left + x as i32, at.top + y as i32);
            return Some(RECT { left: x - half, top: y - half, right: x + half, bottom: y + half / 2 });
        }
        Slot::DockReveal => {
            // where the dock rests, whatever way it comes in
            let w = a.wins.iter().find(|w| matches!(w.part, Part::Dock(_)))?;
            let (s, high, side) = (w.screen, 2 * w.look.bar_h() as i32, w.look.bar_side);
            let (x, y) = ((s.left + s.right) / 2, (s.top + s.bottom) / 2);
            let half = if bar::vertical(side) { w.surface.h } else { w.surface.w } as i32 / 2;
            return Some(match side {
                Side::Bottom => RECT { left: x - half, top: s.bottom - high, right: x + half, bottom: s.bottom },
                Side::Top => RECT { left: x - half, top: s.top, right: x + half, bottom: s.top + high },
                Side::Left => RECT { left: s.left, top: y - half, right: s.left + high, bottom: y + half },
                Side::Right => RECT { left: s.right - high, top: y - half, right: s.right, bottom: y + half },
            });
        }
        Slot::AltOpen | Slot::AltMove | Slot::AltClose => a.switch_win,
        Slot::ToastIn | Slot::ToastOut | Slot::Osd => a.osd_win,
    };
    shown_at(win)
}

fn on_desk(a: &App, widget: &str) -> Option<RECT> {
    let r = a.desk.placed().into_iter().find(|p| p.0 == widget)?.1;
    Some(RECT { left: r.left as i32, top: r.top as i32, right: r.right as i32, bottom: r.bottom as i32 })
}

fn shown_at(win: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { IsWindowVisible(win).as_bool() && GetWindowRect(win, &mut r).is_ok() && r.right - r.left > 1 }.then_some(r)
}

/// The windows filmed that show, the one in front last.
fn front_last() -> Vec<(HWND, RECT)> {
    let ours: Vec<HWND> = film::windows().into_iter().filter(|&h| shown_at(h).is_some()).collect();
    let mut order: Vec<HWND> = Vec::new();
    // the list comes short when another program closes a window meanwhile
    while !ours.iter().all(|h| order.contains(h)) {
        order.clear();
        let _ = unsafe { EnumWindows(Some(push), LPARAM((&raw mut order) as isize)) };
    }
    order.into_iter().rev().filter(|h| ours.contains(h)).filter_map(|h| Some((h, shown_at(h)?))).collect()
}

unsafe extern "system" fn push(h: HWND, lp: LPARAM) -> BOOL {
    unsafe { (*(lp.0 as *mut Vec<HWND>)).push(h) };
    BOOL(1)
}

const SOAK_CYCLES: usize = 30;
pub const T_SOAK: usize = 60;
/// Between two steps of the cycle: an opening or a closing has played out.
const SOAK_STEP_MS: u32 = 400;
/// Between two start-ups measured: the shell is still again and has let its memory go, which `Gpu::settle` does in two times ten seconds.
const START_STEP_MS: u32 = 25000;

/// `--soak <file> <n> starts` measures the start-ups instead, one a step.
fn starts() -> bool {
    apart("--soak").is_some_and(|a| a.get(2).is_some_and(|s| s == "starts"))
}

/// `--soak <file> <n> real` measures what each window motion costs a frame when it plays on a window's own pixels.
fn real() -> bool {
    apart("--soak").is_some_and(|a| a.get(2).is_some_and(|s| s == "real"))
}

/// Each window motion played on the pixels of a window of the bench's own, cloaked: the live pictures it takes, the
/// time each frame takes the shell to place them, and the frames the compositor showed late.
fn real_cost(app: &mut App, file: &str) -> Result<()> {
    use windows::{Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW, WS_VISIBLE}, core::w};
    let r = window();
    let h = unsafe { CreateWindowExW(WINDOW_EX_STYLE::default(), w!("Static"), w!("Bench"), WS_OVERLAPPEDWINDOW | WS_VISIBLE, r.left, r.top, r.right - r.left, r.bottom - r.top, None, None, None, None)? };
    let s = screens()[0].rect;
    let tile = RECT { left: (s.left + s.right) / 2 - 24, top: s.bottom - 48, right: (s.left + s.right) / 2 + 24, bottom: s.bottom };
    let mut said = String::from("slot\tvariant\tpictures\tframes\tms each\tms at most\tlate\n");
    for slot in [Slot::WinOpen, Slot::WinClose, Slot::WinMinimize, Slot::WinMaximize] {
        for &v in slot.variants().iter().filter(|v| **v != "random") {
            set_look(&format!("anim.{}", slot.name()), &format!(":{v}:"))?;
            let way = match slot {
                Slot::WinOpen => frames::Way::Open(r),
                Slot::WinClose => frames::Way::Close(r),
                Slot::WinMinimize => frames::Way::Minimize(r, tile),
                _ => frames::Way::Maximize(r, s),
            };
            if app.winfx.play_real(&app.gpu, way, h, 1.0, 0)?.is_none() {
                continue;
            }
            let (mut frames, mut sum, mut worst, mut late) = (0u32, 0.0f32, 0.0f32, 0);
            let mut last = std::time::Instant::now();
            loop {
                let t = std::time::Instant::now();
                let on = app.winfx.fly();
                let ms = t.elapsed().as_secs_f32() * 1000.0;
                (frames, sum, worst) = (frames + 1, sum + ms, worst.max(ms));
                if !on {
                    break;
                }
                arasaka_ui::wait_frame();
                late += u32::from(last.elapsed().as_secs_f32() * 1000.0 > 1.5 * pace::FRAME_MS as f32);
                last = std::time::Instant::now();
            }
            said += &format!("{}\t{v}\t{}\t{frames}\t{:.3}\t{worst:.3}\t{late}\n", slot.name(), app.winfx.pictures(), sum / frames.max(1) as f32);
            app.winfx.settle();
            app.winfx.hide(&app.gpu)?;
        }
    }
    unsafe {
        let _ = DestroyWindow(h);
        PostQuitMessage(0);
    }
    std::fs::write(file, said).map_err(crate::io)
}

pub fn soak_step() -> u32 {
    if starts() { START_STEP_MS } else { SOAK_STEP_MS }
}

/// Every window this thread makes is cloaked and refused the activation and the focus.
pub fn hide_windows() {
    unsafe {
        let _ = SetWindowsHookExW(WH_CBT, Some(cbt), None, GetCurrentThreadId());
        let _ = SetWindowsHookExW(WH_CALLWNDPROCRET, Some(created), None, GetCurrentThreadId());
    }
}

unsafe extern "system" fn cbt(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if matches!(code as u32, HCBT_ACTIVATE | HCBT_SETFOCUS) {
        return LRESULT(1);
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

// cloaked once made: the compositor does not know of a window yet when the CBT hook hears of its creation
unsafe extern "system" fn created(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let m = &*(lp.0 as *const CWPRETSTRUCT);
        if m.message == WM_CREATE {
            let on = BOOL(1);
            let _ = DwmSetWindowAttribute(m.hwnd, DWMWA_CLOAK, (&raw const on).cast(), size_of::<BOOL>() as u32);
        }
        CallNextHookEx(None, code, wp, lp)
    }
}

type Step = fn(&mut App) -> Result<()>;

/// One cycle: a new wallpaper; a new palette taken live; Start, the search, a menu, Alt+Tab, two status bar panels,
/// each opened then closed; the rail scrolled down and back; the screens going dark and back. The wallpaper's change
/// is long over when the cycle ends.
const CYCLE: [Step; 18] = [
    |a| Ok(a.desk.load(true, true, crate::host())),
    |_| restyle(),
    App::toggle_start,
    App::toggle_start,
    |a| a.toggle_panel(true),
    |a| a.toggle_panel(true),
    |a| a.menu_at_pointer("ArasakaOS", crate::rows_of(crate::START_MENU), String::new()),
    |a| Ok(a.close_menu()),
    |a| a.alt_tab(false),
    |a| a.alt_done(crate::keys::CANCEL),
    |a| panel(a, bar::TrayAction::Clock),
    |a| panel(a, bar::TrayAction::Clock),
    |a| panel(a, bar::TrayAction::Volume),
    |a| panel(a, bar::TrayAction::Volume),
    |a| rail(a, true),
    |a| rail(a, false),
    |a| Ok(a.set_asleep(None, Some(true))),
    |a| Ok(a.set_asleep(None, Some(false))),
];

fn panel(app: &mut App, action: bar::TrayAction) -> Result<()> {
    let tray = app.wins.iter().find(|w| matches!(w.part, crate::Part::Tray(_)) && !w.look.second).map(|w| w.hwnd);
    tray.map_or(Ok(()), |t| app.tray_click(t, action))
}

fn rail(app: &mut App, down: bool) -> Result<()> {
    let Some((hwnd, x, y)) = app.desk.rail_point() else { return Ok(()) };
    for _ in 0..3 {
        app.desk.wheel(&app.gpu, hwnd, x, y, down)?;
    }
    Ok(())
}

/// Another palette.
fn restyle() -> Result<()> {
    static FLIP: AtomicBool = AtomicBool::new(false);
    set_look("palette", if FLIP.fetch_xor(true, Relaxed) { "nightcity" } else { "trauma" })
}

/// `key` in look.txt, taken as the settings window's broadcast is, without the broadcast.
fn set_look(key: &str, value: &str) -> Result<()> {
    let file = std::path::Path::new(&std::env::var_os("ProgramData").unwrap_or_default()).join(r"WinRust\look.txt");
    let kept: String = std::fs::read_to_string(&file).unwrap_or_default().lines().filter(|l| !l.starts_with(&format!("{key}="))).map(|l| format!("{l}\n")).collect();
    std::fs::write(&file, format!("{kept}{key}={value}\n")).map_err(crate::io)?;
    winrust_common::style::reload();
    crate::restyle(crate::host());
    Ok(())
}

static STEP: AtomicUsize = AtomicUsize::new(0);

/// The next step; after the last cycle, the memory written and the loop ended.
pub fn soak_tick(app: &mut App) -> Result<()> {
    let Some((file, cycles)) = soak() else { return Ok(()) };
    let step = STEP.fetch_add(1, Relaxed);
    if starts() {
        return start_cost(app, &file, step);
    }
    if real() {
        return real_cost(app, &file);
    }
    if step == 0 {
        std::fs::write(&file, format!("cycle\tprivate MB\tworking set MB\tGPU MB\tthreads\thandles\tGDI\tUSER\tshown\n0\t{}\n", memory(&app.gpu))).map_err(crate::io)?;
    }
    CYCLE[step % CYCLE.len()](app)?;
    if (step + 1) % CYCLE.len() == 0 {
        let n = (step + 1) / CYCLE.len();
        let mut f = std::fs::OpenOptions::new().append(true).open(&file).map_err(crate::io)?;
        std::io::Write::write_all(&mut f, format!("{n}\t{}\n", memory(&app.gpu)).as_bytes()).map_err(crate::io)?;
        if n >= cycles {
            unsafe { PostQuitMessage(0) };
        }
    }
    Ok(())
}

/// What each scene over the whole screen costs, start-ups, idles and changes of picture, played in real time on the
/// graphics card in cloaked windows: the memory before, at its highest, then once still, an idle still asleep, with the
/// processor's time, the pictures drawn and the timers still on the beat over the wait since it ended.
fn start_cost(app: &mut App, file: &str, step: usize) -> Result<()> {
    static SPENT: AtomicUsize = AtomicUsize::new(0);
    static PAINTED: AtomicUsize = AtomicUsize::new(0);
    let scenes: Vec<(Slot, &str)> = [Slot::Boot, Slot::Idle, Slot::Wallpaper, Slot::WinOpen, Slot::WinClose, Slot::WinMinimize, Slot::WinMaximize].iter().flat_map(|s| s.variants().iter().map(move |v| (*s, *v))).filter(|s| s.1 != "random").collect();
    let mut said = String::new();
    let idle = (cpu_ms() - SPENT.load(Relaxed)) as f32 * 1000.0 / START_STEP_MS as f32;
    if step == 0 {
        said += "scene\twhen\tprivate MB\tworking set MB\tGPU MB\tthreads\thandles\tGDI\tUSER\tshown\tnote\n";
    }
    let was = if step > 1 { scenes[step - 2].1 } else { "none" };
    if step > 0 {
        let beats = [desk::T_MOTION, crate::T_ANIM].iter().filter(|&&t| pace::beats(t)).count();
        said += &format!("{was}\tstill\t{}\t{idle:.1} ms of processor a second, {} pictures drawn, {beats} timers on the beat, left {}\n", memory(&app.gpu), arasaka_ui::paints() - PAINTED.load(Relaxed), app.desk.starting());
    }
    if let Some(&(slot, v)) = step.checked_sub(1).and_then(|k| scenes.get(k)) {
        set_look(&format!("anim.{}", slot.name()), &format!(":{v}:"))?;
        // whatever covers the user's screens, or their lock: the desktop shows, and all of it draws
        app.set_asleep(Some(false), Some(false));
        app.set_idle(false)?;
        app.covers.iter_mut().for_each(|c| c.state = apps::Cover::Free);
        app.desk.place(&app.gpu, &[])?;
        app.desk.set_busy(&app.gpu, Vec::new(), false)?;
        if slot == Slot::Idle {
            // it stays asleep through the wait, where the settings' play would wake it
            app.set_idle(true)?;
        } else {
            app.play_slot(slot)?;
        }
        if slot == Slot::Wallpaper {
            while crate::wall::READY.lock().unwrap().is_none() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            app.desk.take(&app.gpu, true)?;
        }
        let (since, ms) = (std::time::Instant::now(), crate::slots::of(slot).map_or(0.0, |p| p.ms));
        let mut on = true;
        let (mut frames, mut sum, mut worst, mut late, mut top) = (0u32, 0.0f32, 0.0f32, 0, (0.0, String::new()));
        let mut last = std::time::Instant::now();
        while on {
            let t = std::time::Instant::now();
            on = match slot {
                Slot::Wallpaper => app.desk.wipe_tick(&app.gpu)?.is_some(),
                _ => {
                    app.desk.motion_tick(&app.gpu)?;
                    if slot == Slot::Boot { app.desk.starting() } else { since.elapsed().as_secs_f32() * 1000.0 < ms }
                }
            };
            let ms = t.elapsed().as_secs_f32() * 1000.0;
            (frames, sum, worst) = (frames + 1, sum + ms, worst.max(ms));
            if frames % 6 == 0 {
                let m = memory(&app.gpu);
                let total = m.split('\t').filter_map(|v| v.parse::<f32>().ok()).next().unwrap_or(0.0) + app.gpu.video_memory() as f32 / 1048576.0;
                if total > top.0 {
                    top = (total, m);
                }
            }
            arasaka_ui::wait_frame();
            // two frames of the compositor in one
            late += u32::from(last.elapsed().as_secs_f32() * 1000.0 > 1.5 * pace::FRAME_MS as f32);
            last = std::time::Instant::now();
        }
        said += &format!("{v}\tplaying\t{}\t{frames} frames, {:.2} ms each, {worst:.2} at most, {late} late\n", top.1, sum / frames.max(1) as f32);
        crate::arm_motion(&app.desk);
        // the wait starts once it ended
        unsafe { SetTimer(Some(crate::host()), T_SOAK, START_STEP_MS, None) };
    } else if step > scenes.len() {
        unsafe { PostQuitMessage(0) };
    }
    SPENT.store(cpu_ms(), Relaxed);
    PAINTED.store(arasaka_ui::paints(), Relaxed);
    let mut f = std::fs::OpenOptions::new().append(true).create(true).open(file).map_err(crate::io)?;
    std::io::Write::write_all(&mut f, said.as_bytes()).map_err(crate::io)
}

/// The processor's time the process has taken, ms.
fn cpu_ms() -> usize {
    let mut t = [FILETIME::default(); 4];
    let [a, b, kernel, user] = &mut t;
    let _ = unsafe { GetProcessTimes(GetCurrentProcess(), a, b, kernel, user) };
    [kernel, user].iter().map(|f| ((u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime)) / 10_000) as usize).sum()
}

/// The process's private bytes, working set and dedicated video memory, its threads, handles and GDI and USER objects,
/// and its windows a user could see: none while soaking.
fn memory(gpu: &arasaka_ui::Gpu) -> String {
    unsafe {
        let me = GetCurrentProcess();
        let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
        let _ = K32GetProcessMemoryInfo(me, (&raw mut m).cast(), size_of_val(&m) as u32);
        let mut handles = 0;
        let _ = GetProcessHandleCount(me, &mut handles);
        let pid = GetCurrentProcessId();
        let mut threads = 0;
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) {
            let mut t = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
            let mut more = Thread32First(snap, &mut t).is_ok();
            while more {
                threads += u32::from(t.th32OwnerProcessID == pid);
                more = Thread32Next(snap, &mut t).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        let mut shown = 0usize;
        let _ = EnumWindows(Some(count_shown), LPARAM((&raw mut shown) as isize));
        let mb = |b: usize| b as f64 / 1048576.0;
        format!(
            "{:.1}\t{:.1}\t{:.1}\t{threads}\t{handles}\t{}\t{}\t{shown}",
            mb(m.PrivateUsage),
            mb(m.WorkingSetSize),
            mb(gpu.video_memory() as usize),
            GetGuiResources(me, GR_GDIOBJECTS),
            GetGuiResources(me, GR_USEROBJECTS)
        )
    }
}

unsafe extern "system" fn count_shown(h: HWND, lp: LPARAM) -> BOOL {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        if pid == GetCurrentProcessId() && IsWindowVisible(h).as_bool() && cloaked == 0 {
            *(lp.0 as *mut usize) += 1;
        }
    }
    BOOL(1)
}
