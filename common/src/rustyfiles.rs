//! RustyFiles, ArasakaOS's file manager unless the user picks rust-explorer: installed beside rust-explorer in
//! Program Files\ArasakaOS. Its settings and its theme are written from ours: the active family's colours and body font
//! in `themes\arasaka\theme.toml`, and in `settings.toml` every switch that would update it, keep it running, catch
//! Explorer windows or write the registry turned off (ArasakaOS-maquettes\RUSTYFILES-AUDIT.md, sections 4 and 5).
use crate::theme::{self, Element, Family, Look};
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}},
    time::Duration,
};

const EXE: &str = "rustyfiles.exe";
/// The bar setting that picks rust-explorer over RustyFiles, as topbar's settings window writes it: 1 = rust-explorer.
pub const CHOICE: &str = "topbar-files-arasaka.txt";
const THEME: &str = "arasaka";
/// `arasaka-shell --rustyfiles`: install.ps1 writes RustyFiles' settings and theme before it binds folders to it.
pub const SETUP_ARG: &str = "--rustyfiles";

/// The installed RustyFiles, when it is the file manager: not for an elevated caller, which a normal RustyFiles would not
/// answer, and rust-explorer starts itself with the session's own rights. Never without our settings: it would run its
/// first start, which binds folders and Win+E to itself and turns on its background process.
pub fn chosen() -> Option<PathBuf> {
    if crate::proc::elevated() || picks_ours() {
        return None;
    }
    let exe = installed()?;
    static READY: AtomicBool = AtomicBool::new(false);
    until_done(&READY, || write_settings(&theme::of(Element::Apps)).is_ok()).then_some(exe)
}

/// Runs `act` at each call until it succeeds once.
fn until_done(done: &AtomicBool, act: impl FnOnce() -> bool) -> bool {
    if !done.load(Relaxed) && act() {
        done.store(true, Relaxed);
    }
    done.load(Relaxed)
}

pub fn installed() -> Option<PathBuf> {
    Some(crate::program_files().join(r"ArasakaOS").join(EXE)).filter(|p| p.is_file())
}

/// The user chose ArasakaOS's own file manager.
pub fn picks_ours() -> bool {
    crate::env_dir("APPDATA").and_then(|d| std::fs::read_to_string(d.join(CHOICE)).ok()).is_some_and(|s| s.trim() == "1")
}

/// Win+E: RustyFiles on This PC.
pub fn open_home() -> bool {
    chosen().is_some_and(|exe| start(&exe, Some("--win-e")))
}

/// Null std handles: a caller with no console would hand down invalid ones, and the child would not start.
fn start(exe: &Path, arg: Option<&str>) -> bool {
    use std::process::{Command, Stdio};
    Command::new(exe).args(arg).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok()
}

/// Where RustyFiles keeps its settings, as it finds them itself.
fn config_dir() -> Option<PathBuf> {
    std::env::var_os("RUSTYFILES_CONFIG_DIR").map(PathBuf::from).or_else(|| crate::env_dir("APPDATA").map(|d| d.join("rustyfiles")))
}

/// `#RRGGBB` from a COLORREF, `#RRGGBBAA` with `a`.
fn hex(c: u32, a: Option<u8>) -> String {
    let rgb = format!("#{:02X}{:02X}{:02X}", c & 0xFF, (c >> 8) & 0xFF, (c >> 16) & 0xFF);
    a.map_or(rgb.clone(), |a| format!("{rgb}{a:02X}"))
}

/// RustyFiles' 21 colours, its font and its `ok` / `warn` in `look`: the audit's table, the glass alphas only where the
/// look has glass.
pub fn theme_toml(look: &Look) -> String {
    let (r, f, glass) = (&look.roles, look.family, look.glass.is_some());
    let by = |c: [u32; 4]| c[f as usize];
    let seen = |a: u8| glass.then_some(a);
    let neon_or_holo = matches!(f, Family::NeonStreet | Family::Holo).then_some(0x80);
    let tint = match f {
        Family::Corpo => (r.text, [0x0F, 0x1F, 0x2E]),
        Family::Netrunner => (r.accent, [0x1A, 0x33, 0x33]),
        Family::NeonStreet => (r.accent, [0x1F, 0x33, 0x33]),
        Family::Holo => (r.accent2, [0x1F, 0x33, 0x33]),
    };
    let selection = if f == Family::Corpo { (r.accent, 0x2E) } else { (tint.0, tint.1[2]) };
    let colours = [
        ("window_bg", hex(r.bg, seen(0xB3))),
        ("titlebar_bg", hex(r.bg, seen(0x00))),
        ("sidebar_bg", hex(by([r.surface, r.bg, r.surface, r.surface]), seen(0x80))),
        ("content_bg", hex(r.bg, seen(0x99))),
        ("card_bg", hex(by([r.raised, r.surface, r.raised, r.raised]), None)),
        ("bar_bg", hex(r.surface, seen(0x99))),
        ("tile_bg", hex(r.surface, seen(0x99))),
        ("tile_hover", hex(r.raised, seen(0xCC))),
        ("border", hex(r.line, None)),
        ("divider", hex(r.line, neon_or_holo)),
        ("text", hex(r.text, None)),
        ("text_secondary", hex(r.dim, None)),
        ("text_tertiary", hex(r.dim, Some(0xA0))),
        ("accent", hex(r.accent, None)),
        ("accent_text", hex(look.on_accent, None)),
        ("hover", hex(tint.0, Some(tint.1[0]))),
        ("pressed", hex(tint.0, Some(tint.1[1]))),
        ("selection", hex(selection.0, Some(selection.1))),
        ("selection_border", hex(by([r.accent, r.accent, r.glow, r.accent2]), None)),
        ("tab_active", hex(by([r.raised, r.surface, r.raised, r.raised]), seen(0xCC))),
        ("danger", hex(r.danger, None)),
    ];
    let table: String = colours.iter().map(|(k, v)| format!("{k} = \"{v}\"\n")).collect();
    let marks = format!("ok = \"{}\"\nwarn = \"{}\"\n", hex(r.ok, None), hex(r.warn, None));
    format!(
        "# Written by ArasakaOS from the active family: changes here are replaced.\nfont = \"{}\"\n\n[dark]\n{table}\n[light]\n{table}\n[arasaka.dark]\n{marks}\n[arasaka.light]\n{marks}",
        look.tokens.body.family
    )
}

/// What ArasakaOS sets in RustyFiles' `settings.toml`: no update, no background process, no Explorer window catching, no
/// quick search (it opens Control Panel applets in Explorer), no dock, no prompts; our theme. `background_offered` keeps its
/// one-time migration from turning the background process back on for a file it takes for one from before 1.2.0.
fn settings_keys(look: &Look) -> toml::Table {
    use toml::Value::{Boolean, Integer, String as Text};
    let off = ["auto_update", "beta_updates", "addons_auto_update", "catch_explorer_windows", "run_in_background", "directlook_enabled", "quick_search", "dock_enabled", "ferry_enabled", "state_api", "seasonal_decor", "show_whats_new"];
    let on = ["star_asked", "donate_never", "tips_off", "quick_setup_closed", "background_offered"];
    let mut t = toml::Table::new();
    t.insert("first_start_ms".into(), Integer(1));
    t.extend(off.map(|k| (k.to_string(), Boolean(false))));
    t.extend(on.map(|k| (k.to_string(), Boolean(true))));
    t.insert("theme".into(), Text((if look.light { "light" } else { "dark" }).into()));
    t.insert("backdrop".into(), Text((if look.glass.is_some() { "acrylic" } else { "solid" }).into()));
    t.insert("theme_folder".into(), Text(THEME.into()));
    t
}

/// `text` with `keys` set at its top level and every other value as it was, or None when they are set already. RustyFiles
/// writes this file itself, without comments: only its key order may change.
fn merge(text: &str, keys: &toml::Table) -> Result<Option<String>, toml::de::Error> {
    let mut t: toml::Table = text.parse()?;
    if keys.iter().all(|(k, v)| t.get(k) == Some(v)) {
        return Ok(None);
    }
    t.extend(keys.clone());
    Ok(Some(t.to_string()))
}

/// Writes `settings.toml` with our keys set; true when it changed. A file that does not parse is left as it is, and the
/// new one replaces it whole: RustyFiles would set an invalid file aside and start over from its first start.
fn write_settings(look: &Look) -> std::io::Result<bool> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap();
    let invalid = |e: toml::de::Error| std::io::Error::new(std::io::ErrorKind::InvalidData, e);
    let Some(dir) = config_dir() else { return Err(std::io::ErrorKind::NotFound.into()) };
    std::fs::create_dir_all(&dir)?;
    let file = dir.join("settings.toml");
    let old = match std::fs::read_to_string(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        r => r?,
    };
    let Some(new) = merge(&old, &settings_keys(look)).map_err(invalid)? else { return Ok(false) };
    let temp = dir.join(format!("settings.toml.arasaka.{}", std::process::id()));
    std::fs::write(&temp, &new)?;
    if let Err(e) = std::fs::read_to_string(&temp)?.parse::<toml::Table>() {
        let _ = std::fs::remove_file(&temp);
        return Err(invalid(e));
    }
    std::fs::rename(&temp, &file)?;
    Ok(true)
}

/// Copies the fonts of `from` that RustyFiles' theme folder lacks or has older.
fn copy_fonts(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for f in std::fs::read_dir(from)?.flatten() {
        let (src, dst) = (f.path(), to.join(f.file_name()));
        let len = |p: &Path| p.metadata().map(|m| m.len()).ok();
        if src.is_file() && len(&src) != len(&dst) {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

/// The theme and settings for the active look, the fonts from `fonts`; true when both are in place. RustyFiles reads them
/// only as it starts: one running is closed and started again, its tabs restored by its own session. Run off the UI thread.
pub fn sync(fonts: Option<&Path>) -> bool {
    let Some(dir) = config_dir() else { return false };
    if installed().is_none() {
        return false;
    }
    let look = theme::of(Element::Apps);
    let folder = dir.join("themes").join(THEME);
    if let Some(f) = fonts {
        let _ = copy_fonts(f, &folder.join("fonts"));
    }
    let file = folder.join("theme.toml");
    let toml = theme_toml(&look);
    let fresh = std::fs::read_to_string(&file).ok().as_deref() == Some(toml.as_str());
    let themed = !fresh && std::fs::write(&file, &toml).is_ok();
    let set = write_settings(&look);
    if themed || set.as_ref().is_ok_and(|&changed| changed) {
        restart();
    }
    (fresh || themed) && set.is_ok()
}

/// Closes the windows of a running RustyFiles and opens it again; nothing when it shows none.
fn restart() {
    let Some(exe) = installed() else { return };
    let running = || -> Vec<u32> { crate::proc::pids(EXE).into_iter().filter(|&p| crate::proc::exe_path(p).is_some_and(|e| Path::new(&e) == exe)).collect() };
    if !crate::proc::close_windows(&running(), Duration::from_secs(5)) {
        return;
    }
    // a copy under way keeps the process: it takes this start and opens its window again, in the new look from its next run
    start(&exe, None);
    // a look chosen right after this one needs a window to close
    for _ in 0..50 {
        if !crate::proc::windows_of(&running()).is_empty() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Points the folder bindings ArasakaOS made at the file manager now chosen; another program's binding stays.
pub fn bind_folders() {
    let dir = crate::program_files().join("ArasakaOS");
    let exe = chosen().unwrap_or_else(|| dir.join("rust-explorer.exe"));
    for verb in ["Directory", "Folder", "Drive"] {
        let key = format!(r"HKCU\Software\Classes\{verb}\shell\open\command");
        if crate::reg::get_text(&key, "").is_some_and(|c| ours(&c, &dir)) {
            crate::reg::set_text(&key, "", &format!("\"{}\" \"%1\"", exe.display()));
        }
    }
}

/// A folder binding to one of ArasakaOS's file managers.
fn ours(command: &str, dir: &Path) -> bool {
    let c = command.to_lowercase();
    ["rust-explorer.exe", EXE].iter().any(|e| c.contains(&dir.join(e).to_string_lossy().to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_family_gives_all_21_colours_and_its_body_font() {
        for f in ["corpo", "netrunner", "neon", "holo"] {
            let look = theme::Setup::parse(&format!("family={f}")).look(None);
            let t = theme_toml(&look);
            let dark = t.split("[light]").next().unwrap();
            assert_eq!(dark.matches(" = \"#").count(), 21, "{f}");
            let top: toml::Table = t.parse().unwrap();
            assert_eq!(top.get("font").and_then(toml::Value::as_str), Some(look.tokens.body.family), "{f}: the theme's own font, at the top");
            assert!(t.contains("[arasaka.dark]\nok = \"#") && t.contains("[arasaka.light]\nok = \"#"));
        }
    }

    #[test]
    fn a_failure_is_tried_again_and_a_success_is_not() {
        let done = AtomicBool::new(false);
        assert!(!until_done(&done, || false));
        assert!(until_done(&done, || true));
        assert!(until_done(&done, || panic!("done already")));
    }

    #[test]
    fn colours_are_written_as_rgb_with_the_alpha_after() {
        assert_eq!(hex(0x00332211, None), "#112233");
        assert_eq!(hex(0x00332211, Some(0xB3)), "#112233B3");
    }

    #[test]
    fn only_our_keys_change_in_the_settings() {
        let keys = settings_keys(&theme::Setup::parse("family=corpo").look(None));
        // as RustyFiles writes it: sorted keys, nested arrays over several lines, `drive_place_icons` before our keys
        let user = "auto_update = true\ndrive_place_icons = [\n    [\n        \"D:\\\\\",\n        \"music\",\n    ],\n]\nfont = \"Inter\"\nwindow_display = [\n    [\n        1,\n        2,\n    ],\n]\n\n[columns]\nauto_update = true\nwidths = { name = 200, size = [80, 90] }\n";
        let before: toml::Table = user.parse().unwrap();
        let out = merge(user, &keys).unwrap().expect("our keys were missing");
        let after: toml::Table = out.parse().expect("still TOML");
        for (k, v) in &keys {
            assert_eq!(after.get(k), Some(v), "{k}");
        }
        for k in ["drive_place_icons", "font", "window_display", "columns"] {
            assert_eq!(after.get(k), before.get(k), "{k} kept");
        }
        assert_eq!(merge(&out, &keys).unwrap(), None, "set already: not written again");
        assert!(merge("", &keys).unwrap().is_some_and(|t| t.parse::<toml::Table>().is_ok()));
        assert!(merge("drive_place_icons = [\n    [\n", &keys).is_err(), "a broken file is not rewritten");
    }

    #[test]
    fn the_settings_turn_off_what_the_audit_lists() {
        let keys = settings_keys(&theme::Setup::parse("family=corpo").look(None));
        assert_eq!(keys.get("first_start_ms").and_then(toml::Value::as_integer), Some(1));
        for k in ["auto_update", "catch_explorer_windows", "run_in_background", "directlook_enabled", "quick_search", "dock_enabled"] {
            assert_eq!(keys.get(k).and_then(toml::Value::as_bool), Some(false), "{k}");
        }
        assert_eq!(keys.get("background_offered").and_then(toml::Value::as_bool), Some(true));
        assert_eq!(keys.get("theme_folder").and_then(toml::Value::as_str), Some("arasaka"));
    }

    #[test]
    fn only_bindings_to_our_file_managers_are_moved() {
        let dir = Path::new(r"C:\Program Files\ArasakaOS");
        assert!(ours(r#""C:\Program Files\ArasakaOS\rust-explorer.exe" "%1""#, dir));
        assert!(ours(r#""c:\program files\arasakaos\RustyFiles.exe" "%1""#, dir));
        assert!(!ours(r#""C:\Tools\rustyfiles.exe" "%1""#, dir));
        assert!(!ours(r#""C:\Program Files\Files\files.exe" "%1""#, dir));
    }
}
