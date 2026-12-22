//! ArasakaOS's settings folder, shared by arasaka-shell and the explorer's "Pin to the dock".
use std::path::{Path, PathBuf};

/// `%LOCALAPPDATA%\ArasakaOS-Data`, hidden. It sits apart from `%LOCALAPPDATA%\ArasakaOS`, the program folder the
/// installer rewrites, so no deployment or removal can reach it. The old `Documents\ArasakaOS` stays in use until
/// `migrate` has moved it.
pub fn dir() -> PathBuf {
    let new = data_dir();
    if new.is_dir() || crate::SANDBOX {
        return new;
    }
    let old = legacy_dir();
    if old.is_dir() { old } else { new }
}

/// ArasakaOS is installed: its shell sits in its Program Files folder.
pub fn installed() -> bool {
    crate::program_files().join(r"ArasakaOS\arasaka-shell.exe").is_file()
}

/// The argument that tells arasaka-shell it was started again by itself.
pub const RESTART_ARG: &str = "--again";
/// With it, the card went again while the shell started: the processor draws.
pub const SOFT_ARG: &str = "--soft";
/// Leads the seconds before the card is tried again.
pub const WAIT_ARG: &str = "--card-wait=";

/// Whether arasaka-shell started with `args` is the desktop itself, not one of its helpers or tools.
pub fn is_desktop(args: &str) -> bool {
    args.split_whitespace().all(|a| a == RESTART_ARG || a == SOFT_ARG || a.starts_with(WAIT_ARG))
}

/// How long after its last start a part of the desktop that died is started again, after `count` starts in a row: three
/// at once, then 10 s, 20, 40, and every minute from there. It never ends: nothing else would bring the desktop back.
pub fn restart_wait(count: u32) -> std::time::Duration {
    std::time::Duration::from_secs(if count < 3 { 0 } else { (10 << (count - 3).min(3)).min(60) })
}

fn data_dir() -> PathBuf {
    crate::env_dir("LOCALAPPDATA").unwrap_or_default().join("ArasakaOS-Data")
}

/// A known folder (`FOLDERID_...`) where the user has put it.
pub fn known_folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    use windows_sys::Win32::{System::Com::CoTaskMemFree, UI::Shell::SHGetKnownFolderPath};
    let mut p = std::ptr::null_mut();
    unsafe {
        let ok = SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut p) == 0;
        let s = ok.then(|| String::from_utf16_lossy(std::slice::from_raw_parts(p, (0..).take_while(|&i| *p.add(i) != 0).count())));
        CoTaskMemFree(p as _);
        s.map(PathBuf::from)
    }
}

/// A known folder of the user's, `fallback` under the profile when Windows does not say. The render bench's own, under
/// `%LOCALAPPDATA%\Known`: never this machine's desktop or downloads.
pub fn user_folder(id: &windows_sys::core::GUID, fallback: &str) -> PathBuf {
    if crate::bench::on() {
        return crate::env_dir("LOCALAPPDATA").unwrap_or_default().join("Known").join(fallback.trim_start_matches(r"..\"));
    }
    known_folder(id).unwrap_or_else(|| PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join(fallback))
}

pub fn downloads() -> PathBuf {
    user_folder(&windows_sys::Win32::UI::Shell::FOLDERID_Downloads, "Downloads")
}

fn legacy_dir() -> PathBuf {
    known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_Documents).unwrap_or_else(|| PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join("Documents")).join("ArasakaOS")
}

/// Moves `Documents\ArasakaOS` into the data folder once, or creates that folder, and keeps it hidden. Run at the
/// shell's start, before anything reads the settings. `recycle` sends a folder to the Recycle Bin.
pub fn migrate(recycle: impl Fn(&Path) -> std::io::Result<()>) {
    let new = data_dir();
    if let Some(msg) = move_folder(&legacy_dir(), &new, recycle) {
        crate::shell_log(&msg);
    }
    if new.is_dir() {
        hide(&new);
    }
}

/// Moves `old` to `new` unless `new` exists: a rename on the same volume, else a verified copy whose source then goes
/// to the Recycle Bin. `new` only ever appears complete, and `old` is kept whenever anything fails. Returns what to log.
fn move_folder(old: &Path, new: &Path, recycle: impl Fn(&Path) -> std::io::Result<()>) -> Option<String> {
    if new.exists() {
        return None;
    }
    if !old.is_dir() {
        return std::fs::create_dir_all(new).err().map(|e| format!("data folder {} not created: {e}", new.display()));
    }
    if std::fs::rename(old, new).is_ok() {
        repoint(old, new);
        return Some(format!("settings moved from {} to {}", old.display(), new.display()));
    }
    Some(match copy_over(old, new) {
        Err(e) => format!("settings not moved from {}, still used there: {e}", old.display()),
        Ok((files, bytes)) => {
            repoint(old, new);
            match recycle(old) {
                Ok(()) => format!("settings copied to {}: {files} files, {bytes} bytes; old folder sent to the Recycle Bin", new.display()),
                Err(e) => format!("settings copied to {}: {files} files, {bytes} bytes; old folder {} kept: {e}", new.display(), old.display()),
            }
        }
    })
}

/// The pins in dock.txt and the hidden entries in order.json name their files by full path: those inside the old
/// folder are pointed at the new one, as written in each file (order.json escapes its backslashes).
fn repoint(old: &Path, new: &Path) {
    let (from, to) = (old.to_string_lossy(), new.to_string_lossy());
    for (file, from, to) in [("dock.txt", from.to_string(), to.to_string()), ("order.json", from.replace('\\', "\\\\"), to.replace('\\', "\\\\"))] {
        let path = new.join(file);
        if let Ok(text) = std::fs::read_to_string(&path).map(|t| t.replace(&from, &to)) {
            let _ = write_whole(&path, &text);
        }
    }
}

/// Copies `old` into a staging folder beside `new`, checks that both hold the same files and sizes, then renames the
/// copy into place. A failed copy is removed.
fn copy_over(old: &Path, new: &Path) -> std::io::Result<(u64, u64)> {
    let mut name = new.file_name().unwrap_or_default().to_owned();
    name.push(format!(".partial-{}", std::process::id()));
    let part = new.with_file_name(name);
    let done = copy_tree(old, &part).and_then(|copied| {
        if tally(old)? != copied || tally(&part)? != copied {
            return Err(std::io::Error::other("the copy does not match the source"));
        }
        std::fs::rename(&part, new).map(|()| copied)
    });
    if done.is_err() {
        let _ = std::fs::remove_dir_all(&part);
    }
    done
}

/// Copies a folder tree, folder attributes included, and returns its file count and size. A link inside stops it:
/// following one could copy what is not ours.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<(u64, u64)> {
    use std::os::windows::fs::MetadataExt;
    std::fs::create_dir(to)?;
    let mut n = (0, 0);
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let t = e.file_type()?;
        let (files, bytes) = if t.is_symlink() {
            return Err(std::io::Error::other(format!("{} is a link", e.path().display())));
        } else if t.is_dir() {
            copy_tree(&e.path(), &to.join(e.file_name()))?
        } else {
            (1, std::fs::copy(e.path(), to.join(e.file_name()))?)
        };
        n = (n.0 + files, n.1 + bytes);
    }
    set_attributes(to, std::fs::metadata(from)?.file_attributes());
    Ok(n)
}

/// File count and total size of a folder tree.
fn tally(dir: &Path) -> std::io::Result<(u64, u64)> {
    let mut n = (0, 0);
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let (files, bytes) = if e.file_type()?.is_dir() { tally(&e.path())? } else { (1, e.metadata()?.len()) };
        n = (n.0 + files, n.1 + bytes);
    }
    Ok(n)
}

fn hide(dir: &Path) {
    use std::os::windows::fs::MetadataExt;
    if let Ok(m) = std::fs::metadata(dir) {
        set_attributes(dir, m.file_attributes() | windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN);
    }
}

fn set_attributes(path: &Path, attributes: u32) {
    use std::os::windows::ffi::OsStrExt;
    let w: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe { windows_sys::Win32::Storage::FileSystem::SetFileAttributesW(w.as_ptr(), attributes) };
}

/// A file of ours to rewrite: empty when there is none yet, but any other failure stops the change, or the file would
/// be written back from nothing.
pub fn read_for_change(path: &Path) -> std::io::Result<String> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        r => r,
    }
}

/// Writes through a temporary file, so a crash midway leaves the old file whole and a reader never sees it half
/// written. The temporary name carries the process id: two programs write some of these files.
pub fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let done = std::fs::File::create(&tmp)
        .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()).and_then(|()| f.sync_all()))
        .and_then(|()| rename_patiently(&tmp, path, std::time::Duration::from_secs(1)));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// Renames over `to`, tried again for `most` while Windows refuses it: a program that looks at each file just written, an
/// indexer or an antivirus, holds one written twice in a row for a few hundred ms.
fn rename_patiently(from: &Path, to: &Path, most: std::time::Duration) -> std::io::Result<()> {
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
    let since = std::time::Instant::now();
    loop {
        match std::fs::rename(from, to) {
            Err(e) if e.raw_os_error().is_some_and(|c| [ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION].contains(&(c as u32))) && since.elapsed() < most => std::thread::sleep(std::time::Duration::from_millis(10)),
            r => return r,
        }
    }
}

/// What follows `"key":` for each place `key` is a key in `json`, trimmed. The same text can also be a value
/// (`"menuStyle": "wipe"`), so only an occurrence followed by `:` counts. Allocates nothing: the shell asks per frame.
fn after_key<'a>(json: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    let mut from = 0;
    std::iter::from_fn(move || {
        while let Some(i) = json[from..].find(key).filter(|_| !key.is_empty()) {
            let at = from + i;
            from = at + key.len();
            let quoted = json[..at].ends_with('"') && json[from..].starts_with('"');
            if let Some(rest) = json[from..].strip_prefix('"').filter(|_| quoted).and_then(|r| r.trim_start().strip_prefix(':')) {
                return Some(rest.trim_start());
            }
        }
        None
    })
}

/// Where a section's object starts in theme.json: just after the `{` of `"section": {`. A key can also name a flag
/// elsewhere (`"idle": true` among the animations), so only the occurrence that opens an object counts.
fn section_start(json: &str, section: &str) -> Option<usize> {
    after_key(json, section).find(|r| r.starts_with('{')).map(|r| json.len() - r.len() + 1)
}

/// The value of `key` in theme.json's `section` (or at the top level), as written: a number, true, false or a
/// "string". shortcut: a flat scan, as theme.json has no array of objects and unique keys per section; use a JSON
/// parser if it ever gets deeper.
pub fn theme_value(json: &str, section: Option<&str>, key: &str) -> Option<String> {
    let (start, end) = scope(json, section)?;
    value(&json[start..end], key).map(str::to_string)
}

/// The body of a section's flat object in theme.json, without its braces; empty when there is none.
pub fn section<'a>(json: &'a str, section: &str) -> &'a str {
    scope(json, Some(section)).map_or("", |(a, b)| &json[a..b])
}

/// The value of `key` in `text` (theme.json or one of its sections), as written.
pub fn value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    value_at(text, key).map(|(at, len)| &text[at..at + len])
}

/// The part of theme.json a key is looked for in: a section's flat object, or the whole file.
fn scope(json: &str, section: Option<&str>) -> Option<(usize, usize)> {
    match section {
        Some(s) => section_start(json, s).and_then(|a| Some((a, a + json[a..].find('}')?))),
        None => Some((json.find('{')? + 1, json.len())),
    }
}

/// Where `key`'s value starts in `json` and how long it is.
fn value_at(json: &str, key: &str) -> Option<(usize, usize)> {
    let rest = after_key(json, key).next()?;
    let len = if let Some(s) = rest.strip_prefix('"') { s.find('"')? + 2 } else { rest.find([',', '}', '\r', '\n']).unwrap_or(rest.len()) };
    Some((json.len() - rest.len(), rest[..len].trim_end().len()))
}

/// Sets `key` in `section` of theme.json to `value` (written as is: `true`, `0.4`, `"desk"`); a missing key is added
/// at the start of its section. The shell watches the folder and reads the file again at once.
pub fn set_theme_value(section: Option<&str>, key: &str, value: &str) -> std::io::Result<()> {
    let path = dir().join("theme.json");
    let json = read_for_change(&path)?;
    let out = with_value(&json, section, key, value).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "theme.json is not an object"))?;
    write_whole(&path, &out)
}

/// `json` with `key` set to `value`, in `section`, which is added at the end when missing. A blank `json` (no
/// theme.json yet) counts as `{}`.
fn with_value(json: &str, section: Option<&str>, key: &str, value: &str) -> Option<String> {
    let json = if json.trim().is_empty() { "{}" } else { json };
    let Some((start, end)) = scope(json, section) else {
        let head = json[..json.rfind('}')?].trim_end();
        let comma = if head.ends_with('{') { "" } else { "," };
        return Some(format!("{head}{comma}\n  \"{}\": {{ \"{key}\": {value} }}\n}}\n", section?));
    };
    Some(match value_at(&json[start..end], key) {
        Some((at, len)) => format!("{}{value}{}", &json[..start + at], &json[start + at + len..]),
        None => {
            let comma = if json[start..].trim_start().starts_with('}') { "" } else { "," };
            format!("{} \"{key}\": {value}{comma}{}", &json[..start], &json[start..])
        }
    })
}

/// The mapping arasaka-shell shares with its elevated key helper.
pub const KEYS_SHARED: &str = "Local\\arasaka-keys";
/// Where the mapping says the installed helper is older than the shell, a byte.
pub const KEYS_STALE_AT: usize = 36;

/// What the key hooks measured since the mapping was made, at its start: the settings window shows it, so a session
/// can tell whether a hook ever held the keyboard up.
#[repr(C)]
#[derive(Default)]
pub struct KeyStats {
    /// The longest a key waited on a hook, ms.
    pub max_ms: std::sync::atomic::AtomicU32,
    /// Keys a hook injected.
    pub injected: std::sync::atomic::AtomicU32,
    /// Keys that waited past the time Windows gives a hook.
    pub late: std::sync::atomic::AtomicU32,
}

/// The running shell's `KeyStats` as `[max_ms, injected, late]`, and whether its helper is to be installed again; none
/// without a shell.
pub fn key_stats() -> Option<([u32; 3], bool)> {
    use std::sync::atomic::Ordering::Relaxed;
    use windows_sys::Win32::{Foundation::CloseHandle, System::Memory::{FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile}};
    let name: Vec<u16> = KEYS_SHARED.encode_utf16().chain([0]).collect();
    unsafe {
        let h = OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr());
        if h.is_null() {
            return None;
        }
        let view = MapViewOfFile(h, FILE_MAP_READ, 0, 0, KEYS_STALE_AT + 1);
        let s = (view.Value as *const KeyStats).as_ref().map(|s| ([s.max_ms.load(Relaxed), s.injected.load(Relaxed), s.late.load(Relaxed)], *view.Value.cast::<u8>().add(KEYS_STALE_AT) != 0));
        if !view.Value.is_null() {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: view.Value });
        }
        CloseHandle(h);
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_held_for_a_moment_is_still_written() {
        use std::{os::windows::fs::OpenOptionsExt, time::Duration};
        let dir = std::env::temp_dir().join(format!("arasaka-held-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (f, new) = (dir.join("look.txt"), dir.join("new"));
        std::fs::write(&f, "old").unwrap();
        // read by one that lets others read and write, not rename
        let hold = || std::fs::OpenOptions::new().read(true).share_mode(3).open(&f).unwrap();
        let held = hold();
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(held);
        });
        write_whole(&f, "new").unwrap();
        release.join().unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
        let held = hold();
        std::fs::write(&new, "newer").unwrap();
        assert!(rename_patiently(&new, &f, Duration::from_millis(50)).is_err(), "not for ever");
        drop(held);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn theme_values_are_read_in_their_section() {
        let json = "{\n  \"animations\": { \"idle\": true, \"fx\": false },\n  \"glitchIntensity\": 0.4,\n  \"idle\": {\n    \"mode\": \"desk\",\n    \"seconds\": 300\n  }\n}";
        assert_eq!(theme_value(json, Some("animations"), "fx").as_deref(), Some("false"));
        assert_eq!(theme_value(json, Some("animations"), "idle").as_deref(), Some("true"));
        assert_eq!(theme_value(json, Some("idle"), "mode").as_deref(), Some("\"desk\""));
        assert_eq!(theme_value(json, Some("idle"), "seconds").as_deref(), Some("300"));
        assert_eq!(theme_value(json, None, "glitchIntensity").as_deref(), Some("0.4"));
        assert_eq!(theme_value(json, Some("animations"), "wipe"), None);
        assert_eq!(theme_value(json, Some("animations"), "seconds"), None);
    }

    #[test]
    fn a_key_written_as_a_value_elsewhere_is_still_found() {
        let json = r#"{ "animations": {"menuStyle": "wipe", "wipe": false} }"#;
        assert_eq!(theme_value(json, Some("animations"), "wipe").as_deref(), Some("false"));
        let out = with_value(json, Some("animations"), "wipe", "true").unwrap();
        assert_eq!(out, r#"{ "animations": {"menuStyle": "wipe", "wipe": true} }"#);
    }

    #[test]
    fn a_missing_section_is_added_with_its_value() {
        let json = "{\n  \"animations\": { \"fx\": true }\n}\n";
        let out = with_value(json, Some("widgets"), "clock", "false").unwrap();
        assert_eq!(theme_value(&out, Some("widgets"), "clock").as_deref(), Some("false"));
        assert_eq!(theme_value(&out, Some("animations"), "fx").as_deref(), Some("true"));
        let again = with_value(&out, Some("widgets"), "rail", "false").unwrap();
        assert_eq!(theme_value(&again, Some("widgets"), "rail").as_deref(), Some("false"));
        assert_eq!(theme_value(&again, Some("widgets"), "clock").as_deref(), Some("false"));
        for blank in ["", " \r\n"] {
            let fresh = with_value(blank, Some("widgets"), "clock", "false").unwrap();
            assert_eq!(theme_value(&fresh, Some("widgets"), "clock").as_deref(), Some("false"));
            assert_eq!(with_value(blank, None, "glitchIntensity", "0.4").unwrap(), r#"{ "glitchIntensity": 0.4}"#);
        }
        assert_eq!(with_value("{ \"idle\": {} }", Some("idle"), "seconds", "60").unwrap(), r#"{ "idle": { "seconds": 60} }"#);
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("arasaka-migrate-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn sample(old: &Path) {
        std::fs::create_dir_all(old.join(r"Apps\Games")).unwrap();
        std::fs::write(old.join("theme.json"), "{}").unwrap();
        std::fs::write(old.join(r"Apps\Games\a.lnk"), [7u8; 300]).unwrap();
    }

    fn no_partial(d: &Path) -> bool {
        std::fs::read_dir(d).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().contains("partial"))
    }

    #[test]
    fn the_old_folder_is_renamed_into_place() {
        let d = temp("rename");
        let (old, new) = (d.join("old"), d.join("new"));
        sample(&old);
        let lnk = old.join(r"Apps\Games\a.lnk");
        std::fs::write(old.join("dock.txt"), format!("A|{}|\r\nB|C:\\b.exe|b\r\n", lnk.display())).unwrap();
        std::fs::write(old.join("order.json"), format!("{{ \"hidden\": [\"{}\"] }}", lnk.display().to_string().replace('\\', "\\\\"))).unwrap();
        assert!(move_folder(&old, &new, |_| panic!("nothing to recycle")).is_some());
        assert!(!old.exists());
        let moved = new.join(r"Apps\Games\a.lnk");
        assert_eq!(std::fs::read_to_string(new.join("dock.txt")).unwrap(), format!("A|{}|\r\nB|C:\\b.exe|b\r\n", moved.display()));
        assert!(std::fs::read_to_string(new.join("order.json")).unwrap().contains(&moved.display().to_string().replace('\\', "\\\\")));
        assert_eq!(tally(&new.join("Apps")).unwrap(), (1, 300));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn existing_data_is_never_overwritten() {
        let d = temp("keep");
        let (old, new) = (d.join("old"), d.join("new"));
        sample(&old);
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(new.join("theme.json"), "new").unwrap();
        assert_eq!(move_folder(&old, &new, |_| panic!("nothing to recycle")), None);
        assert_eq!(std::fs::read_to_string(new.join("theme.json")).unwrap(), "new");
        assert_eq!(tally(&old).unwrap(), (2, 302));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn with_no_old_folder_the_new_one_is_created() {
        let d = temp("fresh");
        assert!(move_folder(&d.join("old"), &d.join("new"), |_| panic!("nothing to recycle")).is_none());
        assert!(d.join("new").is_dir());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_verified_copy_stands_in_for_a_move_across_volumes() {
        use std::os::windows::fs::MetadataExt;
        let d = temp("copy");
        let (old, new) = (d.join("old"), d.join("new"));
        sample(&old);
        set_attributes(&old.join(r"Apps\Games"), windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN);
        assert_eq!(copy_over(&old, &new).unwrap(), (2, 302));
        assert_eq!(tally(&new).unwrap(), (2, 302));
        assert_eq!(tally(&old).unwrap(), (2, 302));
        assert!(std::fs::metadata(new.join(r"Apps\Games")).unwrap().file_attributes() & 2 != 0);
        assert!(no_partial(&d));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_failed_copy_keeps_the_old_folder_and_leaves_no_new_one() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = temp("fail");
        let (old, new) = (d.join("old"), d.join("new"));
        sample(&old);
        // held with no sharing: both the rename and the copy fail on it
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(old.join("theme.json")).unwrap();
        let msg = move_folder(&old, &new, |_| panic!("nothing to recycle")).unwrap();
        drop(lock);
        assert!(msg.contains("not moved"), "{msg}");
        assert!(!new.exists());
        assert!(no_partial(&d));
        assert_eq!(tally(&old).unwrap(), (2, 302));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_source_the_bin_refuses_is_kept_beside_the_complete_copy() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = temp("bin");
        let (old, new) = (d.join("old"), d.join("new"));
        sample(&old);
        // readable but not deletable: the rename fails, the copy works
        let lock = std::fs::OpenOptions::new().read(true).share_mode(1).open(old.join("theme.json")).unwrap();
        let msg = move_folder(&old, &new, |_| Err(std::io::Error::other("bin refused"))).unwrap();
        drop(lock);
        assert!(msg.contains("kept"), "{msg}");
        assert_eq!(tally(&new).unwrap(), (2, 302));
        assert_eq!(tally(&old).unwrap(), (2, 302));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_that_cannot_be_read_stops_the_change() {
        let d = std::env::temp_dir().join(format!("arasaka-files-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("dock.txt");
        assert_eq!(read_for_change(&f).unwrap(), "");
        std::fs::write(&f, [0xE9u8, b'\n']).unwrap();
        assert!(read_for_change(&f).is_err());
        write_whole(&f, "a|b|c\r\n").unwrap();
        assert_eq!(read_for_change(&f).unwrap(), "a|b|c\r\n");
        let _ = std::fs::remove_dir_all(&d);
    }
}
