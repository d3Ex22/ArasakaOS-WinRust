//! The app groups of arasaka-shell's desktop rail, as files: each folder of `Apps` in the settings folder is a group
//! (its order number dropped from the label), and "#" gathers the shortcuts left loose in `Apps`, on the Desktop and on
//! the public Desktop, and the folders of both Desktops, minus the names already in a group. `order.json` next to
//! `Apps` gives the saved order and the entries and groups taken off the rail. The rail and the settings window both
//! change them here. `icons.json` beside it keeps the icon chosen for a group, an entry or a quick action.
use std::{
    collections::HashSet,
    io::{Error, ErrorKind},
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    sync::Arc,
};

pub const OTHER: &str = "#";

pub struct Item {
    pub name: String,
    pub path: PathBuf,
    /// Premultiplied BGRA pixels of its icon, as the shell reads them.
    pub pixels: Option<Arc<[u8]>>,
}

pub struct Group {
    pub name: String,
    /// Its folder; for "#", `Apps` itself, where its loose shortcuts lie.
    pub dir: PathBuf,
    pub items: Vec<Item>,
    /// The entries taken off this menu, as order.json lists them.
    pub hidden: Vec<String>,
}

/// The folder of the groups; order.json lies beside it.
pub fn apps() -> PathBuf {
    crate::arasaka::dir().join("Apps")
}

fn order_file(apps: &Path) -> PathBuf {
    apps.with_file_name("order.json")
}

pub fn read_order(apps: &Path) -> String {
    std::fs::read_to_string(order_file(apps)).unwrap_or_default()
}

fn edit_order(apps: &Path, change: impl FnOnce(&str) -> String) -> std::io::Result<()> {
    let path = order_file(apps);
    let json = crate::arasaka::read_for_change(&path)?;
    crate::arasaka::write_whole(&path, &change(&json))
}

fn group_dirs(apps: &Path) -> Vec<PathBuf> {
    entries(apps).into_iter().filter(|e| e.path().is_dir()).map(|e| e.path()).collect()
}

/// The group folders, in the menu's order, with their labels, the groups taken off the rail included.
pub fn folders() -> Vec<(String, PathBuf)> {
    let apps = apps();
    ordered(group_dirs(&apps), &strings(&read_order(&apps), "groups")).into_iter().map(|d| (label(&file_name(&d)).to_string(), d)).collect()
}

/// The user's Desktop and the public one, whose shortcuts "#" shows.
pub fn desktops() -> (PathBuf, PathBuf) {
    use windows_sys::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_PublicDesktop};
    use crate::arasaka::user_folder;
    (user_folder(&FOLDERID_Desktop, "Desktop"), user_folder(&FOLDERID_PublicDesktop, r"..\Public\Desktop"))
}

/// Every group with the entries the rail shows in it, the groups taken off the rail included.
pub fn read_all() -> Vec<Group> {
    let (apps, (desktop, public)) = (apps(), desktops());
    let order = read_order(&apps);
    read(&apps, &desktop, &public, &without_groups_hidden(&apps, &order))
}

/// `order` as if every group were on the rail: only its entries stay taken off.
fn without_groups_hidden(apps: &Path, order: &str) -> String {
    let group = |h: &String| Path::new(h).parent().is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(&apps.to_string_lossy()));
    with_strings(order, "hidden", &strings(order, "hidden").into_iter().filter(|h| !group(h)).collect::<Vec<_>>())
}

fn launchable(p: &Path) -> bool {
    p.extension().is_some_and(|e| ["lnk", "url", "exe"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// A shortcut, which the rail may rename or delete; a program or a folder on the Desktop stays as it is.
pub fn shortcut(p: &Path) -> bool {
    p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("url"))
}

fn entries(dir: &Path) -> Vec<std::fs::DirEntry> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().collect()
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// What a menu shows: the name of a folder, the name of a file without its extension.
fn shown_name(p: &Path) -> String {
    if p.is_dir() { file_name(p) } else { p.file_stem().unwrap_or_default().to_string_lossy().into_owned() }
}

/// A group folder's name without the order number it starts with ("01 Jeux AAA").
pub fn label(dir: &str) -> &str {
    let rest = dir.trim_start_matches(|c: char| c.is_ascii_digit());
    if rest.len() < dir.len() && rest.starts_with(char::is_whitespace) { rest.trim_start() } else { dir }
}

/// Names in the saved order first, then the others by name.
fn ordered(mut paths: Vec<PathBuf>, saved: &[String]) -> Vec<PathBuf> {
    paths.sort_by_cached_key(|p| {
        let n = file_name(p);
        (saved.iter().position(|s| *s == n).unwrap_or(usize::MAX), n.to_lowercase())
    });
    paths
}

pub fn read(root: &Path, desktop: &Path, public: &Path, order: &str) -> Vec<Group> {
    let mut taken_off = strings(order, "hidden");
    let hidden: HashSet<String> = taken_off.iter().map(|p| p.to_lowercase()).collect();
    let shown = |p: &PathBuf| !hidden.contains(&p.to_string_lossy().to_lowercase());
    let item = |p: PathBuf| Item { name: shown_name(&p), path: p, pixels: None };
    let mut grouped = HashSet::new();
    let mut out = Vec::new();
    for dir in ordered(group_dirs(root), &strings(order, "groups")) {
        let key = file_name(&dir);
        let files: Vec<PathBuf> = entries(&dir).into_iter().map(|e| e.path()).collect();
        // a hidden group's apps stay out of "#" too
        grouped.extend(files.iter().map(|p| shown_name(p).to_lowercase()));
        let (mine, rest) = taken_off.into_iter().partition(|h| Path::new(h).parent().is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(&dir.to_string_lossy())));
        taken_off = rest;
        if shown(&dir) {
            let items = ordered(files.into_iter().filter(|p| launchable(p) && shown(p)).collect(), &strings(order, &format!("items|{key}")));
            out.push(Group { name: label(&key).to_string(), dir, items: items.into_iter().map(item).collect(), hidden: mine });
        } else {
            taken_off.retain(|h| !h.eq_ignore_ascii_case(&dir.to_string_lossy()));
        }
    }
    let loose = [root, desktop, public].into_iter().flat_map(entries).map(|e| e.path()).filter(|p| p.is_file() && launchable(p));
    let folders = [desktop, public].into_iter().flat_map(entries).filter(|e| {
        let n = e.file_name().to_string_lossy().into_owned();
        e.path().is_dir() && !n.starts_with('_') && e.metadata().is_ok_and(|m| m.file_attributes() & 0x6 == 0)
    });
    let other: Vec<PathBuf> = loose.chain(folders.map(|e| e.path())).filter(|p| grouped.insert(shown_name(p).to_lowercase()) && shown(p)).collect();
    // "#" always shows: its right click makes the first group and brings hidden groups back
    out.push(Group { name: OTHER.to_string(), dir: root.to_path_buf(), items: ordered(other, &strings(order, &format!("items|{OTHER}"))).into_iter().map(item).collect(), hidden: taken_off });
    out
}

/// The group folders taken off the rail.
pub fn hidden_groups(apps: &Path) -> Vec<String> {
    strings(&read_order(apps), "hidden").into_iter().filter(|h| Path::new(h).parent() == Some(apps) && Path::new(h).is_dir()).collect()
}

/// Takes an entry or a group off the rail (`hide`), or puts entries back.
pub fn set_hidden(hide: Option<&Path>, back: &[String]) -> std::io::Result<()> {
    edit_order(&apps(), |json| {
        let mut list: Vec<String> = strings(json, "hidden").into_iter().filter(|h| !back.iter().any(|b| b.eq_ignore_ascii_case(h))).collect();
        list.extend(hide.map(|p| p.to_string_lossy().into_owned()));
        with_strings(json, "hidden", &list)
    })
}

/// The order.json list a folder's entries are kept under: its group's, or "#" for `Apps` and the Desktops.
fn key_of(apps: &Path, dir: &Path) -> String {
    format!("items|{}", if dir.parent() == Some(apps) { file_name(dir) } else { OTHER.to_string() })
}

/// A typed name fit for a file name: trimmed, without the characters Windows refuses.
pub fn clean(name: &str) -> std::io::Result<String> {
    let n = name.trim().trim_end_matches('.').trim_end();
    if n.is_empty() || n.chars().any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c)) {
        return Err(Error::new(ErrorKind::InvalidInput, "invalid name"));
    }
    Ok(n.to_string())
}

/// `path` is `dir` or lies under it, compared without case.
fn under(path: &Path, dir: &Path) -> bool {
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    lower(path).starts_with(lower(dir))
}

/// Renames `from` to `to`, refusing to replace another file; a change of case alone goes through.
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() && !from.to_string_lossy().eq_ignore_ascii_case(&to.to_string_lossy()) {
        return Err(Error::from(ErrorKind::AlreadyExists));
    }
    std::fs::rename(from, to)
}

/// `json` with `old` replaced by `new` in the list under `key`; as it was when the list does not hold it.
fn renamed_in(json: &str, key: &str, old: &str, new: &str) -> String {
    let list = strings(json, key);
    if !list.iter().any(|s| s == old) {
        return json.to_string();
    }
    with_strings(json, key, &list.into_iter().map(|s| if s == old { new.to_string() } else { s }).collect::<Vec<_>>())
}

/// A new group at the end of the rail, numbered after the others ("07 Name").
pub fn create_group(apps: &Path, name: &str) -> std::io::Result<PathBuf> {
    let name = clean(name)?;
    let dirs = group_dirs(apps);
    if name == OTHER || dirs.iter().any(|d| label(&file_name(d)).eq_ignore_ascii_case(&name)) {
        return Err(Error::from(ErrorKind::AlreadyExists));
    }
    let number = |d: &PathBuf| {
        let f = file_name(d);
        f[..f.len() - label(&f).len()].trim().parse::<u32>().ok()
    };
    let dir = apps.join(format!("{:02} {name}", dirs.iter().filter_map(number).max().unwrap_or(0) + 1));
    std::fs::create_dir_all(apps)?;
    std::fs::create_dir(&dir)?;
    let mut order: Vec<String> = ordered(dirs, &strings(&read_order(apps), "groups")).iter().map(|d| file_name(d)).collect();
    order.push(file_name(&dir));
    edit_order(apps, |j| with_strings(j, "groups", &order))?;
    Ok(dir)
}

/// Renames a group's folder, keeping its order number; its place, its entries' order, its hidden entries and the
/// icons chosen for it and its entries follow.
pub fn rename_group(apps: &Path, dir: &Path, name: &str) -> std::io::Result<PathBuf> {
    let name = clean(name)?;
    if name == OTHER {
        return Err(Error::from(ErrorKind::AlreadyExists));
    }
    let old = file_name(dir);
    let new = format!("{}{name}", &old[..old.len() - label(&old).len()]);
    let to = dir.with_file_name(&new);
    rename(dir, &to)?;
    edit_order(apps, |j| {
        let j = renamed_in(j, "groups", &old, &new).replacen(&quoted(&format!("items|{old}")), &quoted(&format!("items|{new}")), 1);
        let hidden: Vec<String> = strings(&j, "hidden")
            .into_iter()
            .map(|h| {
                if !under(Path::new(&h), dir) {
                    return h;
                }
                Path::new(&h).components().skip(dir.components().count()).fold(to.clone(), |p, c| p.join(c)).to_string_lossy().into_owned()
            })
            .collect();
        with_strings(&j, "hidden", &hidden)
    })?;
    edit_icons(apps, |m| {
        rekey(m, &group_key(&old), &group_key(&new));
        rekey(m, &format!("items|{old}|"), &format!("items|{new}|"));
    })?;
    Ok(to)
}

/// Renames a shortcut, keeping its extension, its place in its menu and its icon.
pub fn rename_item(apps: &Path, path: &Path, name: &str) -> std::io::Result<PathBuf> {
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let to = path.with_file_name(format!("{}{ext}", clean(name)?));
    rename(path, &to)?;
    let key = key_of(apps, path.parent().unwrap_or(apps));
    edit_order(apps, |j| renamed_in(j, &key, &file_name(path), &file_name(&to)))?;
    edit_icons(apps, |m| rekey(m, &item_key(apps, path), &item_key(apps, &to)))?;
    Ok(to)
}

/// Puts a shortcut in the folder `dir` at place `at` among `items`, the entries shown there. Moved within `Apps`, its
/// icon with it; copied from the Desktops, which stay as they are: "#" leaves out the original once the copy is in a
/// group.
pub fn move_into(apps: &Path, path: &Path, dir: &Path, items: &[Item], at: usize) -> std::io::Result<()> {
    if !path.is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, "not a shortcut"));
    }
    let inside = path.starts_with(apps);
    // a program itself gets a shortcut to it, not a copy
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let to = if inside || shortcut(path) { dir.join(path.file_name().unwrap_or_default()) } else { dir.join(format!("{}.lnk", stem.trim())) };
    if to.exists() {
        return Err(Error::from(ErrorKind::AlreadyExists));
    }
    if inside {
        std::fs::rename(path, &to)?;
        edit_icons(apps, |m| rekey(m, &item_key(apps, path), &item_key(apps, &to)))?;
    } else if shortcut(path) {
        copy_new(path, &to)?;
    } else {
        add_to(&path.to_string_lossy(), &stem, dir)?;
    }
    let mut names: Vec<String> = items.iter().map(|i| file_name(&i.path)).collect();
    names.insert(at.min(names.len()), file_name(&to));
    edit_order(apps, |j| with_strings(j, &key_of(apps, dir), &names))
}

/// A new group named `name` holding `path`; when `path` cannot go in, the group is taken away again.
pub fn create_group_with(apps: &Path, name: &str, path: &Path) -> std::io::Result<()> {
    let dir = create_group(apps, name)?;
    move_into(apps, path, &dir, &[], 0).inspect_err(|_| {
        if std::fs::remove_dir(&dir).is_ok() {
            let order: Vec<String> = strings(&read_order(apps), "groups").into_iter().filter(|g| *g != file_name(&dir)).collect();
            let _ = edit_order(apps, |j| with_strings(j, "groups", &order));
        }
    })
}

/// Copies `from` to `to`, never over a file already there; a copy that fails leaves no file behind.
pub fn copy_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut src = std::fs::File::open(from)?;
    let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(to)?;
    let copied = std::io::copy(&mut src, &mut out);
    drop(out);
    if copied.is_err() {
        let _ = std::fs::remove_file(to);
    }
    copied.map(drop)
}

/// Puts an app in a group folder: its own shortcut copied, else a new one to the program or the Store app
/// (`shell:AppsFolder\...`). Refused when a shortcut of that name is there already. Needs COM on the calling thread.
pub fn add_to(target: &str, name: &str, dir: &Path) -> std::io::Result<PathBuf> {
    if target.to_ascii_lowercase().ends_with(".lnk") {
        let to = dir.join(Path::new(target).file_name().unwrap_or_default());
        return copy_new(Path::new(target), &to).map(|()| to);
    }
    let file: String = name.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { ' ' } else { c }).collect();
    let to = dir.join(format!("{}.lnk", file.trim()));
    if to.exists() {
        return Err(Error::from(ErrorKind::AlreadyExists));
    }
    make_link(&to, target, "").map_err(Error::other)?;
    Ok(to)
}

/// Adds an app of the Start menu (a shortcut, a program or `shell:AppsFolder\...`) at the end of `g`'s menu.
pub fn add_app(apps: &Path, target: &str, name: &str, g: &Group) -> std::io::Result<()> {
    let to = add_to(target, name, &g.dir)?;
    let mut names: Vec<String> = g.items.iter().map(|i| file_name(&i.path)).collect();
    names.push(file_name(&to));
    edit_order(apps, |j| with_strings(j, &key_of(apps, &g.dir), &names))
}

/// Writes the shortcut `to`, starting `target` with `args`; a `shell:` target is kept as the item it names.
pub fn make_link(to: &Path, target: &str, args: &str) -> windows::core::Result<()> {
    use windows::{
        Win32::{
            System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile},
            UI::Shell::{IShellLinkW, SHParseDisplayName, ShellLink},
        },
        core::{HSTRING, Interface},
    };
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        if target.starts_with("shell:") {
            let mut pidl = std::ptr::null_mut();
            SHParseDisplayName(&HSTRING::from(target), None, &mut pidl, 0, None)?;
            let set = link.SetIDList(pidl);
            CoTaskMemFree(Some(pidl as _));
            set?;
        } else {
            link.SetPath(&HSTRING::from(target))?;
        }
        if !args.is_empty() {
            link.SetArguments(&HSTRING::from(args))?;
        }
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(to.as_os_str()), true)
    }
}

/// Saves a group's entries in the order shown.
pub fn save_items(apps: &Path, g: &Group) -> std::io::Result<()> {
    let names: Vec<String> = g.items.iter().map(|i| file_name(&i.path)).collect();
    edit_order(apps, |j| with_strings(j, &key_of(apps, &g.dir), &names))
}

/// Saves the groups in the order shown; the hidden ones keep their place after them.
pub fn save_groups(apps: &Path, groups: &[Group]) -> std::io::Result<()> {
    let mut names: Vec<String> = groups.iter().filter(|g| g.name != OTHER).map(|g| file_name(&g.dir)).collect();
    edit_order(apps, |j| {
        let rest: Vec<String> = strings(j, "groups").into_iter().filter(|s| !names.contains(s)).collect();
        names.extend(rest);
        with_strings(j, "groups", &names)
    })
}

/// `name` one place up or down in `list`; at an end, or when missing, the list stays.
fn shift(list: &mut [String], name: &str, up: bool) {
    if let Some(i) = list.iter().position(|n| n == name) {
        let j = if up { i.checked_sub(1) } else { Some(i + 1).filter(|&j| j < list.len()) };
        if let Some(j) = j {
            list.swap(i, j);
        }
    }
}

/// Moves a group one place up or down the rail, among all groups, hidden ones included.
pub fn shift_group(apps: &Path, dir: &Path, up: bool) -> std::io::Result<()> {
    let mut names: Vec<String> = ordered(group_dirs(apps), &strings(&read_order(apps), "groups")).iter().map(|d| file_name(d)).collect();
    shift(&mut names, &file_name(dir), up);
    edit_order(apps, |j| with_strings(j, "groups", &names))
}

/// Moves an entry of `g` one place up or down its menu.
pub fn shift_item(apps: &Path, g: &Group, path: &Path, up: bool) -> std::io::Result<()> {
    let mut names: Vec<String> = g.items.iter().map(|i| file_name(&i.path)).collect();
    shift(&mut names, &file_name(path), up);
    edit_order(apps, |j| with_strings(j, &key_of(apps, &g.dir), &names))
}

/// Sends a file or a folder to the Recycle Bin. Windows warns before deleting for good what the bin cannot take.
pub fn recycle(path: &Path) -> std::io::Result<()> {
    use windows_sys::Win32::UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW};
    let from: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
    let flags = FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_SILENT;
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    (op.wFunc, op.pFrom, op.fFlags) = (FO_DELETE, from.as_ptr(), flags as u16);
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc != 0 || op.fAnyOperationsAborted != 0 { Err(Error::other(format!("not recycled: {rc}"))) } else { Ok(()) }
}

/// Sends a group, an entry or a quick action to the Recycle Bin, and forgets what order.json and the icons kept for it.
pub fn delete(apps: &Path, path: &Path) -> std::io::Result<()> {
    let group = path.is_dir() && path.parent() == Some(apps);
    recycle(path)?;
    if group {
        forget_group(apps, path)?;
    }
    forget_icons(apps, path, group)
}

/// Drops a deleted group's place, entry order and hidden entries, itself included, from order.json.
fn forget_group(apps: &Path, dir: &Path) -> std::io::Result<()> {
    let name = file_name(dir);
    edit_order(apps, |j| {
        let items = format!("items|{name}");
        let j = if value_at(j, &items).is_some() { with_strings(j, &items, &[]) } else { j.to_string() };
        let groups: Vec<String> = strings(&j, "groups").into_iter().filter(|g| *g != name).collect();
        let hidden: Vec<String> = strings(&j, "hidden").into_iter().filter(|h| !under(Path::new(h), dir)).collect();
        with_strings(&with_strings(&j, "groups", &groups), "hidden", &hidden)
    })
}

/// Drops the icons of a group (and of its entries), an entry or a quick action that is gone.
fn forget_icons(apps: &Path, path: &Path, group: bool) -> std::io::Result<()> {
    let name = file_name(path);
    let action = path.parent() == Some(apps.with_file_name("Actions").as_path());
    let entries = format!("items|{name}|");
    edit_icons(apps, |m| {
        m.retain(|(k, _)| match (group, action) {
            (true, _) => *k != group_key(&name) && !k.starts_with(&entries),
            (_, true) => *k != action_key(&crate::actions::label(path)),
            _ => *k != item_key(apps, path),
        })
    })
}

/// The broadcast message that tells arasaka-shell the groups, the quick actions or their icons changed: it reads them
/// again.
pub fn changed_msg() -> u32 {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static M: AtomicU32 = AtomicU32::new(0);
    if M.load(Relaxed) == 0 {
        let n: Vec<u16> = "ArasakaGroupsChanged\0".encode_utf16().collect();
        M.store(unsafe { windows_sys::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(n.as_ptr()) }, Relaxed);
    }
    M.load(Relaxed)
}

pub fn tell_changed() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, PostMessageW};
    unsafe { PostMessageW(HWND_BROADCAST, changed_msg(), 0, 0) };
}

/// The key of a group's icon in icons.json, by its folder's name.
pub fn group_key(folder: &str) -> String {
    format!("group|{folder}")
}

/// The key of an entry's icon: its group's list in order.json, then its file name.
pub fn item_key(apps: &Path, path: &Path) -> String {
    format!("{}|{}", key_of(apps, path.parent().unwrap_or(apps)), file_name(path))
}

/// The key of a quick action's icon, by its label.
pub fn action_key(label: &str) -> String {
    format!("action|{label}")
}

fn icons_file(apps: &Path) -> PathBuf {
    apps.with_file_name("icons.json")
}

/// The icons chosen, as (element key, choice) pairs: `set:<name>` for an icon of the active set, `file:<name>` for a
/// picture of the `Icons` folder.
pub fn icons(apps: &Path) -> Vec<(String, String)> {
    let all = all_strings(&std::fs::read_to_string(icons_file(apps)).unwrap_or_default());
    all.chunks_exact(2).map(|p| (p[0].clone(), p[1].clone())).collect()
}

pub fn icon_of<'a>(icons: &'a [(String, String)], key: &str) -> Option<&'a str> {
    icons.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// The picture a `file:` choice names.
pub fn icon_file(apps: &Path, choice: &str) -> Option<PathBuf> {
    Some(apps.with_file_name("Icons").join(choice.strip_prefix("file:")?))
}

/// The size a `w` x `h` picture takes in an `n` square, aspect kept, at least a pixel each way.
pub fn fit(w: u32, h: u32, n: u32) -> (u32, u32) {
    let long = w.max(h).max(1) as u64;
    let side = |s: u32| ((s as u64 * n as u64 + long / 2) / long).clamp(1, n as u64) as u32;
    (side(w), side(h))
}

/// A `w` x `h` premultiplied BGRA picture centred in a transparent `n` square.
pub fn centred(px: &[u8], w: u32, h: u32, n: u32) -> Vec<u8> {
    let mut square = vec![0u8; (n * n * 4) as usize];
    let (x, y) = ((n - w) / 2, (n - h) / 2);
    for (row, line) in px.chunks_exact(w as usize * 4).enumerate() {
        let at = ((y as usize + row) * n as usize + x as usize) * 4;
        square[at..at + line.len()].copy_from_slice(line);
    }
    square
}

fn edit_icons(apps: &Path, change: impl FnOnce(&mut Vec<(String, String)>)) -> std::io::Result<()> {
    let path = icons_file(apps);
    let all = all_strings(&crate::arasaka::read_for_change(&path)?);
    let mut map: Vec<(String, String)> = all.chunks_exact(2).map(|p| (p[0].clone(), p[1].clone())).collect();
    let before = map.clone();
    change(&mut map);
    if map == before {
        return Ok(());
    }
    let body: Vec<String> = map.iter().map(|(k, v)| format!("  {}: {}", quoted(k), quoted(v))).collect();
    crate::arasaka::write_whole(&path, &format!("{{\n{}\n}}\n", body.join(",\n")))
}

/// Sets the icon of `key`, or takes it back to the default with `None`.
pub fn set_icon(apps: &Path, key: &str, choice: Option<&str>) -> std::io::Result<()> {
    edit_icons(apps, |m| {
        m.retain(|(k, _)| k != key);
        m.extend(choice.map(|c| (key.to_string(), c.to_string())));
    })
}

/// Moves the icons of `old` to `new`: the key itself, or, for a prefix ending in '|', every key under it.
fn rekey(map: &mut [(String, String)], old: &str, new: &str) {
    for (k, _) in map.iter_mut() {
        if k == old {
            *k = new.to_string();
        } else if let Some(rest) = k.strip_prefix(old).filter(|_| old.ends_with('|')) {
            *k = format!("{new}{rest}");
        }
    }
}

/// Moves the icon of a quick action renamed from `old` to `new`.
pub fn rekey_action(apps: &Path, old: &str, new: &str) -> std::io::Result<()> {
    edit_icons(apps, |m| rekey(m, &action_key(old), &action_key(new)))
}

/// Copies a picture into the `Icons` folder, under a name of its own, and gives its `file:` choice.
pub fn import_icon(apps: &Path, picture: &Path) -> std::io::Result<String> {
    let dir = apps.with_file_name("Icons");
    std::fs::create_dir_all(&dir)?;
    let stem = picture.file_stem().unwrap_or_default().to_string_lossy();
    let ext = picture.extension().unwrap_or_default().to_string_lossy();
    let mut n = 1;
    loop {
        let name = if n == 1 { format!("custom-{stem}.{ext}") } else { format!("custom-{stem}-{n}.{ext}") };
        match copy_new(picture, &dir.join(&name)) {
            Ok(()) => return Ok(format!("file:{name}")),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    }
}

/// `s` as a JSON string.
fn quoted(s: &str) -> String {
    let mut q = String::from('"');
    for c in s.chars() {
        match c {
            '"' => q.push_str("\\\""),
            '\\' => q.push_str("\\\\"),
            c if (c as u32) < 0x20 => q.push_str(&format!("\\u{:04x}", c as u32)),
            c => q.push(c),
        }
    }
    q + "\""
}

/// Where the value of `"key"` starts in `json`: a list entry with the same text is not a key, as no ':' follows it.
fn value_at(json: &str, key: &str) -> Option<usize> {
    let name = quoted(key);
    let mut from = 0;
    while let Some(i) = json[from..].find(&name) {
        from += i + name.len();
        if let Some(rest) = json[from..].trim_start().strip_prefix(':') {
            return Some(json.len() - rest.len());
        }
    }
    None
}

/// `json` with the list under `"key"` replaced by `values`, or added.
pub fn with_strings(json: &str, key: &str, values: &[String]) -> String {
    let list = format!("[{}]", values.iter().map(|v| quoted(v)).collect::<Vec<_>>().join(", "));
    let name = quoted(key);
    if let Some(at) = value_at(json, key) {
        let open = json[at..].find('[').map(|i| at + i);
        // the closing bracket: the first one outside a string
        let close = open.and_then(|o| {
            let mut quoted = false;
            let mut escaped = false;
            json[o..].char_indices().find(|&(_, c)| {
                let end = !quoted && c == ']';
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    quoted = !quoted;
                }
                end
            }).map(|(i, _)| o + i)
        });
        if let (Some(o), Some(c)) = (open, close) {
            return format!("{}{}{}", &json[..o], list, &json[c + 1..]);
        }
    }
    // one brace off each end: a nested object closing last keeps its own
    let body = json.trim();
    let body = body.strip_prefix('{').unwrap_or(body);
    let body = body.strip_suffix('}').unwrap_or(body).trim();
    if body.is_empty() { format!("{{ {name}: {list} }}") } else { format!("{{ {body}, {name}: {list} }}") }
}

/// The JSON string that `chars` starts inside of, just after its opening quote; leaves `chars` after its closing one.
fn read_string(chars: &mut std::str::Chars) -> String {
    let mut s = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('n') => s.push('\n'),
                Some('t') => s.push('\t'),
                Some('u') => {
                    let hex: String = chars.by_ref().take(4).collect();
                    s.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));
                }
                Some(c) => s.push(c),
                None => break,
            },
            c => s.push(c),
        }
    }
    s
}

/// Every string of `text`, in order: icons.json holds only string keys and string values.
fn all_strings(text: &str) -> Vec<String> {
    let mut chars = text.chars();
    let mut out = Vec::new();
    while let Some(c) = chars.next() {
        if c == '"' {
            out.push(read_string(&mut chars));
        }
    }
    out
}

/// The list of strings under `"key": [...]`. shortcut: reads string arrays only, which is all order.json holds for
/// these keys; use a real parser if it grows nested lists.
pub fn strings(json: &str, key: &str) -> Vec<String> {
    let Some(rest) = value_at(json, key).and_then(|at| json[at..].trim_start().strip_prefix('[')) else { return Vec::new() };
    let mut out = Vec::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            ']' => break,
            '"' => out.push(read_string(&mut chars)),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh folder holding `Apps` (with these group folders), a Desktop and a public Desktop.
    fn tree(name: &str, groups: &[&str]) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("arasaka-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (apps, desk, public) = (root.join("Apps"), root.join("Desktop"), root.join("Public"));
        for d in [&apps, &desk, &public] {
            std::fs::create_dir_all(d).unwrap();
        }
        for g in groups {
            std::fs::create_dir_all(apps.join(g)).unwrap();
        }
        (root, apps, desk, public)
    }

    fn touch(p: &Path) {
        std::fs::write(p, b"").unwrap();
    }

    #[test]
    fn order_json_lists_are_read_with_their_escapes() {
        let json = r#"{ "groups": ["01 Jeux AAA", "04 Jeux Myst\u00E8re"], "hidden": [ "C:\\Users\\Public\\Desktop\\W.lnk" ], "items|01 Jeux AAA": ["No Man\u0027s Sky.url"] }"#;
        assert_eq!(strings(json, "groups"), ["01 Jeux AAA", "04 Jeux Mystère"]);
        assert_eq!(strings(json, "hidden"), [r"C:\Users\Public\Desktop\W.lnk"]);
        assert_eq!(strings(json, "items|01 Jeux AAA"), ["No Man's Sky.url"]);
        assert!(strings(json, "sizes").is_empty());
    }

    #[test]
    fn order_json_lists_are_written_back() {
        let json = r#"{ "groups": ["A"], "hidden": ["C:\\x\\a]b.lnk"], "items|A": ["B"] }"#;
        let back = with_strings(json, "hidden", &[r#"C:\y\q"t.lnk"#.to_string()]);
        assert_eq!(strings(&back, "hidden"), [r#"C:\y\q"t.lnk"#]);
        assert_eq!((strings(&back, "groups"), strings(&back, "items|A")), (vec!["A".to_string()], vec!["B".to_string()]));
        assert_eq!(strings(&with_strings("", "hidden", &["z".into()]), "hidden"), ["z"]);
        assert_eq!(strings(&with_strings(r#"{"groups": []}"#, "hidden", &["z".into()]), "groups"), Vec::<String>::new());
    }

    #[test]
    fn groups_keep_the_saved_order_and_other_takes_the_rest() {
        let (root, apps, desk, public) = tree("read", &["01 Jeux", "02 Outils", "03 Cache"]);
        for d in ["_hidden", "Projets"] {
            std::fs::create_dir_all(desk.join(d)).unwrap();
        }
        for f in ["01 Jeux/B.lnk", "01 Jeux/A.url", "01 Jeux/notes.txt", "02 Outils/Gone.lnk", "03 Cache/Secret.lnk", "Loose.lnk"] {
            touch(&apps.join(f));
        }
        touch(&desk.join("A.lnk"));
        touch(&desk.join("Secret.lnk"));
        touch(&public.join("Shared.lnk"));
        let esc = |p: PathBuf| p.to_string_lossy().replace('\\', "\\\\");
        let (gone, cache) = (esc(apps.join("02 Outils").join("Gone.lnk")), esc(apps.join("03 Cache")));
        let json = format!(r#"{{"items|01 Jeux": ["B.lnk"], "hidden": ["{gone}", "{cache}"]}}"#);
        let groups = read(&apps, &desk, &public, &json);
        std::fs::write(order_file(&apps), &json).unwrap();
        let hidden = hidden_groups(&apps);
        std::fs::remove_dir_all(&root).unwrap();
        let names: Vec<(&str, Vec<&str>)> = groups.iter().map(|g| (g.name.as_str(), g.items.iter().map(|i| i.name.as_str()).collect())).collect();
        assert_eq!(names, [("Jeux", vec!["B", "A"]), ("Outils", vec![]), (OTHER, vec!["Loose", "Projets", "Shared"])]);
        assert_eq!(groups[1].hidden.len(), 1);
        assert!(groups[2].hidden.is_empty());
        assert_eq!(hidden.len(), 1);
        assert!(read(&apps, &desk, &public, "").iter().any(|g| g.name == OTHER), "# shows even with nothing in it");
    }

    #[test]
    fn new_groups_are_numbered_after_the_others_and_come_last() {
        let (root, apps, ..) = tree("create", &["01 Jeux", "05 Outils"]);
        std::fs::write(order_file(&apps), r#"{"groups": ["05 Outils", "01 Jeux"]}"#).unwrap();
        let made = create_group(&apps, "  Musique ").unwrap();
        let dup = create_group(&apps, "jeux").is_err();
        let bad = create_group(&apps, "a/b").is_err() || create_group(&apps, "  ").is_ok();
        let groups = strings(&read_order(&apps), "groups");
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(file_name(&made), "06 Musique");
        assert_eq!(groups, ["05 Outils", "01 Jeux", "06 Musique"]);
        assert!(dup && bad);
    }

    #[test]
    fn a_renamed_group_keeps_its_number_place_order_hidden_entries_and_icons() {
        let (root, apps, ..) = tree("rename", &["03 Jeux", "04 Outils", "03 Taken"]);
        let old = apps.join("03 Jeux");
        let esc = |p: PathBuf| p.to_string_lossy().replace('\\', "\\\\");
        let (hidden, group, other) = (esc(old.join("X.lnk")), esc(old.clone()), esc(apps.join("03 Jeux 2")));
        std::fs::write(order_file(&apps), format!(r#"{{"groups": ["04 Outils", "03 Jeux"], "items|03 Jeux": ["B.lnk", "A.lnk"], "hidden": ["{hidden}", "{group}", "{other}"]}}"#)).unwrap();
        set_icon(&apps, &group_key("03 Jeux"), Some("set:music")).unwrap();
        set_icon(&apps, &item_key(&apps, &old.join("B.lnk")), Some("file:b.png")).unwrap();
        set_icon(&apps, &group_key("03 Jeux 2"), Some("set:mail")).unwrap();
        let taken = rename_group(&apps, &old, "Taken").is_err();
        let to = rename_group(&apps, &old, "Games").unwrap();
        let (json, icons) = (read_order(&apps), icons(&apps));
        let moved = to.is_dir() && !old.exists();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(file_name(&to), "03 Games");
        assert!(moved && taken);
        assert_eq!(strings(&json, "groups"), ["04 Outils", "03 Games"]);
        assert_eq!(strings(&json, "items|03 Games"), ["B.lnk", "A.lnk"]);
        assert!(strings(&json, "items|03 Jeux").is_empty());
        assert_eq!(strings(&json, "hidden"), [to.join("X.lnk").to_string_lossy(), to.to_string_lossy(), apps.join("03 Jeux 2").to_string_lossy()]);
        assert_eq!(icon_of(&icons, "group|03 Games"), Some("set:music"));
        assert_eq!(icon_of(&icons, "items|03 Games|B.lnk"), Some("file:b.png"));
        assert_eq!(icon_of(&icons, "group|03 Jeux 2"), Some("set:mail"), "a longer name is not under the old one");
        assert_eq!(label("Sans numéro"), "Sans numéro");
    }

    #[test]
    fn a_renamed_shortcut_keeps_its_extension_place_and_icon() {
        let (root, apps, ..) = tree("item", &["01 Jeux"]);
        let dir = apps.join("01 Jeux");
        for f in ["A.lnk", "B.url"] {
            touch(&dir.join(f));
        }
        std::fs::write(order_file(&apps), r#"{"items|01 Jeux": ["B.url", "A.lnk"]}"#).unwrap();
        set_icon(&apps, &item_key(&apps, &dir.join("B.url")), Some("set:browser")).unwrap();
        let to = rename_item(&apps, &dir.join("B.url"), "Site").unwrap();
        let case = rename_item(&apps, &dir.join("A.lnk"), "a").is_ok();
        let (json, icons) = (read_order(&apps), icons(&apps));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(file_name(&to), "Site.url");
        assert_eq!(strings(&json, "items|01 Jeux"), ["Site.url", "a.lnk"]);
        assert_eq!(icons, [("items|01 Jeux|Site.url".to_string(), "set:browser".to_string())]);
        assert!(case);
    }

    #[test]
    fn a_list_entry_named_like_a_key_is_not_the_key() {
        let json = r#"{ "groups": ["hidden", "02 Outils"], "hidden": ["C:\\a.lnk"] }"#;
        assert_eq!(strings(json, "hidden"), ["C:\\a.lnk"]);
        let json = with_strings(json, "hidden", &["C:\\b.lnk".into()]);
        assert_eq!(strings(&json, "groups"), ["hidden", "02 Outils"]);
        assert_eq!(strings(&json, "hidden"), ["C:\\b.lnk"]);
    }

    #[test]
    fn a_new_group_whose_app_cannot_go_in_is_taken_away() {
        let (root, apps, desk, _) = tree("with", &["01 Jeux"]);
        assert!(create_group_with(&apps, "Outils", &desk.join("missing.lnk")).is_err());
        assert_eq!(group_dirs(&apps), [apps.join("01 Jeux")]);
        assert!(!strings(&read_order(&apps), "groups").iter().any(|g| g.contains("Outils")));
        create_group_with(&apps, "Outils", &{
            touch(&desk.join("A.lnk"));
            desk.join("A.lnk")
        })
        .unwrap();
        assert!(apps.join("02 Outils").join("A.lnk").is_file());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_program_on_the_desktop_gets_a_shortcut_not_a_copy() {
        use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        let (root, apps, desk, _) = tree("exe", &["01 Jeux"]);
        touch(&desk.join("Tool.exe"));
        move_into(&apps, &desk.join("Tool.exe"), &apps.join("01 Jeux"), &[], 0).unwrap();
        assert!(apps.join("01 Jeux").join("Tool.lnk").is_file());
        assert!(!apps.join("01 Jeux").join("Tool.exe").exists());
        assert!(move_into(&apps, &desk.join("Tool.exe"), &apps.join("01 Jeux"), &[], 0).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn shortcuts_move_between_groups_with_their_icon_and_desktop_ones_are_copied() {
        let (root, apps, desk, _) = tree("move", &["01 Jeux", "02 Outils"]);
        let (jeux, outils) = (apps.join("01 Jeux"), apps.join("02 Outils"));
        for p in [jeux.join("A.lnk"), outils.join("B.lnk"), outils.join("C.lnk"), desk.join("D.lnk")] {
            touch(&p);
        }
        set_icon(&apps, &item_key(&apps, &jeux.join("A.lnk")), Some("set:terminal")).unwrap();
        let shown = |names: &[&str]| names.iter().map(|n| Item { name: n.to_string(), path: outils.join(n), pixels: None }).collect::<Vec<_>>();
        move_into(&apps, &jeux.join("A.lnk"), &outils, &shown(&["B.lnk", "C.lnk"]), 1).unwrap();
        move_into(&apps, &desk.join("D.lnk"), &outils, &shown(&["B.lnk", "A.lnk", "C.lnk"]), usize::MAX).unwrap();
        let again = move_into(&apps, &desk.join("D.lnk"), &outils, &[], 0).is_err();
        move_into(&apps, &outils.join("C.lnk"), &apps, &[], 0).unwrap();
        let (json, icons) = (read_order(&apps), icons(&apps));
        let files = (jeux.join("A.lnk").exists(), outils.join("A.lnk").exists(), desk.join("D.lnk").exists(), outils.join("D.lnk").exists(), apps.join("C.lnk").exists());
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(files, (false, true, true, true, true));
        assert!(again);
        assert_eq!(strings(&json, "items|02 Outils"), ["B.lnk", "A.lnk", "C.lnk", "D.lnk"]);
        assert_eq!(strings(&json, &format!("items|{OTHER}")), ["C.lnk"]);
        assert_eq!(icon_of(&icons, "items|02 Outils|A.lnk"), Some("set:terminal"));
    }

    #[test]
    fn the_group_order_saved_keeps_hidden_groups_after_the_shown_ones() {
        let (root, apps, ..) = tree("save", &[]);
        std::fs::write(order_file(&apps), r#"{"groups": ["01 A", "02 B", "03 C"]}"#).unwrap();
        let g = |n: &str, dir: PathBuf| Group { name: n.into(), dir, items: Vec::new(), hidden: Vec::new() };
        save_groups(&apps, &[g("C", apps.join("03 C")), g("A", apps.join("01 A")), g(OTHER, apps.clone())]).unwrap();
        let json = read_order(&apps);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(strings(&json, "groups"), ["03 C", "01 A", "02 B"]);
    }

    #[test]
    fn groups_and_entries_move_one_place_and_stop_at_the_ends() {
        let (root, apps, ..) = tree("shift", &["01 A", "02 B", "03 C"]);
        std::fs::write(order_file(&apps), r#"{"groups": ["02 B", "01 A", "03 C"], "sizes": {"01 A": {"w": 1}}}"#).unwrap();
        shift_group(&apps, &apps.join("03 C"), true).unwrap();
        shift_group(&apps, &apps.join("02 B"), true).unwrap();
        let groups = strings(&read_order(&apps), "groups");
        let g = Group { name: "A".into(), dir: apps.join("01 A"), items: ["x.lnk", "y.lnk", "z.lnk"].iter().map(|n| Item { name: n.to_string(), path: apps.join("01 A").join(n), pixels: None }).collect(), hidden: Vec::new() };
        shift_item(&apps, &g, &g.items[2].path, false).unwrap();
        let last = strings(&read_order(&apps), "items|01 A");
        shift_item(&apps, &g, &g.items[0].path, false).unwrap();
        let json = read_order(&apps);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(groups, ["02 B", "03 C", "01 A"]);
        assert_eq!(last, ["x.lnk", "y.lnk", "z.lnk"]);
        assert_eq!(strings(&json, "items|01 A"), ["y.lnk", "x.lnk", "z.lnk"]);
        assert!(json.contains(r#""sizes": {"01 A": {"w": 1}}"#), "other keys stay as written");
    }

    #[test]
    fn icons_are_set_kept_and_taken_back() {
        let (root, apps, ..) = tree("icons", &[]);
        set_icon(&apps, "group|01 A", Some("set:music")).unwrap();
        set_icon(&apps, r#"items|#|Q"x\y.lnk"#, Some("file:q.png")).unwrap();
        set_icon(&apps, "group|01 A", Some("set:mail")).unwrap();
        let both = icons(&apps);
        set_icon(&apps, "group|01 A", None).unwrap();
        rekey_action(&apps, "Veille", "Dormir").unwrap();
        let after = icons(&apps);
        let picture = root.join("logo.png");
        std::fs::write(&picture, b"png").unwrap();
        let (first, second) = (import_icon(&apps, &picture).unwrap(), import_icon(&apps, &picture).unwrap());
        let copied = icon_file(&apps, &second).is_some_and(|p| p.is_file());
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(icon_of(&both, "group|01 A"), Some("set:mail"));
        assert_eq!(icon_of(&both, r#"items|#|Q"x\y.lnk"#), Some("file:q.png"));
        assert_eq!(after.len(), 1);
        assert_eq!((first.as_str(), second.as_str()), ("file:custom-logo.png", "file:custom-logo-2.png"));
        assert!(copied);
    }

    #[test]
    fn an_added_app_goes_last_in_its_group() {
        let (root, apps, ..) = tree("add-app", &["01 A"]);
        let g = Group { name: "A".into(), dir: apps.join("01 A"), items: vec![Item { name: "b".into(), path: apps.join(r"01 A\b.lnk"), pixels: None }], hidden: Vec::new() };
        touch(&root.join("x.lnk"));
        add_app(&apps, &root.join("x.lnk").to_string_lossy(), "x", &g).unwrap();
        let again = add_app(&apps, &root.join("x.lnk").to_string_lossy(), "x", &g);
        let (order, copied) = (read_order(&apps), apps.join(r"01 A\x.lnk").is_file());
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(strings(&order, "items|01 A"), ["b.lnk", "x.lnk"]);
        assert!(copied && again.is_err());
    }

    #[test]
    fn hidden_groups_are_read_for_the_settings() {
        let (root, apps, desk, public) = tree("read-all", &["01 A"]);
        let (a, b) = (apps.join(r"01 A\a.lnk"), apps.join(r"01 A\b.lnk"));
        touch(&a);
        touch(&b);
        let order = with_strings("{}", "hidden", &[apps.join("01 A").to_string_lossy().into_owned(), b.to_string_lossy().into_owned()]);
        let (rail, all) = (read(&apps, &desk, &public, &order), read(&apps, &desk, &public, &without_groups_hidden(&apps, &order)));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(rail.len(), 1);
        assert_eq!(all[0].items.iter().map(|i| i.path.clone()).collect::<Vec<_>>(), [a]);
    }

    #[test]
    fn pictures_fit_their_square() {
        assert_eq!(fit(200, 100, 32), (32, 16));
        assert_eq!(fit(10, 300, 30), (1, 30));
        assert_eq!(fit(16, 16, 48), (48, 48));
        assert_eq!(fit(0, 0, 8), (1, 1));
        let one = centred(&[1, 2, 3, 4], 1, 1, 3);
        assert_eq!((&one[16..20], one.iter().map(|&b| b as u32).sum::<u32>()), (&[1, 2, 3, 4][..], 10));
    }

    #[test]
    fn a_deleted_group_leaves_nothing_in_order_json() {
        let (root, apps, ..) = tree("forget-group", &["01 A", "01 AB"]);
        let (a, ab) = (apps.join("01 A"), apps.join("01 AB"));
        let hidden = [a.clone(), a.join("x.lnk"), ab.clone(), ab.join("y.lnk")].map(|p| p.to_string_lossy().into_owned());
        let order = with_strings(&with_strings(&with_strings("{}", "groups", &["01 AB".into(), "01 A".into()]), "items|01 A", &["x.lnk".into()]), "hidden", &hidden);
        std::fs::write(order_file(&apps), order).unwrap();
        forget_group(&apps, &a).unwrap();
        let json = read_order(&apps);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(strings(&json, "groups"), ["01 AB"]);
        assert!(strings(&json, "items|01 A").is_empty());
        assert_eq!(strings(&json, "hidden"), hidden[2..]);
    }

    #[test]
    fn a_failed_copy_leaves_no_file() {
        let (root, apps, ..) = tree("copy-new", &[]);
        let to = apps.join("x.lnk");
        assert!(copy_new(&root.join("missing.lnk"), &to).is_err());
        let left = to.exists();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(!left);
    }

    #[test]
    fn deleted_things_lose_their_icons() {
        let (root, apps, ..) = tree("forget", &["01 A"]);
        for k in ["group|01 A", "items|01 A|x.lnk", "items|#|y.lnk", "action|Veille", "group|02 B"] {
            set_icon(&apps, k, Some("set:music")).unwrap();
        }
        forget_icons(&apps, &apps.join("01 A"), true).unwrap();
        forget_icons(&apps, &apps.join("y.lnk"), false).unwrap();
        forget_icons(&apps, &root.join(r"Actions\2 Veille.lnk"), false).unwrap();
        let left = icons(&apps);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(left, [("group|02 B".to_string(), "set:music".to_string())]);
    }
}
