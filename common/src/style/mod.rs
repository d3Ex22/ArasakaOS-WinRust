//! The UI style shared by the WinRust programs: %ProgramData%\WinRust\style.txt holds its name (the topbar settings window writes it).
//! Programs read it again and repaint on the broadcast every setter sends (`msg()`).
use std::{
    io,
    sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, PostMessageW, RegisterWindowMessageW};

mod backdrop;
mod bar;
mod cache;
mod corners;
mod fonts;
mod glass;
mod menus;
mod own;
mod palette;
mod storage;
mod themes;
mod windows_looks;
mod classic;
pub use classic::finish;

pub use backdrop::{backdrop, set_glass};
pub use bar::{
    AUTOHIDES, AutoHide, BAR_SIZES, ICON_SIZES, OPACITIES, SIDES, SIZE_MAX, Side, align_left, alttab_per_monitor, autohide,
    autohide_mode, bar_opacity, bar_size, choice, floating, hide_delay, icon_size, set_align_left, set_alttab_per_monitor,
    set_autohide_mode, set_bar_opacity, set_bar_size, set_choice, set_floating, set_icon_size, set_side, set_start_left,
    set_tray_all, side, start_left, tiling_top, tray_all,
};
pub(crate) use cache::generation;
pub use corners::{CORNERS, Corners, corners, set_corners};
pub use fonts::{
    custom_ui_font, icon_face, load_private_fonts, mac_face, sans_face, set_custom_ui_font,
    system_font_substitute, ui_face,
};
pub use glass::{
    DOCK_HEIGHTS, DOCK_ICONS, GLASS_DEFAULT, GlassCfg, START_LINKS, START_LINKS_DEFAULT,
    dock_apps, dock_seen, dock_side, dock_sizes, glass_cfg, glass_file, glass_text, mac_light,
    nearest_size, parse_glass, set_dock_apps, set_dock_seen, set_glass_cfg, start_links, welcome_due,
    welcome_due_of, welcome_file, welcome_seen,
};
pub use menus::{high_contrast, menus, set_menu_theme, uxtheme_mode};
pub use own::{OwnStyle, set_own_style, set_tools_style, tools_style};
pub use palette::{
    BAD, COLOR_NAMES, INK, MAC_LIGHT, PALS, Pal, WHITE, at_lightness, bad, bgr, card, custom_colors, from_hsv, good, hsv,
    lightness, mix, on_accent, pal, parse_hex, reset_custom, rgb, set_custom_color, warn,
};
pub(crate) use palette::{custom_pal, read_colors};
pub use storage::{SHARED_FILES, data_dir, data_file, is_writable, write_atomic_bytes};
pub use themes::{Theme, reset_all, save_themes, themes, themes_from_text, themes_text};
pub use windows_looks::{
    WindowsLooks, following_windows, refresh_windows_look, set_windows_looks, windows_looks,
};

use cache::{Cached, Parsed};
use corners::square_with;
use palette::{colors_text, parse_colors};
pub use storage::read_or_missing;
pub(crate) use storage::{read, read_file, write_atomic, write_file};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style {
    Normal,   // Arasaka: near-black with the brand red
    Terminal, // Arasaka terminal: monospace, square corners
    Dock,     // Orbital: cold steel, the bar a floating pill in the middle
    Tiling,   // Saburo: black and gold, a thin status strip at the top, windows side by side
    Road,     // Bone: light off-white, faint facets traced in red
    Ruby,     // Crimson: a deep red gradient
    Win98,    // Ghost: black and white only, square corners
    Win7,     // Neon: night-city pink-red on violet black
    Win7Dark, // charcoal surfaces, the same taskbar, Start menu and tools, no Aero glass
    Win11Light,
    Win11Dark,
    Mac,      // Oxid: a Liquid Glass dock hugging its icons, glass menus, Inter type
    Sakura,   // blush pink, light, with soft glows
    Lagoon,   // deep turquoise, dark, with soft glows
}

pub const ALL: [Style; 14] = [Style::Normal, Style::Terminal, Style::Dock, Style::Tiling, Style::Road, Style::Ruby, Style::Win98, Style::Win7, Style::Win7Dark, Style::Win11Light, Style::Win11Dark, Style::Mac, Style::Sakura, Style::Lagoon];

impl Style {
    pub fn name(self) -> &'static str {
        match self {
            Style::Normal => "normal",
            Style::Terminal => "terminal",
            Style::Dock => "dock",
            Style::Tiling => "tiling",
            Style::Road => "road",
            Style::Ruby => "ruby",
            Style::Sakura => "sakura",
            Style::Lagoon => "lagoon",
            Style::Win98 => "win98",
            Style::Win7 => "win7",
            Style::Win7Dark => "win7-dark",
            Style::Win11Light => "win11-light",
            Style::Win11Dark => "win11-dark",
            Style::Mac => "oxid",
        }
    }
    /// The name the user sees.
    pub fn title(self) -> &'static str {
        match self {
            Style::Normal => crate::t!("Обычный", "Normal", ar: "عادي", ja: "通常", pt: "Normal", zh: "正常", es: "Normal", tw: "標準", ko: "기본", uk: "Звичайний"),
            Style::Terminal => crate::t!("Терминал", "Terminal", ar: "الوحدة الطرفية", ja: "ターミナル", pt: "Terminal", zh: "终端", es: "Terminal", tw: "終端機", ko: "터미널", uk: "Термінал"),
            Style::Dock => crate::t!("Плавающий док", "Floating dock", ar: "رصيف عائم", ja: "フローティング ドック", pt: "Dock flutuante", zh: "悬浮停靠", es: "Dock flotante", de: "Schwebendes Dock", fr: "Dock flottant", tr: "Yüzen dock", tw: "浮動 Dock", ko: "플로팅 도크", uk: "Плавучий док"),
            Style::Tiling => crate::t!("Тайлинг", "Tiling", ar: "التجانب", ja: "タイル表示", pt: "Lado a lado", zh: "平铺", es: "Mosaico", de: "Kacheln", fr: "Mosaïque", tr: "Döşeme", tw: "並排", ko: "창 타일링", uk: "Тайлінг"),
            Style::Road => crate::t!("Белая дорога", "White road", ar: "الطريق الأبيض", ja: "白い道", pt: "Estrada branca", zh: "白色道路", es: "Camino blanco", de: "Weiße Straße", fr: "Route blanche", tr: "Beyaz yol", tw: "白色道路", ko: "화이트 로드", uk: "Біла дорога"),
            Style::Ruby => crate::t!("Рубин", "Ruby", ar: "ياقوتي", ja: "ルビー", pt: "Rubi", zh: "红宝石", es: "Rubí", de: "Rubin", fr: "Rubis", tr: "Yakut", tw: "紅寶石", ko: "루비", uk: "Рубін"),
            Style::Win98 => "Windows 98",
            Style::Win7 => "Windows 7",
            Style::Win7Dark => crate::t!("Windows 7 (тёмная)", "Windows 7 Dark", ar: "Windows 7 داكن", ja: "Windows 7 ダーク", pt: "Windows 7 escuro", zh: "Windows 7 深色", es: "Windows 7 oscuro", tw: "Windows 7 深色", uk: "Windows 7 (темна)"),
            Style::Win11Light => crate::t!("Windows 11 (светлая)", "Windows 11 Light", ar: "Windows 11 فاتح", ja: "Windows 11 ライト", pt: "Windows 11 claro", zh: "Windows 11 浅色", es: "Windows 11 claro", tw: "Windows 11 淺色", uk: "Windows 11 (світла)"),
            Style::Win11Dark => crate::t!("Windows 11 (тёмная)", "Windows 11 Dark", ar: "Windows 11 داكن", ja: "Windows 11 ダーク", pt: "Windows 11 escuro", zh: "Windows 11 深色", es: "Windows 11 oscuro", tw: "Windows 11 深色", uk: "Windows 11 (темна)"),
            Style::Mac => "Oxid",
            Style::Sakura => crate::t!("Сакура", "Sakura", ar: "ساكورا", ja: "さくら", pt: "Sakura", zh: "樱花", es: "Sakura", tw: "櫻花", uk: "Сакура", fr: "Sakura", de: "Sakura", tr: "Sakura", ko: "벚꽃"),
            Style::Lagoon => crate::t!("Лагуна", "Lagoon", ar: "لاغون", ja: "ラグーン", pt: "Lagoa", zh: "泻湖", es: "Laguna", tw: "潟湖", uk: "Лагуна", fr: "Lagon", de: "Lagune", tr: "Lagün", ko: "라군"),
        }
    }
    /// Unknown or empty text (no file yet, a hand edit) is the normal style.
    pub fn parse(s: &str) -> Style {
        if s.trim().eq_ignore_ascii_case("macos") {
            return Style::Mac; // what Oxid was called before it had a name
        }
        ALL.into_iter().find(|v| v.name().eq_ignore_ascii_case(s.trim())).unwrap_or(Style::Normal)
    }
    /// Square corners everywhere: the user's choice, else the style's own.
    // only the terminal keeps the monospace, square look; tiling uses the same sans and rounded shapes as the rest
    pub fn square(self) -> bool {
        square_with(self, corners())
    }
    /// Still unfinished: the menu marks it with a red BETA.
    pub fn beta(self) -> bool {
        matches!(self, Style::Win98 | Style::Mac)
    }
    /// The Windows 7 look family: the Win7 style and its dark version share the taskbar, buttons, Start menu and tools.
    pub fn is_win7(self) -> bool {
        matches!(self, Style::Win7 | Style::Win7Dark)
    }
    /// Frosted glass: the bar and its panels blur what is behind them (DWM acrylic), drawn on black that DWM keys out.
    pub fn glass(self) -> bool {
        self == Style::Mac
    }
    pub fn mono(self) -> bool {
        self == Style::Terminal
    }
    /// The colours of the soft glows of the two tinted styles; None for the others.
    pub fn glows(self) -> Option<[u32; 3]> {
        match self {
            Style::Sakura => Some([rgb(255, 143, 189), rgb(196, 156, 255), rgb(255, 184, 150)]),
            Style::Lagoon => Some([rgb(20, 214, 190), rgb(36, 132, 224), rgb(110, 232, 170)]),
            _ => None,
        }
    }
    /// Dark text on a light background.
    pub fn light(self) -> bool {
        matches!(self, Style::Road | Style::Win11Light | Style::Sakura) || (self == Style::Mac && mac_light())
    }
}

static QUIET: AtomicBool = AtomicBool::new(false); // inside batch(): one broadcast at the end, not one per setter

/// Writes a setting's file and tells every WinRust window to read the settings again.
fn save(name: &str, text: &str) -> io::Result<()> {
    write_file(name, text)?;
    broadcast();
    Ok(())
}

/// Every write done; the failed ones, if any, in one error.
fn all(writes: impl IntoIterator<Item = io::Result<()>>) -> io::Result<()> {
    let errs: Vec<String> = writes.into_iter().filter_map(Result::err).map(|e| e.to_string()).collect();
    if errs.is_empty() { Ok(()) } else { Err(io::Error::other(errs.join("; "))) }
}

/// Tells every WinRust window that the look changed: each calls `reload()` and repaints.
pub fn broadcast() {
    // tests never reach the user's open windows
    if !QUIET.load(Relaxed) && !crate::SANDBOX {
        crate::terminal::sync();
        unsafe { PostMessageW(HWND_BROADCAST, msg(), 0, 0) };
    }
}

/// Runs several setters with a single broadcast at the end.
pub(crate) fn batch(f: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    let outer = QUIET.swap(true, Relaxed);
    let r = f();
    QUIET.store(outer, Relaxed);
    broadcast();
    r
}

/// Held by a test that calls `reload`, or counts on nothing calling it: the caches of the whole process are read again.
#[cfg(test)]
pub(crate) fn alone() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Forgets every cached setting, so each is read from its file again when next asked (on the broadcast `msg()`).
pub fn reload() {
    crate::reload_lang(); // the same broadcast also announces a language switch
    windows_looks::reload();
    fonts::forget_windows_face();
    cache::forget();
}

/// The look shown instead of look.txt's: this program's own style, else the saved look "follow Windows" has on screen.
pub(crate) fn shown_look() -> Option<crate::theme::Setup> {
    own::look().or_else(following_look)
}

/// The saved look the "follow Windows" pair has on screen now, if any.
pub(crate) fn following_look() -> Option<crate::theme::Setup> {
    windows_looks::active().map(|l| l.look)
}

/// Ends "follow Windows": the user chose a look of their own.
pub(crate) fn stop_following() {
    windows_looks::clear();
}

static STYLE: Cached = Cached::new(); // index into ALL

fn index(s: Style) -> u8 {
    ALL.iter().position(|&v| v == s).unwrap_or(0) as u8
}

/// The style this program shows: the shared one, unless it has its own (`set_own_style`).
pub fn style() -> Style {
    own::active().unwrap_or_else(bar_style)
}

/// The shared style, which the bar shows.
pub fn bar_style() -> Style {
    if let Some(s) = windows_looks::active_with(|l| l.style) {
        return s;
    }
    // WINRUST_STYLE overrides the file for this process only (to look at a style without switching every window)
    let i = STYLE.get(|| index(Style::parse(&std::env::var("WINRUST_STYLE").ok().or_else(|| read_file("style.txt")).unwrap_or_default())));
    ALL[i as usize % ALL.len()]
}

/// Switches this process, writes the choice and tells the other WinRust windows to repaint in it.
pub fn set_style(s: Style) -> io::Result<()> {
    write_file("style.txt", s.name())?;
    windows_looks::clear();
    STYLE.set(index(s));
    broadcast();
    Ok(())
}

/// The broadcast message a window gets when the style changed: call `reload()` and repaint.
pub fn msg() -> u32 {
    static M: AtomicU32 = AtomicU32::new(0);
    match M.load(Relaxed) {
        0 => {
            let n: Vec<u16> = "WinRustStyleChanged\0".encode_utf16().collect();
            let m = unsafe { RegisterWindowMessageW(n.as_ptr()) };
            M.store(m, Relaxed);
            m
        }
        m => m,
    }
}

/// The message that opens the bar's settings window, for WinRust Settings (#2177). 0 when Windows gave none.
pub fn bar_settings_msg() -> u32 {
    static M: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *M.get_or_init(|| unsafe { RegisterWindowMessageW("WinRustBarSettings\0".encode_utf16().collect::<Vec<u16>>().as_ptr()) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::backdrop::hash;
    use super::bar::valid_icon_size;
    use super::fonts::{message_face, parse_font_substitute, set_custom_ui_font_in};
    use super::storage::{is_writable_in, keep_tmp_on_replace_error, split_atomic_target, write_file_in};
    use super::themes::{b64url_decode, b64url_encode};
    use std::path::Path;

    #[test]
    fn starts_links_and_recent_apps_are_kept_in_the_settings_file() {
        let on: Vec<&str> = start_links(GLASS_DEFAULT.links).into_iter().map(|i| START_LINKS[i].2).collect();
        assert_eq!(on, ["File Explorer", "Downloads", "Documents", "Settings", "Microsoft Store", "Installed apps", "Terminal", "Task Manager"]);
        // a file from before these settings existed has them as a new install does
        let old = parse_glass("liquid=0\nappearance=1\n");
        assert_eq!((old.recent, old.links, old.store), (6, START_LINKS_DEFAULT, false));
        let mine = GlassCfg { recent: 8, links: 0b101, store: true, ..GLASS_DEFAULT };
        assert_eq!(parse_glass(&glass_text(&mine)), mine);
        // a bit past the table is dropped, the list switched off stays off
        assert_eq!(parse_glass("links=4294967295\n").links, (1 << START_LINKS.len()) - 1);
        assert_eq!(parse_glass("links=0\nrecent=99\n").links, 0);
        assert_eq!(parse_glass("recent=99\n").recent, 12);
        // the glass looks behind itself every other second unless told otherwise; never less often than every ten
        assert_eq!((old.look, parse_glass("look=0\n").look, parse_glass("look=1\n").look, parse_glass("look=60\n").look), (2, 0, 1, 10));
        assert_eq!(parse_glass(&glass_text(&GlassCfg { look: 5, ..GLASS_DEFAULT })).look, 5);
        // the most opened apps fill Start's grid unless switched off
        assert!(old.mostused && !parse_glass(&glass_text(&GlassCfg { mostused: false, ..GLASS_DEFAULT })).mostused);
    }

    #[test]
    fn glass_settings_are_written_and_read_back() {
        let _alone = alone();
        let c = GlassCfg { tint: 42, round: 7, ..GLASS_DEFAULT };
        set_glass_cfg(&c).unwrap();
        assert_eq!(glass_cfg(), c);
        reload();
        assert_eq!(glass_cfg(), c, "read from glass.txt");
        set_glass_cfg(&GLASS_DEFAULT).unwrap();
    }

    #[test]
    fn a_setting_that_cannot_be_written_is_an_error() {
        std::fs::create_dir_all(data_dir().unwrap()).unwrap();
        let blocked = data_file("x.txt").unwrap();
        std::fs::create_dir_all(&blocked).unwrap();
        let into_a_folder = save("x.txt", "1");
        std::fs::remove_dir(&blocked).unwrap();
        assert!(into_a_folder.is_err_and(|e| e.to_string().starts_with("x.txt: ")));
        let both = all([Ok(()), Err(std::io::Error::other("a.txt: denied")), Ok(()), Err(std::io::Error::other("b.txt: full"))]);
        assert_eq!(both.unwrap_err().to_string(), "a.txt: denied; b.txt: full");
        assert!(all([Ok(()), Ok(())]).is_ok());
    }

    #[test]
    fn names_round_trip_and_junk_is_normal() {
        for s in ALL {
            assert_eq!(Style::parse(s.name()), s);
        }
        assert_eq!(Style::parse(" Tiling\r\n"), Style::Tiling);
        assert_eq!(Style::parse(""), Style::Normal);
        assert_eq!(Style::parse("neon"), Style::Normal);
        assert_eq!(PALS.len(), ALL.len());
    }

    #[test]
    fn oxid_is_a_beta_style_with_a_legacy_alias() {
        assert_eq!(Style::parse(" Oxid "), Style::Mac);
        assert_eq!(Style::parse("MACOS"), Style::Mac);
        assert_eq!(Style::Mac.name(), "oxid");
        assert!(Style::Mac.beta());
        let index = ALL.iter().position(|&s| s == Style::Mac).unwrap();
        assert_eq!(PALS[index].accent, rgb(10, 132, 255));
    }

    #[test]
    fn win7_dark_is_the_dark_look_of_the_win7_family() {
        assert_eq!(Style::parse("WIN7-DARK"), Style::Win7Dark);
        assert!(Style::Win7.is_win7() && Style::Win7Dark.is_win7());
        assert!(!Style::Win98.is_win7() && !Style::Win11Dark.is_win7());
        let pal = &PALS[ALL.iter().position(|&s| s == Style::Win7Dark).unwrap()];
        assert_eq!((pal.bg, pal.accent), (rgb(18, 20, 26), rgb(88, 156, 255)));
        assert!(!Style::Win7Dark.light() && !Style::Win7Dark.glass() && !Style::Win7Dark.beta());
    }

    #[test]
    fn windows_11_styles_have_light_and_dark_palettes() {
        assert_eq!(Style::parse("WIN11-LIGHT"), Style::Win11Light);
        assert_eq!(Style::parse("win11-dark"), Style::Win11Dark);
        assert!(Style::Win11Light.light());
        assert!(!Style::Win11Dark.light());
        assert!(!square_with(Style::Win11Light, Corners::Style) && !square_with(Style::Win11Dark, Corners::Style));
        assert!(!Style::Win11Light.beta() && !Style::Win11Dark.beta());
        assert_eq!(PALS[9].bg, rgb(243, 243, 243));
        assert_eq!(PALS[10].bg, rgb(32, 32, 32));
        assert_eq!(PALS[9].accent, rgb(0, 103, 192));
        assert_eq!(PALS[10].accent, rgb(96, 205, 255));
    }

    #[test]
    fn hash_is_stable_and_in_range() {
        assert_eq!(hash(3, 4, 1), hash(3, 4, 1));
        assert!((0..50).all(|i| (0.0..=1.0).contains(&hash(i, -i, 2))));
        assert_eq!(mix(rgb(0, 0, 0), rgb(200, 100, 50), 0.5), rgb(100, 50, 25));
    }

    #[test]
    fn templates_saved_with_a_bom_keep_their_first_line() {
        std::fs::create_dir_all(data_dir().unwrap()).unwrap();
        std::fs::write(data_file("themes.txt").unwrap(), "\u{feff}Old\truby\t80\tbg=010203;\n").unwrap();
        assert_eq!(themes().unwrap().iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Old"]);
        std::fs::remove_file(data_file("themes.txt").unwrap()).unwrap();
    }

    #[test]
    fn theme_line_round_trips() {
        let mut c = [u32::MAX; 7];
        c[0] = rgb(1, 2, 3);
        c[4] = rgb(250, 128, 0);
        let mut look = crate::theme::Setup::default();
        assert!(look.apply("family", Some("holo")) && look.apply("dock.palette", Some("voodoo")) && look.apply("anim.menuOpen", Some("neon:strike:")));
        let t = Theme { name: "Ночь\tтест".into(), style: Style::Ruby, colors: c, opacity: 70, look };
        let back = Theme::parse(&t.line()).unwrap();
        assert_eq!(back.name, "Ночь тест");
        assert_eq!((back.style, back.colors, back.opacity, &back.look), (Style::Ruby, c, 70, &t.look));
        // a line saved before look.txt existed: its style and colours, migrated
        let old = Theme::parse("Old\truby\t80\tbg=010203;").unwrap();
        let mut bg = [u32::MAX; 7];
        bg[0] = rgb(1, 2, 3);
        assert_eq!((old.colors, old.look.clone()), (bg, crate::theme::migrate(Style::Ruby, bg)));
        assert_eq!(old.look.look(None).roles.bg, rgb(1, 2, 3));
        assert_eq!(Theme::parse("a\tnormal\t150\t").unwrap().opacity, 100);
        assert!(Theme::parse("").is_none() && Theme::parse("x\tnormal").is_none());
        let mut one = [u32::MAX; 7];
        one[0] = rgb(1, 2, 3);
        assert_eq!(parse_colors("bg=010203\nzz=1;text=GG"), one);
    }

    #[test]
    fn a_file_of_looks_round_trips_through_text() {
        let mut c = [u32::MAX; 7];
        c[4] = rgb(250, 128, 0);
        let looks = vec![
            Theme { name: "Ночь".into(), style: Style::Ruby, colors: c, opacity: 70, look: crate::theme::Setup::default() },
            Theme { name: "Day".into(), style: Style::Win11Light, colors: [u32::MAX; 7], opacity: 100, look: crate::theme::Setup::default() },
        ];
        let text = themes_text(&looks);
        assert_eq!(themes_from_text(&text), looks);
        // a byte order mark, comments and junk lines change nothing; order is kept
        let marked = format!("\u{FEFF}# my looks\n{text}junk line\n");
        assert_eq!(themes_from_text(&marked), looks);
        assert!(themes_from_text("nothing here").is_empty() && themes_from_text("").is_empty());
    }

    #[test]
    fn theme_share_code_round_trips() {
        let mut c = [u32::MAX; 7];
        c[0] = rgb(1, 2, 3);
        c[6] = rgb(200, 100, 50);
        let t = Theme { name: "Ночь 🌙".into(), style: Style::Mac, colors: c, opacity: 70, look: crate::theme::Setup::default() };
        let code = t.share_code();
        assert!(code.starts_with("WINRUST-LOOK-1:") && !code.contains(char::is_whitespace));
        let back = Theme::from_share_code(&format!("```text\n{code}\n```\n")).unwrap();
        assert_eq!(back, t);
        assert!(Theme::from_share_code("WINRUST-LOOK-1:not-base64!").is_none());
        assert!(Theme::from_share_code("other").is_none());
        assert_eq!(b64url_encode(b"hello"), "aGVsbG8");
        assert_eq!(b64url_decode("aGVsbG8"), Some(b"hello".to_vec()));
        assert!(b64url_decode("a").is_none() && b64url_decode("a!").is_none());
    }

    #[test]
    fn side_parses_and_defaults_to_bottom() {
        assert_eq!(Side::parse(" Left
"), Side::Left);
        assert_eq!(Side::parse("right"), Side::Right);
        assert_eq!(Side::parse("TOP"), Side::Top);
        assert_eq!(Side::Top.name(), "top");
        assert_eq!(Side::parse(""), Side::Bottom);
        assert_eq!(Side::parse("unknown"), Side::Bottom);
    }

    #[test]
    fn icon_size_accepts_menu_choices_only() {
        assert_eq!(valid_icon_size(50), Some(50));
        assert_eq!(valid_icon_size(60), Some(60));
        assert_eq!(valid_icon_size(100), Some(100));
        assert_eq!(valid_icon_size(55), None);
        assert_eq!(valid_icon_size(0), None);
    }

    #[test]
    fn shared_files_and_option_tables_are_complete() {
        let mut seen = std::collections::HashSet::new();
        for &name in SHARED_FILES {
            assert!(seen.insert(name), "duplicate shared file {name}");
        }
        for required in ["icons.txt", "windows-looks.txt", "tray-all.txt", "alttab-monitor.txt", "style.txt", "colors.txt", "ui-font.txt"] {
            assert!(seen.contains(required), "missing shared file {required}");
        }
        assert!(ICON_SIZES.iter().all(|&v| valid_icon_size(v) == Some(v)));
        assert!(OPACITIES.iter().all(|&v| v <= 100));
        assert_eq!(SIDES.len(), 4);
        assert_eq!(AUTOHIDES.len(), 3);
    }
    #[test]
    fn message_face_reads_horizontal_logfont_names_up_to_the_first_nul() {
        let face = |s: &str| message_face(&s.encode_utf16().collect::<Vec<_>>());
        assert_eq!(face("DejaVu Sans Mono\0old name").as_deref(), Some("DejaVu Sans Mono"));
        assert_eq!(face("微软雅黑").as_deref(), Some("微软雅黑"));
        assert_eq!(face("@微软雅黑"), None);
        assert_eq!(face(" \0stale"), None);
        assert_eq!(message_face(&[0xd800, 0]), None);
    }

    #[test]
    fn parse_font_substitute_handles_custom_names_and_defaults() {
        assert_eq!(parse_font_substitute(""), None);
        assert_eq!(parse_font_substitute("   "), None);
        assert_eq!(parse_font_substitute("Segoe UI"), None);
        assert_eq!(parse_font_substitute("segoe ui,0"), None);
        assert_eq!(parse_font_substitute("Pacifico"), Some("Pacifico"));
        assert_eq!(parse_font_substitute("  JetBrains Mono, 0 "), Some("JetBrains Mono"));
    }

    #[test]
    fn a_font_change_leaves_an_unreadable_glass_file_alone() {
        let dir = std::env::temp_dir().join(format!("winrust-style-glass-unreadable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let other = b"\xff\xfel\0"; // UTF-16
        std::fs::write(dir.join("glass.txt"), other).unwrap();
        let (font_cache, glass_cache) = (Parsed::new("ui-font.txt", None), Parsed::new("glass.txt", GLASS_DEFAULT));
        let res = set_custom_ui_font_in(Some(&dir), &font_cache, &glass_cache, "JetBrains Mono");
        let (left, font) = (std::fs::read(dir.join("glass.txt")).unwrap(), std::fs::read_to_string(dir.join("ui-font.txt")));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(left, other);
        assert!(res.is_ok());
        assert_eq!(font.unwrap(), "JetBrains Mono");
    }

    #[test]
    fn cached_and_custom_ui_font_sync_glass_and_leave_no_temp_files() {
        let _alone = alone();
        let dir = std::env::temp_dir().join(format!("winrust-style-font-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let font_cache = Parsed::new("ui-font.txt", None);
        let glass_cache = Parsed::new("glass.txt", GLASS_DEFAULT);

        set_custom_ui_font_in(Some(&dir), &font_cache, &glass_cache, "JetBrains Mono").unwrap();
        assert_eq!(font_cache.get_in(Some(&dir), |t| t.and_then(|s| parse_font_substitute(s).map(str::to_string))).as_deref(), Some("JetBrains Mono"));
        assert_eq!(glass_cache.get_in(Some(&dir), |t| parse_glass(t.unwrap_or_default())).font, 3);
        assert_eq!(std::fs::read_to_string(dir.join("ui-font.txt")).unwrap(), "JetBrains Mono");

        // Disk change is cached until invalidated.
        std::fs::write(dir.join("ui-font.txt"), "Fira Code").unwrap();
        assert_eq!(font_cache.get_in(Some(&dir), |t| t.and_then(|s| parse_font_substitute(s).map(str::to_string))).as_deref(), Some("JetBrains Mono"));
        font_cache.invalidate();
        assert_eq!(font_cache.get_in(Some(&dir), |t| t.and_then(|s| parse_font_substitute(s).map(str::to_string))).as_deref(), Some("Fira Code"));

        // Clearing removes ui-font.txt and resets glass.txt font 3 -> 0.
        set_custom_ui_font_in(Some(&dir), &font_cache, &glass_cache, "").unwrap();
        assert!(!dir.join("ui-font.txt").exists());
        assert_eq!(font_cache.get_in(Some(&dir), |t| t.and_then(|s| parse_font_substitute(s).map(str::to_string))), None);
        assert_eq!(glass_cache.get_in(Some(&dir), |t| parse_glass(t.unwrap_or_default())).font, 0);

        // Clearing when glass.txt already chose another built-in font (e.g. 1) keeps it intact.
        let mut custom_g = GLASS_DEFAULT;
        custom_g.font = 1;
        assert!(is_writable_in(Some(&dir), "new-file.txt") && !is_writable_in(None, "glass.txt"));
        write_file_in(Some(&dir), "glass.txt", &glass_text(&custom_g)).unwrap();
        glass_cache.invalidate();
        write_file_in(Some(&dir), "ui-font.txt", "Inter").unwrap();
        set_custom_ui_font_in(Some(&dir), &font_cache, &glass_cache, "").unwrap();
        assert!(!dir.join("ui-font.txt").exists());
        assert_eq!(glass_cache.get_in(Some(&dir), |t| parse_glass(t.unwrap_or_default())).font, 1);

        // Atomic writes must leave no sibling .tmp files behind.
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "leftover tmp files: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn keep_tmp_only_on_replace_move_errors() {
        use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_UNABLE_TO_MOVE_REPLACEMENT, ERROR_UNABLE_TO_MOVE_REPLACEMENT_2, ERROR_UNABLE_TO_REMOVE_REPLACED};
        assert!(keep_tmp_on_replace_error(&io::Error::from_raw_os_error(ERROR_UNABLE_TO_MOVE_REPLACEMENT as i32)));
        assert!(keep_tmp_on_replace_error(&io::Error::from_raw_os_error(ERROR_UNABLE_TO_MOVE_REPLACEMENT_2 as i32)));
        assert!(!keep_tmp_on_replace_error(&io::Error::from_raw_os_error(ERROR_UNABLE_TO_REMOVE_REPLACED as i32)));
        assert!(!keep_tmp_on_replace_error(&io::Error::from_raw_os_error(ERROR_SHARING_VIOLATION as i32)));
        assert!(!keep_tmp_on_replace_error(&io::Error::from_raw_os_error(ERROR_ACCESS_DENIED as i32)));
    }

    #[test]
    fn write_atomic_bytes_validates_targets_and_supports_non_utf8_names() {
        assert_eq!(split_atomic_target(Path::new("bare.txt")).unwrap(), (Path::new("."), std::ffi::OsStr::new("bare.txt")));
        assert_eq!(split_atomic_target(Path::new("sub/file.txt")).unwrap(), (Path::new("sub"), std::ffi::OsStr::new("file.txt")));
        for bad in ["", ".", "sub/dir/", "dir/.", "/"] {
            assert_eq!(write_atomic_bytes(Path::new(bad), b"x").unwrap_err().kind(), io::ErrorKind::InvalidInput, "bad={bad:?}");
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt;
            for bad in ["C:\\", "sub\\dir\\", "dir\\."] {
                assert_eq!(write_atomic_bytes(Path::new(bad), b"x").unwrap_err().kind(), io::ErrorKind::InvalidInput, "bad={bad:?}");
            }
            let dir = std::env::temp_dir().join(format!("winrust-atomic-nonutf8-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let name = std::ffi::OsString::from_wide(&[b'a' as u16, 0xD800, b'.' as u16, b't' as u16, b'x' as u16, b't' as u16]);
            let target = dir.join(&name);
            write_atomic_bytes(&target, b"first").unwrap();
            assert_eq!(std::fs::read(&target).unwrap(), b"first");
            write_atomic_bytes(&target, b"second").unwrap();
            assert_eq!(std::fs::read(&target).unwrap(), b"second");
            let leftovers: Vec<_> = std::fs::read_dir(&dir)
                .unwrap()
                .filter_map(|e| e.ok())
                .filter(|e| e.file_name().as_encoded_bytes().ends_with(b".tmp"))
                .collect();
            assert!(leftovers.is_empty(), "leftover tmp files: {leftovers:?}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
