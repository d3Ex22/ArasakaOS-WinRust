//! ArasakaOS look, kept apart from upstream so it can be reapplied on every update.
//!
//! * Corner radii are fixed at build time (`RUSTYFILES_RADIUS`, `RUSTYFILES_RADIUS_SM`, whole pixels, default 0: square corners).
//! * The theme folder's `theme.toml` may carry `ok` / `warn` colours in `[arasaka.dark]` and `[arasaka.light]`. Its font is
//!   upstream's top-level `font`, its faces in the theme's `fonts\`.

use std::sync::RwLock;

use gpui_kit::{App, Hsla, px};

use crate::theme::Palette;

pub const RADIUS: f32 = whole_px(option_env!("RUSTYFILES_RADIUS"));
pub const RADIUS_SM: f32 = whole_px(option_env!("RUSTYFILES_RADIUS_SM"));

const fn whole_px(v: Option<&str>) -> f32 {
    let Some(s) = v else { return 0.0 };
    let b = s.as_bytes();
    let mut n = 0u32;
    let mut i = 0;
    while i < b.len() {
        assert!(b[i].is_ascii_digit(), "RUSTYFILES_RADIUS and RUSTYFILES_RADIUS_SM take whole pixels");
        n = n * 10 + (b[i] - b'0') as u32;
        i += 1;
    }
    n as f32
}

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

/// After the toolkit's theme is set: our corners and danger colour over it. Reads the theme folder again (a settings change).
pub fn apply_component(cx: &mut App) {
    use gpui_kit::component::theme::Theme;
    let theme_folder = cx.global::<crate::settings::Settings>().theme_folder.clone();
    let folder = crate::themes::dir().filter(|_| !theme_folder.is_empty() && !theme_folder.contains(['/', '\\', ':'])).map(|d| d.join(&theme_folder));
    let config = folder.as_ref().and_then(|f| std::fs::read_to_string(f.join("theme.toml")).ok()).map(|t| parse(&t)).unwrap_or_default();
    let themed = folder.is_some();
    if let Ok(mut c) = CONFIG.write() {
        *c = Some(config);
    }
    Theme::update(cx, |t| {
        t.radius = px(RADIUS_SM);
        t.radius_lg = px(RADIUS);
        if themed {
            let mut p = if t.mode.is_dark() { Palette::dark() } else { Palette::light() };
            crate::themes::apply(&mut p);
            t.danger = p.danger;
            t.selection = p.accent.opacity(if p.dark { 0.45 } else { 0.32 });
        }
    });
}

fn pick(p: &Palette, get: impl Fn(&Config) -> [Option<Hsla>; 2], fallback: u32) -> Hsla {
    let i = usize::from(!p.dark);
    CONFIG.read().ok().and_then(|c| c.as_ref().and_then(|c| get(c)[i])).unwrap_or_else(|| gpui_kit::rgb(fallback).into())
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
    fn radius_is_read_as_whole_pixels() {
        assert_eq!(whole_px(None), 0.0);
        assert_eq!(whole_px(Some("8")), 8.0);
        assert_eq!(whole_px(Some("12")), 12.0);
    }

    #[test]
    fn the_arasaka_table_is_read_and_the_rest_ignored() {
        let c = parse("font = \"Barlow\"\n[dark]\naccent = \"#E0142F\"\n[arasaka.dark]\nok = \"#30D158\"\n[arasaka.light]\nwarn = \"#7E6C29\"\n");
        assert!(c.ok[0].is_some() && c.ok[1].is_none());
        assert!(c.warn[0].is_none() && c.warn[1].is_some());
        let none = parse("[dark]\naccent = \"#E0142F\"\n");
        assert!(none.ok == [None, None] && none.warn == [None, None]);
    }
}
