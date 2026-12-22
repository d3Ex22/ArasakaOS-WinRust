//! Smart idle, as the previous theme did it: after a while without input the desktop fades in over the windows and the
//! desktop widgets dim. It never starts over a fullscreen app (a gamepad is no input to Windows), nor, as set in
//! theme.json, while a game is open, a player shows a playing video or the microphone is in use.
use crate::config;
use windows::{
    Win32::{
        System::{
            Registry::{HKEY, HKEY_CURRENT_USER, KEY_READ, REG_VALUE_TYPE, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW},
            SystemInformation::GetTickCount,
        },
        UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
    },
    core::{HSTRING, PWSTR},
};

pub struct Rules {
    pub on: bool,
    /// The desktop comes over the windows; otherwise only the widgets dim.
    pub cover: bool,
    pub seconds: u32,
    pub game: bool,
    pub video: bool,
    pub voice: bool,
}

impl Rules {
    pub fn load() -> Self {
        let json = config::theme();
        let idle = config::section(&json, "idle");
        Self {
            on: config::flag(config::section(&json, "animations"), "idle").unwrap_or(true),
            cover: !idle.contains("\"mode\"") || idle.contains("\"desk\""),
            seconds: config::number(idle, "seconds").map_or(300, |s| s.max(30.0) as u32),
            game: config::flag(idle, "blockGameOpen").unwrap_or(true),
            video: config::flag(idle, "blockVideoVisible").unwrap_or(true),
            voice: config::flag(idle, "blockVoiceOrCall").unwrap_or(true),
        }
    }
}

/// When the last keyboard or mouse input came, in ticks; now when Windows cannot say. A hand never rests while the bench
/// films.
pub fn last_input() -> u32 {
    static MOVES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if arasaka_ui::film::on() {
        return MOVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    let mut li = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    if unsafe { GetLastInputInfo(&mut li) }.as_bool() { li.dwTime } else { unsafe { GetTickCount() } }
}

/// Milliseconds since the last keyboard or mouse input.
pub fn idle_ms() -> u32 {
    if arasaka_ui::film::on() { 0 } else { unsafe { GetTickCount() }.wrapping_sub(last_input()) }
}

/// The stores' own launchers live beside their games: they are not games.
pub fn is_game(path: &str) -> bool {
    const GAMES: [&str; 8] = [r"\steamapps\common\", r"\epic games\", r"\gog galaxy\games\", r"\gog games\", r"\xboxgames\", r"\riot games\", r"\ubisoft game launcher\games\", r"\ea games\"];
    const LAUNCHERS: [&str; 2] = [r"\epic games\launcher\", r"\riot client\"];
    let p = path.to_lowercase();
    GAMES.iter().any(|g| p.contains(g)) && !LAUNCHERS.iter().any(|l| p.contains(l))
}

/// An app holds the microphone right now: Windows' privacy store has a start time and no stop time for it.
pub fn mic_in_use() -> bool {
    let base = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    [base.to_string(), format!(r"{base}\NonPackaged")].iter().any(|path| unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path.as_str()), None, KEY_READ, &mut key).is_err() {
            return false;
        }
        let mut busy = false;
        let mut i = 0;
        loop {
            let mut name = [0u16; 512];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(key, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None).is_err() {
                break;
            }
            i += 1;
            let sub = String::from_utf16_lossy(&name[..len as usize]);
            if sub == "NonPackaged" {
                continue;
            }
            let mut app = HKEY::default();
            if RegOpenKeyExW(key, &HSTRING::from(sub), None, KEY_READ, &mut app).is_ok() {
                let time = |v: &str| {
                    let (mut data, mut size, mut kind) = (0i64, 8u32, REG_VALUE_TYPE::default());
                    RegQueryValueExW(app, &HSTRING::from(v), None, Some(&mut kind), Some((&mut data as *mut i64).cast()), Some(&mut size)).is_ok().then_some(data)
                };
                busy = time("LastUsedTimeStart").is_some_and(|t| t > 0) && time("LastUsedTimeStop") == Some(0);
                let _ = RegCloseKey(app);
            }
            if busy {
                break;
            }
        }
        let _ = RegCloseKey(key);
        busy
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_launchers_are_not_games() {
        assert!(is_game(r"D:\SteamLibrary\steamapps\common\Cyberpunk 2077\bin\x64\Cyberpunk2077.exe"));
        assert!(!is_game(r"C:\Program Files (x86)\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe"));
        assert!(!is_game(r"C:\Windows\explorer.exe"));
    }
}
