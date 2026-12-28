//! ArasakaOS look, kept apart from upstream so it can be reapplied on every update.
//!
//! The theme folder's `theme.toml` may carry `ok` / `warn` colours in `[arasaka.dark]` and `[arasaka.light]`. Its font is upstream's
//! top-level `font`, its faces in the theme's `fonts\`. The corners are in `rf_ui::arasaka`.

use std::sync::RwLock;

use gpui::{App, Hsla};

use crate::theme::Palette;

#[derive(Default)]
struct Config {
    /// [dark, light]
    ok: [Option<Hsla>; 2],
    warn: [Option<Hsla>; 2],
}

static CONFIG: RwLock<Option<Config>> = RwLock::new(None);

fn parse(text: &str) -> Config {
    let Ok(table) = text.parse::<toml::Table>() else { return Config::default() };
    let Some(toml::Value::Table(a)) = table.get("arasaka") else { return Config::default() };
    let color = |part: &str, key: &str| match a.get(part) {
        Some(toml::Value::Table(t)) => t.get(key).and_then(|v| v.as_str()).and_then(crate::themes::parse_hex),
        _ => None,
    };
    Config {
        ok: [color("dark", "ok"), color("light", "ok")],
        warn: [color("dark", "warn"), color("light", "warn")],
    }
}

/// Reads the theme folder's colours again (a settings change).
pub fn load(cx: &App) {
    let theme_folder = &cx.global::<crate::settings::Settings>().theme_folder;
    let folder = crate::themes::dir().filter(|_| !theme_folder.is_empty() && !theme_folder.contains(['/', '\\', ':'])).map(|d| d.join(theme_folder));
    let config = folder.and_then(|f| std::fs::read_to_string(f.join("theme.toml")).ok()).map(|t| parse(&t)).unwrap_or_default();
    if let Ok(mut c) = CONFIG.write() {
        *c = Some(config);
    }
}

fn pick(p: &Palette, get: impl Fn(&Config) -> [Option<Hsla>; 2], fallback: u32) -> Hsla {
    let i = usize::from(!p.dark);
    CONFIG.read().ok().and_then(|c| c.as_ref().and_then(|c| get(c)[i])).unwrap_or_else(|| gpui::rgb(fallback).into())
}

/// Success: done, verified, the same, kept on this device.
pub fn ok(p: &Palette, fallback: u32) -> Hsla {
    pick(p, |c| c.ok, fallback)
}

pub fn warn(p: &Palette, fallback: u32) -> Hsla {
    pick(p, |c| c.warn, fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arasaka_table_is_read_and_the_rest_ignored() {
        let c = parse("font = \"Barlow\"\n[dark]\naccent = \"#E0142F\"\n[arasaka.dark]\nok = \"#30D158\"\n[arasaka.light]\nwarn = \"#7E6C29\"\n");
        assert!(c.ok[0].is_some() && c.ok[1].is_none());
        assert!(c.warn[0].is_none() && c.warn[1].is_some());
        let none = parse("[dark]\naccent = \"#E0142F\"\n");
        assert!(none.ok == [None, None] && none.warn == [None, None]);
    }
}
