use std::{cell::RefCell, ffi::c_void, path::{Path, PathBuf}, sync::Mutex, time::{Duration, Instant}};
use windows::{core::*, Win32::{Foundation::*, System::Com::*, UI::{Shell::*, WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL}}}};

// ---------- phones, cameras and other portable (MTP) devices ----------
// They are not drives: Windows shows them under This PC through the shell. Their folders get readable paths here
// ("Portable devices\Nothing Phone\Internal storage\DCIM"), mapped to the shell's own items. Their parsing names do not survive
// SHCreateItemFromParsingName on some phones: the storage folder then never opened (#319).

pub const PORTABLE: &str = "Portable devices";

thread_local! {
    pub(super) static ITEMS: RefCell<std::collections::HashMap<PathBuf, IShellItem>> = RefCell::new(std::collections::HashMap::new());
}

/// A folder with no path on disk, listed through the shell: a phone or the Network folder.
pub fn is_portable(p: &PathBuf) -> bool { p.starts_with(PORTABLE) || is_network(p) }

/// Resolve Paste after the menu closes. A portable item is a Shell object, not a directory on disk.
pub fn paste_target<'a>(dir: &'a Path, paths: &'a [PathBuf]) -> Result<&'a Path> {
    use windows::Win32::System::SystemServices::SFGAO_FOLDER;
    let [p] = paths else { return Ok(dir) };
    let folder = if is_portable(p) {
        // The cache is keyed by display path. Two sibling rows can share it; neither can safely be picked by name.
        let name = p.strip_prefix(dir).ok();
        let count = crate::ST.with_borrow(|st| if st.dir != dir { 0 } else {
            st.rows.iter().filter(|r| !r.hdr && Some(Path::new(&r.name)) == name).take(2).count()
        });
        if count != 1 { return Err((if count == 0 { ERROR_NOT_FOUND } else { ERROR_DUP_NAME }).to_hresult().into()); }
        let it = ITEMS.with_borrow(|m| m.get(p).cloned()).ok_or_else(|| Error::from(ERROR_NOT_FOUND.to_hresult()))?;
        unsafe { it.GetAttributes(SFGAO_FOLDER)? }.0 & SFGAO_FOLDER.0 != 0
    } else { p.is_dir() };
    Ok(if folder { p } else { dir })
}

#[test]
fn portable_paste_uses_the_shell_item_at_selection() {
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
    unsafe { OleInitialize(None).unwrap() };
    let dir = PathBuf::from(PORTABLE).join("Synthetic paste target");
    let exe = std::env::current_exe().unwrap();
    crate::ST.with_borrow_mut(|st| {
        st.dir = dir.clone();
        st.rows = ["folder", "file"].map(|name| crate::row(name.into(), None)).into();
    });
    for (name, real, folder) in [("folder", exe.parent().unwrap(), true), ("file", exe.as_path(), false)] {
        let key = dir.join(name);
        let object = super::fileop::item(&real.to_owned()).unwrap();
        ITEMS.with_borrow_mut(|m| assert!(m.insert(key.clone(), object).is_none()));
        let target = paste_target(&dir, std::slice::from_ref(&key));
        if folder {
            crate::ST.with_borrow_mut(|st| st.rows.push(crate::row(name.into(), None)));
            assert_eq!(paste_target(&dir, std::slice::from_ref(&key)).unwrap_err().code(), ERROR_DUP_NAME.to_hresult());
            drop(crate::ST.with_borrow_mut(|st| st.rows.pop()));
        }
        drop(ITEMS.with_borrow_mut(|m| m.remove(&key)));
        assert_eq!(target.unwrap(), if folder { &key } else { &dir });
        assert_eq!(paste_target(&dir, std::slice::from_ref(&key)).unwrap_err().code(), ERROR_NOT_FOUND.to_hresult());
    }
    crate::ST.with_borrow_mut(|st| { st.rows.clear(); st.dir.clear(); });
    unsafe { OleUninitialize() };
}

pub(super) unsafe fn name_of(it: &IShellItem, sigdn: SIGDN) -> Option<String> {
    unsafe {
        let p = it.GetDisplayName(sigdn).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s
    }
}

/// The items of a folder, and the error that cut the listing short (None: it ended by itself). Err when it cannot be opened.
unsafe fn enumerate(parent: &IShellItem) -> Result<(Vec<IShellItem>, Option<Error>)> { unsafe {
    let mut first = Some(parent.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems)?);
    let mut cut = None;
    let items = collect_children(|| first.take().or_else(|| parent.BindToHandler(None, &BHID_EnumItems).ok()), |en, buf, n| {
        cut = en.Next(buf, Some(n)).err();
        cut.is_none()
    });
    Ok((items.unwrap_or_default(), cut))
} }

/// None when the folder cannot be opened (the device is gone).
unsafe fn children(parent: &IShellItem) -> Option<Vec<IShellItem>> { unsafe { enumerate(parent).ok().map(|(items, _)| items) } }

fn collect_children<E, T>(mut open: impl FnMut() -> Option<E>, mut next: impl FnMut(&mut E, &mut [Option<T>], &mut u32) -> bool) -> Option<Vec<T>> {
    let mut en = open()?;
    let mut out = vec![];
    let mut width = 32;
    loop {
        let mut buf = [const { None }; 32];
        let mut n = 0;
        if !next(&mut en, &mut buf[..width], &mut n) {
            if width == 1 { break; }
            let Some(fresh) = open() else { break };
            // A failed batch can advance the cursor: retry single items from the beginning, never splice two listings.
            en = fresh; width = 1; out.clear(); continue;
        }
        if n == 0 { break; }
        out.extend(buf.into_iter().take(n as usize).flatten()); // include the final partial batch (S_FALSE)
    }
    Some(out)
}

#[test]
fn shell_enumeration_keeps_partial_batches_and_restarts_on_failure() {
    for fail_at in [None, Some(1), Some(2)] {
        let mut calls = 0;
        let out = collect_children(|| Some(0..65), |input, buf, n| {
            calls += 1;
            if Some(calls) == fail_at { input.next(); return false; } // the failing batch consumed an item
            for (slot, item) in buf.iter_mut().zip(input) { *slot = Some(item); *n += 1; }
            true
        }).unwrap();
        assert_eq!(out, (0..65).collect::<Vec<_>>());
        assert_eq!(calls, fail_at.map_or(4, |failed| failed + 66));
    }
}

/// The devices under This PC that are not drives (no file-system path): phones, cameras, media players.
pub fn portable_devices() -> Vec<String> {
    unsafe {
        let Ok(pc) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_ComputerFolder, KF_FLAG_DEFAULT, None) else { return vec![] };
        children(&pc).unwrap_or_default().iter().filter_map(|it| {
            use windows::Win32::System::SystemServices::{SFGAO_FILESYSANCESTOR, SFGAO_FILESYSTEM, SFGAO_FOLDER};
            let a = it.GetAttributes(SFGAO_FOLDER | SFGAO_FILESYSTEM | SFGAO_FILESYSANCESTOR).ok()?.0;
            // drives and known folders carry a file-system path or contain one; a device has neither
            if a & SFGAO_FOLDER.0 == 0 || a & (SFGAO_FILESYSTEM.0 | SFGAO_FILESYSANCESTOR.0) != 0 { return None; }
            let parse = name_of(it, SIGDN_DESKTOPABSOLUTEPARSING)?;
            if !parse.contains(r"\\?\") { return None; } // device paths (\\?\usb#..., \\?\swd#wpdbusenum#...), not shell folders like Network
            let shown = name_of(it, SIGDN_NORMALDISPLAY)?;
            ITEMS.with_borrow_mut(|m| m.insert(PathBuf::from(PORTABLE).join(&shown), it.clone()));
            Some(shown)
        }).collect()
    }
}

/// The rows of a portable-device folder: (name, is folder, icon index or -1 for "not known"). None when the device is gone.
pub fn portable_rows(dir: &PathBuf) -> Option<Vec<(String, bool, i32)>> {
    if is_network(dir) { return Some(network_rows()); }
    if dir.as_os_str() == PORTABLE {
        return Some(portable_devices().into_iter().map(|n| (n, true, -1)).collect());
    }
    let it = ITEMS.with_borrow(|m| m.get(dir).cloned()).or_else(|| { portable_devices(); ITEMS.with_borrow(|m| m.get(dir).cloned()) })?;
    unsafe {
        Some(children(&it)?.iter().filter_map(|c| {
            let shown = name_of(c, SIGDN_NORMALDISPLAY)?;
            use windows::Win32::System::SystemServices::SFGAO_FOLDER;
            let folder = c.GetAttributes(SFGAO_FOLDER).is_ok_and(|a| a.0 & SFGAO_FOLDER.0 != 0);
            ITEMS.with_borrow_mut(|m| m.insert(dir.join(&shown), c.clone()));
            Some((shown, folder, -1))
        }).collect())
    }
}

// ---------- the network: the computers the shell finds ----------
// The shell's Network folder has no path on disk either: "Network" lists the computers found, and one of them opens as
// `\\host` (its shares, listed by open_path). Asking the network takes seconds: a worker thread does it, the list shows
// the last answer (kept on disk between runs), the status line says it is asking, and the window reloads when a new one
// is in.

use winrust_common::t;

pub const NETWORK: &str = "Network";

/// A computer as the last scan saw it: the name shown, the address to open it with, the shell's icon index.
struct NetRow { name: String, addr: String, icon: i32 }
/// The last answer: how long ago, whether one is under way.
struct NetScan { at: Option<Instant>, scanning: bool, rows: Vec<NetRow> }
static NET: Mutex<Option<NetScan>> = Mutex::new(None);

pub fn is_network(p: &Path) -> bool { p.starts_with(NETWORK) }

/// `\\host` for a "Network\name" folder: the address the scan found, else `\\name`. None for anything else.
pub fn computer_address(dir: &Path) -> Option<PathBuf> {
    let name = dir.strip_prefix(NETWORK).ok()?.components().next()?.as_os_str().to_string_lossy().into_owned();
    let found = NET.lock().unwrap().as_ref().and_then(|n| n.rows.iter().find(|r| r.name == name).map(|r| r.addr.clone()));
    Some(PathBuf::from(found.filter(|a| a.starts_with(r"\\")).unwrap_or_else(|| format!(r"\\{name}"))))
}

/// What the last scan found (nothing before the first answer): (name, is folder, icon index or -1).
fn network_rows() -> Vec<(String, bool, i32)> {
    NET.lock().unwrap().as_ref().map_or_else(Vec::new, |n| n.rows.iter().map(|r| (r.name.clone(), true, r.icon)).collect())
}

fn scanning() -> bool { NET.lock().unwrap().as_ref().is_none_or(|n| n.scanning) }

/// What the status line says while the network is being asked.
pub fn network_status(in_network: bool) -> Option<String> {
    (in_network && scanning()).then(|| t!("Поиск в сети…", "Searching the network…", fr: "Recherche sur le réseau…", ja: "ネットワークを検索中…", pt: "Procurando na rede…", zh: "正在搜索网络…").to_string())
}

/// What the empty Network folder says (title, hint): the scan is under way or found nothing. None: not that folder.
pub fn network_note(dir: &Path) -> Option<(&'static str, &'static str)> {
    if !is_network(dir) { return None; }
    Some(if scanning() {
        (t!("Поиск в сети…", "Searching the network…", fr: "Recherche sur le réseau…", ja: "ネットワークを検索中…", pt: "Procurando na rede…", zh: "正在搜索网络…"), "")
    } else {
        (t!("Компьютеры не найдены", "No computers found", fr: "Aucun ordinateur trouvé", ja: "コンピューターが見つかりません", pt: "Nenhum computador encontrado", zh: "未找到计算机"),
            t!("Возможно, сетевое обнаружение отключено. F5: повторить поиск", "Network discovery may be turned off. Press F5 to search again", fr: "La découverte du réseau est peut-être désactivée. Appuyez sur F5 pour relancer la recherche", ja: "ネットワーク探索が無効の可能性があります。F5 で再検索します", pt: "A descoberta de rede pode estar desativada. Pressione F5 para procurar de novo", zh: "网络发现可能已关闭。按 F5 重新搜索"))
    })
}

/// The next scan asks the network again instead of trusting the last answer (F5 in the Network folder).
pub fn rescan(dir: &Path) {
    if is_network(dir) && let Some(n) = NET.lock().unwrap().as_mut() { n.at = None; }
}

/// Where the last answer is kept between runs: one `name<TAB>address` line per computer.
fn cache_file() -> PathBuf { crate::place_file().with_file_name("network.txt") }

fn load_cache() -> NetScan {
    let rows = std::fs::read_to_string(cache_file()).unwrap_or_default().lines()
        .filter_map(|l| l.split_once('\t')).map(|(name, addr)| NetRow { name: name.into(), addr: addr.into(), icon: -1 }).collect();
    NetScan { at: None, scanning: false, rows }
}

fn save_cache(rows: &[NetRow]) {
    let text: String = rows.iter().map(|r| format!("{}\t{}\r\n", r.name, r.addr)).collect();
    let file = cache_file();
    if let Some(parent) = file.parent() { let _ = std::fs::create_dir_all(parent); }
    let _ = winrust_common::arasaka::write_whole(&file, &text);
}

/// Asks the network in the background unless the last answer is younger than 10 s; `main` gets WM_NETDONE when it is in.
pub fn scan_network(main: isize) {
    let mut net = NET.lock().unwrap();
    let n = net.get_or_insert_with(load_cache); // the last run's answer shows at once
    if n.scanning || n.at.is_some_and(|t| t.elapsed() < Duration::from_secs(10)) { return; }
    n.scanning = true;
    drop(net);
    std::thread::spawn(move || {
        let found = unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let found = list_network();
            CoUninitialize();
            found
        };
        if let Ok(rows) = &found { save_cache(rows); }
        if let Some(n) = NET.lock().unwrap().as_mut() {
            if let Ok(rows) = found { n.rows = rows; }
            (n.at, n.scanning) = (Some(Instant::now()), false);
        }
        unsafe { let _ = PostMessageW(Some(HWND(main as *mut c_void)), crate::wm::WM_NETDONE, WPARAM(0), LPARAM(0)); }
    });
}

/// The computers of the shell's Network folder: name and address of each. Blocks: for worker threads.
unsafe fn list_network() -> Result<Vec<NetRow>> {
    use windows::Win32::System::SystemServices::SFGAO_FOLDER;
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_NetworkFolder, KF_FLAG_DEFAULT, None)?;
        let (items, cut) = enumerate(&folder)?;
        if let (true, Some(e)) = (items.is_empty(), cut) { return Err(e); }
        Ok(items.iter().filter_map(|it| {
            if it.GetAttributes(SFGAO_FOLDER).ok()?.0 & SFGAO_FOLDER.0 == 0 { return None; }
            Some(NetRow { name: name_of(it, SIGDN_NORMALDISPLAY)?, addr: name_of(it, SIGDN_DESKTOPABSOLUTEPARSING)?, icon: icon_index(it) })
        }).collect())
    }
}

/// The shell's small-icon index of an item: the icon Explorer draws for that computer or NAS. -1 when it has none.
unsafe fn icon_index(it: &IShellItem) -> i32 {
    use windows_sys::Win32::UI::Shell::{SHFILEINFOW, SHGFI_PIDL, SHGFI_SMALLICON, SHGFI_SYSICONINDEX, SHGetFileInfoW};
    unsafe {
        let Ok(pidl) = SHGetIDListFromObject(it) else { return -1 };
        let mut fi: SHFILEINFOW = std::mem::zeroed();
        let ok = SHGetFileInfoW(pidl as *const u16, 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_PIDL | SHGFI_SYSICONINDEX | SHGFI_SMALLICON) != 0;
        CoTaskMemFree(Some(pidl as *const c_void));
        if ok { fi.iIcon } else { -1 }
    }
}

/// Opens a file on a device with its default app (the shell copies it out first, as Explorer does).
pub fn open_portable(h: *mut c_void, p: &PathBuf) -> Result<()> {
    let it = ITEMS.with_borrow(|m| m.get(p).cloned()).ok_or(Error::empty())?;
    unsafe {
        let pidl = SHGetIDListFromObject(&it)?;
        let mut ei = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_IDLIST, hwnd: HWND(h), lpIDList: pidl as *mut c_void, nShow: SW_SHOWNORMAL.0, ..Default::default() };
        let r = ShellExecuteExW(&mut ei);
        CoTaskMemFree(Some(pidl as *const c_void));
        r
    }
}

