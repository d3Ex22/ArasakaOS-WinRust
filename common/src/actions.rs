//! The quick actions of arasaka-shell's desktop: the shortcuts of `Actions` in the settings folder, in the order of the
//! number their names start with ("2 Veille.lnk"), labelled without it. The wallpaper button is one of them, an Internet
//! shortcut to `arasaka:next-wallpaper` that the shell runs itself.
use std::{
    io::{Error, ErrorKind},
    path::{Path, PathBuf},
};

/// The number the actions are counted from when they move; the wallpaper button is first made as number 1.
const FIRST: u32 = 2;

pub fn folder() -> PathBuf {
    crate::arasaka::dir().join("Actions")
}

/// The order number a name starts with, and the label after it.
fn split(stem: &str) -> (Option<u32>, &str) {
    let rest = stem.trim_start_matches(|c: char| c.is_ascii_digit());
    (stem[..stem.len() - rest.len()].parse().ok(), rest.trim_start())
}

pub fn label(p: &Path) -> String {
    split(&p.file_stem().unwrap_or_default().to_string_lossy()).1.to_string()
}

/// The actions by number, then by label.
pub fn list(dir: &Path) -> Vec<PathBuf> {
    let link = |p: &PathBuf| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("url"));
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(link).collect();
    files.sort_by_cached_key(|p| {
        let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let (n, l) = split(&stem);
        (n.unwrap_or(u32::MAX), l.to_lowercase())
    });
    files
}

/// The line that makes an Internet shortcut the wallpaper button.
const NEXT_WALLPAPER: &str = "URL=arasaka:next-wallpaper";

pub fn is_wallpaper(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("url")) && std::fs::read_to_string(p).is_ok_and(|t| t.lines().any(|l| l.trim().eq_ignore_ascii_case(NEXT_WALLPAPER)))
}

/// The wallpaper button among the actions.
pub fn wallpaper(all: &[PathBuf]) -> Option<PathBuf> {
    all.iter().find(|p| is_wallpaper(p)).cloned()
}

/// The actions and the wallpaper button among them, its file written first in line, named `label`, when there is none.
pub fn with_wallpaper(dir: &Path, label: &str) -> (Vec<PathBuf>, Option<PathBuf>) {
    let all = list(dir);
    if let Some(w) = wallpaper(&all) {
        return (all, Some(w));
    }
    let file = dir.join(format!("1 {}.url", crate::groups::clean(label).unwrap_or_else(|_| "Wallpaper".into())));
    // unwritable, the actions are shown without it
    let _ = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&file, format!("[InternetShortcut]\r\n{NEXT_WALLPAPER}\r\n")));
    let all = list(dir);
    let w = wallpaper(&all);
    (all, w)
}

/// A label for a new or renamed action: a valid file name no other action has.
fn free_label(dir: &Path, name: &str, except: Option<&Path>) -> std::io::Result<String> {
    let name = crate::groups::clean(name)?;
    if list(dir).iter().any(|p| Some(p.as_path()) != except && label(p).eq_ignore_ascii_case(&name)) {
        return Err(Error::from(ErrorKind::AlreadyExists));
    }
    Ok(name)
}

/// A new action at the end: a shortcut starting `target` with `args`. Needs COM on the calling thread.
pub fn add(dir: &Path, name: &str, target: &str, args: &str) -> std::io::Result<PathBuf> {
    let name = free_label(dir, name, None)?;
    let last = list(dir).iter().filter_map(|p| split(&p.file_stem().unwrap_or_default().to_string_lossy()).0).max();
    std::fs::create_dir_all(dir)?;
    let to = dir.join(format!("{} {name}.lnk", last.map_or(FIRST, |n| n + 1)));
    crate::groups::make_link(&to, target, args).map_err(Error::other)?;
    Ok(to)
}

/// Gives the actions the numbers of their order in `all`.
fn renumber(all: &[PathBuf]) -> std::io::Result<()> {
    for (i, p) in all.iter().enumerate() {
        let ext = p.extension().unwrap_or_default().to_string_lossy();
        let to = p.with_file_name(format!("{} {}.{ext}", FIRST + i as u32, label(p)));
        if to != *p {
            // two actions of one label, written by hand, would take each other's name
            if to.exists() {
                return Err(Error::from(ErrorKind::AlreadyExists));
            }
            std::fs::rename(p, &to)?;
        }
    }
    Ok(())
}

/// Moves an action one place up or down.
pub fn shift(dir: &Path, p: &Path, up: bool) -> std::io::Result<()> {
    let mut all = list(dir);
    let Some(i) = all.iter().position(|q| q == p) else { return Ok(()) };
    let j = if up { i.checked_sub(1) } else { Some(i + 1).filter(|&j| j < all.len()) };
    let Some(j) = j else { return Ok(()) };
    all.swap(i, j);
    renumber(&all)
}

/// Renames an action, keeping its number and its icon.
pub fn rename(dir: &Path, p: &Path, name: &str) -> std::io::Result<PathBuf> {
    let name = free_label(dir, name, Some(p))?;
    let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let number = &stem[..stem.len() - split(&stem).1.len()];
    let ext = p.extension().unwrap_or_default().to_string_lossy();
    let to = p.with_file_name(format!("{number}{name}.{ext}"));
    std::fs::rename(p, &to)?;
    crate::groups::rekey_action(&dir.with_file_name("Apps"), &label(p), &name)?;
    Ok(to)
}

/// The argument that asks the running arasaka-shell for its smart idle now.
pub const IDLE_ARG: &str = "--idle";

/// A shortcut that puts Windows to sleep, as the old theme's "Veille" action did.
fn is_sleep(target: &str, args: &str) -> bool {
    Path::new(target).file_name().is_some_and(|f| f.eq_ignore_ascii_case("rundll32.exe")) && args.trim().eq_ignore_ascii_case("powrprof.dll,SetSuspendState 0,1,0")
}

/// Points the actions that put Windows to sleep at `shell` `--idle`: ArasakaOS's smart idle instead. Their name and
/// icon stay. Needs COM on the calling thread; how many were changed.
pub fn sleep_to_idle(dir: &Path, shell: &Path) -> usize {
    use windows::{
        Win32::{
            System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READWRITE},
            UI::Shell::{IShellLinkW, ShellLink},
        },
        core::{HSTRING, Interface},
    };
    let text = |buf: &[u16]| String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]);
    let lnk = |p: &&PathBuf| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
    list(dir)
        .iter()
        .filter(lnk)
        .filter(|p| unsafe {
            let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return false };
            let Ok(file) = link.cast::<IPersistFile>() else { return false };
            let (mut target, mut args) = ([0u16; 260], [0u16; 1024]);
            let read = file.Load(&HSTRING::from(p.as_os_str()), STGM_READWRITE).is_ok() && link.GetPath(&mut target, std::ptr::null_mut(), 0).is_ok() && link.GetArguments(&mut args).is_ok();
            read && is_sleep(&text(&target), &text(&args))
                && link.SetPath(&HSTRING::from(shell.as_os_str())).is_ok()
                && link.SetArguments(&HSTRING::from(IDLE_ARG)).is_ok()
                && file.Save(None, true).is_ok()
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_sleep_shortcut_turns_into_the_idle() {
        assert!(is_sleep(r"C:\Windows\System32\rundll32.exe", "powrprof.dll,SetSuspendState 0,1,0"));
        assert!(is_sleep(r"C:\WINDOWS\system32\RUNDLL32.EXE", " powrprof.dll,SetSuspendState 0,1,0 "));
        assert!(!is_sleep(r"C:\Windows\System32\rundll32.exe", "powrprof.dll,SetSuspendState 1,1,0"), "hibernate stays");
        assert!(!is_sleep(r"C:\Windows\System32\shutdown.exe", "/s /t 0"));
    }

    fn folder(name: &str, files: &[&str]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("arasaka-actions-{name}-{}", std::process::id())).join("Actions");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for f in files {
            std::fs::write(d.join(f), b"").unwrap();
        }
        d
    }

    fn names(d: &Path) -> Vec<String> {
        list(d).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn the_wallpaper_button_is_made_once_then_moves_like_the_others() {
        let d = folder("wallpaper", &["2 Veille.lnk", "3 Site.url"]);
        let (first, wall) = with_wallpaper(&d, "Fond suivant");
        let (again, _) = with_wallpaper(&d, "Fond suivant");
        shift(&d, wall.as_deref().unwrap(), false).unwrap();
        let (moved, plain) = (names(&d), is_wallpaper(&d.join("3 Site.url")));
        std::fs::remove_dir_all(d.parent().unwrap()).unwrap();
        assert_eq!(first, again);
        assert_eq!(wall, Some(d.join("1 Fond suivant.url")));
        assert_eq!(moved, ["2 Veille.lnk", "3 Fond suivant.url", "4 Site.url"]);
        assert!(!plain);
    }

    #[test]
    fn actions_go_by_number_then_label() {
        let d = folder("list", &["10 Dix.lnk", "2 Veille.lnk", "Sans.url", "3 Éteindre.lnk", "notes.txt"]);
        let got = names(&d);
        std::fs::remove_dir_all(d.parent().unwrap()).unwrap();
        assert_eq!(got, ["2 Veille.lnk", "3 Éteindre.lnk", "10 Dix.lnk", "Sans.url"]);
        assert_eq!(label(Path::new("12 Mon action.lnk")), "Mon action");
        assert_eq!(label(Path::new("Seule.lnk")), "Seule");
    }

    #[test]
    fn a_moved_action_renumbers_them_all() {
        let d = folder("shift", &["2 Veille.lnk", "3 Éteindre.lnk", "7 Site.url"]);
        shift(&d, &d.join("7 Site.url"), true).unwrap();
        let up = names(&d);
        shift(&d, &d.join("2 Veille.lnk"), true).unwrap();
        let top = names(&d);
        std::fs::remove_dir_all(d.parent().unwrap()).unwrap();
        assert_eq!(up, ["2 Veille.lnk", "3 Site.url", "4 Éteindre.lnk"]);
        assert_eq!(top, up, "the first stays first");
    }

    #[test]
    fn two_actions_never_share_a_label() {
        let d = folder("label", &["2 Veille.lnk", "3 Éteindre.lnk"]);
        let taken = rename(&d, &d.join("3 Éteindre.lnk"), "veille").is_err();
        let bad = add(&d, "a/b", "x.exe", "").is_err() || add(&d, "Veille", "x.exe", "").is_ok();
        let apps = d.with_file_name("Apps");
        crate::groups::set_icon(&apps, &crate::groups::action_key("Éteindre"), Some("set:shutdown")).unwrap();
        let to = rename(&d, &d.join("3 Éteindre.lnk"), "Arrêter").unwrap();
        let icons = crate::groups::icons(&apps);
        std::fs::remove_dir_all(d.parent().unwrap()).unwrap();
        assert!(taken && bad);
        assert_eq!(to.file_name().unwrap(), "3 Arrêter.lnk");
        assert_eq!(crate::groups::icon_of(&icons, "action|Arrêter"), Some("set:shutdown"));
    }

    #[test]
    fn a_new_action_is_numbered_last_with_its_arguments() {
        use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        let d = folder("add", &["2 Veille.lnk", "5 Site.url"]);
        let made = add(&d, " Verrouiller ", r"C:\Windows\System32\rundll32.exe", "user32.dll,LockWorkStation").unwrap();
        let first = folder("first", &[]);
        let alone = add(&first, "Seule", r"C:\Windows\System32\shutdown.exe", "/s /t 0").unwrap();
        let ok = made.is_file() && alone.is_file();
        let _ = (std::fs::remove_dir_all(d.parent().unwrap()), std::fs::remove_dir_all(first.parent().unwrap()));
        assert_eq!(made.file_name().unwrap(), "6 Verrouiller.lnk");
        assert_eq!(alone.file_name().unwrap(), "2 Seule.lnk");
        assert!(ok);
    }
}
