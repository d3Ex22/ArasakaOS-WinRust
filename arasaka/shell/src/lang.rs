//! The interface in the user's display language. Windows' own translations come first: a string Windows ships is read
//! from its resources (`file,-id`, or `page:` for a Settings page as Windows' search names it), so ArasakaOS words
//! things as Windows does in every language. What Windows has no string for comes from our table, in French or
//! English. Dates, times and sizes use the user's regional formats.
use std::{collections::HashMap, sync::Mutex};
use windows::{
    Win32::{
        Foundation::SYSTEMTIME,
        Globalization::*,
        UI::Shell::{SFBS_FLAGS_ROUND_TO_NEAREST_DISPLAYED_DIGIT, SHLoadIndirectString, StrFormatByteSizeEx, StrFormatKBSizeW},
    },
    core::{HSTRING, PCWSTR},
};

/// Windows' resource, if it has the string, then English and French.
pub type Tr = (&'static str, &'static str, &'static str);

static CACHE: Mutex<Option<HashMap<(&'static str, &'static str), &'static str>>> = Mutex::new(None);

fn french() -> bool {
    winrust_common::look::fr()
}

/// Removes the menu accelerators Windows marks with `&`; `&&` is a real ampersand.
pub fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match (c, it.peek()) {
            ('&', Some('&')) => {
                out.push('&');
                it.next();
            }
            ('&', Some(n)) if !n.is_whitespace() => {}
            _ => out.push(c),
        }
    }
    out.trim().to_string()
}

fn resource(path: &str) -> String {
    match path.strip_prefix("page:") {
        Some(page) => format!("@{{windows?ms-resource://Windows.UI.SettingsAppThreshold/SearchResources/{page}/Description}}"),
        None => format!(r"@%SystemRoot%\system32\{path}"),
    }
}

fn load(indirect: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    unsafe { SHLoadIndirectString(&HSTRING::from(indirect), &mut buf, None) }.ok()?;
    let s = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]);
    (!s.is_empty()).then(|| plain(&s))
}

/// The string in the user's language. Read once, then kept for the life of the shell.
pub fn tr(t: Tr) -> &'static str {
    let mut cache = CACHE.lock().unwrap();
    let cache = cache.get_or_insert_with(HashMap::new);
    *cache.entry((t.0, t.1)).or_insert_with(|| {
        let s = (!t.0.is_empty()).then(|| load(&resource(t.0))).flatten().unwrap_or_else(|| if french() { t.2 } else { t.1 }.to_string());
        Box::leak(s.into_boxed_str())
    })
}

/// Our own string with one `{}` filled in.
pub fn fill(t: Tr, v: impl std::fmt::Display) -> String {
    tr(t).replacen("{}", &v.to_string(), 1)
}

/// The words Windows' search also matches a Settings page by, folded to lower case.
pub fn keywords(page: &str) -> Vec<String> {
    let indirect = format!("@{{windows?ms-resource://Windows.UI.SettingsAppThreshold/SearchResources/{page}/HighKeywords}}");
    load(&indirect).map(|k| k.split(';').map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).collect()).unwrap_or_default()
}

fn locale(kind: u32) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), kind, Some(&mut buf)) };
    String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize])
}

fn locale_of(lcid: u32, kind: u32) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetLocaleInfoW(lcid, kind, Some(&mut buf)) };
    String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize])
}

const LAYOUTS_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Keyboard Layouts";

fn machine_text(key: &str, value: &str) -> Option<String> {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let mut buf = [0u16; 260];
    let mut n = (buf.len() * 2) as u32;
    unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, &HSTRING::from(key), &HSTRING::from(value), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut n)) }.ok().ok()?;
    let s = String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)]);
    (!s.is_empty()).then_some(s)
}

/// The registry name of a keyboard layout handle's layout: its high word names the layout, or holds an IME's whole
/// id, or points to a layout variant by its "Layout Id".
fn klid(hkl: usize) -> Option<String> {
    let dev = (hkl >> 16) & 0xFFFF;
    match dev & 0xF000 {
        0xE000 => Some(format!("{:08X}", hkl as u32)),
        0xF000 => {
            use windows::Win32::System::Registry::{HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW};
            let id = format!("{:04x}", dev & 0x0FFF);
            let mut key = HKEY::default();
            unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, &HSTRING::from(LAYOUTS_KEY), None, KEY_READ, &mut key) }.ok().ok()?;
            let mut found = None;
            for i in 0.. {
                let mut name = [0u16; 16];
                let mut len = name.len() as u32;
                if unsafe { RegEnumKeyExW(key, i, Some(windows::core::PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None) }.is_err() {
                    break;
                }
                let sub = String::from_utf16_lossy(&name[..len as usize]);
                if machine_text(&format!(r"{LAYOUTS_KEY}\{sub}"), "Layout Id").is_some_and(|v| v.eq_ignore_ascii_case(&id)) {
                    found = Some(sub);
                    break;
                }
            }
            unsafe {
                let _ = RegCloseKey(key);
            }
            found
        }
        _ => Some(format!("0000{dev:04X}")),
    }
}

/// A keyboard layout as the Language panel lists it: its language in three letters, the language's name in the
/// user's, and the layout's own name.
pub fn layout(hkl: usize) -> (String, String, String) {
    let lcid = (hkl & 0xFFFF) as u32;
    let key = klid(hkl).map(|k| format!(r"{LAYOUTS_KEY}\{k}"));
    let named = key.as_deref().and_then(|k| machine_text(k, "Layout Display Name").and_then(|n| load(&n)).or_else(|| machine_text(k, "Layout Text")));
    (locale_of(lcid, LOCALE_SABBREVLANGNAME).to_uppercase(), locale_of(lcid, LOCALE_SLOCALIZEDDISPLAYNAME), named.unwrap_or_default())
}

/// Monday 0 to Sunday 6, as the user's region abbreviates them.
pub fn day_initial(d: u32) -> String {
    locale(LOCALE_SSHORTESTDAYNAME1 + d)
}

/// The first column of the calendar, Monday 0 to Sunday 6.
pub fn first_day() -> u32 {
    locale(LOCALE_IFIRSTDAYOFWEEK).parse().unwrap_or(0) % 7
}

fn date_as(t: &SYSTEMTIME, flags: ENUM_DATE_FORMATS_FLAGS) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetDateFormatEx(PCWSTR::null(), flags, Some(t), PCWSTR::null(), Some(&mut buf), PCWSTR::null()) };
    String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize])
}

pub fn long_date(t: &SYSTEMTIME) -> String {
    date_as(t, DATE_LONGDATE)
}

pub fn short_date(t: &SYSTEMTIME) -> String {
    date_as(t, DATE_SHORTDATE)
}

pub fn month_title(y: i32, m: u32) -> String {
    let t = SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDay: 1, ..Default::default() };
    date_as(&t, DATE_YEARMONTH)
}

pub fn time(t: &SYSTEMTIME) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, Some(t), PCWSTR::null(), Some(&mut buf)) };
    String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize])
}

/// A size as Explorer writes it, with the decimal mark of the shell's language, as the apps write it.
pub fn size(bytes: u64) -> String {
    let mut buf = [0u16; 64];
    if unsafe { StrFormatByteSizeEx(bytes, SFBS_FLAGS_ROUND_TO_NEAREST_DISPLAYED_DIGIT, &mut buf) }.is_err() {
        return bytes.to_string();
    }
    decimal(String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]))
}

fn decimal(s: String) -> String {
    if winrust_common::dot!() { s } else { s.replace('.', ",") }
}

/// A transfer rate in the user's units: whole kilobytes under a megabyte a second, as Windows' Task Manager shows.
pub fn rate(bytes_per_s: u64) -> String {
    if bytes_per_s >= 1 << 20 {
        return format!("{}/s", size(bytes_per_s));
    }
    let mut buf = [0u16; 64];
    if unsafe { StrFormatKBSizeW(bytes_per_s as i64, &mut buf) }.is_null() {
        return format!("{bytes_per_s}/s");
    }
    format!("{}/s", decimal(String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)])))
}

// Windows' own strings. The Win+X menu
pub const APPS_INSTALLED: Tr = ("twinui.pcshell.dll,-10946", "Installed apps", "Applications installées");
pub const POWER_OPTIONS: Tr = ("twinui.pcshell.dll,-10913", "Power Options", "Options d'alimentation");
pub const EVENT_VIEWER: Tr = ("twinui.pcshell.dll,-10914", "Event Viewer", "Observateur d'événements");
pub const SYSTEM: Tr = ("twinui.pcshell.dll,-10915", "System", "Système");
pub const DEVICE_MANAGER: Tr = ("twinui.pcshell.dll,-10916", "Device Manager", "Gestionnaire de périphériques");
pub const NETWORK_CONNECTIONS: Tr = ("twinui.pcshell.dll,-10912", "Network Connections", "Connexions réseau");
pub const DISK_MANAGEMENT: Tr = ("twinui.pcshell.dll,-10917", "Disk Management", "Gestion des disques");
pub const COMPUTER_MANAGEMENT: Tr = ("twinui.pcshell.dll,-10918", "Computer Management", "Gestion de l'ordinateur");
pub const TERMINAL: Tr = ("twinui.pcshell.dll,-10960", "Terminal", "Terminal");
pub const TERMINAL_ADMIN: Tr = ("twinui.pcshell.dll,-10961", "Terminal (Admin)", "Terminal (administrateur)");
pub const TASK_MANAGER: Tr = ("twinui.pcshell.dll,-10921", "Task Manager", "Gestionnaire des tâches");
pub const SETTINGS: Tr = ("twinui.pcshell.dll,-10922", "Settings", "Paramètres");
pub const ARASAKA_SETTINGS: Tr = ("", "ArasakaOS settings", "Paramètres d'ArasakaOS");
pub const FILE_EXPLORER: Tr = ("twinui.pcshell.dll,-10923", "File Explorer", "Explorateur de fichiers");
pub const SEARCH: Tr = ("twinui.pcshell.dll,-10924", "Search", "Rechercher");
pub const RUN: Tr = ("twinui.pcshell.dll,-10925", "Run", "Exécuter");
pub const DESKTOP: Tr = ("twinui.pcshell.dll,-10926", "Desktop", "Bureau");
pub const APPS: Tr = ("twinui.pcshell.dll,-14507", "Apps", "Applications");
// shutting down
pub const SIGN_OUT: Tr = ("shutdownux.dll,-3034", "Sign out", "Se déconnecter");
pub const SLEEP: Tr = ("shutdownux.dll,-3019", "Sleep", "Mettre en veille");
pub const RESTART: Tr = ("shutdownux.dll,-3016", "Restart", "Redémarrer");
pub const SHUT_DOWN: Tr = ("shutdownux.dll,-3013", "Shut down", "Arrêter");
pub const LOCK: Tr = ("shutdownux.dll,-3042", "Lock", "Verrouiller");
// the taskbar and its icons
pub const HIDDEN_ICONS: Tr = ("Taskbar.dll,-543", "Show hidden icons", "Afficher les icônes cachées");
pub const EJECT: Tr = ("", "Eject {}", "Éjecter {}");
pub const USB_DRIVE: Tr = ("", "USB drive", "Clé USB");
pub const IN_USE: Tr = ("", "{} is in use: close the files open on it", "{} est utilisé : fermez les fichiers ouverts dessus");
pub const SAFE_TO_REMOVE: Tr = ("", "{} can be safely removed", "{} peut être retiré en toute sécurité");
pub const UNPLUGGED: Tr = ("", "{} is no longer connected", "{} n'est plus branché");
pub const TASK_VIEW: Tr = ("", "Task View", "Affichage des tâches");
pub const TOUCH_KEYBOARD: Tr = ("", "Touch keyboard", "Clavier tactile");
pub const SEARCH_BOX: Tr = ("Taskbar.dll,-907", "Type here to search", "Tapez ici pour effectuer une recherche");
pub const NETWORK: Tr = ("Taskbar.dll,-601", "Network", "Réseau");
pub const NOTIFICATIONS: Tr = ("twinui.dll,-5591", "Notifications", "Notifications");
pub const NO_NOTIFICATIONS: Tr = ("Taskbar.dll,-20000", "No new notifications", "Aucune nouvelle notification");
pub const NETWORK_INTERNET: Tr = ("shell32.dll,-32010", "Network and Internet", "Réseau et Internet");
pub const NOT_CONNECTED: Tr = ("mmsys.cpl,-336", "Not connected", "Non connecté");
pub const CONNECTED: Tr = ("bthprops.cpl,-1017", "Connected", "Connecté");
pub const CONNECT: Tr = ("ActionCenter.dll,-2003", "Connect", "Se connecter");
pub const DISCONNECT: Tr = ("ActionCenter.dll,-2008", "Disconnect", "Se déconnecter");
pub const ADD_BLUETOOTH: Tr = ("shell32.dll,-24123", "Add a Bluetooth device", "Ajouter un périphérique Bluetooth");
pub const SEND_RECEIVE_FILE: Tr = ("shell32.dll,-24338", "Send or receive a file", "Envoyer ou recevoir un fichier");
pub const BLUETOOTH_SETTINGS: Tr = ("bthprops.cpl,-1015", "Bluetooth settings", "Paramètres Bluetooth");
pub const SOUND: Tr = ("mmsys.cpl,-300", "Sound", "Son");
pub const VOLUME_MIXER: Tr = ("SndVolSSO.dll,-2010", "Open Volume mixer", "Ouvrir le mélangeur de volume");
pub const SOUND_TROUBLESHOOT: Tr = ("SndVolSSO.dll,-2011", "Troubleshoot sound problems", "Résoudre les problèmes de son");
pub const DATE_TIME: Tr = ("timedate.cpl,-51", "Date and Time", "Date et heure");
// the shell's verbs and folders
pub const OPEN: Tr = ("shell32.dll,-12850", "Open", "Ouvrir");
pub const NEW_WINDOW: Tr = ("StartTileData.dll,-1001", "Open new window", "Ouvrir une nouvelle fenêtre");
pub const RUN_AS_ADMIN: Tr = ("shell32.dll,-37417", "Run as administrator", "Exécuter en tant qu'administrateur");
pub const OPEN_LOCATION: Tr = ("shell32.dll,-34654", "Open file location", "Ouvrir l'emplacement du fichier");
pub const OPEN_LINK_LOCATION: Tr = ("", "Open shortcut location", "Ouvrir l'emplacement du raccourci");
pub const TARGET_GONE: Tr = ("", "File location: target not found", "Emplacement du fichier introuvable");
pub const MINIMIZE: Tr = ("user32.dll,-900", "Minimize", "Réduire");
pub const RESTORE: Tr = ("ExplorerFrame.dll,-49959", "Restore", "Restaurer");
pub const ADD_TO: Tr = ("", "Add to", "Ajouter à");
pub const PIN: Tr = ("shell32.dll,-37423", "Pin to taskbar", "Épingler à la barre des tâches");
pub const UNPIN: Tr = ("StartTileData.dll,-1010", "Unpin from taskbar", "Détacher de la barre des tâches");
pub const RECYCLE_BIN: Tr = ("shell32.dll,-8964", "Recycle Bin", "Corbeille");
pub const EMPTY_BIN: Tr = ("shell32.dll,-31331", "Empty Recycle Bin", "Vider la Corbeille");
pub const DOWNLOADS: Tr = ("shell32.dll,-21798", "Downloads", "Téléchargements");
pub const OPEN_FOLDER: Tr = ("shell32.dll,-32960", "Open folder", "Ouvrir le dossier");
// Settings pages, as Windows' search names them
pub const TROUBLESHOOT: Tr = ("page:SettingsPageTroubleshoot", "Troubleshoot settings", "Paramètres de résolution des problèmes");
pub const SOUND_SETTINGS: Tr = ("page:SettingsPageAudio", "Sound settings", "Paramètres de son");
pub const REGION_LANGUAGE: Tr = ("page:SettingsPageTimeRegionLanguage", "Region settings", "Options régionales");
pub const KEYBOARD_SETTINGS: Tr = ("page:SettingsPageTimeRegionKeyboard", "Keyboard settings", "Paramètres du clavier");
pub const DATE_TIME_SETTINGS: Tr = ("page:SettingsPageTimeRegionDateTime", "Date and time settings", "Paramètres de date et d'heure");
pub const NOTIFICATION_SETTINGS: Tr = ("page:SettingsPageAppsNotifications", "Notifications & actions", "Notifications & actions");

// Ours: Windows has no string for these.
pub const BLUETOOTH: Tr = ("", "Bluetooth", "Bluetooth");
pub const LANGUAGE: Tr = ("", "Language", "Langue");
/// `{}`: the palette's name, the house the look is dressed as.
pub const START_TITLE: Tr = ("", "{} // ACCESS", "{} // ACCÈS");
pub const SEARCH_TITLE: Tr = ("", "{} // SEARCH", "{} // RECHERCHE");
pub const APP_COUNT: Tr = ("", "{} apps", "{} applications");
pub const SETTING_TAG: Tr = ("", "Setting", "Paramètre");
pub const NO_RESULTS: Tr = ("", "No results", "Aucun résultat");
pub const WALLPAPER: Tr = ("", "Next wallpaper", "Fond d'écran suivant");
pub const DISPLAY_SETTINGS: Tr = ("", "Display settings", "Paramètres d'affichage");
pub const PERSONALIZE: Tr = ("", "Personalize", "Personnaliser");
pub const PASTE: Tr = ("", "Paste", "Coller");
pub const MORE: Tr = ("", "More", "Plus");
pub const CONFIRM_SHORT: Tr = ("", "Confirm", "Confirmer");
pub const PEAK: Tr = ("", "peak", "pic");
pub const HIDE_ENTRY: Tr = ("", "Remove from menu", "Retirer du menu");
pub const UNHIDE: Tr = ("", "Show {} removed entries again", "Réafficher {} entrées retirées");
pub const ENTRIES: Tr = ("", "{} entries", "{} entrées");
pub const NEW_GROUP: Tr = ("", "New group", "Nouveau groupe");
pub const NEW_GROUP_WITH: Tr = ("", "New group with this app", "Nouveau groupe avec cette app");
pub const RENAME: Tr = ("", "Rename", "Renommer");
pub const HIDE_GROUP: Tr = ("", "Hide group", "Masquer le groupe");
pub const SHOW_GROUPS: Tr = ("", "Show {} hidden groups again", "Réafficher {} groupes masqués");
pub const DELETE_GROUP: Tr = ("", "Delete group", "Supprimer le groupe");
pub const DELETE_SHORTCUT: Tr = ("", "Delete shortcut", "Supprimer le raccourci");
pub const TO_BIN: Tr = ("", "Confirm: send to the Recycle Bin", "Confirmer : envoyer à la corbeille");
pub const BAD_NAME: Tr = ("", "This name cannot be used here", "Ce nom ne peut pas être utilisé ici");
pub const BEST_MATCH: Tr = ("", "Best match", "Meilleur résultat");
pub const CLOSE_WINDOW: Tr = ("", "Close window", "Fermer la fenêtre");
pub const CLOSE_WINDOWS: Tr = ("", "Close all {} windows", "Fermer les {} fenêtres");
pub const END_TASK: Tr = ("", "End task", "Forcer l'arrêt");
pub const EMPTY: Tr = ("", "Empty", "Vide");
pub const FORGET: Tr = ("", "Forget", "Oublier");
pub const WIFI_SETTINGS: Tr = ("", "Wi-Fi settings", "Paramètres Wi-Fi");
pub const WIFI_OFF: Tr = ("", "Wi-Fi is off", "Wi-Fi désactivé");
pub const SEARCHING: Tr = ("", "Looking for networks", "Recherche des réseaux");
pub const NETWORKS_HIDDEN: Tr = (
    "",
    "Location is off: Windows shows the networks nearby in its own Settings only.",
    "Localisation coupée : Windows ne montre les réseaux à proximité que dans ses propres Paramètres.",
);
pub const WINDOWS_WIFI: Tr = ("", "Open Windows Settings", "Ouvrir les Paramètres Windows");
pub const KNOWN_NETWORKS: Tr = ("", "Saved networks", "Réseaux enregistrés");
pub const NO_KNOWN_NETWORK: Tr = ("", "No saved network", "Aucun réseau enregistré");
pub const LOCATION: Tr = ("", "Location", "Localisation");
pub const CONNECTING_TO: Tr = ("", "Connecting to “{}”", "Connexion à « {} »");
pub const CONNECTING: Tr = ("", "Connecting", "Connexion");
pub const CANNOT_CONNECT: Tr = ("", "Could not connect to “{}”", "Connexion impossible à « {} »");
pub const BAD_PASSWORD: Tr = ("", "Windows refused the password", "Mot de passe refusé par Windows");
pub const PASSWORD_FOR: Tr = ("", "Password for “{}”", "Mot de passe de « {} »");
pub const ENTER: Tr = ("", "Enter", "Entrée");
pub const OPEN_NETWORK: Tr = ("", "Open", "Ouvert");
pub const SECURED: Tr = ("", "Secured", "Sécurisé");
pub const AVAILABLE_NETWORKS: Tr = ("", "Available networks", "Réseaux disponibles");
pub const NO_NETWORK: Tr = ("", "No network in range", "Aucun réseau à portée");
pub const OUTPUTS: Tr = ("", "Outputs", "Sorties");
pub const NO_OUTPUT: Tr = ("", "No sound output", "Aucune sortie audio");
pub const MUTED: Tr = ("", "Muted", "Muet");
pub const BLUETOOTH_OFF: Tr = ("", "Bluetooth is off", "Bluetooth désactivé");
pub const READING_DEVICES: Tr = ("", "Reading the devices", "Lecture des appareils");
pub const NO_DEVICE_CONNECTED: Tr = ("", "No device connected", "Aucun appareil connecté");
pub const ONE_DEVICE: Tr = ("", "1 device connected", "1 appareil connecté");
pub const DEVICES: Tr = ("", "{} devices connected", "{} appareils connectés");
pub const PAIRED: Tr = ("", "Paired devices", "Appareils associés");
pub const NO_PAIRED: Tr = ("", "No paired device", "Aucun appareil associé");
pub const CLEAR_ALL: Tr = ("", "Clear all", "Tout effacer");
pub const ALLOW_ACCESS: Tr = ("", "Allow access", "Autoriser l'accès");
pub const NOTES_DENIED: Tr = ("", "Windows denies access to the notifications", "Windows refuse l'accès aux notifications");
pub const READING: Tr = ("", "Reading", "Lecture");
pub const POWER: Tr = ("", "Power", "Alimentation");
pub const UPTIME: Tr = ("", "On for {}", "Allumé depuis {}");
pub const HOLD: Tr = ("", "Hold", "Maintenir");
pub const LAYOUTS: Tr = ("", "Keyboard layouts", "Dispositions");
pub const SWITCH_HINT: Tr = ("", "Switch: Win + Space", "Bascule : Win + Espace");
pub const PINNED: Tr = ("", "Pinned", "Épinglées");
pub const MOST_USED: Tr = ("", "Most launched", "Les plus lancées");
pub const ALL_APPS: Tr = ("", "All apps", "Toutes les applications");
pub const HOME: Tr = ("", "Home", "Accueil");
pub const RESULTS: Tr = ("", "{} results", "{} résultats");
pub const ONE_RESULT: Tr = ("", "1 result", "1 résultat");

#[cfg(test)]
mod tests {
    #[test]
    fn accelerators_go_ampersands_stay() {
        assert_eq!(super::plain("Para&mètres"), "Paramètres");
        assert_eq!(super::plain("Notifications & actions"), "Notifications & actions");
        assert_eq!(super::plain("R&&D"), "R&D");
    }
}
