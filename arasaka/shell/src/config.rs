//! The user's settings, all in `%LOCALAPPDATA%\ArasakaOS-Data`: `theme.json` (bar sizes, animations), `dock.txt` (pinned apps,
//! one `Name|Target|Process` per line), the app groups in `Apps`, the desktop buttons in `Actions`, the wallpapers.
use std::path::PathBuf;
use winrust_common::theme::Slot;

pub use winrust_common::arasaka::{dir, read_for_change, write_whole};

/// How long the pointer rests on the bottom edge of a covered screen before its bar comes back over the app.
pub fn reveal_ms() -> u64 {
    winrust_common::theme::setup().anim.reveal_delay_ms as u64
}

/// One of WinRust's bar settings, `%APPDATA%\topbar-<name>.txt`, which its settings window writes: 0 when unset.
/// Read once, then again only after something in `%APPDATA%` changed: some are asked every few seconds.
pub fn bar_opt(name: &'static str) -> u32 {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    static READ: std::sync::Mutex<Option<std::collections::HashMap<&'static str, u32>>> = std::sync::Mutex::new(None);
    static STALE: AtomicBool = AtomicBool::new(true);
    static WATCH: std::sync::Once = std::sync::Once::new();
    fn appdata() -> PathBuf {
        winrust_common::env_dir("APPDATA").unwrap_or_default()
    }
    WATCH.call_once(|| watch(appdata, || STALE.store(true, Relaxed)));
    let mut read = READ.lock().unwrap();
    if STALE.swap(false, Relaxed) {
        *read = None;
    }
    *read.get_or_insert_with(Default::default).entry(name).or_insert_with(|| {
        std::fs::read_to_string(appdata().join(format!("topbar-{name}.txt"))).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0)
    })
}

/// The range in minutes between two wallpaper draws, `"wallMinutes": [10, 20]` in theme.json.
pub fn wall_minutes() -> (u32, u32) {
    let json = theme();
    let range = json.find("\"wallMinutes\"").and_then(|i| {
        let rest = &json[i..];
        let list = &rest[rest.find('[')? + 1..rest.find(']')?];
        let mut n = list.split(',').filter_map(|s| s.trim().parse::<u32>().ok());
        Some((n.next()?, n.next()?))
    });
    range.filter(|&(a, b)| a > 0 && a <= b).unwrap_or((10, 20))
}

pub use winrust_common::arasaka::section;

/// The number set for `key` in `text`, theme.json or one of its sections.
pub fn number(text: &str, key: &str) -> Option<f32> {
    winrust_common::arasaka::value(text, key)?.parse().ok()
}

pub fn flag(text: &str, key: &str) -> Option<bool> {
    winrust_common::arasaka::value(text, key)?.parse().ok()
}

/// The widgets' glitch in theme.json (`"animations": { "glitchStyle": "tear" }`), the first the default.
const GLITCHES: [&str; 3] = ["split", "tear", "letters"];

struct Theme {
    json: std::sync::Arc<str>,
    glitch: &'static str,
}

/// Set when something in the settings folder changes: theme.json is read again on the next ask, not on every frame,
/// and dock.txt on the next clock tick.
static STALE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static PINS_STALE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WATCH: std::sync::Once = std::sync::Once::new();

fn watch_settings() {
    use std::sync::atomic::Ordering::Relaxed;
    watch(dir, || {
        STALE.store(true, Relaxed);
        PINS_STALE.store(true, Relaxed);
    });
}

/// Has the language read again when it changes, and only then.
pub fn watch_lang() {
    watch(winrust_common::lang_dir, || {
        winrust_common::reload_lang();
        winrust_common::lang_told();
    });
}

/// How long a watched folder that went is left alone before it is looked for again.
pub const GONE: std::time::Duration = std::time::Duration::from_secs(5);

/// Calls `changed` on every change in `folder`, and once at the start; tries again every few seconds while it is
/// missing.
fn watch(folder: fn() -> PathBuf, changed: fn()) {
    use windows::Win32::{
        Storage::FileSystem::{FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification},
        System::Threading::{INFINITE, WaitForSingleObject},
    };
    std::thread::spawn(move || loop {
        let dir = windows::core::HSTRING::from(folder().as_os_str());
        match unsafe { FindFirstChangeNotificationW(&dir, false, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE) } {
            Ok(change) => {
                changed();
                while unsafe { WaitForSingleObject(change, INFINITE) }.0 == 0 {
                    changed();
                    if unsafe { FindNextChangeNotification(change) }.is_err() {
                        break;
                    }
                }
                let _ = unsafe { FindCloseChangeNotification(change) };
            }
            Err(_) => changed(),
        }
        std::thread::sleep(GONE);
    });
}

/// theme.json, read again only after it changed: the animations ask on every frame they draw.
fn cached<T>(f: impl FnOnce(&Theme) -> T) -> T {
    static CACHE: std::sync::Mutex<Option<Theme>> = std::sync::Mutex::new(None);
    WATCH.call_once(watch_settings);
    let mut c = CACHE.lock().unwrap();
    if STALE.swap(false, std::sync::atomic::Ordering::Relaxed) || c.is_none() {
        let json: std::sync::Arc<str> = std::fs::read_to_string(dir().join("theme.json")).unwrap_or_default().into();
        let glitch = style_in(&json, "glitchStyle", &GLITCHES);
        *c = Some(Theme { json, glitch });
    }
    f(c.as_ref().unwrap())
}

pub fn theme() -> std::sync::Arc<str> {
    cached(|t| t.json.clone())
}

/// The value of `key` in the animations section when it is one of `names`, else the first of them.
fn style_in(json: &str, key: &str, names: &[&'static str]) -> &'static str {
    let set = winrust_common::arasaka::value(section(json, "animations"), key);
    names.iter().copied().find(|n| set.is_some_and(|v| v.trim_matches('"') == *n)).unwrap_or(names[0])
}

/// The widgets' glitch: an effect rather than a slot, it stays in theme.json.
pub fn glitch_style() -> &'static str {
    cached(|t| t.glitch)
}

/// The wallpaper transition look.txt picks.
pub fn wipe_style() -> &'static str {
    wallpaper(crate::slots::of(Slot::Wallpaper).map_or("", |p| p.variant))
}

/// A wallpaper variant as one of `wipe::STYLES`, the band when it is none of them.
fn wallpaper(variant: &str) -> &'static str {
    crate::wipe::STYLES.into_iter().find(|s| *s == variant).unwrap_or(crate::wipe::STYLES[0])
}

/// Whether an animation plays, by its old theme.json name. Those that became slots follow look.txt; the desktop's
/// effects (`fx`, `neon`, `glitch`...) stay theme.json toggles, off with Windows' animations unless look.txt says
/// not to follow them.
pub fn animation(name: &str) -> bool {
    let slot = match name {
        "boot" => return !RESTARTED.load(std::sync::atomic::Ordering::Relaxed) && crate::slots::of(Slot::Boot).is_some(),
        "menu" => Slot::MenuOpen,
        "gauge" => Slot::Gauge,
        "wipe" => Slot::Wallpaper,
        "idle" => Slot::Wake,
        _ => return effects() && flag(section(&theme(), "animations"), name).unwrap_or(true),
    };
    crate::slots::of(slot).is_some()
}

/// The desktop's effects may run: Windows' animations are on, or look.txt does not follow them.
fn effects() -> bool {
    winrust_common::theme::windows_animations() || !winrust_common::theme::setup().anim.follow_windows
}

/// Puts look.txt's motion settings where code that reads no settings finds them: whether the ui crate's motions run.
pub fn take_motions() {
    arasaka_ui::set_animate(effects());
}

/// Reads Windows' animation effects again, for the settings and for the motions the compositor runs.
pub fn system_animations_changed() {
    winrust_common::theme::windows_animations_changed();
    take_motions();
}

/// A desktop widget, or a part of one, turned on in theme.json (`"widgets": { "rail": false }`); on when not listed.
pub fn widget(name: &str) -> bool {
    flag(section(&theme(), "widgets"), name).unwrap_or(true)
}

/// A widget setting by its theme.json name (`"widgets": { "clockStyle": "compact" }`); places and spacings come from
/// the look's layout.
fn widget_value(key: &str) -> Option<String> {
    winrust_common::theme::widget_value(key).or_else(|| winrust_common::arasaka::value(section(&theme(), "widgets"), key).map(|v| v.trim_matches('"').to_string()))
}

/// Whether a widget's look or place is set to `style`.
pub fn widget_style(key: &str, style: &str) -> bool {
    widget_value(key).is_some_and(|v| v == style)
}

/// A widget spacing against the theme's: 1 when unset.
pub fn widget_factor(key: &str) -> f32 {
    widget_value(key).and_then(|v| v.parse().ok()).unwrap_or(1.0)
}

/// The widget settings the desktop lays out again when they change; any other one needs a new start.
const LIVE_WIDGETS: [&str; 13] = ["edgeDistance", "gap", "actionsGap", "clock", "clockAt", "clockStyle", "gaugeStyle", "actions", "actionStyle", "actionsAt", "playerAt", "playerStyle", "railEnds"];

/// theme.json's widget settings in two: those that need a new start, and those laid out live.
pub fn widget_settings(json: &str) -> (String, String) {
    let mut rest: String = section(json, "widgets").chars().filter(|c| !c.is_whitespace()).collect();
    let live = LIVE_WIDGETS.map(|k| winrust_common::arasaka::value(&rest, k).unwrap_or_default().to_string()).join(",");
    for k in LIVE_WIDGETS {
        let Some(at) = rest.find(&format!("\"{k}\":")) else { continue };
        let Some(v) = winrust_common::arasaka::value(&rest[at..], k).map(str::len) else { continue };
        let end = at + k.len() + 3 + v;
        let (a, b) = if rest[end..].starts_with(',') { (at, end + 1) } else { (at.saturating_sub(rest[..at].ends_with(',') as usize), end) };
        rest.replace_range(a..b, "");
    }
    (rest, live)
}

/// Started again by the shell itself (a setting changed, the graphics device was lost): no boot sequence, the desktop
/// comes back as it was.
pub static RESTARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The argument that tells it.
pub const RESTART_ARG: &str = "--again";
/// With it, the card went again while the shell started: the processor draws.
pub const SOFT_ARG: &str = "--soft";

/// How often the widgets glitch, `"glitchIntensity"` in theme.json.
pub fn glitch_intensity() -> f32 {
    number(&theme(), "glitchIntensity").unwrap_or(1.0)
}

#[derive(PartialEq)]
pub struct Pin {
    pub name: String,
    pub target: String,
    pub process: String,
}

/// Whether the settings folder changed since the last ask: the file manager pins apps by writing `dock.txt`.
pub fn pins_stale() -> bool {
    WATCH.call_once(watch_settings);
    PINS_STALE.swap(false, std::sync::atomic::Ordering::Relaxed)
}

pub fn pins() -> Vec<Pin> {
    std::fs::read_to_string(dir().join("dock.txt"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut f = l.split('|').map(str::trim);
            let (name, target, process) = (f.next()?, f.next()?, f.next().unwrap_or(""));
            (!name.is_empty() && !target.is_empty()).then(|| Pin { name: name.into(), target: target.into(), process: process.into() })
        })
        .collect()
}

fn save_pins(text: &str) -> std::io::Result<()> {
    write_whole(&dir().join("dock.txt"), text)
}

/// A Store app is pinned by its AppUserModelID: its program path carries its version and goes away with the next update.
pub fn add_pin(name: &str, target: &str, process: &str) -> std::io::Result<()> {
    let mut text = read_for_change(&dir().join("dock.txt"))?;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push_str("\r\n");
    }
    text.push_str(&format!("{}|{target}|{process}\r\n", name.replace('|', " ")));
    save_pins(&text)
}

pub fn remove_pin(target: &str) -> std::io::Result<()> {
    save_pins(&without(&read_for_change(&dir().join("dock.txt"))?, target))
}

pub fn reorder(targets: &[String]) -> std::io::Result<()> {
    save_pins(&reordered(&read_for_change(&dir().join("dock.txt"))?, targets))
}

/// The pin list with the pins of `targets` first, in that order; the other lines follow as written.
fn reordered(text: &str, targets: &[String]) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let target_of = |l: &str| l.split('|').nth(1).map(str::trim).map(str::to_string);
    let mut used = vec![false; lines.len()];
    let mut out = Vec::new();
    for t in targets {
        if let Some(k) = (0..lines.len()).find(|&k| !used[k] && target_of(lines[k]).as_ref() == Some(t)) {
            used[k] = true;
            out.push(lines[k]);
        }
    }
    out.extend(lines.iter().enumerate().filter(|(k, _)| !used[*k]).map(|(_, l)| *l));
    out.iter().map(|l| format!("{l}\r\n")).collect()
}

/// The pin list without the first line pointing at `target`; the other lines are kept as written.
fn without(text: &str, target: &str) -> String {
    let mut gone = false;
    text.split_inclusive('\n')
        .filter(|l| {
            let hit = !gone && l.split('|').nth(1).map(str::trim) == Some(target);
            gone |= hit;
            !hit
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn reordered_moves_pins_and_keeps_the_rest() {
        let text = "A|a.exe|a\r\nB|b.exe|b\r\n# note\r\nC|c.exe|c\r\n";
        let order = ["c.exe".to_string(), "a.exe".to_string(), "b.exe".to_string()];
        assert_eq!(super::reordered(text, &order), "C|c.exe|c\r\nA|a.exe|a\r\nB|b.exe|b\r\n# note\r\n");
    }

    #[test]
    fn without_removes_one_pin() {
        let text = "A|x.exe|a\r\nB|y.exe|b\r\nC|y.exe|c\r\n";
        assert_eq!(super::without(text, "y.exe"), "A|x.exe|a\r\nC|y.exe|c\r\n");
        assert_eq!(super::without(text, "z.exe"), text);
    }

    #[test]
    fn rules_are_read_from_their_own_sections() {
        let json = r#"{ "animations": { "boot": true, "idle": false }, "idle": { "mode": "desk", "seconds": 120, "blockGameOpen": false } }"#;
        assert_eq!(super::flag(super::section(json, "animations"), "idle"), Some(false));
        let idle = super::section(json, "idle");
        assert_eq!(super::number(idle, "seconds"), Some(120.0));
        assert_eq!(super::flag(idle, "blockGameOpen"), Some(false));
        assert_eq!(super::flag(idle, "blockVideoVisible"), None);
    }

    #[test]
    fn a_key_written_as_a_value_elsewhere_is_still_found() {
        let json = r#"{ "animations": {"menuStyle": "wipe", "wipe": false} }"#;
        assert_eq!(super::flag(super::section(json, "animations"), "wipe"), Some(false));
    }

    #[test]
    fn a_wallpaper_variant_plays_its_own_transition_or_the_band() {
        assert_eq!(super::wallpaper("crt"), "crt");
        assert_eq!(super::wallpaper("edge"), "edge");
        assert_eq!(super::wallpaper(""), "band");
    }

    #[test]
    fn a_style_falls_back_to_its_first_name() {
        assert_eq!(super::style_in(r#"{ "animations": { "glitchStyle": "letters" } }"#, "glitchStyle", &super::GLITCHES), "letters");
        assert_eq!(super::style_in(r#"{ "animations": { "glitchStyle": "neon" } }"#, "glitchStyle", &super::GLITCHES), "split");
        assert_eq!(super::style_in("{}", "glitchStyle", &super::GLITCHES), "split");
    }

    #[test]
    fn live_widget_settings_leave_the_restart_key_alone() {
        let base = r#"{ "widgets": { "rail": false, "railAt": "right" } }"#;
        let (rest, live) = super::widget_settings(base);
        for json in [r#"{ "widgets": { "gap": "2", "rail": false, "railAt": "right" } }"#, r#"{ "widgets": { "rail": false, "railAt": "right", "clockAt" : "top-right" } }"#] {
            let (r, l) = super::widget_settings(json);
            assert_eq!(r, rest, "{json}");
            assert_ne!(l, live, "{json}");
        }
        assert_ne!(super::widget_settings(r#"{ "widgets": { "rail": true, "railAt": "right" } }"#).0, rest);
    }

    #[test]
    fn number_reads_nested_values() {
        let json = r#"{ "bar": { "iconPx": 42, "paddingPx" : 6.5 }, "x": -3 }"#;
        assert_eq!(super::number(json, "iconPx"), Some(42.0));
        assert_eq!(super::number(json, "paddingPx"), Some(6.5));
        assert_eq!(super::number(json, "x"), Some(-3.0));
        assert_eq!(super::number(json, "missing"), None);
    }
}
