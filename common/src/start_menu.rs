//! The apps of the Start menu, read the way WinRust's Start does: the Start menu shortcuts, folders of several apps as
//! rows, and the packaged apps of the Apps folder that have no shortcut. arasaka-shell's Start lists them, and the
//! settings window adds them to the rail's groups. Needs COM on the calling thread.
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use windows::{
    Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, KF_FLAG_DEFAULT, SHCreateItemFromParsingName, SHGetKnownFolderItem, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING},
    },
    core::{HSTRING, Result},
};

const PROGRAMS: &str = r"\Start Menu\Programs\";

/// Shortcuts that are not apps.
const NOISE: &[&str] = &["uninstall", "désinstall", "desinstall", "readme", "lisez-moi", "manual", "manuel", "website", "site web", "support"];
const NOISE_WORDS: &[&str] = &["help", "aide"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    App,
    /// A Start menu folder of several apps; its target is the folder's name.
    Group,
    Setting,
}

/// The Start menu folder a shortcut sits in: the first one below "Programs".
pub fn group_of(target: &str) -> Option<&str> {
    target.split_once(PROGRAMS)?.1.split_once('\\').map(|p| p.0)
}

fn noise(name: &str) -> bool {
    let n = name.to_lowercase();
    NOISE.iter().any(|w| n.contains(w)) || n.split(|c: char| !c.is_alphanumeric()).any(|w| NOISE_WORDS.contains(&w))
}

/// A shell item's name of the kind asked.
pub fn name_of(item: &IShellItem, kind: SIGDN) -> Option<String> {
    unsafe {
        let p = item.GetDisplayName(kind).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// (display name, parsing name) of everything in a shell folder.
fn children(folder: Result<IShellItem>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(all) = folder.and_then(|f| unsafe { f.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) }) else { return out };
    loop {
        let mut one = [None];
        if unsafe { all.Next(&mut one, None) }.is_err() {
            break;
        }
        let Some(it) = one[0].take() else { break };
        if let (Some(n), Some(p)) = (name_of(&it, SIGDN_NORMALDISPLAY), name_of(&it, SIGDN_PARENTRELATIVEPARSING)) {
            out.push((n, p));
        }
    }
    out
}

fn shortcuts(dir: &Path, depth: u8, out: &mut Vec<(String, String)>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() && depth < 4 {
            shortcuts(&p, depth + 1, out);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
            let name = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
            if !noise(&name) {
                out.push((name, p.to_string_lossy().to_string()));
            }
        }
    }
}

/// Apps and folder rows, A to Z, from the shortcuts and the Apps folder entries: a packaged app or program only joins
/// when no shortcut has its name, and a folder gets a row when it holds several apps.
fn apps_of(mut v: Vec<(String, String)>, apps_folder: Vec<(String, String)>) -> Vec<(String, String, Kind)> {
    let have: HashSet<String> = v.iter().map(|a| a.0.to_lowercase()).collect();
    for (name, id) in apps_folder {
        let app = id.contains('!') || id.to_lowercase().ends_with(".exe") || id.starts_with("Microsoft.Windows.");
        if app && !have.contains(&name.to_lowercase()) && !noise(&name) {
            v.push((name, format!(r"shell:AppsFolder\{id}")));
        }
    }
    // of two shortcuts with one name, the one inside a folder is the app's own
    v.sort_by_key(|a| (fold(&a.0), group_of(&a.1).is_none()));
    v.dedup_by(|a, b| a.0.eq_ignore_ascii_case(&b.0));
    let mut count = BTreeMap::<String, u32>::new();
    v.iter().filter_map(|a| group_of(&a.1)).for_each(|g| *count.entry(g.to_string()).or_default() += 1);
    let groups: Vec<String> = count.into_iter().filter(|c| c.1 > 1).map(|c| c.0).collect();
    // a shortcut outside a folder and named like it (Administrative Tools) only repeats its row; the app inside a
    // folder of its own name (LibreWolf) is the app itself
    let repeats = |a: &(String, String)| groups.iter().any(|g| g.eq_ignore_ascii_case(&a.0) && group_of(&a.1) != Some(g.as_str()));
    let mut out: Vec<_> = v.into_iter().filter(|a| !repeats(a)).map(|(n, t)| (n, t, Kind::App)).collect();
    out.extend(groups.into_iter().map(|g| (g.clone(), g, Kind::Group)));
    out.sort_by_key(|a| fold(&a.0));
    out
}

/// The Start menu's app and folder rows, A to Z: (name, target, kind).
pub fn apps() -> Vec<(String, String, Kind)> {
    let mut lnk = Vec::new();
    for var in ["ProgramData", "APPDATA"] {
        if let Some(b) = std::env::var_os(var) {
            shortcuts(&Path::new(&b).join(r"Microsoft\Windows\Start Menu\Programs"), 0, &mut lnk);
        }
    }
    // the render bench sees only the shortcuts of its own folders
    let installed = if std::env::var_os("ARASAKA_BENCH").is_some() { Vec::new() } else { children(unsafe { SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) }) };
    apps_of(lnk, installed)
}

/// (display name, parsing name) of everything in the shell folder `parsing` names.
pub fn folder(parsing: &str) -> Vec<(String, String)> {
    children(unsafe { SHCreateItemFromParsingName(&HSTRING::from(parsing), None) })
}

/// Lower case without accents, to compare names as people type them.
pub fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'à' | 'â' | 'ä' | 'á' | 'ã' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' | 'í' | 'ì' => 'i',
            'ô' | 'ö' | 'ó' | 'ò' | 'õ' => 'o',
            'ù' | 'û' | 'ü' | 'ú' => 'u',
            'ç' => 'c',
            'ÿ' => 'y',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}


#[cfg(test)]
mod tests {
    use super::*;

    const P: &str = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\";

    #[test]
    fn folders_of_several_apps_get_a_row() {
        let lnk = |n: &str, path: &str| (n.to_string(), format!("{P}{path}"));
        let rows = apps_of(
            vec![
                lnk("Word", r"Office\Word.lnk"),
                lnk("Excel", r"Office\Excel.lnk"),
                lnk("Office", "Office.lnk"),
                lnk("Steam", r"Steam\Steam.lnk"),
                lnk("Paint", "Paint.lnk"),
                lnk("LibreWolf", "LibreWolf.lnk"),
                lnk("LibreWolf", r"LibreWolf\LibreWolf.lnk"),
                lnk("LibreWolf WinUpdater", r"LibreWolf\LibreWolf WinUpdater.lnk"),
            ],
            vec![("Paint".into(), "Microsoft.Paint_8wekyb3d8bbwe!App".into()), ("Calculatrice".into(), "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into()), ("Docs".into(), "https://x".into())],
        );
        let names: Vec<(&str, Kind)> = rows.iter().map(|r| (r.0.as_str(), r.2)).collect();
        assert_eq!(
            names,
            [
                ("Calculatrice", Kind::App),
                ("Excel", Kind::App),
                ("LibreWolf", Kind::App),
                ("LibreWolf", Kind::Group),
                ("LibreWolf WinUpdater", Kind::App),
                ("Office", Kind::Group),
                ("Paint", Kind::App),
                ("Steam", Kind::App),
                ("Word", Kind::App),
            ]
        );
        assert!(rows[2].1.ends_with(r"LibreWolf\LibreWolf.lnk"));
        assert!(rows[6].1.ends_with("Paint.lnk"));
    }

    #[test]
    fn noise_is_left_out() {
        assert!(noise("Uninstall Foo"));
        assert!(noise("Foo Help"));
        assert!(!noise("Helper Tool"));
    }
}
