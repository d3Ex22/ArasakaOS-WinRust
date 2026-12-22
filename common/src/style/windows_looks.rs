//! An optional, read-only overlay of two existing saved looks over the fixed appearance.
use super::{Style, Theme, themes};
use std::{
    io,
    sync::{LazyLock, Mutex},
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowsLooks {
    pub light: String,
    pub dark: String,
}

impl WindowsLooks {
    fn parse(text: &str) -> Self {
        let mut result = Self::default();
        for (key, name) in text.lines().filter_map(|line| line.split_once('=')) {
            match key {
                "light" => result.light = name.into(),
                "dark" => result.dark = name.into(),
                _ => {}
            }
        }
        result
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Look {
    pub style: Style,
    pub opacity: u8,
    pub look: crate::theme::Setup,
}

impl From<&Theme> for Look {
    fn from(value: &Theme) -> Self {
        Self { style: value.style, opacity: value.opacity, look: value.look.clone() }
    }
}

#[derive(Default)]
struct Selection {
    pair: Option<[Look; 2]>,
    light: bool,
}

impl Selection {
    fn read() -> Self {
        let pair = if std::env::var_os("WINRUST_STYLE").is_some() {
            None // a process's existing preview override takes priority
        } else {
            let names = windows_looks();
            if names.light.is_empty() || names.dark.is_empty() { None } else { find_pair(&names, &themes().unwrap_or_default()) }
        };
        Self { light: pair.is_some() && windows_is_light(), pair }
    }

    fn shown(&self) -> Option<&Look> {
        self.pair.as_ref().map(|pair| &pair[usize::from(!self.light)])
    }

    fn active(&self) -> Option<Look> {
        self.shown().cloned()
    }
}

static STATE: LazyLock<Mutex<Selection>> = LazyLock::new(|| Mutex::new(Selection::read()));

pub fn windows_looks() -> WindowsLooks {
    let text = super::read_file("windows-looks.txt").unwrap_or_default();
    WindowsLooks::parse(&text)
}

fn find_pair(names: &WindowsLooks, themes: &[Theme]) -> Option<[Look; 2]> {
    let find = |name| themes.iter().find(|t| t.name == name).map(Look::from);
    Some([find(names.light.as_str())?, find(names.dark.as_str())?])
}

fn windows_is_light() -> bool {
    crate::reg::get_dword(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme").unwrap_or(1) != 0
}

pub(super) fn active() -> Option<Look> {
    STATE.lock().unwrap().active()
}

/// Reads one field of the look on screen without copying it: `style()` and `bar_opacity()` run in paint paths.
pub(super) fn active_with<R>(f: impl FnOnce(&Look) -> R) -> Option<R> {
    STATE.lock().unwrap().shown().map(f)
}

pub fn following_windows() -> bool {
    STATE.lock().unwrap().pair.is_some()
}

pub(super) fn reload() -> bool {
    let next = Selection::read();
    let mut state = STATE.lock().unwrap();
    let changed = state.active() != next.active();
    *state = next;
    changed
}

/// Update the effective saved look on a Windows appearance notification. No settings are written.
pub fn refresh_windows_look() -> bool {
    let mut state = STATE.lock().unwrap();
    let before = state.active();
    if before.is_none() { return false; }
    state.light = windows_is_light();
    let changed = state.active() != before;
    if changed {
        super::GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    changed
}

fn save(names: &WindowsLooks) -> io::Result<()> {
    super::write_file("windows-looks.txt", &format!("light={}\ndark={}\n", names.light, names.dark))
}

pub fn set_windows_looks(names: &WindowsLooks) -> io::Result<()> {
    save(names)?;
    reload();
    super::GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    super::broadcast();
    Ok(())
}

pub(super) fn clear() {
    if windows_looks() != WindowsLooks::default() {
        let _ = save(&WindowsLooks::default());
    }
    *STATE.lock().unwrap() = Selection::default();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_between_named_looks_and_requires_both_to_exist() {
        let day = crate::theme::migrate(Style::Road, [u32::MAX; 7]);
        let themes = [
            Theme { name: "Day = ivory".into(), style: Style::Road, colors: [1; 7], opacity: 100, look: day.clone() },
            Theme { name: "Night = ink".into(), style: Style::Dock, colors: [2; 7], opacity: 85, look: crate::theme::migrate(Style::Dock, [u32::MAX; 7]) },
        ];
        let names = WindowsLooks::parse("light=Day = ivory\r\ndark=Night = ink\r\n");
        let pair = find_pair(&names, &themes).unwrap();
        assert_eq!(Selection { pair: Some(pair.clone()), light: true }.active().unwrap().look, day);
        assert_eq!(Selection { pair: Some(pair), light: false }.active().unwrap().opacity, 85);
        assert!(find_pair(&names, &themes[..1]).is_none());
        assert!(find_pair(&WindowsLooks::default(), &themes).is_none());
    }
}
