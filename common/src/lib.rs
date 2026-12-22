//! Code shared by the WinRust programs: the language switch (`t!`, `tf!`, `lang!`, `en!`), the NTFS MFT reader, Win+D.
//! Use it with `#[macro_use] extern crate winrust_common;` at the crate root.
//!
//! The language of %ProgramData%\WinRust\lang.txt ("en", "ru", "ja", "pt", "zh", "cs" or "fr", written by the language list in the
//! installer and in rust-settings); until one is picked, the Windows display language (English if untranslated).
//! Every program follows a switch live: the file is read again at most once a second, and the switch broadcasts the
//! "style changed" message (`style::msg()`, which makes windows repaint and re-read it at once).
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed},
};

#[cfg(feature = "audio")]
pub mod audio;
pub mod apps;
pub mod assoc;
pub mod bar_displays;
pub mod actions;
pub mod arasaka;
pub mod bench;
pub mod calendar;
pub mod cards;
pub mod caption;
pub mod desktop;
#[cfg(feature = "dwrite")]
pub mod dwrite;
pub mod eco;
pub mod fg;
pub mod files;
pub mod icons;
pub mod groups;
pub mod icon_sets;
pub mod install;
pub mod journal;
pub mod launch;
pub mod live_wallpaper;
pub mod look;
pub mod mem;
pub mod mft;
pub mod mft_runs;
pub mod mods;
pub mod motion;
pub mod place;
pub mod policy;
pub mod power;
pub mod proc;
#[cfg(feature = "radios")]
pub mod radios;
pub mod recycle;
pub mod reg;
pub mod content;
pub mod extract;
pub mod rustyfiles;
pub mod search;
pub mod settings;
pub mod start_menu;
pub mod shortcuts;
pub mod startup;
pub mod style;
pub mod tables;
pub mod touch;
pub mod tweaks;
pub mod usage;
pub mod utf16;
pub mod svc;
pub mod theme;
pub mod tray;
pub mod usb;
pub mod wallpaper;
pub mod window_list;

/// Console programs print the UI language, and Rust writes UTF-8: a console decodes those bytes with its output code page,
/// which is 936 on a Chinese Windows, so every non-ASCII line would come out as noise. Switch this window's output code
/// page to UTF-8. A pipe or a file is left alone: another program reads those bytes as UTF-8 anyway (rtaskmgr reads rs-du).
pub fn utf8_console() {
    use windows_sys::Win32::System::Console::{GetConsoleMode, GetStdHandle, SetConsoleOutputCP, STD_OUTPUT_HANDLE};
    unsafe {
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut mode = 0u32;
        if !h.is_null() && h != windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE && GetConsoleMode(h, &mut mode) != 0 {
            SetConsoleOutputCP(65001);
        }
    }
}

/// Appends a line to %LOCALAPPDATA%\rs-shell\log.txt: a shell has no console, so this is the only way to see what it did.
pub fn shell_log(msg: &str) {
    use std::io::Write;
    let Some(base) = env_dir("LOCALAPPDATA") else { return };
    let dir = base.join("rs-shell");
    let _ = std::fs::create_dir_all(&dir);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("log.txt")) { let _ = writeln!(f, "[{t}] {msg}"); }
}

/// Program Files where Windows has it, not where `%ProgramFiles%` says: any process of the user can set that variable.
pub fn program_files() -> PathBuf {
    arasaka::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_ProgramFiles).unwrap_or_else(|| r"C:\Program Files".into())
}

/// wlanapi.dll exists. Windows Server without the Wireless LAN Service feature has none; topbar and rust-settings load it
/// only on first use (/DELAYLOAD in their build.rs) so they start there anyway (#390). Ask this before any Wlan* call:
/// a delay-loaded call into a missing DLL ends the process.
pub fn wlan_api() -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| {
        use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
        let name: Vec<u16> = "wlanapi.dll".encode_utf16().chain([0]).collect();
        !unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) }.is_null() // stays loaded for the delay-load stubs
    })
}

/// The file manager that opens folders: RustyFiles when ArasakaOS installed it and the user keeps it, else the installed
/// rust-explorer: ArasakaOS's or WinRust's in Program Files, beside this program, or ArasakaOS's in the user's folder.
pub fn file_manager() -> Option<PathBuf> {
    if let Some(rf) = rustyfiles::chosen() {
        return Some(rf);
    }
    let pf = program_files();
    let beside = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("rust-explorer.exe")));
    let user = env_dir("LOCALAPPDATA").map(|d| d.join(r"ArasakaOS\rust-explorer.exe"));
    let all = [Some(pf.join(r"ArasakaOS\rust-explorer.exe")), Some(pf.join(r"rust-explorer\rust-explorer.exe")), beside, user];
    pick_file_manager(all.into_iter().flatten(), &pf, proc::elevated(), |p| p.is_file())
}

/// The first of `all` that `exists`. An elevated caller takes only one under Program Files: any process of the user can
/// replace an exe elsewhere, and it would run with admin rights.
fn pick_file_manager(all: impl IntoIterator<Item = PathBuf>, pf: &Path, elevated: bool, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let under = |p: &Path| {
        let (p, pf) = (p.to_string_lossy().to_lowercase(), pf.to_string_lossy().to_lowercase());
        !p.contains(r"\..\") && p.strip_prefix(pf.trim_end_matches('\\')).is_some_and(|rest| rest.starts_with('\\'))
    };
    all.into_iter().filter(|p| !elevated || under(p)).find(|p| exists(p))
}

/// Redirect Windows Explorer entry points only while the replacement is enabled.
pub fn replacement_file_manager() -> Option<PathBuf> {
    (reg::get_dword(r"HKCU\Software\rs-shell", "ReplaceExplorer") == Some(1)).then(file_manager).flatten()
}

/// "Show in folder": opens `path`'s folder with the file selected in the file manager, else in Windows Explorer.
pub fn reveal(path: &str) {
    use std::{os::windows::process::CommandExt, process::Command};
    let _ = match file_manager() {
        Some(rx) => Command::new(rx).raw_arg(format!("/select,\"{path}\"")).spawn(),
        None => Command::new("explorer.exe").raw_arg(format!("/select,\"{path}\"")).spawn(),
    };
}

pub const THIS_PC: &str = "shell:MyComputerFolder";

pub fn is_this_pc_address(address: &str) -> bool {
    [THIS_PC, "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", "shell:::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"]
        .iter().any(|known| address.eq_ignore_ascii_case(known))
}

/// Open the supported This PC address in the active replacement; leave other addresses alone.
pub fn open_this_pc(address: &str) -> bool {
    is_this_pc_address(address) && replacement_file_manager().is_some_and(|exe| launch::executable_args(&exe, &[THIS_PC]))
}

/// The UI languages. The Windows display language by default (English if untranslated); the choice lives in %ProgramData%\WinRust\lang.txt.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    Ru,
    Ja,
    Pt,
    Zh,
    /// Czech: texts without `cs:` show the English one (#259).
    Cs,
    Es,
    De,
    Fr,
    Tr,
    ZhTw,
    Ko,
}

impl Lang {
    /// Every language, in the order the language menus show them: English and French first.
    pub const ALL: [Lang; 12] = [Lang::En, Lang::Fr, Lang::Ru, Lang::Ja, Lang::Pt, Lang::Zh, Lang::Cs, Lang::Es, Lang::De, Lang::Tr, Lang::ZhTw, Lang::Ko];

    /// The name of the language in itself (for the switch button).
    pub fn name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Ru => "Русский",
            Lang::Ja => "日本語",
            Lang::Pt => "Português",
            Lang::Zh => "简体中文",
            Lang::Cs => "Čeština",
            Lang::ZhTw => "繁體中文",
            Lang::Tr => "Türkçe",
            Lang::Fr => "Français",
            Lang::De => "Deutsch",
            Lang::Es => "Español",
            Lang::Ko => "한국어",
        }
    }
    /// The language after this one: the switch button goes round them.
    pub fn next(self) -> Lang {
        match self {
            Lang::En => Lang::Ru,
            Lang::Ru => Lang::Ja,
            Lang::Ja => Lang::Pt,
            Lang::Pt => Lang::Zh,
            Lang::Zh => Lang::Cs,
            Lang::Cs => Lang::Es,
            Lang::Es => Lang::De,
            Lang::De => Lang::Fr,
            Lang::Fr => Lang::Tr,
            Lang::Tr => Lang::ZhTw,
            Lang::ZhTw => Lang::Ko,
            Lang::Ko => Lang::En,
        }
    }
    fn code(self) -> &'static str {
        ["en", "ru", "ja", "pt", "zh", "cs", "es", "de", "fr", "tr", "zh-TW", "ko"][self as usize]
    }
    /// The language of a code or a lang.txt line (`en`, `ru`, `ja`, `pt`, `zh`; `zh-CN` and `zh_CN` work too).
    pub fn parse(s: &str) -> Lang {
        let s = s.strip_prefix('\u{feff}').unwrap_or(s).trim().to_ascii_lowercase().replace('_', "-");
        if ["zh-tw", "zh-hk", "zh-mo", "zh-hant"].iter().any(|p| s.starts_with(p)) {
            return Lang::ZhTw;
        }
        match s.get(..2) {
            Some("ru") => Lang::Ru,
            Some("ja") => Lang::Ja,
            Some("pt") => Lang::Pt,
            Some("zh") => Lang::Zh,
            Some("cs") => Lang::Cs,
            Some("tr") => Lang::Tr,
            Some("fr") => Lang::Fr,
            Some("de") => Lang::De,
            Some("es") => Lang::Es,
            Some("ko") => Lang::Ko,
            _ => Lang::En,
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(u8::MAX); // MAX = not read yet, else a `Lang`
static LANG_AT: AtomicU64 = AtomicU64::new(0); // when lang.txt was last read, ms since 1970
static LANG_TOLD: AtomicBool = AtomicBool::new(false); // this program calls `reload_lang` on each change of lang.txt

fn file() -> Option<PathBuf> {
    env_dir("ProgramData").map(|p| p.join("WinRust").join("lang.txt"))
}

/// Under tests, which must never read or write the user's settings. Crates whose tests reach them turn on `test-sandbox`.
pub const SANDBOX: bool = cfg!(any(test, feature = "test-sandbox"));

/// A folder named by the environment (`ProgramData`, `APPDATA`, `LOCALAPPDATA`); in the `SANDBOX`, an empty temp folder
/// of the process's own, removed when the process exits.
pub fn env_dir(var: &str) -> Option<PathBuf> {
    if SANDBOX {
        fn sandbox() -> PathBuf {
            std::env::temp_dir().join(format!("winrust-test-{}", std::process::id()))
        }
        extern "C" fn clean() {
            let _ = std::fs::remove_dir_all(sandbox());
        }
        unsafe extern "C" {
            fn atexit(f: extern "C" fn()) -> i32;
        }
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| unsafe {
            atexit(clean);
        });
        return Some(sandbox().join(var));
    }
    std::env::var_os(var).map(PathBuf::from)
}

/// The current language at run time. In code that has unit tests use `lang!()` instead: it is always Russian under `cargo test`.
pub fn lang() -> Lang {
    if !LANG_TOLD.load(Relaxed) && now_ms().saturating_sub(LANG_AT.load(Relaxed)) > 1000 {
        reload_lang(); // another WinRust program may have switched it
    }
    match LANG.load(Relaxed) {
        0 => Lang::En,
        1 => Lang::Ru,
        2 => Lang::Ja,
        3 => Lang::Pt,
        4 => Lang::Zh,
        5 => Lang::Cs,
        6 => Lang::Es,
        7 => Lang::De,
        8 => Lang::Fr,
        9 => Lang::Tr,
        10 => Lang::ZhTw,
        11 => Lang::Ko,
        _ => {
            let l = file().and_then(|f| std::fs::read_to_string(f).ok()).map_or_else(system_lang, |s| Lang::parse(&s));
            LANG.store(l as u8, Relaxed);
            LANG_AT.store(now_ms(), Relaxed);
            l
        }
    }
}

/// Until a language is picked (no lang.txt yet, e.g. the installer's first start): the Windows display language,
/// English when we have no translation for it (#172).
fn system_lang() -> Lang {
    lang_of_langid(unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() })
}

/// Windows' display language is ours: the texts Windows translates itself (folder names, its MUI strings) read in it.
pub fn windows_speaks_ours() -> bool {
    speaks(unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() }, lang())
}

/// The date `y`-`m`-`d` in the user's regional short format.
pub fn short_date(y: u16, m: u16, d: u16) -> String {
    use windows_sys::Win32::{Foundation::SYSTEMTIME, Globalization::{DATE_SHORTDATE, GetDateFormatEx}};
    let t = SYSTEMTIME { wYear: y, wMonth: m, wDay: d, ..unsafe { std::mem::zeroed() } };
    let mut buf = [0u16; 64];
    let n = unsafe { GetDateFormatEx(std::ptr::null(), DATE_SHORTDATE, &t, std::ptr::null(), buf.as_mut_ptr(), buf.len() as i32, std::ptr::null()) };
    String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize])
}

fn speaks(langid: u16, l: Lang) -> bool {
    lang_of_langid(langid) == l && (l != Lang::En || langid & 0x3FF == 0x09)
}

/// The language of a Windows LANGID, by its primary language (the low 10 bits).
fn lang_of_langid(id: u16) -> Lang {
    match id & 0x3FF {
        0x19 => Lang::Ru,
        0x11 => Lang::Ja,
        0x16 => Lang::Pt,
        0x04 if matches!(id >> 10, 1 | 3 | 5) => Lang::ZhTw, // Taiwan, Hong Kong, Macau
        0x04 => Lang::Zh,
        0x05 => Lang::Cs,
        0x1F => Lang::Tr,
        0x0C => Lang::Fr,
        0x07 => Lang::De,
        0x0A => Lang::Es,
        0x12 => Lang::Ko,
        _ => Lang::En,
    }
}

#[test]
fn language_file_accepts_utf8_bom_without_losing_chinese() {
    assert_eq!(Lang::parse(std::str::from_utf8(b"\xef\xbb\xbfzh").unwrap()), Lang::Zh);
    assert_eq!(Lang::parse(std::str::from_utf8(b"\xef\xbb\xbfzh-TW\r\n").unwrap()), Lang::ZhTw);
    assert_eq!(Lang::parse(" zh_CN\r\n"), Lang::Zh);
    assert_eq!(Lang::parse("zh-Hant"), Lang::ZhTw);
}

#[test]
fn langid_maps_to_ui_language() {
    assert_eq!(lang_of_langid(0x0419), Lang::Ru); // ru-RU
    assert_eq!(lang_of_langid(0x0411), Lang::Ja);
    assert_eq!(lang_of_langid(0x0416), Lang::Pt); // pt-BR
    assert_eq!(lang_of_langid(0x0816), Lang::Pt); // pt-PT
    assert_eq!(lang_of_langid(0x0804), Lang::Zh); // zh-CN
    assert_eq!(lang_of_langid(0x0409), Lang::En);
    assert_eq!(lang_of_langid(0x0405), Lang::Cs); // cs-CZ
    assert_eq!(lang_of_langid(0x0C0A), Lang::Es); // es-ES
    assert_eq!(lang_of_langid(0x0407), Lang::De); // de-DE
    assert_eq!(lang_of_langid(0x040C), Lang::Fr); // fr-FR
    assert_eq!(lang_of_langid(0x0C0C), Lang::Fr); // fr-CA
    assert_eq!(lang_of_langid(0x041F), Lang::Tr); // tr-TR
    assert_eq!(lang_of_langid(0x0404), Lang::ZhTw); // zh-TW
    assert_eq!(lang_of_langid(0x0C04), Lang::ZhTw); // zh-HK
    assert_eq!(lang_of_langid(0x0412), Lang::Ko); // ko-KR
    assert!(speaks(0x040C, Lang::Fr) && speaks(0x0409, Lang::En));
    assert!(!speaks(0x0407, Lang::En)); // German Windows, English texts: its folder names would be German
    assert!(!speaks(0x0409, Lang::Fr));
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// The Windows build number (19045 = Windows 10 22H2, 22000 and up = Windows 11), read once. 0 if the registry will not say.
pub fn windows_build() -> u32 {
    static BUILD: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *BUILD.get_or_init(|| reg::get_text(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber").and_then(|s| s.trim().parse().ok()).unwrap_or(0))
}

/// Windows 11 or later: the taskbar moved its buttons to the middle there.
pub fn win11() -> bool {
    windows_build() >= 22000
}

#[test]
fn the_build_number_is_read() {
    // any Windows these programs run on is 10 or later; 0 would mean the registry read broke
    assert!(windows_build() >= 10240, "{}", windows_build());
    assert_eq!(win11(), windows_build() >= 22000);
}

/// For a program that watches `lang_dir` and calls `reload_lang` on each change there: lang.txt is then read only after
/// one, not once a second by whatever thread asks for the language. A disk that stalls would hold that thread.
pub fn lang_told() {
    LANG_TOLD.store(true, Relaxed);
}

/// The folder of lang.txt.
pub fn lang_dir() -> PathBuf {
    file().and_then(|f| f.parent().map(PathBuf::from)).unwrap_or_default()
}

/// Forgets the cached language: the next `lang()` reads lang.txt (on the broadcast, see `style::reload`).
pub fn reload_lang() {
    LANG.store(u8::MAX, Relaxed);
}

/// Switches this process, writes the choice and tells every WinRust window to repaint in it.
/// False: the file could not be written (an unelevated installer, a user without rights on %ProgramData%), so the
/// other programs keep their language; the caller can say so instead of promising a restart that changes nothing.
pub fn set_lang(l: Lang) -> bool {
    LANG.store(l as u8, Relaxed);
    LANG_AT.store(now_ms(), Relaxed);
    let ok = match file() {
        Some(f) => {
            let _ = std::fs::create_dir_all(f.parent().unwrap());
            crate::arasaka::write_whole(&f, l.code()).is_ok()
        }
        None => false,
    };
    if ok {
        style::broadcast();
    }
    ok
}

/// `lang!()`: the current `Lang`. `cfg!(test)` is checked in the calling crate, so its unit tests keep their Russian expectations.
#[macro_export]
macro_rules! lang {
    () => {
        if cfg!(test) { $crate::Lang::Ru } else { $crate::lang() }
    };
}

/// `en!()`: true for English only.
#[macro_export]
macro_rules! en {
    () => {
        $crate::lang!() == $crate::Lang::En
    };
}

/// `dot!()`: true where the decimal separator is a dot (English, Japanese, Chinese); Russian and Portuguese use a comma.
#[macro_export]
macro_rules! dot {
    () => {
        matches!($crate::lang!(), $crate::Lang::En | $crate::Lang::Ja | $crate::Lang::Zh | $crate::Lang::ZhTw | $crate::Lang::Ko)
    };
}

/// `t!("русский", "english", fr: "français", ja: "日本語", pt: "português", ..)`: a text in the current language. The named arms are
/// optional, in any order; a language without its arm shows the English text.
#[macro_export]
macro_rules! t {
    ($ru:expr, $en:expr $(, $k:ident : $v:expr)* $(,)?) => {{
        let l = $crate::lang!();
        #[allow(clippy::never_loop)]
        'text: loop {
            $( if l == $crate::__lang!($k) { break 'text $v; } )*
            break 'text if l == $crate::Lang::Ru { $ru } else { $en };
        }
    }};
}

/// `tf!("русский {}", "english {}", fr: "français {}", ja: "日本語 {}", .., args...)`: format! in the current language (all templates are
/// checked at compile time). A language without its arm uses the English one.
#[macro_export]
macro_rules! tf {
    // collect the named arms one by one (a repetition cannot be followed by the format arguments)
    (@arms $ru:literal $en:literal [$($acc:tt)*] , $k:ident : $v:literal $($rest:tt)*) => {
        $crate::tf!(@arms $ru $en [$($acc)* ($k $v)] $($rest)*)
    };
    (@arms $ru:literal $en:literal $arms:tt $($args:tt)*) => {
        $crate::tf!(@pick $ru $en $arms [$($args)*])
    };
    // the arguments travel as one tree, so that each arm can repeat them
    (@pick $ru:literal $en:literal [$(($k:ident $v:literal))*] $args:tt) => {{
        let l = $crate::lang!();
        #[allow(clippy::never_loop)]
        'text: loop {
            $( if l == $crate::__lang!($k) { break 'text $crate::tf!(@fmt $v $args); } )*
            break 'text if l == $crate::Lang::Ru { $crate::tf!(@fmt $ru $args) } else { $crate::tf!(@fmt $en $args) };
        }
    }};
    (@fmt $f:literal [$(, $a:expr)* $(,)?]) => {
        format!($f $(, $a)*)
    };
    ($ru:literal, $en:literal $($rest:tt)*) => {
        $crate::tf!(@arms $ru $en [] $($rest)*)
    };
}

/// The language a `t!`/`tf!` arm is named after.
#[doc(hidden)]
#[macro_export]
macro_rules! __lang {
    (ja) => { $crate::Lang::Ja };
    (pt) => { $crate::Lang::Pt };
    (zh) => { $crate::Lang::Zh };
    (cs) => { $crate::Lang::Cs };
    (tw) => { $crate::Lang::ZhTw };
    (ko) => { $crate::Lang::Ko };
    (tr) => { $crate::Lang::Tr };
    (fr) => { $crate::Lang::Fr };
    (de) => { $crate::Lang::De };
    (es) => { $crate::Lang::Es };
}

#[cfg(test)]
mod tests {
    /// install.ps1 knows an exe built for the tests, which keeps no setting, by the name of its folder.
    #[test]
    fn the_installer_tells_a_test_build() {
        let name = super::env_dir("APPDATA").unwrap().parent().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        let mark = name.trim_end_matches(|c: char| c.is_ascii_digit());
        assert!(include_str!("../../arasaka/install.ps1").contains(&format!("Contains('{mark}')")), "{mark}");
    }

    #[test]
    fn an_elevated_caller_takes_a_file_manager_only_from_program_files() {
        use std::path::{Path, PathBuf};
        let pf = Path::new(r"C:\Program Files");
        let all = || [r"C:\Users\me\AppData\Local\ArasakaOS\rust-explorer.exe", r"C:\Program Files\..\Users\me\rust-explorer.exe", r"C:\Program FilesX\rust-explorer.exe", r"c:\program files\ArasakaOS\rust-explorer.exe"].map(PathBuf::from);
        let pick = |elevated, exists: fn(&Path) -> bool| super::pick_file_manager(all(), pf, elevated, exists);
        assert_eq!(pick(false, |_| true), Some(all()[0].clone()), "the first that exists");
        assert_eq!(pick(true, |_| true), Some(all()[3].clone()), "only under Program Files, whatever the case");
        assert_eq!(pick(true, |p| !p.starts_with(r"c:\program files")), None, "none: Windows Explorer instead");
        assert_eq!(super::pick_file_manager(all().into_iter().take(3), pf, true, |_| true), None);
    }

    #[test]
    fn tests_run_in_russian() {
        assert_eq!(t!("да", "yes", fr: "oui"), "да");
        assert_eq!(tf!("{} шт", "{} pcs", fr: "{} pièces", 3), "3 шт");
        assert_eq!(t!("да", "yes", fr: "oui", ja: "はい", pt: "sim", zh: "是"), "да");
        assert_eq!(tf!("{} шт", "{} pcs", fr: "{} pièces", ja: "{} 個", pt: "{} un.", zh: "{} 个", 3), "3 шт");
        assert_eq!(t!("да", "yes", fr: "oui", ja: "はい", pt: "sim", zh: "是"), "да");
        assert_eq!(t!("да", "yes", fr: "oui"), "да");
        assert_eq!(tf!("{} шт", "{} pcs", fr: "{} pièces", ja: "{} 個", pt: "{} un.", zh: "{} 个", 3), "3 шт");
        assert_eq!(tf!("{} шт", "{} pcs", fr: "{} pièces", 3), "3 шт");
    }

    #[test]
    fn lang_codes() {
        use super::Lang;
        assert_eq!(Lang::parse(" pt-BR "), Lang::Pt);
        assert_eq!(Lang::parse("ZH-cn"), Lang::Zh);
        assert_eq!(Lang::parse("zh_Hans"), Lang::Zh);
        assert_eq!(Lang::Zh.next(), Lang::Cs);
        assert_eq!(Lang::Cs.next(), Lang::Es);
        assert_eq!(Lang::Es.next(), Lang::De);
        assert_eq!(Lang::De.next(), Lang::Fr);
        assert_eq!(Lang::Fr.next(), Lang::Tr);
        assert_eq!(Lang::Tr.next(), Lang::ZhTw);
        assert_eq!(Lang::ZhTw.next(), Lang::Ko);
        assert_eq!(Lang::Ko.next(), Lang::En);
        assert_eq!(Lang::parse("ko-KR"), Lang::Ko);
        assert_eq!(Lang::parse("zh-TW"), Lang::ZhTw);
        assert_eq!(Lang::parse("tr"), Lang::Tr);
        assert_eq!(Lang::parse("fr"), Lang::Fr);
        assert_eq!(Lang::parse("fr-FR"), Lang::Fr);
        assert_eq!(Lang::parse("de"), Lang::De);
        assert_eq!(Lang::parse("es"), Lang::Es);
        assert_eq!(Lang::parse("cs-CZ"), Lang::Cs);
        assert_eq!(Lang::parse("JA"), Lang::Ja);
        assert_eq!(Lang::parse("ru"), Lang::Ru);
        assert_eq!(Lang::parse("x"), Lang::En);
        assert_eq!(Lang::Pt.next(), Lang::Zh);
    }
}
