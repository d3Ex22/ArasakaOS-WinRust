//! What the Start menu lists, read the way WinRust's Start does: the Start menu shortcuts, folders of several apps as
//! rows that open, the packaged apps of the Apps folder that have no shortcut, and for a search also the main Settings
//! pages and the Control Panel tasks. Search ranks by match, then by how often an app was launched.
use crate::{
    config, icons,
    lang::{self, Tr},
};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
pub use winrust_common::start_menu::{Kind, fold, group_of};
use winrust_common::start_menu::{self, name_of};
use windows::{
    Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree},
        UI::{
            Shell::{
                BHID_EnumItems, IEnumShellItems, IShellItem, SEE_MASK_INVOKEIDLIST, SHCreateItemFromParsingName,
                SHELLEXECUTEINFOW, SHGetIDListFromObject, ShellExecuteExW, SIGDN_PARENTRELATIVEPARSING,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HSTRING, w},
};

const TASKS: &str = "shell:::{ED7BA470-8E54-465E-825C-99712043E01C}";

pub const ICON_PX: i32 = 48;

/// The main Settings pages and admin tools: the name Windows gives them in its own search, else one from the shell.
const SETTINGS: &[(Tr, &str)] = &[
    (("", "Virus & threat protection", "Protection contre les virus et menaces"), "windowsdefender://threat"),
    (("shell32.dll,-12707", "Windows Security", "Sécurité Windows"), "windowsdefender:"),
    (("", "Firewall & network protection", "Pare-feu et protection du réseau"), "windowsdefender://network"),
    (("page:SettingsPageRestoreMusUpdate", "Windows Update settings", "Paramètres de Windows Update"), "ms-settings:windowsupdate"),
    (("page:SettingsPagePCSystemDisplay", "Display settings", "Paramètres d'écran"), "ms-settings:display"),
    (("", "Graphics", "Graphiques"), "ms-settings:display-advancedgraphics"),
    (lang::SOUND_SETTINGS, "ms-settings:sound"),
    (lang::NOTIFICATION_SETTINGS, "ms-settings:notifications"),
    (("page:SettingsPageScreenPowerAndSleep", "Power & sleep settings", "Paramètres d'alimentation et de mise en veille"), "ms-settings:powersleep"),
    (("page:SettingsPageStorageSenseStorageOverview", "Storage settings", "Paramètres de stockage"), "ms-settings:storagesense"),
    (("page:SettingsPageMultiTasking", "Multitasking settings", "Paramètres multitâche"), "ms-settings:multitasking"),
    (("page:SettingsPagePCSystemBluetooth", "Bluetooth settings", "Paramètres Bluetooth"), "ms-settings:bluetooth"),
    (("page:SettingsPageDevicesPrinters", "Printers & scanners", "Imprimantes et scanners"), "ms-settings:printers"),
    (("page:SettingsPagePCSystemDeviceSettings", "Mouse settings", "Paramètres de la souris"), "ms-settings:mousetouchpad"),
    (("page:SettingsPageTimeRegionSpelling", "Typing settings", "Paramètres de saisie"), "ms-settings:typing"),
    (lang::NETWORK_INTERNET, "ms-settings:network"),
    (lang::WIFI_SETTINGS, "ms-settings:network-wifi"),
    (("page:SettingsPageNetworkVPN", "VPN settings", "Paramètres VPN"), "ms-settings:network-vpn"),
    (("powercpl.dll,-132", "Personalization", "Personnalisation"), "ms-settings:personalization"),
    (("", "Colors", "Couleurs"), "ms-settings:colors"),
    (("page:SettingsPageBackground", "Background image settings", "Paramètres de l'image d'arrière-plan"), "ms-settings:personalization-background"),
    (lang::APPS_INSTALLED, "ms-settings:appsfeatures"),
    (("page:SettingsPageAppsDefaults", "Default apps", "Applications par défaut"), "ms-settings:defaultapps"),
    (("page:SettingsPageStartup", "Startup apps", "Applications de démarrage"), "ms-settings:startupapps"),
    (("twinui.dll,-5627", "Accounts", "Comptes"), "ms-settings:accounts"),
    (("page:SettingsPageSignInOptions", "Sign-in options", "Options de connexion"), "ms-settings:signinoptions"),
    (lang::DATE_TIME_SETTINGS, "ms-settings:dateandtime"),
    (lang::REGION_LANGUAGE, "ms-settings:regionlanguage"),
    (("page:SettingsPageGameMode", "Game Mode settings", "Paramètres du mode Jeu"), "ms-settings:gaming-gamemode"),
    (("shell32.dll,-21840", "Accessibility", "Accessibilité"), "ms-settings:easeofaccess"),
    (("twinui.dll,-5570", "Privacy", "Confidentialité"), "ms-settings:privacy"),
    (lang::LOCATION, "ms-settings:privacy-location"),
    (("", "Microphone", "Microphone"), "ms-settings:privacy-microphone"),
    (("page:SettingsPageRestoreRestore", "Recovery options", "Options de récupération"), "ms-settings:recovery"),
    (("page:SettingsPageAbout", "About your PC", "À propos de votre PC"), "ms-settings:about"),
    (("", "For developers", "Espace développeurs"), "ms-settings:developers"),
    (("shell32.dll,-4161", "Control Panel", "Panneau de configuration"), "control.exe"),
    (("shell32.dll,-33248", "Programs and Features", "Programmes et fonctionnalités"), "appwiz.cpl"),
    (("shell32.dll,-22049", "Network Connections", "Connexions réseau"), "ncpa.cpl"),
    (("shell32.dll,-31294", "System Properties", "Propriétés système"), "sysdm.cpl"),
    (("shell32.dll,-24225", "Device Manager", "Gestionnaire de périphériques"), "devmgmt.msc"),
    (lang::DISK_MANAGEMENT, "diskmgmt.msc"),
    (lang::TASK_MANAGER, "taskmgr.exe"),
    (lang::EVENT_VIEWER, "eventvwr.msc"),
    (("shell32.dll,-22059", "Services", "Services"), "services.msc"),
    (("", "Registry Editor", "Éditeur du Registre"), "regedit.exe"),
];

pub struct Item {
    pub name: String,
    /// A shortcut or program path, `shell:AppsFolder\...`, a Settings page, or `task:` and a Control Panel task.
    pub target: String,
    pub kind: Kind,
    /// Windows' icon, ICON_PX square, premultiplied BGRA.
    pub icon: Option<Arc<[u8]>>,
    /// Other words that find a Settings page, as Windows' search knows them, folded.
    pub keys: Vec<String>,
}

impl Item {
    /// The file behind an app, for "run as administrator" and "open location". Packaged apps have none.
    pub fn file(&self) -> Option<&str> {
        (self.kind == Kind::App && self.target.contains(":\\")).then_some(self.target.as_str())
    }
}

/// Icons already extracted, by target: a new read only extracts those of new apps.
static ICONS: Mutex<Option<HashMap<String, Arc<[u8]>>>> = Mutex::new(None);

/// Reads everything, icons included, on a thread of its own.
pub fn read() -> Vec<Item> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let rows = start_menu::apps();
    let mut known = ICONS.lock().unwrap().take().unwrap_or_default();
    let mut kept = HashMap::new();
    let mut items: Vec<Item> = rows
        .into_iter()
        .map(|(name, target, kind)| {
            let icon = if kind != Kind::App {
                None
            } else {
                let icon = known.remove(&target).or_else(|| icons::icon_pixels(&target, ICON_PX).ok().map(Arc::from));
                // a failed icon is not kept: the next read tries it again
                if let Some(i) = &icon {
                    kept.insert(target.clone(), i.clone());
                }
                icon
            };
            Item { name, target, kind, icon, keys: Vec::new() }
        })
        .collect();
    *ICONS.lock().unwrap() = Some(kept);
    let mut seen: HashSet<String> = items.iter().map(|i| i.name.to_lowercase()).collect();
    for &(name, target) in SETTINGS {
        let name = lang::tr(name);
        if seen.insert(name.to_lowercase()) {
            let keys = SETTINGS.iter().find(|s| s.1 == target).and_then(|s| s.0.0.strip_prefix("page:")).map(lang::keywords).unwrap_or_default();
            items.push(Item { name: name.into(), target: target.into(), kind: Kind::Setting, icon: None, keys: keys.iter().map(|k| fold(k)).collect() });
        }
    }
    for (name, path) in start_menu::folder(TASKS) {
        if seen.insert(name.to_lowercase()) {
            items.push(Item { name, target: format!("task:{path}"), kind: Kind::Setting, icon: None, keys: Vec::new() });
        }
    }
    items
}

/// The list with nothing typed: loose apps and folder rows A to Z, the open folder's apps under its row.
pub fn listing(items: &[Item], open: &str) -> Vec<usize> {
    let has_row = |g: &str| items.iter().any(|i| i.kind == Kind::Group && i.target == g);
    let mut v = Vec::new();
    for (i, it) in items.iter().enumerate() {
        if it.kind == Kind::Setting || (it.kind == Kind::App && group_of(&it.target).is_some_and(has_row)) {
            continue;
        }
        v.push(i);
        if it.kind == Kind::Group && it.target == open {
            v.extend((0..items.len()).filter(|&k| items[k].kind == Kind::App && group_of(&items[k].target) == Some(open)));
        }
    }
    v
}

/// How well a folded name matches the folded query: 0 it is the name, 1 the name starts with it, 2 a word does, 3 the
/// word initials do ("vsc" = Visual Studio Code), 4 it is somewhere inside.
fn score(name: &str, q: &str) -> Option<u8> {
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let initials: String = words.iter().filter_map(|w| w.chars().next()).collect();
    if name == q {
        Some(0)
    } else if name.starts_with(q) {
        Some(1)
    } else if words.iter().any(|w| w.starts_with(q)) {
        Some(2)
    } else if q.chars().count() >= 2 && initials.starts_with(q) {
        Some(3)
    } else if name.contains(q) {
        Some(4)
    } else {
        None
    }
}

/// A Settings page whose search words start with the query, ranked as a weak match; short queries skip them, since
/// a letter or two would find half the pages.
fn keyword(keys: &[String], q: &str) -> Option<u8> {
    (q.chars().count() >= 3 && keys.iter().any(|k| k.split(' ').any(|w| w.starts_with(q)))).then_some(4)
}

/// Apps then Settings pages, each by best match, then most launched, then A to Z. Indexes into `items`.
pub fn search(items: &[Item], query: &str, usage: &Usage) -> Vec<usize> {
    let q = fold(query.trim());
    if q.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(u8, u32, usize)> = items
        .iter()
        .enumerate()
        .filter(|(_, it)| it.kind != Kind::Group)
        .filter_map(|(i, it)| {
            let s = score(&fold(&it.name), &q).or_else(|| keyword(&it.keys, &q))?;
            Some((s + if it.kind == Kind::Setting { 5 } else { 0 }, u32::MAX - usage.of(&it.name), i))
        })
        .collect();
    hits.sort_unstable();
    hits.into_iter().take(80).map(|h| h.2).collect()
}

/// How many times each app was launched from Start, by name.
pub struct Usage(HashMap<String, u32>);

impl Usage {
    fn file() -> std::path::PathBuf {
        config::dir().join("start-usage.txt")
    }

    pub fn load() -> Self {
        let text = std::fs::read_to_string(Self::file()).unwrap_or_default();
        Self(text.lines().filter_map(|l| l.rsplit_once('\t')).filter_map(|(k, n)| Some((k.to_string(), n.parse().ok()?))).collect())
    }

    pub fn of(&self, name: &str) -> u32 {
        self.0.get(&name.to_lowercase()).copied().unwrap_or(0)
    }

    pub fn bump(&mut self, name: &str) {
        *self.0.entry(name.to_lowercase()).or_insert(0) += 1;
        let _ = config::write_whole(&Self::file(), &self.0.iter().map(|(k, n)| format!("{k}\t{n}\n")).collect::<String>());
    }
}

/// The `n` apps launched most often from Start, most first, then A to Z; never-launched ones are left out.
pub fn most_used(items: &[Item], usage: &Usage, n: usize) -> Vec<usize> {
    let mut used: Vec<(std::cmp::Reverse<u32>, String, usize)> =
        items.iter().enumerate().filter(|(_, it)| it.kind == Kind::App && usage.of(&it.name) > 0).map(|(i, it)| (std::cmp::Reverse(usage.of(&it.name)), fold(&it.name), i)).collect();
    used.sort_unstable();
    used.dedup_by(|a, b| a.1 == b.1);
    used.into_iter().take(n).map(|u| u.2).collect()
}

/// A Control Panel task only runs through its shell item: Explorer cannot open its path.
pub fn run_task(path: String) {
    crate::apps::let_forward();
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(tasks) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(TASKS), None) else { return };
        let Ok(all) = tasks.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return };
        let mut one = [None];
        while all.Next(&mut one, None).is_ok() {
            let Some(it) = one[0].take() else { return };
            if name_of(&it, SIGDN_PARENTRELATIVEPARSING).as_deref() != Some(path.as_str()) {
                continue;
            }
            let Ok(pidl) = SHGetIDListFromObject(&it) else { return };
            let mut info = SHELLEXECUTEINFOW {
                cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                fMask: SEE_MASK_INVOKEIDLIST,
                lpVerb: w!("open"),
                lpIDList: pidl as *mut _,
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            let _ = ShellExecuteExW(&mut info);
            CoTaskMemFree(Some(pidl as *const _));
            return;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: &str = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\";

    fn item(name: &str, target: &str, kind: Kind) -> Item {
        Item { name: name.into(), target: target.into(), kind, icon: None, keys: Vec::new() }
    }

    #[test]
    fn settings_are_found_by_their_search_words() {
        let mut page = item("Paramètres d'écran", "ms-settings:display", Kind::Setting);
        page.keys = vec!["luminosite".into(), "resolution de l'ecran".into()];
        let items = [item("Lumina", "", Kind::App), page];
        let usage = Usage(HashMap::new());
        assert_eq!(search(&items, "lumi", &usage), vec![0, 1]);
        assert_eq!(search(&items, "resol", &usage), vec![1]);
        assert!(search(&items, "lu", &usage) == vec![0]);
    }

    #[test]
    fn score_ranks_prefix_word_initials_inside() {
        assert_eq!(score("paint", "paint"), Some(0));
        assert_eq!(score("paint", "pa"), Some(1));
        assert_eq!(score("microsoft paint", "pa"), Some(2));
        assert_eq!(score("visual studio code", "vsc"), Some(3));
        assert_eq!(score("repaint", "pa"), Some(4));
        assert_eq!(score("repaint", "x"), None);
    }

    #[test]
    fn listing_folds_folders_and_opens_one() {
        let items = [
            item("Excel", &format!(r"{P}Office\Excel.lnk"), Kind::App),
            item("Office", "Office", Kind::Group),
            item("Steam", &format!(r"{P}Steam\Steam.lnk"), Kind::App),
            item("Word", &format!(r"{P}Office\Word.lnk"), Kind::App),
            item("Son", "ms-settings:sound", Kind::Setting),
        ];
        assert_eq!(listing(&items, ""), vec![1, 2]);
        assert_eq!(listing(&items, "Office"), vec![1, 0, 3, 2]);
    }

    #[test]
    fn most_used_ranks_by_count_then_name_and_skips_the_unused() {
        let items = [item("Steam", "a", Kind::App), item("Discord", "b", Kind::App), item("Firefox", "c", Kind::App), item("Son", "ms-settings:sound", Kind::Setting), item("Calc", "d", Kind::App)];
        let mut usage = Usage(HashMap::new());
        assert!(most_used(&items, &usage, 3).is_empty());
        for (name, n) in [("steam", 2), ("discord", 5), ("firefox", 2), ("son", 9)] {
            usage.0.insert(name.into(), n);
        }
        assert_eq!(most_used(&items, &usage, 3), vec![1, 2, 0]);
        assert_eq!(most_used(&items, &usage, 1), vec![1]);
    }

    #[test]
    fn search_puts_apps_first_then_most_launched() {
        let items = [item("Paint", "", Kind::App), item("Repaint", "", Kind::App), item("Paintbrush", "", Kind::App), item("Pare-feu", "", Kind::Setting), item("Office", "Office", Kind::Group)];
        let mut usage = Usage(HashMap::new());
        assert_eq!(search(&items, "pa", &usage), vec![0, 2, 1, 3]);
        usage.0.insert("paintbrush".into(), 3);
        assert_eq!(search(&items, "pa", &usage), vec![2, 0, 1, 3]);
        assert!(search(&items, "off", &usage).is_empty());
    }
}
