//! Taskbar placement, sizing, opacity, auto-hide, and Alt+Tab monitor preferences.
use super::{Cached, all, bar_style, broadcast, read_file, save, windows_looks, write_file};
use std::io;

pub const OPACITIES: [u8; 6] = [100, 85, 70, 55, 40, 0];
pub const ICON_SIZES: [u8; 6] = [50, 60, 70, 80, 90, 100];
pub const SIDES: [Side; 4] = [Side::Bottom, Side::Top, Side::Left, Side::Right];
pub const AUTOHIDES: [AutoHide; 3] = [AutoHide::Off, AutoHide::Smart, AutoHide::Always];

/// The bar hides when the pointer is away and comes back at the screen edge: never, only while the window in front
/// is in its way, or always (#458). autohide.txt holds 0, 2 or 1.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AutoHide {
    Off,
    Always,
    Smart,
}

static HIDE: Cached = Cached::new();

pub fn autohide_mode() -> AutoHide {
    match HIDE.get(|| read_file("autohide.txt").and_then(|s| s.trim().parse().ok()).unwrap_or(0)) {
        1 => AutoHide::Always,
        2 => AutoHide::Smart,
        _ => AutoHide::Off,
    }
}

/// The bar may hide, so it reserves no strip of the screen.
pub fn autohide() -> bool {
    autohide_mode() != AutoHide::Off
}

/// How long a bar stays once the pointer has left it, in ms: the `chosen` time, or without one (0) longer for a bar that
/// always hides than for one called back over an app.
pub fn hide_delay(chosen: u32, autohide: bool) -> u32 {
    match (chosen, autohide) {
        (0, true) => 2000,
        (0, false) => 1500,
        (ms, _) => ms,
    }
}

pub fn set_autohide_mode(m: AutoHide) -> io::Result<()> {
    HIDE.set(m as u8);
    save("autohide.txt", &(m as u8).to_string())
}

static FLOATING: Cached = Cached::new();

/// Whether non-Dock bars use the floating appearance.
pub fn floating() -> bool {
    FLOATING.flag("floating.txt", || false)
}

pub fn set_floating(on: bool) -> io::Result<()> {
    FLOATING.set_flag("floating.txt", on)
}

static LEFT: Cached = Cached::new();

/// Start and the pinned apps sit at the bar's left end, like Windows 10 (off unless the file says 1).
pub fn align_left() -> bool {
    // the Windows 7 styles always run from the left corner
    bar_style().is_win7() || LEFT.flag("align-left.txt", || false)
}

pub fn set_align_left(on: bool) -> io::Result<()> {
    LEFT.set_flag("align-left.txt", on)
}

static TRAY_ALL: Cached = Cached::new();

/// Every tray icon sits on the bar, none behind the arrow. Without a choice of ours: Windows 10's "Always show all icons"
/// (Windows 11 dropped that switch; its per-icon choices seed the bar instead, see topbar's tray.rs).
pub fn tray_all() -> bool {
    TRAY_ALL.flag("tray-all.txt", || !crate::win11() && crate::reg::get_dword(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer", "EnableAutoTray") == Some(0))
}

pub fn set_tray_all(on: bool) -> io::Result<()> {
    TRAY_ALL.set_flag("tray-all.txt", on)
}

static START_LEFT: Cached = Cached::new();

/// Start (Windows) button sits at the bar's far left end next to the gear, even when app buttons stay centered.
pub fn start_left() -> bool {
    bar_style().is_win7() || START_LEFT.flag("start-left.txt", || false)
}

pub fn set_start_left(on: bool) -> io::Result<()> {
    START_LEFT.set_flag("start-left.txt", on)
}

/// Which screen edge the topbar sits on.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Side {
    Bottom,
    Top,
    Left,
    Right,
}

impl Side {
    pub fn parse(s: &str) -> Side {
        match s.trim().to_ascii_lowercase().as_str() {
            "top" => Side::Top,
            "left" => Side::Left,
            "right" => Side::Right,
            _ => Side::Bottom,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Side::Bottom => "bottom",
            Side::Top => "top",
            Side::Left => "left",
            Side::Right => "right",
        }
    }
}

/// The tiling style draws its bar at the top although the side says bottom.
pub fn tiling_top() -> bool {
    bar_style() == super::Style::Tiling && side() == Side::Bottom
}

/// The bar's edge: look.txt's `layout.bar`.
pub fn side() -> Side {
    crate::theme::layout().bar
}

pub fn set_side(s: Side) -> io::Result<()> {
    crate::theme::set("layout.bar", Some(s.name()))
}

static OPACITY: Cached = Cached::new();

/// How opaque the topbar's background is, percent (0..=100; 0 = only the icons and texts show).
pub fn bar_opacity() -> u8 {
    if let Some(o) = windows_looks::active_with(|l| l.opacity) {
        return o;
    }
    OPACITY.get(|| read_file("bar-opacity.txt").and_then(|s| s.trim().parse::<u8>().ok()).map_or(100, |v| v.min(100)))
}

pub fn set_bar_opacity(v: u8) -> io::Result<()> {
    let v = v.min(100);
    write_file("bar-opacity.txt", &v.to_string())?;
    windows_looks::clear(); // a manual change ends "Follow Windows"
    OPACITY.set(v);
    broadcast();
    Ok(())
}

static SIZE: Cached = Cached::new();

/// The largest size class: 0 small, 1 normal, 2 large, 3 very small.
pub const SIZE_MAX: u8 = 3;

fn read_size(name: &str) -> Option<u8> {
    read_file(name).and_then(|s| s.trim().parse::<u8>().ok()).filter(|v| *v <= SIZE_MAX)
}

/// Height class of the topbar: 0 small, 1 normal (default), 2 large, 3 very small (added last, so a saved size keeps its
/// meaning).
pub fn bar_size() -> u8 {
    SIZE.get(|| read_size("bar-size.txt").unwrap_or(1))
}

/// The bar sizes in the order the settings list them, smallest first.
pub const BAR_SIZES: [u8; 4] = [3, 0, 1, 2];

pub fn set_bar_size(v: u8) -> io::Result<()> {
    SIZE.set(v.min(SIZE_MAX));
    save("bar-size.txt", &v.min(SIZE_MAX).to_string())
}

/// One of ArasakaOS's bar choices, %ProgramData%\WinRust\<name>.txt: 0, the default, to `max`. Read when asked:
/// arasaka-shell reads them once at its start.
pub fn choice(name: &str, max: u8) -> u8 {
    read_file(&format!("{name}.txt")).and_then(|s| s.trim().parse::<u8>().ok()).filter(|v| *v <= max).unwrap_or(0)
}

pub fn set_choice(name: &str, v: u8) -> io::Result<()> {
    save(&format!("{name}.txt"), &v.to_string())
}

static ICON_SIZE: Cached = Cached::new();

pub(super) fn valid_icon_size(v: u8) -> Option<u8> {
    (50..=100).contains(&v).then_some(v).filter(|v| v % 10 == 0)
}

/// Icon size as a percentage of the original, 60 by default.
pub fn icon_size() -> u8 {
    ICON_SIZE.get(|| read_file("icon-size.txt").and_then(|s| s.trim().parse::<u8>().ok()).and_then(valid_icon_size).unwrap_or(60))
}

pub fn set_icon_size(v: u8) -> io::Result<()> {
    let v = valid_icon_size(v).unwrap_or(60);
    ICON_SIZE.set(v);
    save("icon-size.txt", &v.to_string())
}

static MON: Cached = Cached::new();

/// Alt+Tab lists only the windows of the monitor the active window is on (off unless the file says 1).
pub fn alttab_per_monitor() -> bool {
    MON.flag("alttab-monitor.txt", || false)
}

pub fn set_alttab_per_monitor(on: bool) -> io::Result<()> {
    MON.set_flag("alttab-monitor.txt", on)
}

/// The bar's own files, back to how a fresh install has them.
pub(super) fn reset_bar() -> io::Result<()> {
    TRAY_ALL.clear("tray-all.txt");
    all([
        set_side(Side::Bottom),
        set_bar_size(1),
        set_icon_size(60),
        set_autohide_mode(AutoHide::Off),
        set_floating(false),
        set_align_left(false),
        set_start_left(false),
        set_alttab_per_monitor(false),
    ])
}
