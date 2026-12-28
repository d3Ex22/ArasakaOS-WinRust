use crate::{env_dir, style};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed},
};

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
    Uk,
    /// Arabic: texts without `ar:` show the English one. The UI layout is still left-to-right;
    /// full RTL mirroring is a separate change.
    Ar,
}

impl Lang {
    /// Every language, in the order the language menus show them: English and French first.
    pub const ALL: [Lang; 14] = [Lang::En, Lang::Fr, Lang::Ru, Lang::Ja, Lang::Pt, Lang::Zh, Lang::Cs, Lang::Es, Lang::De, Lang::Tr, Lang::ZhTw, Lang::Ko, Lang::Uk, Lang::Ar];

    /// The name of the language in itself (for the switch button).
    pub fn name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Ru => "Русский",
            Lang::Ja => "日本語",
            Lang::Pt => "Português",
            Lang::Zh => "简体中文",
            Lang::Cs => "Čeština",
            Lang::ZhTw => "繁體中文（台灣）",
            Lang::Tr => "Türkçe",
            Lang::Fr => "Français",
            Lang::De => "Deutsch",
            Lang::Es => "Español",
            Lang::Ko => "한국어",
            Lang::Uk => "Українська",
            Lang::Ar => "العربية",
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
            Lang::Ko => Lang::Uk,
            Lang::Uk => Lang::Ar,
            Lang::Ar => Lang::En,
        }
    }
    fn code(self) -> &'static str {
        ["en", "ru", "ja", "pt", "zh", "cs", "es", "de", "fr", "tr", "zh-TW", "ko", "uk", "ar"][self as usize]
    }
    /// The language of a code or a lang.txt line (`en`, `ru`, `ja`, `pt`, `zh`, `uk`, `ar`; `zh-CN`, `zh_CN`, `ar-SA`, and `ar_SA` work too).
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
            Some("uk") => Lang::Uk,
            Some("ar") => Lang::Ar,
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
        12 => Lang::Uk,
        13 => Lang::Ar,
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
        0x22 => Lang::Uk,
        0x01 => Lang::Ar,
        _ => Lang::En,
    }
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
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

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(lang_of_langid(0x041F), Lang::Tr); // tr-TR
        assert_eq!(lang_of_langid(0x0404), Lang::ZhTw); // zh-TW
        assert_eq!(lang_of_langid(0x0C04), Lang::ZhTw); // zh-HK
        assert_eq!(lang_of_langid(0x0412), Lang::Ko); // ko-KR
        assert_eq!(lang_of_langid(0x0422), Lang::Uk); // uk-UA
        assert_eq!(lang_of_langid(0x0401), Lang::Ar); // ar-SA
        assert!(speaks(0x040C, Lang::Fr) && speaks(0x0409, Lang::En));
        assert!(!speaks(0x0407, Lang::En)); // German Windows, English texts: its folder names would be German
        assert!(!speaks(0x0409, Lang::Fr));
    }
}
