//! Shell integration through COM (windows crate): file operations, context menu, drag and drop.

use std::{cell::RefCell, ffi::c_void, os::windows::ffi::OsStrExt, path::{Path, PathBuf}, sync::Mutex, time::{Duration, Instant}};
use windows::{core::*, Win32::{Foundation::*, System::{Com::*, DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW}, Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock}, Ole::*, SystemServices::MODIFIERKEYS_FLAGS}, UI::{Shell::{Common::ITEMIDLIST, *}, WindowsAndMessaging::*}}};

#[derive(Clone, Copy)]
pub enum Op { Copy, Move, Delete, Erase } // Delete: into the bin. Erase: for good, the shell asks first

/// The three outcomes a Shell file operation can have. Cancelling one of its confirmation boxes can still
/// return S_OK from PerformOperations; GetAnyOperationsAborted is the authoritative cancellation flag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome { Done, Cancelled, Failed(String) }

unsafe fn finish(fo: &IFileOperation, r: Result<()>) -> Outcome {
    match r {
        Err(e) if matches!(e.code(), COPYENGINE_E_USER_CANCELLED | COPYENGINE_E_CANCELLED | E_ABORT)
            || e.code() == ERROR_CANCELLED.to_hresult() => Outcome::Cancelled,
        Err(e) => Outcome::Failed(e.message()),
        Ok(()) => match unsafe { fo.GetAnyOperationsAborted() } {
            Ok(aborted) if aborted.as_bool() => Outcome::Cancelled,
            Ok(_) => Outcome::Done,
            Err(e) => Outcome::Failed(e.message()),
        },
    }
}

unsafe fn perform(fo: IFileOperation) -> Outcome {
    let r = unsafe { fo.PerformOperations() };
    unsafe { finish(&fo, r) }
}

pub struct DeleteResult {
    pub outcome: Outcome,
    pub new_paths: Vec<PathBuf>,
    pub deleted: Vec<PathBuf>,
}

#[implement(IFileOperationProgressSink)]
struct DeleteSink {
    new_items: std::sync::Arc<std::sync::Mutex<Vec<PathBuf>>>,
    deleted: std::sync::Arc<std::sync::Mutex<Vec<PathBuf>>>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>, // set by the dialog's Cancel button
    pause: std::sync::Arc<std::sync::atomic::AtomicBool>, // set by the dialog's Pause button
    files: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

/// A sink callback that returns an error stops the shell operation: E_ABORT when Cancel was pressed; while Pause is
/// on the callback blocks, which holds the shell operation where it is.
fn wait_abort(cancel: &std::sync::atomic::AtomicBool, pause: &std::sync::atomic::AtomicBool) -> Result<()> {
    loop {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(Error::from_hresult(E_ABORT));
        }
        if !pause.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
}

impl IFileOperationProgressSink_Impl for DeleteSink_Impl {
    fn StartOperations(&self) -> Result<()> { Ok(()) }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> { Ok(()) }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> Result<()> { wait_abort(&self.cancel, &self.pause) }
    fn PostDeleteItem(&self, _: u32, psiitem: Ref<IShellItem>, hrdelete: HRESULT, psinewlycreated: Ref<IShellItem>) -> Result<()> {
        if hrdelete.is_ok() {
            if let Ok(it) = psiitem.ok() {
                if let Some(p) = unsafe { name_of(it, SIGDN_DESKTOPABSOLUTEPARSING) } {
                    self.deleted.lock().unwrap().push(PathBuf::from(p));
                    self.files.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            }
            if let Ok(it) = psinewlycreated.ok() {
                if let Some(p) = unsafe { name_of(it, SIGDN_DESKTOPABSOLUTEPARSING) } { self.new_items.lock().unwrap().push(PathBuf::from(p)); }
            }
        }
        wait_abort(&self.cancel, &self.pause)
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn UpdateProgress(&self, _total: u32, _done: u32) -> Result<()> {
        // The shell counts copy units here (two per recycled item), not items; the item count comes from
        // PostDeleteItem. Keep only the pause/cancel responsiveness.
        wait_abort(&self.cancel, &self.pause)
    }
    fn ResetTimer(&self) -> Result<()> { Ok(()) }
    fn PauseTimer(&self) -> Result<()> { Ok(()) }
    fn ResumeTimer(&self) -> Result<()> { Ok(()) }
}

/// [user Desktop, public Desktop] (the user one may be redirected, e.g. to OneDrive).
pub fn desktop_dirs() -> Vec<PathBuf> {
    [&FOLDERID_Desktop, &FOLDERID_PublicDesktop].iter().filter_map(|id| unsafe {
        let p = SHGetKnownFolderPath(*id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s.map(PathBuf::from)
    }).collect()
}

/// A known folder where Windows says it is (it may be moved to another drive).
pub fn known_dir(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s.map(PathBuf::from)
    }
}

/// A known folder's name in Windows' own language, from its definition: a folder that lost its desktop.ini shows
/// its plain file name ("Downloads") in its display name.
pub fn known_name(id: &GUID) -> Option<String> {
    unsafe {
        let m: IKnownFolderManager = CoCreateInstance(&KnownFolderManager, None, CLSCTX_INPROC_SERVER).ok()?;
        let mut d = KNOWNFOLDER_DEFINITION::default();
        m.GetFolder(id).ok()?.GetFolderDefinition(&mut d).ok()?;
        let mut buf = [0u16; MAX_PATH as usize];
        let s = (!d.pszLocalizedName.is_null() && SHLoadIndirectString(PCWSTR(d.pszLocalizedName.0), &mut buf, None).is_ok())
            .then(|| String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]));
        for p in [d.pszName, d.pszDescription, d.pszRelativePath, d.pszParsingName, d.pszTooltip, d.pszLocalizedName, d.pszIcon, d.pszSecurity] {
            CoTaskMemFree(Some(p.0 as *const c_void));
        }
        s.filter(|s| !s.is_empty())
    }
}

pub fn init() { unsafe { let _ = OleInitialize(None); } }

// ---------- phones, cameras and other portable (MTP) devices ----------
// They are not drives: Windows shows them under This PC through the shell. Their folders get readable paths here
// ("Portable devices\Nothing Phone\Internal storage\DCIM"), mapped to the shell's own items. Their parsing names do not survive
// SHCreateItemFromParsingName on some phones: the storage folder then never opened (#319).

pub const PORTABLE: &str = "Portable devices";

thread_local! {
    static ITEMS: RefCell<std::collections::HashMap<PathBuf, IShellItem>> = RefCell::new(std::collections::HashMap::new());
}

/// A folder with no path on disk, listed through the shell: a phone or the Network folder.
pub fn is_portable(p: &PathBuf) -> bool { p.starts_with(PORTABLE) || is_network(p) }

unsafe fn name_of(it: &IShellItem, sigdn: SIGDN) -> Option<String> {
    unsafe {
        let p = it.GetDisplayName(sigdn).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s
    }
}

/// The items of a folder, and the error that cut the listing short (None: it ended by itself). Err when it cannot be opened.
unsafe fn enumerate(parent: &IShellItem) -> Result<(Vec<IShellItem>, Option<Error>)> { unsafe {
    let mut out = vec![];
    let en: IEnumShellItems = parent.BindToHandler(None, &BHID_EnumItems)?;
    loop {
        let mut got = [None];
        let mut n = 0;
        if let Err(e) = en.Next(&mut got, Some(&mut n)) { return Ok((out, Some(e))); }
        if n == 0 { break; }
        if let Some(it) = got[0].take() { out.push(it); }
    }
    Ok((out, None))
} }

/// None when the folder cannot be opened (the device is gone).
unsafe fn children(parent: &IShellItem) -> Option<Vec<IShellItem>> { unsafe { enumerate(parent).ok().map(|(items, _)| items) } }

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
fn cache_file() -> PathBuf { super::place_file().with_file_name("network.txt") }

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
        unsafe { let _ = PostMessageW(Some(HWND(main as *mut c_void)), super::WM_NETDONE, WPARAM(0), LPARAM(0)); }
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

fn wide(p: &PathBuf) -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() }

/// The shell item of a path: a file, or something on a phone (listed before).
fn item(p: &PathBuf) -> Result<IShellItem> {
    match ITEMS.with_borrow(|m| m.get(p).cloned()) {
        Some(it) => Ok(it),
        None => unsafe { SHCreateItemFromParsingName(PCWSTR(wide(p).as_ptr()), None) },
    }
}

fn has_format(data: &IDataObject, name: PCWSTR) -> bool {
    unsafe {
        let fmt = FORMATETC { cfFormat: RegisterClipboardFormatW(name) as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        data.QueryGetData(&fmt) == S_OK
    }
}

fn has_virtual_files(data: &IDataObject) -> bool {
    has_format(data, w!("FileGroupDescriptorW")) || has_format(data, w!("FileGroupDescriptor"))
}

/// Pastes clipboard items without filesystem paths: shell items from portable devices (#160)
/// and virtual files such as RDP clipboard transfers (`FileGroupDescriptorW` + `FileContents`, #617).
pub fn paste_items(h: *mut c_void, to: &PathBuf) -> Outcome {
    unsafe {
        let data = match OleGetClipboard() { Ok(d) => d, Err(e) => return Outcome::Failed(e.message()) };
        match paste_data_object(HWND(h), &data, to) {
            Ok(true) => Outcome::Done,
            Ok(false) => Outcome::Cancelled,
            Err(e) => Outcome::Failed(e.message()),
        }
    }
}

/// Ok(true) = done, Ok(false) = cancelled in a Shell prompt.
fn paste_data_object(h: HWND, data: &IDataObject, to: &PathBuf) -> Result<bool> {
    unsafe {
        let dest = item(to)?;
        let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        fo.SetOwnerWindow(h)?;
        fo.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR)?; // a taken name is asked about, like Explorer (#433)
        if fo.CopyItems(data, &dest).is_ok() {
            fo.PerformOperations()?;
            return Ok(!fo.GetAnyOperationsAborted()?.as_bool());
        }
        if has_virtual_files(data) {
            drop_onto_folder(h, data, &dest)?;
            return Ok(true);
        }
        Err(DV_E_FORMATETC.into())
    }
}

/// Delegates a virtual clipboard data object (e.g. `FileGroupDescriptorW` + `FileContents` from RDP)
/// to the destination folder's own shell `IDropTarget`, matching Explorer's Paste path.
fn drop_onto_folder(h: HWND, data: &IDataObject, dest: &IShellItem) -> Result<()> {
    unsafe {
        let folder: IShellFolder = dest.BindToHandler(None, &BHID_SFObject)?;
        let target: IDropTarget = folder.CreateViewObject(h)?;
        let mut eff = preferred_drop_effect(data)
            .map(|v| DROPEFFECT(v & (DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0)))
            .filter(|&e| e != DROPEFFECT_NONE)
            .unwrap_or(DROPEFFECT_COPY | DROPEFFECT_MOVE);
        target.DragEnter(data, MODIFIERKEYS_FLAGS(0), POINTL::default(), &mut eff)?;
        if eff == DROPEFFECT_NONE {
            let _ = target.DragLeave();
            return Err(E_FAIL.into());
        }
        target.Drop(data, MODIFIERKEYS_FLAGS(0), POINTL::default(), &mut eff)
    }
}

/// Copy / move into `to`, or recycle. Must not be called while ST is borrowed (the shell pumps messages).
/// A name that is taken in `to` gets Explorer's own box (replace, skip, decide for each); a copy into the folder it came
/// from still becomes "name - Copy". Renaming every clash on the quiet doubled folders and left the old file under the
/// name people open (#433).
pub fn fileop(h: *mut c_void, op: Op, from: &[PathBuf], to: &PathBuf) -> Outcome {
    unsafe {
        let run = || -> Result<IFileOperation> {
            let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            fo.SetOwnerWindow(HWND(h))?;
            fo.SetOperationFlags(match op {
                Op::Delete => FOF_ALLOWUNDO,
                Op::Erase => FILEOPERATION_FLAGS(0), // no undo and no FOF_NOCONFIRMATION: Windows' "delete permanently?" box
                _ => FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR,
            })?;
            let dest = if matches!(op, Op::Delete | Op::Erase) { None } else { Some(item(to)?) };
            for p in from {
                let it = item(p)?;
                match (op, &dest) {
                    (Op::Copy, Some(d)) => fo.CopyItem(&it, d, PCWSTR::null(), None)?,
                    (Op::Move, Some(d)) => fo.MoveItem(&it, d, PCWSTR::null(), None)?,
                    _ => fo.DeleteItem(&it, None)?,
                }
            }
            Ok(fo)
        };
        match run() {
            Ok(fo) => perform(fo),
            Err(e) => Outcome::Failed(e.message()),
        }
    }
}

/// Moves one item to an exact destination path through the shell. Using the destination's name directly avoids
/// a staging move under the source's current name, which may already exist in the destination folder.
pub fn move_as(h: *mut c_void, from: &Path, to: &Path) -> Outcome {
    unsafe {
        let run = || -> Result<IFileOperation> {
            let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            fo.SetOwnerWindow(HWND(h))?;
            fo.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR)?;
            let dest = item(&to.parent().ok_or_else(Error::empty)?.to_path_buf())?;
            let name = to.file_name().ok_or_else(Error::empty)?;
            let name: Vec<u16> = name.encode_wide().chain([0]).collect();
            fo.MoveItem(&item(&from.to_path_buf())?, &dest, PCWSTR(name.as_ptr()), None)?;
            Ok(fo)
        };
        match run() {
            Ok(fo) => perform(fo),
            Err(e) => Outcome::Failed(e.message()),
        }
    }
}

/// Copies one item to an exact destination path through the shell (used when redoing a paste).
pub fn copy_as(h: *mut c_void, from: &Path, to: &Path) -> Outcome {
    unsafe {
        let run = || -> Result<IFileOperation> {
            let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            fo.SetOwnerWindow(HWND(h))?;
            fo.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR)?;
            let dest = item(&to.parent().ok_or_else(Error::empty)?.to_path_buf())?;
            let name = to.file_name().ok_or_else(Error::empty)?;
            let name: Vec<u16> = name.encode_wide().chain([0]).collect();
            fo.CopyItem(&item(&from.to_path_buf())?, &dest, PCWSTR(name.as_ptr()), None)?;
            Ok(fo)
        };
        match run() {
            Ok(fo) => perform(fo),
            Err(e) => Outcome::Failed(e.message()),
        }
    }
}

/// Delete to the Recycle Bin with a progress sink, so the undo record knows exactly which items succeeded and
/// where the shell put them without scanning every drive twice.
pub fn delete_recycle(h: *mut c_void, from: &[PathBuf], cancel: std::sync::Arc<std::sync::atomic::AtomicBool>, pause: std::sync::Arc<std::sync::atomic::AtomicBool>, files: std::sync::Arc<std::sync::atomic::AtomicU64>) -> DeleteResult {
    let new_items = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let deleted = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    unsafe {
        let run = || -> Result<Outcome> {
            let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            fo.SetOwnerWindow(HWND(h))?;
            fo.SetOperationFlags(FOF_ALLOWUNDO)?;
            for p in from {
                fo.DeleteItem(&item(p)?, None)?;
            }
            let sink: IFileOperationProgressSink = DeleteSink { new_items: new_items.clone(), deleted: deleted.clone(), cancel, pause, files }.into();
            let cookie = fo.Advise(&sink)?;
            let outcome = perform(fo.clone());
            let _ = fo.Unadvise(cookie);
            Ok(outcome)
        };
        let outcome = run().unwrap_or_else(|e| Outcome::Failed(e.message()));
        let new_paths = std::mem::take(&mut *new_items.lock().unwrap());
        let deleted = std::mem::take(&mut *deleted.lock().unwrap());
        DeleteResult { outcome, new_paths, deleted }
    }
}

/// Rename through the shell: a file in use gets its "Try again" box and a taken name is asked about (#385).
/// Like `fileop`, not while ST is borrowed.
pub fn rename(h: *mut c_void, from: &PathBuf, new: &str) -> Outcome {
    unsafe {
        let run = || -> Result<IFileOperation> {
            let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            fo.SetOwnerWindow(HWND(h))?;
            fo.SetOperationFlags(FOF_ALLOWUNDO)?;
            fo.RenameItem(&item(from)?, PCWSTR(wide(&PathBuf::from(new)).as_ptr()), None)?;
            Ok(fo)
        };
        match run() {
            Ok(fo) => perform(fo),
            Err(e) => Outcome::Failed(e.message()),
        }
    }
}

/// Background thumbnail loaders: GetImage for each (era, row, path) asked for, result posted to the main window.
/// Several threads: a folder seen for the first time has its pictures made one by one by their handlers (3D models,
/// videos, folders made of their contents), and with one thread the last one waited for all the others.
pub fn start_thumbs(main: isize) {
    use super::thumbq::{Ask, THUMBS};
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(4, 8));
    for _ in 0..threads {
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            loop {
                let Ask { era, row, path, make } = THUMBS.next(|| super::GEN.load(std::sync::atomic::Ordering::Relaxed));
                let t = super::thumb();
                let Some(bmp) = picture(&path, t, make) else {
                    // not in Windows' cache: its turn comes after those on screen that are
                    if !make { THUMBS.push(Ask { era, row, path, make: true }); }
                    continue;
                };
                let padded = pad(bmp.0, t);
                windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp.0 as _);
                if padded.is_null() { continue; }
                let b = Box::new((era, row, padded as isize));
                let _ = PostMessageW(Some(HWND(main as *mut c_void)), super::WM_THUMB, WPARAM(Box::into_raw(b) as usize), LPARAM(0));
            }
        });
    }
}

/// The picture of `path`, at most `t` pixels on a side. `make`: false only looks into Windows' thumbnail cache, true reads
/// the file when it is not there.
unsafe fn picture(path: &std::path::Path, t: i32, make: bool) -> Option<windows::Win32::Graphics::Gdi::HBITMAP> {
    unsafe {
        let norm = PathBuf::from(path.to_string_lossy().replace('/', "\\"));
        let f = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(PCWSTR(wide(&norm).as_ptr()), None).ok()?;
        // never bigger than the cell: a folder asked at 144 px came back 256 px and pad() cut it off (#988)
        if make { return f.GetImage(SIZE { cx: t, cy: t }, SIIGBF_RESIZETOFIT).ok(); }
        let bmp = f.GetImage(SIZE { cx: t, cy: t }, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY | SIIGBF_INCACHEONLY).ok()?;
        let mut bm: windows_sys::Win32::Graphics::Gdi::BITMAP = std::mem::zeroed();
        windows_sys::Win32::Graphics::Gdi::GetObjectW(bmp.0 as _, size_of_val(&bm) as i32, &mut bm as *mut _ as _);
        if bm.bmWidth >= t || bm.bmHeight >= t { return Some(bmp); }
        windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp.0 as _); // smaller than asked: kept from a smaller view, or a small picture
        None
    }
}

/// The item's picture, at most `size` on a side, as an HBITMAP the caller deletes. Blocks: for worker threads.
pub fn image(path: &PathBuf, size: i32) -> Option<isize> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let bmp = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(PCWSTR(wide(path).as_ptr()), None)
            .and_then(|f| f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_RESIZETOFIT));
        CoUninitialize();
        bmp.ok().map(|b| b.0 as isize)
    }
}

/// Centers `src` (any size up to `t`, 32-bit with alpha) on a transparent t x t bitmap: ImageList_Add needs exact sizes.
unsafe fn pad(src: *mut c_void, t: i32) -> *mut c_void {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        let mut bm: BITMAP = std::mem::zeroed();
        GetObjectW(src as _, size_of::<BITMAP>() as i32, &mut bm as *mut _ as _);
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: t, biHeight: -t, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
        let mut bits = std::ptr::null_mut();
        let dst = CreateDIBSection(std::ptr::null_mut(), &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if dst.is_null() { return std::ptr::null_mut(); }
        let (dc, sdc) = (CreateCompatibleDC(std::ptr::null_mut()), CreateCompatibleDC(std::ptr::null_mut()));
        let (o1, o2) = (SelectObject(dc, dst), SelectObject(sdc, src as _));
        BitBlt(dc, (t - bm.bmWidth) / 2, (t - bm.bmHeight) / 2, bm.bmWidth, bm.bmHeight, sdc, 0, 0, SRCCOPY);
        SelectObject(dc, o1); SelectObject(sdc, o2);
        DeleteDC(dc); DeleteDC(sdc);
        dst
    }
}

/// Like `pad`, but for the grouped icon view: places the thumb() square `src` at the bottom of a thumb() x
/// (thumb() + top) bitmap, leaving `top` transparent pixels above it for the taller date heading.
pub unsafe fn pad_group(src: *mut c_void) -> *mut c_void {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        let (t, top) = (super::thumb(), super::ui::sc(super::GROUP_HEAD_PAD));
        let mut bm: BITMAP = std::mem::zeroed();
        GetObjectW(src as _, size_of::<BITMAP>() as i32, &mut bm as *mut _ as _);
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: t, biHeight: -(t + top), biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
        let mut bits = std::ptr::null_mut();
        let dst = CreateDIBSection(std::ptr::null_mut(), &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if dst.is_null() { return std::ptr::null_mut(); }
        let (dc, sdc) = (CreateCompatibleDC(std::ptr::null_mut()), CreateCompatibleDC(std::ptr::null_mut()));
        let (o1, o2) = (SelectObject(dc, dst), SelectObject(sdc, src as _));
        BitBlt(dc, (t - bm.bmWidth) / 2, top + (t - bm.bmHeight) / 2, bm.bmWidth, bm.bmHeight, sdc, 0, 0, SRCCOPY);
        SelectObject(dc, o1); SelectObject(sdc, o2);
        DeleteDC(dc); DeleteDC(sdc);
        dst
    }
}

/// Puts `paths` on the system clipboard like Explorer: the shell's own data object plus the "Preferred DropEffect"
/// marker (copy or cut), so Ctrl+V works in a real Explorer window and in other file managers.
pub fn clip_set(h: *mut c_void, paths: &[PathBuf], cut: bool) -> Result<()> {
    unsafe {
        let data: IDataObject = ui(HWND(h), paths)?;
        let fmt = FORMATETC { cfFormat: RegisterClipboardFormatW(w!("Preferred DropEffect")) as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let hg = GlobalAlloc(GMEM_MOVEABLE, 4)?;
        *(GlobalLock(hg) as *mut u32) = if cut { DROPEFFECT_MOVE.0 } else { DROPEFFECT_COPY.0 };
        let _ = GlobalUnlock(hg);
        let med = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: hg }, pUnkForRelease: std::mem::ManuallyDrop::new(None) };
        data.SetData(&fmt, &med, true)?; // the data object owns the memory from here
        OleSetClipboard(&data)
    }
}

fn has_clipboard_format(name: PCWSTR) -> bool {
    unsafe { IsClipboardFormatAvailable(RegisterClipboardFormatW(name)).is_ok() }
}

fn preferred_drop_effect(o: &IDataObject) -> Option<u32> {
    unsafe {
        let fmt = FORMATETC { cfFormat: RegisterClipboardFormatW(w!("Preferred DropEffect")) as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let mut m = o.GetData(&fmt).ok()?;
        let p = GlobalLock(m.u.hGlobal) as *const u32;
        let v = (!p.is_null()).then(|| *p);
        let _ = GlobalUnlock(m.u.hGlobal);
        ReleaseStgMedium(&mut m);
        v
    }
}

/// What is on the system clipboard as files: (paths, cut?). None = no files there.
/// Something Paste can take: files, shell items such as a phone's (#160), or virtual files such as RDP's (#617).
/// Without any of them it is greyed out (#438).
pub fn can_paste() -> bool {
    unsafe {
        IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok()
            || has_clipboard_format(w!("Shell IDList Array"))
            || has_clipboard_format(w!("FileGroupDescriptorW"))
            || has_clipboard_format(w!("FileGroupDescriptor"))
    }
}

/// Files or folders with paths on the clipboard: what "Paste shortcut" can point shortcuts at. Shell items and virtual
/// files (a phone's, RDP's) have no path for a `.lnk`, so they leave it greyed out.
pub fn can_paste_link() -> bool {
    unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() }
}

pub fn clip_get() -> Option<(Vec<PathBuf>, bool)> {
    unsafe {
        let o = OleGetClipboard().ok()?;
        let paths = hdrop_paths(&o).ok().filter(|p| !p.is_empty())?;
        let cut = preferred_drop_effect(&o).is_some_and(|v| v & DROPEFFECT_MOVE.0 != 0);
        Some((paths, cut))
    }
}

pub fn clip_clear() { unsafe { let _ = OleSetClipboard(None); } }

/// Plain text on the clipboard ("Copy as path").
pub fn clip_text(h: *mut c_void, text: &str) -> Result<()> {
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        OpenClipboard(Some(HWND(h)))?;
        let put = (|| {
            EmptyClipboard()?;
            let hg = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2)?;
            std::ptr::copy_nonoverlapping(wide.as_ptr(), GlobalLock(hg) as *mut u16, wide.len());
            let _ = GlobalUnlock(hg);
            SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(hg.0)))?; // the clipboard owns the memory from here
            Ok(())
        })();
        let _ = CloseClipboard();
        put
    }
}

struct Pidls(Vec<*mut ITEMIDLIST>);
impl Drop for Pidls { fn drop(&mut self) { for p in &self.0 { unsafe { CoTaskMemFree(Some(*p as *const c_void)) }; } } }

/// Shell menus, clipboard and drag data all use the same item binding.
fn ui<T: Interface>(h: HWND, paths: &[PathBuf]) -> Result<T> {
    selection_ui(h, paths, super::desk())
}

pub fn data_object_for(h: *mut c_void, paths: &[PathBuf]) -> Result<IDataObject> {
    ui(HWND(h), paths)
}

fn selection_ui<T: Interface>(h: HWND, paths: &[PathBuf], desktop: bool) -> Result<T> {
    unsafe {
        let mut abs = Pidls(vec![]);
        for p in paths {
            abs.0.push(SHGetIDListFromObject(&item(p)?)?);
        }
        if desktop && paths.windows(2).any(|p| p[0].parent() != p[1].parent()) {
            // User and Public Desktop files have different filesystem parents. Binding a Public Desktop
            // child ID to the first item's folder can target another file with the same name.
            // Parse each path through the Desktop folder so its PIDL is a real Desktop child on every Windows
            // build; full file-system PIDLs from another parent crashed the shell menu on Windows 11 26200 (#1042).
            let desktop_folder: IShellFolder = SHGetDesktopFolder()?;
            let mut ids: Vec<*const ITEMIDLIST> = Vec::with_capacity(paths.len());
            for p in paths {
                let mut name = wide(p);
                let mut pidl = std::ptr::null_mut();
                desktop_folder.ParseDisplayName(h, None::<&IBindCtx>, PWSTR(name.as_mut_ptr()), None, &mut pidl, std::ptr::null_mut())?;
                abs.0.push(pidl);
                ids.push(pidl.cast_const());
            }
            return desktop_folder.GetUIObjectOf(h, &ids, None);
        }
        let parent: IShellFolder = SHBindToParent(abs.0[0], None)?;
        let kids: Vec<*const ITEMIDLIST> = abs.0.iter().map(|&p| ILFindLastID(p) as *const _).collect();
        parent.GetUIObjectOf(h, &kids, None)
    }
}

const CMIC_MASK_ASYNCOK: u32 = 0x0010_0000;
const CMIC_MASK_NOASYNC: u32 = 0x0000_0100;
const QUERY_TIMEOUT_MS: u64 = 4_000;

#[derive(Clone)]
enum MenuMessages {
    Native(IContextMenu2),
    Themed(IContextMenu3),
}

thread_local! { static MENU_MESSAGES: RefCell<Option<MenuMessages>> = const { RefCell::new(None) }; }
static SHELL_MENU_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static MENU_HOST_REG: std::sync::Once = std::sync::Once::new();

struct MenuMessagesGuard;
impl MenuMessagesGuard {
    fn set(msg: Option<MenuMessages>) -> Self { MENU_MESSAGES.set(msg); Self }
}
impl Drop for MenuMessagesGuard {
    fn drop(&mut self) { MENU_MESSAGES.set(None); }
}

/// Forward popup initialization and drawing back to the Shell, including dynamic submenus.
/// Clones the COM interface out of TLS before invoking it so nested Shell callbacks cannot re-enter RefCell.
pub fn menu_msg(m: u32, wp: usize, lp: isize) -> Option<isize> {
    let handled = if matches!(m, super::WM_DRAWITEM | super::WM_MEASUREITEM) { 1 } else { 0 };
    let active = MENU_MESSAGES.with_borrow(|c| c.clone())?;
    unsafe {
        match active {
            MenuMessages::Themed(cm) => {
                let mut result = LRESULT(handled);
                cm.HandleMenuMsg2(m, WPARAM(wp), LPARAM(lp), Some(&mut result)).ok()?;
                Some(if handled != 0 { handled } else { result.0 })
            }
            MenuMessages::Native(cm) if m != super::WM_MENUCHAR => cm.HandleMenuMsg(m, WPARAM(wp), LPARAM(lp)).ok().map(|_| handled),
            _ => None,
        }
    }
}

/// Localized display name of Windows' "Send to > Compressed (zipped) folder", cached once to avoid per-click disk I/O.
pub(crate) fn system_zip_name() -> Option<String> {
    static NAME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let dir = PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\SendTo");
        let f = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path())
            .find(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ZFSendToTarget")))?;
        let mut fi: super::SHFILEINFOW = unsafe { std::mem::zeroed() };
        let ok = unsafe { super::SHGetFileInfoW(wide(&f).as_ptr(), 0, &mut fi, size_of::<super::SHFILEINFOW>() as u32, super::SHGFI_DISPLAYNAME) };
        if ok != 0 {
            let end = fi.szDisplayName.iter().position(|&c| c == 0).unwrap_or(fi.szDisplayName.len());
            let s = String::from_utf16_lossy(&fi.szDisplayName[..end]);
            if !s.is_empty() { return Some(s); }
        }
        f.file_stem().map(|s| s.to_string_lossy().into_owned())
    }).clone()
}

/// Strips matching Windows "Compressed (zipped) folder" rows from a single populated menu level without expanding submenus.
pub(crate) unsafe fn strip_system_zip(menu: HMENU) {
    let Some(name) = system_zip_name() else { return };
    unsafe { strip_menu_name(menu, &name); }
}

unsafe fn strip_menu_name(menu: HMENU, name: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{DeleteMenu, GetMenuItemCount, GetMenuStringW, MF_BYPOSITION};
    unsafe {
        for i in (0..GetMenuItemCount(Some(menu)).max(0)).rev() {
            let mut b = [0u16; 256];
            let n = GetMenuStringW(menu, i as u32, Some(&mut b), MF_BYPOSITION);
            if String::from_utf16_lossy(&b[..n.max(0) as usize]).replace('&', "").eq_ignore_ascii_case(name) {
                let _ = DeleteMenu(menu, i as u32, MF_BYPOSITION);
            }
        }
    }
}

fn is_plain_command(ftype: u32, has_submenu: bool, id: u32) -> bool {
    (1..=0x7FFF).contains(&id) && !has_submenu && (ftype & (MFT_SEPARATOR.0 | MFT_OWNERDRAW.0)) == 0
}

/// Replace the Shell's Home pin verbs without probing submenus, separators, or third-party owner-draw entries.
fn hide_shell_pins(cm: &IContextMenu, menu: HMENU) {
    unsafe {
        for pos in (0..GetMenuItemCount(Some(menu)).max(0)).rev() {
            let mut mi = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_FTYPE | MIIM_ID | MIIM_SUBMENU, ..Default::default() };
            if GetMenuItemInfoW(menu, pos as u32, true, &mut mi).is_err() { continue; }
            if !is_plain_command(mi.fType.0, !mi.hSubMenu.is_invalid(), mi.wID) { continue; }
            let mut verb = [0u16; 64];
            if cm.GetCommandString((mi.wID - 1) as usize, GCS_VERBW, None, PSTR(verb.as_mut_ptr().cast()), verb.len() as u32).is_err() { continue; }
            let end = verb.iter().position(|&c| c == 0).unwrap_or(verb.len());
            let verb = String::from_utf16_lossy(&verb[..end]);
            if verb.eq_ignore_ascii_case("pintohome") || verb.eq_ignore_ascii_case("unpinfromhome") {
                let _ = DeleteMenu(menu, pos as u32, MF_BYPOSITION);
            }
        }
    }
}

const MENU_EJECT: u32 = 0x9100;

/// The letter of `paths` when it is a single drive root on a USB disk.
fn usb_disk(paths: &[PathBuf]) -> Option<char> {
    let [p] = paths else { return None };
    let s = p.to_string_lossy();
    let letter = s.chars().next().filter(|c| c.is_ascii_alphabetic() && s[1..].trim_end_matches('\\') == ":")?.to_ascii_uppercase();
    winrust_common::usb::drives().into_iter().any(|d| d.letters.contains(&letter)).then_some(letter)
}

/// Puts our Eject in place of the shell's, under the shell's own words: its verb ejects the medium only, which can
/// leave writes behind in the cache. False when the menu has none.
unsafe fn take_eject(cm: &IContextMenu, menu: HMENU) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{DeleteMenu, GetMenuItemCount, GetMenuItemID, GetMenuStringW, InsertMenuW, MF_BYPOSITION, MF_STRING};
    unsafe {
        for i in 0..GetMenuItemCount(Some(menu)).max(0) {
            let id = GetMenuItemID(menu, i);
            if id == 0 || id > 0x7FFF {
                continue;
            }
            let mut verb = [0u16; 32];
            if cm.GetCommandString(id as usize - 1, GCS_VERBW, None, PSTR(verb.as_mut_ptr() as *mut u8), verb.len() as u32).is_err() {
                continue;
            }
            if !String::from_utf16_lossy(&verb[..verb.iter().position(|&c| c == 0).unwrap_or(0)]).eq_ignore_ascii_case("eject") {
                continue;
            }
            let mut text = [0u16; 128];
            let n = GetMenuStringW(menu, i as u32, Some(&mut text), MF_BYPOSITION).max(0) as usize;
            let _ = DeleteMenu(menu, i as u32, MF_BYPOSITION);
            let _ = InsertMenuW(menu, i as u32, MF_BYPOSITION | MF_STRING, MENU_EJECT as usize, PCWSTR(text[..=n.min(127)].as_ptr()));
            return true;
        }
        false
    }
}

/// Hands the device to arasaka-shell, which removes it and says how it went; without it, removes it on a thread
/// (Windows may take a few seconds) and says so.
fn eject(h: isize, letter: char) {
    use winrust_common::usb;
    if usb::ask_shell(letter) {
        return;
    }
    std::thread::spawn(move || {
        let text = match usb::eject(letter) {
            Ok(()) => winrust_common::tf!("{}: можно безопасно извлечь.", "{}: can be safely removed.", fr: "{} : peut être retiré en toute sécurité.", ja: "{}: を安全に取り外すことができます。", pt: "{}: pode ser removido com segurança.", zh: "{}: 可以安全移除。", letter),
            Err(usb::Kept::Gone) => winrust_common::tf!("{}: больше не подключён.", "{}: is no longer connected.", fr: "{} : n'est plus connecté.", ja: "{}: は接続されていません。", pt: "{}: não está mais conectado.", zh: "{}: 已不再连接。", letter),
            Err(usb::Kept::InUse) => winrust_common::t!("Устройство используется. Закройте открытые на нём файлы и повторите.", "The device is in use. Close the files open on it and try again.", fr: "Le périphérique est utilisé. Fermez les fichiers ouverts dessus et réessayez.", ja: "デバイスは使用中です。開いているファイルを閉じてから再試行してください。", pt: "O dispositivo está em uso. Feche os arquivos abertos nele e tente novamente.", zh: "设备正在使用中。请关闭其上打开的文件后重试。").to_string(),
        };
        super::warn(h as _, &text);
    });
}

unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
    unsafe { (*(lp.0 as *mut Vec<isize>)).push(h.0 as isize); }
    TRUE
}

pub(crate) fn top_windows() -> Vec<isize> {
    let mut v: Vec<isize> = vec![];
    unsafe { let _ = EnumWindows(Some(collect), LPARAM(&mut v as *mut _ as isize)); }
    v
}

/// Dialogs the shell opens for a command ("Open with" > choose another app, Properties) can land partly or fully off
/// screen on some setups. For a few seconds after the command, any new window that sticks out of its monitor is centered
/// back inside the monitor's work area (works on any resolution, DPI, and multi-monitor layout).
pub(crate) fn keep_on_screen(before: Vec<isize>) {
    std::thread::spawn(move || {
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(150));
            for h in top_windows().into_iter().filter(|h| !before.contains(h)) {
                let _ = winrust_common::place::reposition_dialog(h as _, false);
            }
        }
    });
}

pub enum MenuChoice { Dismissed, Shell { mutates: bool }, Delete, Rename, Paste, Custom(u32) }

fn command_verb(cm: &IContextMenu, id: i32) -> Option<String> {
    unsafe {
        let mut verb = [0u16; 128];
        cm.GetCommandString((id - 1) as usize, GCS_VERBW, None, PSTR(verb.as_mut_ptr().cast()), verb.len() as u32).ok()?;
        let end = verb.iter().position(|&c| c == 0).unwrap_or(verb.len());
        Some(String::from_utf16_lossy(&verb[..end]).to_ascii_lowercase())
    }
}

/// Shell verbs that only open, inspect, print or copy data. Unknown extension verbs are treated as possibly
/// changing files: clearing undo history is safer than later undoing an operation older than such a change.
fn shell_verb_is_read_only(verb: &str) -> bool {
    matches!(verb,
        "open" | "openas" | "openwith" | "opennew" | "opencontaining" | "explore" | "find" |
        "properties" | "copy" | "cut" | "copyaspath" | "print" | "printto" | "preview" | "share" |
        "pintohome" | "unpinfromhome" | "pintostart" | "unpinfromstart" | "pin" | "unpin" |
        "link" | "edit" | "play" | "browse" | "select" | "view" | "refresh" | "customize" | "tiles" | "window"
    )
}

unsafe extern "system" fn menu_host_proc(h: windows_sys::Win32::Foundation::HWND, m: u32, wp: windows_sys::Win32::Foundation::WPARAM, lp: windows_sys::Win32::Foundation::LPARAM) -> windows_sys::Win32::Foundation::LRESULT {
    unsafe {
        match m {
            super::WM_DRAWITEM | super::WM_MEASUREITEM if super::menu::message(h, m, lp) => 1,
            super::WM_INITMENUPOPUP => {
                let res = menu_msg(m, wp, lp);
                strip_system_zip(HMENU(wp as *mut c_void));
                if super::menu::themed_shell_active() { super::menu::init_shell_popup(wp as _); }
                res.unwrap_or_else(|| windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(h, m, wp, lp))
            }
            super::WM_MENUCHAR if super::menu::themed_shell_active() => menu_msg(m, wp, lp).filter(|&r| r != 0)
                .or_else(|| super::menu::menu_char(lp as _, wp as u16))
                .unwrap_or_else(|| windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(h, m, wp, lp)),
            super::WM_DRAWITEM | super::WM_MEASUREITEM => menu_msg(m, wp, lp)
                .unwrap_or_else(|| windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(h, m, wp, lp)),
            _ => windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(h, m, wp, lp),
        }
    }
}

/// `wait`: CMIC_MASK_ASYNCOK on a thread with a message loop, CMIC_MASK_NOASYNC on one that ends after the call.
unsafe fn invoke_shell_verb(cm: &IContextMenu, hwnd: HWND, id: i32, pt: POINT, wait: u32) -> Result<()> {
    let ci = CMINVOKECOMMANDINFOEX {
        cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
        fMask: CMIC_MASK_PTINVOKE | wait,
        hwnd,
        lpVerb: PCSTR((id - 1) as usize as *const u8),
        nShow: SW_SHOWNORMAL.0,
        ptInvoke: pt,
        ..Default::default()
    };
    let before = top_windows();
    let res = unsafe { cm.InvokeCommand(&ci as *const _ as *const CMINVOKECOMMANDINFO) };
    if res.is_ok() { keep_on_screen(before); }
    res
}

/// Runs the shell menu synchronously on the current thread (used only for MTP portable items whose IShellItem lives in main TLS).
unsafe fn show_inline(hwnd: HWND, paths: &[PathBuf], extra: &[(u32, &str)], pt: POINT, shift: bool, themed: bool, undoable: bool) -> Result<MenuChoice> {
    unsafe {
        let cm: IContextMenu = ui(hwnd, paths)?;
        let menu = CreatePopupMenu()?;
        let mut popup = super::menu::Popup::new(menu.0);
        cm.QueryContextMenu(menu, 0, 1, 0x7FFF, if shift { CMF_NORMAL | CMF_EXTENDEDVERBS } else { CMF_NORMAL }).ok()?;
        strip_system_zip(menu);
        if extra.iter().any(|&(id, _)| id == super::MENU_PIN) { hide_shell_pins(&cm, menu); }
        let usb = usb_disk(paths).filter(|_| take_eject(&cm, menu));
        if !extra.is_empty() {
            let _ = InsertMenuW(menu, 0, MF_BYPOSITION | MF_SEPARATOR, 0, PCWSTR::null());
            for (id, text) in extra.iter().rev() {
                let t: Vec<u16> = text.encode_utf16().chain([0]).collect();
                let _ = InsertMenuW(menu, 0, MF_BYPOSITION | MF_STRING, *id as usize, PCWSTR(t.as_ptr()));
            }
        }
        if themed { popup.apply_shell_theme(); }
        let msg = if super::menu::themed_shell_active() { cm.cast::<IContextMenu3>().ok().map(MenuMessages::Themed) } else { None };
        let _guard = MenuMessagesGuard::set(msg.or_else(|| cm.cast::<IContextMenu2>().ok().map(MenuMessages::Native)));
        let _ = SetForegroundWindow(hwnd);
        let id = TrackPopupMenuEx(menu, TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0, pt.x, pt.y, hwnd, None).0;
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        drop(_guard);
        if id == 0 || extra.iter().any(|e| e.0 as i32 == id) {
            return Ok(if id == 0 { MenuChoice::Dismissed } else { MenuChoice::Custom(id as u32) });
        }
        if let (Some(letter), MENU_EJECT) = (usb, id as u32) {
            eject(hwnd.0 as isize, letter);
            return Ok(MenuChoice::Dismissed);
        }
        if id > 0 {
            let verb = if undoable { command_verb(&cm, id) } else { None };
            if undoable {
                match verb.as_deref() {
                    Some("delete") => return Ok(MenuChoice::Delete),
                    Some("rename") => return Ok(MenuChoice::Rename),
                    Some("paste") => return Ok(MenuChoice::Paste),
                    _ => {}
                }
            }
            invoke_shell_verb(&cm, hwnd, id, pt, CMIC_MASK_ASYNCOK)?;
            let mutates = undoable && !verb.as_deref().is_some_and(shell_verb_is_read_only);
            return Ok(MenuChoice::Shell { mutates });
        }
        Ok(MenuChoice::Dismissed)
    }
}

fn wait_menu_event(done_ev: windows_sys::Win32::Foundation::HANDLE, ready: &std::sync::atomic::AtomicBool, cancelled: &std::sync::atomic::AtomicBool, timeout_ms: u64) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let started = std::time::Instant::now();
    loop {
        let is_ready = ready.load(Relaxed);
        let wait_ms = if is_ready {
            100u32
        } else {
            let elapsed = started.elapsed().as_millis() as u64;
            if elapsed >= timeout_ms {
                cancelled.store(true, Relaxed);
                return false;
            }
            (timeout_ms - elapsed).min(50) as u32
        };
        let r = unsafe { MsgWaitForMultipleObjects(1, &done_ev, 0, wait_ms, QS_PAINT | QS_TIMER | QS_SENDMESSAGE | QS_KEY) };
        if r == 0 { return true; } // WAIT_OBJECT_0: worker finished
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            // Keep the main window painting and responsive to DWM/SendMessage while QueryContextMenu runs off-thread.
            while PeekMessageW(&mut msg, std::ptr::null_mut(), WM_PAINT, WM_PAINT, PM_REMOVE) != 0 { DispatchMessageW(&msg); }
            while PeekMessageW(&mut msg, std::ptr::null_mut(), WM_TIMER, WM_TIMER, PM_REMOVE) != 0 { DispatchMessageW(&msg); }
            while PeekMessageW(&mut msg, std::ptr::null_mut(), WM_KEYDOWN, WM_KEYDOWN, PM_REMOVE) != 0 {
                if msg.wParam == 0x1B && !ready.load(Relaxed) {
                    cancelled.store(true, Relaxed);
                    return false;
                }
            }
            let _ = PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
        }
    }
}

pub fn show(h: *mut c_void, paths: &[PathBuf], extra: &[(u32, &str)], at: Option<windows_sys::Win32::Foundation::POINT>, undoable: bool) -> Result<MenuChoice> {
    use std::sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}, mpsc};
    use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};
    if SHELL_MENU_BUSY.swap(true, Relaxed) { return Ok(MenuChoice::Dismissed); }
    struct BusyGuard;
    impl Drop for BusyGuard { fn drop(&mut self) { SHELL_MENU_BUSY.store(false, Relaxed); } }
    let _busy = BusyGuard;

    unsafe {
        let hwnd = HWND(h);
        let pt = match at {
            Some(at) => POINT { x: at.x, y: at.y },
            None => { let mut pt = POINT::default(); GetCursorPos(&mut pt)?; pt }
        };
        let shift = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0; // VK_SHIFT
        let desktop = super::desk();
        let themed = desktop && super::desktop_menu_theme().exists();
        if paths.iter().any(is_portable) {
            return show_inline(hwnd, paths, extra, pt, shift, themed, undoable);
        }

        struct EventHandle(usize);
        impl EventHandle {
            fn raw(&self) -> windows_sys::Win32::Foundation::HANDLE { self.0 as _ }
            fn set(&self) { unsafe { SetEvent(self.raw()); } }
        }
        impl Drop for EventHandle {
            fn drop(&mut self) { if self.0 != 0 { unsafe { windows_sys::Win32::Foundation::CloseHandle(self.raw()); } } }
        }

        let done_ev = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
        if done_ev.is_null() { return show_inline(hwnd, paths, extra, pt, shift, themed, undoable); }
        let ev = Arc::new(EventHandle(done_ev as usize));
        let ev_w = Arc::clone(&ev);
        let main_raw = h as isize;
        let dpi = (super::ui::sc(96) as u32).max(96);
        let paths_owned = paths.to_vec();
        let extra_owned: Vec<(u32, String)> = extra.iter().map(|&(id, s)| (id, s.to_string())).collect();
        let ready = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::new(AtomicBool::new(false));
        let (ready_w, cancel_w) = (Arc::clone(&ready), Arc::clone(&cancelled));
        let (tx, rx) = mpsc::channel::<Result<MenuChoice>>();

        let spawned = std::thread::Builder::new().name("rx-shell-menu".into()).spawn(move || {
            struct OleGuard(bool);
            impl Drop for OleGuard { fn drop(&mut self) { if self.0 { unsafe { OleUninitialize(); } } } }
            struct HostGuard(HWND);
            impl Drop for HostGuard { fn drop(&mut self) { if !self.0.0.is_null() { unsafe { let _ = DestroyWindow(self.0); } } } }

            let ole_ok = OleInitialize(None).is_ok();
            let _ole = OleGuard(ole_ok);
            super::ui::set_dpi(dpi);
            let inst = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
            let cls = super::w("RxShellMenuHost");
            MENU_HOST_REG.call_once(|| {
                let wc = windows_sys::Win32::UI::WindowsAndMessaging::WNDCLASSW {
                    lpfnWndProc: Some(menu_host_proc), hInstance: inst, lpszClassName: cls.as_ptr(), ..std::mem::zeroed()
                };
                windows_sys::Win32::UI::WindowsAndMessaging::RegisterClassW(&wc);
            });
            let host_raw = windows_sys::Win32::UI::WindowsAndMessaging::CreateWindowExW(
                windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_TOOLWINDOW,
                cls.as_ptr(), std::ptr::null(), windows_sys::Win32::UI::WindowsAndMessaging::WS_POPUP,
                pt.x, pt.y, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null(),
            );
            let host = HWND(host_raw);
            let _host = HostGuard(host);

            let signal = |res: Result<MenuChoice>| {
                let _ = tx.send(res);
                ev_w.set();
            };

            let built = (|| -> Result<(IContextMenu, super::menu::Popup, HMENU)> {
                let cm: IContextMenu = selection_ui(host, &paths_owned, desktop)?;
                let menu = CreatePopupMenu()?;
                let popup = super::menu::Popup::new(menu.0);
                cm.QueryContextMenu(menu, 0, 1, 0x7FFF, if shift { CMF_NORMAL | CMF_EXTENDEDVERBS } else { CMF_NORMAL }).ok()?;
                Ok((cm, popup, menu))
            })();

            let (cm, mut popup, menu) = match built {
                Ok(v) => v,
                Err(e) => { signal(Err(e)); return; }
            };
            if cancel_w.load(Relaxed) { return; }

            strip_system_zip(menu);
            if extra_owned.iter().any(|&(id, _)| id == super::MENU_PIN) { hide_shell_pins(&cm, menu); }
            let usb = usb_disk(&paths_owned).filter(|_| take_eject(&cm, menu));
            if !extra_owned.is_empty() {
                let _ = InsertMenuW(menu, 0, MF_BYPOSITION | MF_SEPARATOR, 0, PCWSTR::null());
                for (id, text) in extra_owned.iter().rev() {
                    let t: Vec<u16> = text.encode_utf16().chain([0]).collect();
                    let _ = InsertMenuW(menu, 0, MF_BYPOSITION | MF_STRING, *id as usize, PCWSTR(t.as_ptr()));
                }
            }
            if themed { popup.apply_shell_theme(); }
            let msg = if super::menu::themed_shell_active() { cm.cast::<IContextMenu3>().ok().map(MenuMessages::Themed) } else { None };
            let _guard = MenuMessagesGuard::set(msg.or_else(|| cm.cast::<IContextMenu2>().ok().map(MenuMessages::Native)));

            ready_w.store(true, Relaxed);
            let _ = SetForegroundWindow(host);
            let id = TrackPopupMenuEx(menu, TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0, pt.x, pt.y, host, None).0;
            let _ = PostMessageW(Some(host), WM_NULL, WPARAM(0), LPARAM(0));
            drop(_guard);

            if let (Some(letter), MENU_EJECT) = (usb, id as u32) {
                signal(Ok(MenuChoice::Dismissed));
                eject(main_raw, letter);
                return;
            }
            if id == 0 || extra_owned.iter().any(|e| e.0 as i32 == id) {
                if !desktop && GetForegroundWindow() == host {
                    let _ = SetForegroundWindow(HWND(main_raw as *mut c_void));
                }
                signal(Ok(if id == 0 { MenuChoice::Dismissed } else { MenuChoice::Custom(id as u32) }));
                return;
            }
            // the bin's own "properties" verb answers "not available" when invoked from here; ShellExecuteEx opens it (#1106)
            if paths_owned.len() == 1 && super::is_bin(&paths_owned[0]) && command_verb(&cm, id).as_deref() == Some("properties") {
                signal(Ok(MenuChoice::Custom(super::MENU_PROPERTIES)));
                return;
            }
            let verb = if undoable { command_verb(&cm, id) } else { None };
            if undoable {
                let intercepted = match verb.as_deref() {
                    Some("delete") => Some(MenuChoice::Delete),
                    Some("rename") => Some(MenuChoice::Rename),
                    Some("paste") => Some(MenuChoice::Paste),
                    _ => None,
                };
                if let Some(choice) = intercepted {
                    if !desktop && GetForegroundWindow() == host {
                        let _ = SetForegroundWindow(HWND(main_raw as *mut c_void));
                    }
                    signal(Ok(choice));
                    return;
                }
            }
            let mutates = undoable && !verb.as_deref().is_some_and(shell_verb_is_read_only);
            // Release the main UI thread immediately while InvokeCommand runs off-thread.
            signal(Ok(MenuChoice::Shell { mutates }));
            let _ = invoke_shell_verb(&cm, HWND(main_raw as *mut c_void), id, pt, CMIC_MASK_NOASYNC);
            // Preserve any clipboard data (e.g. Copy / Cut / Copy as path) before OleUninitialize.
            let _ = OleFlushClipboard();
            let _ = PostMessageW(Some(HWND(main_raw as *mut c_void)), super::WM_APP, WPARAM(0), LPARAM(0));
            drop(popup);
        });

        if spawned.is_err() {
            return show_inline(hwnd, paths, extra, pt, shift, themed, undoable);
        }
        let finished = wait_menu_event(ev.raw(), &ready, &cancelled, QUERY_TIMEOUT_MS);
        if !finished { return Err(E_ABORT.into()); }
        rx.recv().unwrap_or(Ok(MenuChoice::Dismissed))
    }
}

#[cfg(test)]
#[test]
fn mixed_desktop_selection_keeps_same_named_files_distinct() {
    use std::fs;

    init();
    let root = std::env::temp_dir().join(format!("rx-mixed-desktop-{}", std::process::id()));
    let paths = [root.join("user").join("same.txt"), root.join("public").join("same.txt")];
    for path in &paths {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"desktop selection fixture").unwrap();
    }
    unsafe {
        let data: IDataObject = selection_ui(HWND::default(), &paths, true).unwrap();
        let selected = hdrop_paths(&data).unwrap();
        let cm: IContextMenu = selection_ui(HWND::default(), &paths, true).unwrap();
        let menu = CreatePopupMenu().unwrap();
        let loaded = cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL);
        let menu_items = GetMenuItemCount(Some(menu));
        DestroyMenu(menu).unwrap();
        // the shell answers with long names, TEMP may be a short one (RUNNER~1 on CI)
        let real = |v: &[PathBuf]| { let mut v: Vec<PathBuf> = v.iter().map(|p| fs::canonicalize(p).unwrap()).collect(); v.sort(); v };
        let (got, want) = (real(&selected), real(&paths));
        fs::remove_dir_all(root).unwrap();
        assert_eq!(got, want);
        loaded.ok().unwrap();
        assert!(menu_items > 0);
    }
}

#[cfg(test)]
pub fn menu_dump(paths: &[PathBuf]) -> Vec<String> {
    use windows::Win32::UI::WindowsAndMessaging::{GetMenuItemCount, GetMenuItemID, GetMenuStringW, GetSubMenu, MF_BYPOSITION};
    fn walk(cm2: Option<&IContextMenu2>, m: HMENU, depth: usize, out: &mut Vec<String>) {
        unsafe {
            strip_system_zip(m);
            for i in 0..GetMenuItemCount(Some(m)).max(0) as u32 {
                let mut b = [0u16; 256];
                let n = GetMenuStringW(m, i, Some(&mut b), MF_BYPOSITION);
                out.push(format!("{}{} (id {})", "  ".repeat(depth), String::from_utf16_lossy(&b[..n.max(0) as usize]), GetMenuItemID(m, i as i32)));
                let sub = GetSubMenu(m, i as i32);
                if !sub.is_invalid() {
                    if let Some(c2) = cm2 { let _ = c2.HandleMenuMsg(0x0117, WPARAM(sub.0 as usize), LPARAM(0)); }
                    walk(cm2, sub, depth + 1, out);
                }
            }
        }
    }
    let mut out = vec![];
    unsafe {
        let cm: IContextMenu = ui(HWND::default(), paths).unwrap();
        let menu = CreatePopupMenu().unwrap();
        cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL).ok().unwrap();
        let cm2 = cm.cast::<IContextMenu2>().ok();
        walk(cm2.as_ref(), menu, 0, &mut out);
    }
    out
}

#[cfg(test)]
mod menu_hang_tests {
    use super::*;
    use std::sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}};

    #[test]
    fn plain_command_filter_skips_submenus_separators_and_owner_draw() {
        assert!(is_plain_command(MFT_STRING.0, false, 42));
        assert!(!is_plain_command(MFT_STRING.0, true, 42));
        assert!(!is_plain_command(MFT_SEPARATOR.0, false, 42));
        assert!(!is_plain_command(MFT_OWNERDRAW.0, false, 42));
        assert!(!is_plain_command(MFT_STRING.0, false, 0));
        assert!(!is_plain_command(MFT_STRING.0, false, 0x9001));
    }

    #[test]
    fn strip_menu_name_removes_matching_entry_case_insensitively() {
        unsafe {
            let m = CreatePopupMenu().unwrap();
            let a = super::super::w("蓝牙设备");
            let b = super::super::w("压缩(zipped)文件夹");
            let c = super::super::w("桌面快捷方式");
            let _ = AppendMenuW(m, MF_STRING, 1, PCWSTR(a.as_ptr()));
            let _ = AppendMenuW(m, MF_STRING, 2, PCWSTR(b.as_ptr()));
            let _ = AppendMenuW(m, MF_STRING, 3, PCWSTR(c.as_ptr()));
            strip_menu_name(m, "压缩(zipped)文件夹");
            assert_eq!(GetMenuItemCount(Some(m)), 2);
            assert_eq!(GetMenuItemID(m, 0), 1);
            assert_eq!(GetMenuItemID(m, 1), 3);
            let _ = DestroyMenu(m);
        }
    }

    #[test]
    fn wait_menu_event_times_out_and_cancels_hanging_query() {
        unsafe {
            let ev = windows_sys::Win32::System::Threading::CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
            let ready = Arc::new(AtomicBool::new(false));
            let cancelled = Arc::new(AtomicBool::new(false));
            assert!(!wait_menu_event(ev, &ready, &cancelled, 60));
            assert!(cancelled.load(Relaxed));
            windows_sys::Win32::Foundation::CloseHandle(ev);
        }
    }
}

/// Starts an OLE drag of `paths` with an Explorer-style translucent drag ghost (blocks until dropped).
pub fn drag(h: *mut c_void, list: *mut c_void, paths: &[PathBuf], drag_bmp: Option<(*mut c_void, i32, i32)>) -> Result<()> {
    unsafe {
        let hwnd = HWND(h);
        let data: IDataObject = ui(hwnd, paths)?;
        if let Ok(helper) = CoCreateInstance::<_, IDragSourceHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) {
            if let Some((hbmp, bw, bh)) = drag_bmp.filter(|(b, w, h)| !b.is_null() && *w > 0 && *h > 0) {
                let shdi = SHDRAGIMAGE { sizeDragImage: SIZE { cx: bw, cy: bh }, ptOffset: POINT { x: bw / 2, y: bh / 2 }, hbmpDragImage: windows::Win32::Graphics::Gdi::HBITMAP(hbmp), crColorKey: COLORREF(0x00FF_00FF) };
                if helper.InitializeFromBitmap(&shdi, &data).is_err() { let _ = windows::Win32::Graphics::Gdi::DeleteObject(windows::Win32::Graphics::Gdi::HGDIOBJ(hbmp)); }
            } else if !list.is_null() {
                let _ = helper.InitializeFromWindow(Some(HWND(list)), None, &data);
            }
        } else if let Some((hbmp, ..)) = drag_bmp.filter(|(b, ..)| !b.is_null()) {
            let _ = windows::Win32::Graphics::Gdi::DeleteObject(windows::Win32::Graphics::Gdi::HGDIOBJ(hbmp));
        }
        SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK)?;
        Ok(())
    }
}

/// Drags things inside the archive `arc` out as virtual files (ZipData): nothing is unpacked before a target reads it.
pub fn drag_zip(h: *mut c_void, arc: &Path, names: &[String]) -> Result<()> {
    let items = super::zipx::pick_some(arc, names).map_err(|e| Error::new(E_FAIL, e))?;
    descriptors(&items)?; // a path too long for a descriptor fails here, not at the drop
    let data: IDataObject = ZipData { h: h as isize, arc: arc.to_path_buf(), names: names.to_vec(), items, real: RefCell::new(None), kept: RefCell::new(vec![]) }.into();
    unsafe { SHDoDragDrop(Some(HWND(h)), &data, None, DROPEFFECT_COPY)?; }
    Ok(())
}

fn clip_format(name: PCWSTR) -> u16 { unsafe { RegisterClipboardFormatW(name) as u16 } }

fn format(cf: u16, tymed: TYMED, lindex: i32) -> FORMATETC {
    FORMATETC { cfFormat: cf, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0 as u32, lindex, tymed: tymed.0 as u32 }
}

fn global_medium(bytes: &[u8]) -> Result<STGMEDIUM> {
    unsafe {
        let hg = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), GlobalLock(hg) as *mut u8, bytes.len());
        let _ = GlobalUnlock(hg);
        Ok(STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: hg }, pUnkForRelease: std::mem::ManuallyDrop::new(None) })
    }
}

/// The FileGroupDescriptorW of `items`: folders as directory entries, files with their size and time, paths with
/// backslashes, so a target makes the folders and puts each file under its own.
fn descriptors(items: &[super::zipx::Picked]) -> Result<Vec<u8>> {
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
    let mut out = (items.len() as u32).to_le_bytes().to_vec();
    for it in items {
        let mut d = FILEDESCRIPTORW::default();
        let name: Vec<u16> = it.rel.replace('/', "\\").encode_utf16().collect();
        let mut file_name = [0u16; 260]; // the struct is packed: filled here, then copied in
        if name.len() >= file_name.len() { return Err(Error::new(E_FAIL, format!("{}: the path is too long to drag out", it.rel))); }
        file_name[..name.len()].copy_from_slice(&name);
        d.cFileName = file_name;
        let ft = super::zipx::dos_to_filetime(it.time);
        d.dwFlags = (FD_ATTRIBUTES.0 | FD_PROGRESSUI.0) as u32;
        if !it.dir { d.dwFlags |= FD_FILESIZE.0 as u32; }
        if ft != 0 { d.dwFlags |= FD_WRITESTIME.0 as u32; }
        d.dwFileAttributes = if it.dir { FILE_ATTRIBUTE_DIRECTORY.0 } else { FILE_ATTRIBUTE_NORMAL.0 };
        d.ftLastWriteTime = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
        (d.nFileSizeHigh, d.nFileSizeLow) = ((it.size >> 32) as u32, it.size as u32);
        out.extend_from_slice(unsafe { std::slice::from_raw_parts(&d as *const _ as *const u8, size_of::<FILEDESCRIPTORW>()) });
    }
    Ok(out)
}

/// Things inside a .zip dragged out as virtual files (FileGroupDescriptorW + FileContents, a copy): the target reads each
/// file through an EntryStream. A target that only takes real files asks for CF_HDROP instead: they are unpacked to the
/// temp folder then, once, on a worker while this thread keeps serving messages and COM calls.
#[implement(IDataObject)]
struct ZipData {
    h: isize,
    arc: PathBuf,
    names: Vec<String>,
    items: Vec<super::zipx::Picked>,
    real: RefCell<Option<IDataObject>>,
    kept: RefCell<Vec<(FORMATETC, STGMEDIUM)>>, // what the drag helper stores on it (the drag image)
}

impl Drop for ZipData {
    fn drop(&mut self) {
        for (_, m) in self.kept.get_mut() { unsafe { ReleaseStgMedium(m) }; }
    }
}

impl ZipData {
    fn formats(&self) -> Vec<FORMATETC> {
        let mut v = vec![
            format(clip_format(CFSTR_FILEDESCRIPTORW), TYMED_HGLOBAL, -1),
            format(clip_format(CFSTR_FILECONTENTS), TYMED_ISTREAM, -1),
            format(clip_format(CFSTR_PREFERREDDROPEFFECT), TYMED_HGLOBAL, -1),
        ];
        if self.hdrop() { v.push(format(CF_HDROP.0, TYMED_HGLOBAL, -1)); }
        v.extend(self.kept.borrow().iter().map(|k| k.0));
        v
    }

    /// Real files are offered for a small selection only: some targets ask for them on hover, and a big one would be
    /// unpacked to the temp folder just for that.
    fn hdrop(&self) -> bool {
        const HDROP_MAX: u64 = 200 << 20;
        self.items.iter().map(|it| it.size).sum::<u64>() < HDROP_MAX
    }

    /// The shell's data object for a temp-folder copy of the selection, made at the first ask. Esc stops the unpacking.
    fn real(&self) -> Result<IDataObject> {
        if let Some(o) = self.real.borrow().clone() { return Ok(o); }
        let (arc, names) = (self.arc.clone(), self.names.clone());
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let t = std::thread::spawn({ let stop = stop.clone(); move || super::materialize(&arc, &names, &stop) });
        // the drop target waits for this answer: the window keeps painting meanwhile
        let done = HANDLE(std::os::windows::io::AsRawHandle::as_raw_handle(&t));
        loop {
            match unsafe { CoWaitForMultipleHandles((COWAIT_DISPATCH_WINDOW_MESSAGES.0 | COWAIT_DISPATCH_CALLS.0) as u32, 100, &[done]) } {
                Err(e) if e.code() == RPC_S_CALLPENDING => {
                    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
                    if unsafe { GetAsyncKeyState(VK_ESCAPE as i32) } < 0 { stop.store(true, std::sync::atomic::Ordering::Relaxed); }
                }
                _ => break,
            }
        }
        let paths = t.join().map_err(|_| Error::from(E_FAIL))?.map_err(|e| Error::new(E_FAIL, e))?;
        let o: IDataObject = ui(HWND(self.h as *mut c_void), &paths)?;
        *self.real.borrow_mut() = Some(o.clone());
        Ok(o)
    }
}

impl IDataObject_Impl for ZipData_Impl {
    fn GetData(&self, f: *const FORMATETC) -> Result<STGMEDIUM> {
        let f = unsafe { *f };
        let has = |t: TYMED| f.tymed & t.0 as u32 != 0;
        if f.cfFormat == clip_format(CFSTR_FILEDESCRIPTORW) && has(TYMED_HGLOBAL) { return global_medium(&descriptors(&self.items)?); }
        if f.cfFormat == clip_format(CFSTR_FILECONTENTS) && has(TYMED_ISTREAM) {
            let it = usize::try_from(f.lindex).ok().and_then(|i| self.items.get(i)).ok_or(Error::from(DV_E_LINDEX))?;
            let entry = it.entry.clone().ok_or(Error::from(DV_E_LINDEX))?;
            let s: IStream = EntryStream { arc: self.arc.clone(), entry, size: it.size, rx: RefCell::new(None), chunk: RefCell::new((vec![], 0)), pos: std::cell::Cell::new(0) }.into();
            return Ok(STGMEDIUM { tymed: TYMED_ISTREAM.0 as u32, u: STGMEDIUM_0 { pstm: std::mem::ManuallyDrop::new(Some(s)) }, pUnkForRelease: std::mem::ManuallyDrop::new(None) });
        }
        if f.cfFormat == clip_format(CFSTR_PREFERREDDROPEFFECT) && has(TYMED_HGLOBAL) { return global_medium(&DROPEFFECT_COPY.0.to_le_bytes()); }
        if f.cfFormat == CF_HDROP.0 && has(TYMED_HGLOBAL) && self.hdrop() { return unsafe { self.real()?.GetData(&f) }; }
        if let Some((_, m)) = self.kept.borrow().iter().find(|k| k.0.cfFormat == f.cfFormat && has(TYMED_HGLOBAL)) {
            let copy = unsafe { OleDuplicateData(HANDLE(m.u.hGlobal.0), CLIPBOARD_FORMAT(f.cfFormat), GMEM_MOVEABLE) };
            if copy.is_invalid() { return Err(E_OUTOFMEMORY.into()); }
            return Ok(STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: HGLOBAL(copy.0) }, pUnkForRelease: std::mem::ManuallyDrop::new(None) });
        }
        Err(DV_E_FORMATETC.into())
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {
        let f = unsafe { *f };
        if self.formats().iter().any(|k| k.cfFormat == f.cfFormat && k.tymed & f.tymed != 0) { S_OK } else { DV_E_FORMATETC }
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
        unsafe { (*out).ptd = std::ptr::null_mut() };
        E_NOTIMPL
    }
    fn SetData(&self, f: *const FORMATETC, m: *const STGMEDIUM, release: BOOL) -> Result<()> {
        let (f, m) = unsafe { (*f, &*m) };
        if m.tymed != TYMED_HGLOBAL.0 as u32 { return Err(E_NOTIMPL.into()); }
        let mine = if release.as_bool() {
            m.clone() // ours to release from here
        } else {
            let copy = unsafe { OleDuplicateData(HANDLE(m.u.hGlobal.0), CLIPBOARD_FORMAT(f.cfFormat), GMEM_MOVEABLE) };
            if copy.is_invalid() { return Err(E_OUTOFMEMORY.into()); }
            STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: HGLOBAL(copy.0) }, pUnkForRelease: std::mem::ManuallyDrop::new(None) }
        };
        let mut kept = self.kept.borrow_mut();
        if let Some(i) = kept.iter().position(|k| k.0.cfFormat == f.cfFormat) { unsafe { ReleaseStgMedium(&mut kept.remove(i).1) }; }
        kept.push((f, mine));
        Ok(())
    }
    fn EnumFormatEtc(&self, dir: u32) -> Result<IEnumFORMATETC> {
        if dir != DATADIR_GET.0 as u32 { return Err(E_NOTIMPL.into()); }
        unsafe { SHCreateStdEnumFmtEtc(&self.formats()) }
    }
    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<'_, IAdviseSink>) -> Result<u32> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
    fn DUnadvise(&self, _: u32) -> Result<()> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
}

/// One file of a zip drag, unpacked on a worker as the target reads it. Forward only: the data is never all in memory.
#[implement(IStream)]
struct EntryStream {
    arc: PathBuf,
    entry: super::zipx::Entry,
    size: u64,
    rx: RefCell<Option<std::sync::mpsc::Receiver<Option<Vec<u8>>>>>, // None = the entry could not be unpacked
    chunk: RefCell<(Vec<u8>, usize)>,
    pos: std::cell::Cell<u64>,
}

/// Unpacks `entry` on a worker into a small bounded queue; it stops when the reader goes away.
fn unpack_entry(arc: PathBuf, entry: super::zipx::Entry) ->std::sync::mpsc::Receiver<Option<Vec<u8>>> {
    struct Chunks(std::sync::mpsc::SyncSender<Option<Vec<u8>>>);
    impl std::io::Write for Chunks {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.send(Some(b.to_vec())).map_err(|_| std::io::Error::from(std::io::ErrorKind::BrokenPipe))?;
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    let (tx, rx) = std::sync::mpsc::sync_channel(8);
    std::thread::spawn(move || {
        let mut w = std::io::BufWriter::with_capacity(1 << 18, Chunks(tx.clone()));
        if super::zipx::read_entry(&arc, &entry, &mut w).is_err(){ let _ = tx.send(None); }
    });
    rx
}

impl ISequentialStream_Impl for EntryStream_Impl {
    fn Read(&self, pv: *mut c_void, cb: u32, read: *mut u32) -> HRESULT {
        let mut rx = self.rx.borrow_mut();
        let rx = rx.get_or_insert_with(|| unpack_entry(self.arc.clone(), self.entry.clone()));
        let mut chunk = self.chunk.borrow_mut();
        let out = unsafe { std::slice::from_raw_parts_mut(pv as *mut u8, cb as usize) };
        let mut n = 0;
        while n < out.len() {
            if chunk.1 == chunk.0.len() {
                match rx.recv() {
                    Ok(Some(v)) => *chunk = (v, 0),
                    Ok(None) => return E_FAIL,
                    Err(_) => break, // all of it was read
                }
                continue;
            }
            let k = (chunk.0.len() - chunk.1).min(out.len() - n);
            out[n..n + k].copy_from_slice(&chunk.0[chunk.1..chunk.1 + k]);
            chunk.1 += k;
            n += k;
        }
        self.pos.set(self.pos.get() + n as u64);
        if !read.is_null() { unsafe { *read = n as u32 }; }
        if n < out.len() { S_FALSE } else { S_OK }
    }
    fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT { STG_E_ACCESSDENIED }
}

impl IStream_Impl for EntryStream_Impl {
    fn Seek(&self, mv: i64, origin: STREAM_SEEK, new: *mut u64) -> Result<()> {
        let pos = self.pos.get();
        let to = match origin { STREAM_SEEK_SET => mv, STREAM_SEEK_CUR => pos as i64 + mv, STREAM_SEEK_END => self.size as i64 + mv, _ => -1 };
        if to != pos as i64 { return Err(STG_E_INVALIDFUNCTION.into()); }
        if !new.is_null() { unsafe { *new = pos }; }
        Ok(())
    }
    fn SetSize(&self, _: u64) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn CopyTo(&self, to: Ref<'_, IStream>, cb: u64, read: *mut u64, written: *mut u64) -> Result<()> {
        let to = to.ok()?;
        let (mut buf, mut total) = (vec![0u8; 1 << 16], 0u64);
        while total < cb {
            let mut n = 0u32;
            ISequentialStream_Impl::Read(self, buf.as_mut_ptr() as _, (cb - total).min(buf.len() as u64) as u32, &mut n).ok()?;
            if n == 0 { break; }
            unsafe { to.Write(buf.as_ptr() as _, n, None).ok()? };
            total += n as u64;
        }
        for p in [read, written] { if !p.is_null() { unsafe { *p = total }; } }
        Ok(())
    }
    fn Commit(&self, _: &STGC) -> Result<()> { Ok(()) }
    fn Revert(&self) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> { Err(STG_E_INVALIDFUNCTION.into()) }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> { Err(STG_E_INVALIDFUNCTION.into()) }
    fn Stat(&self, s: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        unsafe {
            *s = std::mem::zeroed();
            (*s).r#type = STGTY_STREAM.0 as u32;
            (*s).cbSize = self.size;
        }
        Ok(())
    }
    fn Clone(&self) -> Result<IStream> { Err(E_NOTIMPL.into()) }
}

/// The items of a FileGroupDescriptorW: name (a relative path), folder or not, size and time when given.
fn parse_descriptors(b: &[u8]) -> Vec<super::jobs::Incoming> {
    let Some(n) = b.get(..4).map(|n| u32::from_le_bytes(n.try_into().unwrap()) as usize) else { return vec![] };
    let size = size_of::<FILEDESCRIPTORW>();
    (0..n).map_while(|i| b.get(4 + i * size..4 + (i + 1) * size)).map(|raw| {
        let d: FILEDESCRIPTORW = unsafe { std::ptr::read_unaligned(raw.as_ptr() as *const _) };
        let name = d.cFileName;
        let has = |f: FD_FLAGS| d.dwFlags & f.0 as u32 != 0;
        let ticks = (d.ftLastWriteTime.dwHighDateTime as u64) << 32 | d.ftLastWriteTime.dwLowDateTime as u64;
        super::jobs::Incoming {
            name: String::from_utf16_lossy(&name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())]),
            dir: has(FD_ATTRIBUTES) && d.dwFileAttributes & windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY.0 != 0,
            size: has(FD_FILESIZE).then_some((d.nFileSizeHigh as u64) << 32 | d.nFileSizeLow as u64),
            time: ticks.checked_sub(116_444_736_000_000_000).filter(|_| has(FD_WRITESTIME)).map(|t| std::time::UNIX_EPOCH + std::time::Duration::from_nanos(t * 100)),
        }
    }).collect()
}

fn read_descriptors(o: &IDataObject) -> Result<Vec<super::jobs::Incoming>> {
    unsafe {
        let mut m = o.GetData(&format(clip_format(CFSTR_FILEDESCRIPTORW), TYMED_HGLOBAL, -1))?;
        let p = GlobalLock(m.u.hGlobal) as *const u8;
        let bytes = if p.is_null() { vec![] } else { std::slice::from_raw_parts(p, windows::Win32::System::Memory::GlobalSize(m.u.hGlobal)).to_vec() };
        let _ = GlobalUnlock(m.u.hGlobal);
        ReleaseStgMedium(&mut m);
        Ok(parse_descriptors(&bytes))
    }
}

/// An IStream as io::Read, for the worker that writes a virtual-file drop.
struct StreamRead(IStream);
impl std::io::Read for StreamRead {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let mut n = 0u32;
        let hr = unsafe { self.0.Read(b.as_mut_ptr() as _, b.len() as u32, Some(&mut n)) };
        if hr.is_err() { Err(std::io::Error::other(hr.message())) } else { Ok(n as usize) }
    }
}

/// The data of virtual file `i`, as a stream or a memory block (the two media sources give).
fn contents(o: &IDataObject, i: usize) -> std::io::Result<Box<dyn std::io::Read>> {
    unsafe {
        let fmt = format(clip_format(CFSTR_FILECONTENTS), TYMED(TYMED_ISTREAM.0 | TYMED_HGLOBAL.0), i as i32);
        let mut m = o.GetData(&fmt).map_err(|e| std::io::Error::other(e.message()))?;
        let r: std::io::Result<Box<dyn std::io::Read>> = if m.tymed == TYMED_ISTREAM.0 as u32 && let Some(s) = (*m.u.pstm).clone() {
            let _ = s.Seek(0, STREAM_SEEK_SET, None); // some sources hand it over at its end
            Ok(Box::new(StreamRead(s)))
        } else if m.tymed == TYMED_HGLOBAL.0 as u32 {
            let p = GlobalLock(m.u.hGlobal) as *const u8;
            let v = if p.is_null() { vec![] } else { std::slice::from_raw_parts(p, windows::Win32::System::Memory::GlobalSize(m.u.hGlobal)).to_vec() };
            let _ = GlobalUnlock(m.u.hGlobal);
            Ok(Box::new(std::io::Cursor::new(v)))
        } else {
            Err(std::io::Error::other("the source gives this item in a form that cannot be saved"))
        };
        ReleaseStgMedium(&mut m);
        r
    }
}

fn hdrop_paths(o: &IDataObject) -> Result<Vec<PathBuf>> {
    unsafe {
        let fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let mut med = o.GetData(&fmt)?;
        let hd = HDROP(med.u.hGlobal.0);
        let mut out = vec![];
        for i in 0..DragQueryFileW(hd, u32::MAX, None) {
            let mut buf = vec![0u16; DragQueryFileW(hd, i, None) as usize + 1];
            let n = DragQueryFileW(hd, i, Some(&mut buf)) as usize;
            out.push(PathBuf::from(String::from_utf16_lossy(&buf[..n])));
        }
        ReleaseStgMedium(&mut med);
        Ok(out)
    }
}

/// What lies under a drop: a folder (its folder), the Recycle Bin, or a file to run with the dropped files (#1055).
enum DropAt { Folder(PathBuf), Bin(PathBuf), File(PathBuf) }

impl DropAt {
    fn path(&self) -> &Path {
        match self { DropAt::Folder(p) | DropAt::Bin(p) | DropAt::File(p) => p }
    }
}

/// Only programs take dropped files (Explorer's rule): a slip onto a document or a script must not open it.
pub fn takes_files(p: &Path) -> bool {
    p.extension().is_some_and(|e| ["exe", "com", "bat", "cmd", "lnk"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

fn drop_args(paths: &[PathBuf]) -> String {
    paths.iter().map(|p| format!("\"{}\"", p.display())).collect::<Vec<_>>().join(" ")
}

/// Runs `target` with the dropped files as its command line, like Explorer's drop on a file (#1055).
pub fn open_with_files(h: HWND, target: &Path, paths: &[PathBuf]) {
    let params = drop_args(paths);
    let target = target.to_path_buf();
    let dir = target.parent().map(|p| p.to_path_buf());
    let hw = h.0 as usize;
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let ut = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<u16>>();
        let (file, args) = (ut(target.as_os_str()), params.encode_utf16().chain([0]).collect::<Vec<u16>>());
        let d = dir.as_ref().map(|p| ut(p.as_os_str()));
        let dptr = d.as_ref().map_or(std::ptr::null(), |d| d.as_ptr());
        let open = ut(std::ffi::OsStr::new("open"));
        let hw = HWND(hw as *mut c_void);
        let r = ShellExecuteW(Some(hw), PCWSTR(open.as_ptr()), PCWSTR(file.as_ptr()), PCWSTR(args.as_ptr()), PCWSTR(dptr), SW_SHOWNORMAL);
        if (r.0 as isize) <= 32 {
            ShellExecuteW(Some(hw), PCWSTR::null(), PCWSTR(file.as_ptr()), PCWSTR(args.as_ptr()), PCWSTR(dptr), SW_SHOWNORMAL);
        }
    });
}

#[implement(IDropTarget)]
struct DropT { main: isize, own: isize, dragged: std::cell::RefCell<Vec<PathBuf>>, pin: std::cell::Cell<bool>, pin_ok: std::cell::Cell<bool>, lit: std::cell::Cell<isize>, helper: Option<IDropTargetHelper>, virtual_files: std::cell::Cell<bool> }

fn transfer(keys: MODIFIERKEYS_FLAGS, allowed: DROPEFFECT, paths: &[PathBuf], to: &std::path::Path) -> DROPEFFECT {
    DROPEFFECT(super::drop_effect::choose(keys.0, allowed.0, paths, to))
}

/// What a drop onto `to` really has to do: nothing for a folder onto itself, or a move into the folder it is in.
pub(super) fn to_do(paths: Vec<PathBuf>, to: &std::path::Path, copy: bool) -> Vec<PathBuf> {
    paths.into_iter().filter(|p| !to.starts_with(p) && (copy || p.parent() != Some(to))).collect()
}

impl DropT {
    /// The folder a drop at screen point `pt` goes into, lighting what the pointer is over (#187): a folder of the
    /// left pane, a folder row (or desktop icon), else the folder shown.
    fn target(&self, pt: &POINTL) -> Option<DropAt> {
        use windows_sys::Win32::{Foundation::POINT, Graphics::Gdi::ScreenToClient};
        let mut p = POINT { x: pt.x, y: pt.y };
        let nav = super::ui::nav_window();
        if self.own == nav {
            unsafe { ScreenToClient(nav as _, &mut p) };
            // a folder dropped on an empty part of the pane is pinned to Quick access, like Explorer
            if let Some(h) = super::ui::nav_at(p.y).filter(|(_, path)| path.as_os_str() != super::ui::MAPDRIVE) {
                self.pin.set(false);
                super::ui::nav_pin_hot(false);
                super::ui::nav_hot(h.0 as i32);
                return (!super::this_pc(&h.1)).then_some(DropAt::Folder(h.1));
            }
            let pin = self.pin_ok.get() && super::ui::nav_pin_zone(p.y);
            self.pin.set(pin);
            super::ui::nav_hot(-1);
            super::ui::nav_pin_hot(pin);
            return None;
        }
        self.pin.set(false);
        let list = super::ST.with_borrow(|st| st.list);
        unsafe { ScreenToClient(list, &mut p) };
        let mut ht: super::LVHITTESTINFO = unsafe { std::mem::zeroed() };
        ht.pt = p;
        let i = super::put(list, super::LVM_HITTEST, 0, &mut ht as *mut _ as isize);
        let row = super::ST.with_borrow(|st| {
            let r = usize::try_from(i).ok().and_then(|i| st.rows.get(i)).filter(|r| !r.hdr && (r.dir || r.name == super::BIN || takes_files(Path::new(&r.name))))?;
            let p = st.dir.join(&r.name);
            Some(if r.name == super::BIN { DropAt::Bin(p) } else if r.dir { DropAt::Folder(p) } else { DropAt::File(p) })
        });
        // an item that is being dragged is no target for itself
        let row = row.filter(|d| !self.dragged.borrow().iter().any(|p| p == d.path()));
        self.light(if row.is_some() { i } else { -1 });
        if super::in_zip() { return None; } // nothing can be dropped into an archive
        row.or_else(|| {
            let dir = super::cur_dir();
            (!super::this_pc(&dir)).then_some(DropAt::Folder(dir))
        })
    }

    fn light(&self, i: isize) {
        let old = self.lit.replace(i);
        if old == i { return; }
        let list = super::ST.with_borrow(|st| st.list);
        for (row, state) in [(old, 0), (i, super::LVIS_DROPHILITED)] {
            if row < 0 { continue; }
            let mut it: super::LVITEMW = unsafe { std::mem::zeroed() };
            it.stateMask = super::LVIS_DROPHILITED;
            it.state = state;
            super::put(list, super::LVM_SETITEMSTATE, row as usize, &it as *const _ as isize);
            super::put(list, super::LVM_REDRAWITEMS, row as usize, row);
        }
        if super::desk() { unsafe { super::desk_alpha::request_render(list) }; }
    }

    /// Virtual files (Outlook attachments, browser downloads, files inside an archive) written into `to` by a job.
    /// false = none offered, or a job already runs.
    fn receive_virtual(&self, o: &IDataObject, to: &std::path::Path) -> bool {
        let Ok(items) = read_descriptors(o) else { return false };
        if items.is_empty() || super::jobs::busy() { return false; }
        unsafe {
            use windows::Win32::System::Com::{Marshal::CoMarshalInterThreadInterfaceInStream, StructuredStorage::CoGetInterfaceAndReleaseStream};
            let Ok(s) = CoMarshalInterThreadInterfaceInStream(&IDataObject::IID, o) else { return false };
            // a source that can wait is told the drop goes on after Drop returns, so it keeps its data meanwhile
            let wait = o.cast::<IDataObjectAsyncCapability>().ok().filter(|a| a.GetAsyncMode().is_ok_and(|m| m.as_bool()) && a.StartOperation(None).is_ok()).is_some();
            let s = s.into_raw() as usize;
            super::jobs::receive(self.main, to.to_path_buf(), items, move |write| {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let s = IStream::from_raw(s as *mut c_void);
                let o = CoGetInterfaceAndReleaseStream::<_, IDataObject>(&s);
                std::mem::forget(s); // released by the call above
                let r = match &o {
                    Ok(o) => write(&mut |i| contents(o, i)),
                    Err(e) => Err(e.message()),
                };
                if wait && let Ok(a) = o.as_ref().map(|o| o.cast::<IDataObjectAsyncCapability>()) && let Ok(a) = a {
                    let _ = a.EndOperation(if r.is_ok() { S_OK } else { E_FAIL }, None, DROPEFFECT_COPY.0);
                }
                drop(o);
                CoUninitialize();
                r
            })
        }
    }

    fn unlight(&self) {
        if self.own == super::ui::nav_window() { super::ui::nav_hot(-1); super::ui::nav_pin_hot(false); } else { self.light(-1); }
    }

    unsafe fn offer(&self, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) {
        let to = self.target(pt);
        unsafe {
            *e = if self.pin.get() {
                DROPEFFECT_LINK
            } else {
            match to {
                None => DROPEFFECT_NONE,
                Some(DropAt::Bin(_)) => {
                    if self.dragged.borrow().is_empty() { DROPEFFECT_NONE } else { DROPEFFECT(DROPEFFECT_MOVE.0 & (*e).0) }
                }
                Some(DropAt::File(_)) => {
                    if self.dragged.borrow().is_empty() { DROPEFFECT_NONE }
                    else if (*e).0 & DROPEFFECT_LINK.0 != 0 { DROPEFFECT_LINK }
                    else { DROPEFFECT(DROPEFFECT_COPY.0 & (*e).0) }
                }
                Some(DropAt::Folder(to)) => {
                    let link = DROPEFFECT(super::drop_effect::shortcut(k.0, (*e).0));
                    if self.virtual_files.get() { DROPEFFECT(DROPEFFECT_COPY.0 & (*e).0) }
                    else if link != DROPEFFECT_NONE { link } else { transfer(k, *e, &self.dragged.borrow(), &to) }
                }
                }
            }
        };
    }
    fn notify_drop(&self, o: &Ref<'_, IDataObject>, pt: &POINTL, eff: DROPEFFECT) {
        if let (Some(h), Ok(obj)) = (&self.helper, o.ok()) {
            let p = POINT { x: pt.x, y: pt.y };
            unsafe { let _ = h.Drop(obj, &p, eff); }
        }
    }
}

impl IDropTarget_Impl for DropT_Impl {
    fn DragEnter(&self, o: Ref<'_, IDataObject>, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        // virtual files (out of a zip): asking for their CF_HDROP would unpack them just for this hover
        let paths = o.ok().ok().filter(|o| unsafe { o.QueryGetData(&format(clip_format(CFSTR_FILEDESCRIPTORW), TYMED_HGLOBAL, -1)) } != S_OK)
            .and_then(|o| hdrop_paths(o).ok()).unwrap_or_default();
        self.pin_ok.set(!paths.is_empty() && paths.iter().all(|p| p.is_dir()));
        self.virtual_files.set(paths.is_empty() && o.ok().is_ok_and(has_virtual_files));
        *self.dragged.borrow_mut() = paths;
        unsafe {
            self.offer(k, pt, e);
            if let (Some(h), Ok(obj)) = (&self.helper, o.ok()) {
                let p = POINT { x: pt.x, y: pt.y };
                let _ = h.DragEnter(HWND(self.own as *mut c_void), obj, &p, *e);
            }
        }
        Ok(())
    }
    fn DragOver(&self, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            self.offer(k, pt, e);
            if let Some(h) = &self.helper { let p = POINT { x: pt.x, y: pt.y }; let _ = h.DragOver(&p, *e); }
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        self.unlight();
        if let Some(h) = &self.helper { unsafe { let _ = h.DragLeave(); } }
        Ok(())
    }
    fn Drop(&self, o: Ref<'_, IDataObject>, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        let allowed = unsafe { *e };
        unsafe { *e = DROPEFFECT_NONE };
        let to = self.target(pt);
        let pin = self.pin.get();
        self.unlight();
        if pin {
            // dropped on the pane's empty part: pin the folders to Quick access, nothing is moved or copied
            let paths = hdrop_paths(o.ok()?)?;
            let hwnd = self.main as *mut c_void;
            for p in paths.iter().filter(|p| p.is_dir()) {
                super::menus::edit_pin(hwnd, p, super::pins::Action::Pin);
            }
            unsafe { *e = DROPEFFECT_LINK };
            self.notify_drop(&o, pt, DROPEFFECT_LINK);
            return Ok(());
        }
        if super::desk::dragging() {
            // desktop icons dropped back on the desktop: a move of the icons, not of the files (the dragger finishes it)
            super::desk::dropped_here((pt.x, pt.y));
            unsafe { *e = DROPEFFECT_NONE };
            self.notify_drop(&o, pt, DROPEFFECT_NONE);
            return Ok(());
        }
        let Some(to) = to else {
            unsafe { *e = DROPEFFECT_NONE };
            self.notify_drop(&o, pt, DROPEFFECT_NONE);
            return Ok(());
        };
        if let DropAt::Folder(dir) = &to {
            if super::jobs::busy() && read_descriptors(o.ok()?).is_ok_and(|i| !i.is_empty()) {
                super::jobs::note(super::arasaka::tr("An operation is in progress, drop again once it has finished", "Une opération est en cours, redéposez quand elle sera terminée"));
                unsafe { *e = DROPEFFECT_NONE };
                self.notify_drop(&o, pt, DROPEFFECT_NONE);
                return Ok(());
            }
            // virtual files first: a source that offers both (our own zip drag) would otherwise unpack to the temp folder
            if self.receive_virtual(o.ok()?, dir) {
                unsafe { *e = DROPEFFECT_COPY };
                self.notify_drop(&o, pt, DROPEFFECT_COPY);
                return Ok(());
            }
            if self.virtual_files.get() {
                // no files on disk that we could read ourselves: the folder's own drop target writes them
                let done = paste_data_object(HWND(self.main as *mut c_void), o.ok()?, dir)?;
                let eff = if done { DROPEFFECT(DROPEFFECT_COPY.0 & allowed.0) } else { DROPEFFECT_NONE };
                unsafe { *e = eff };
                self.notify_drop(&o, pt, eff);
                if done { super::undo::record_unsupported(); }
                unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), super::WM_APP, WPARAM(0), LPARAM(0)); }
                return Ok(());
            }
        }
        let paths = hdrop_paths(o.ok()?)?;
        let (to, bin) = match to {
            DropAt::File(target) => {
                if paths.is_empty() {
                    self.notify_drop(&o, pt, DROPEFFECT_NONE);
                } else {
                    open_with_files(HWND(self.main as *mut c_void), &target, &paths);
                    let eff = DROPEFFECT(DROPEFFECT_LINK.0 & allowed.0);
                    unsafe { *e = eff };
                    self.notify_drop(&o, pt, eff);
                }
                return Ok(());
            }
            DropAt::Bin(p) => (p, true),
            DropAt::Folder(p) => (p, false),
        };
        if bin {
            // onto the Recycle Bin icon: into the bin, undoable, like Explorer
            if paths.is_empty() || allowed.0 & DROPEFFECT_MOVE.0 == 0 {
                self.notify_drop(&o, pt, DROPEFFECT_NONE);
                return Ok(());
            }
            self.notify_drop(&o, pt, DROPEFFECT_MOVE);
            if super::undo::delete_to_bin(self.main as *mut c_void, &paths, &to) {
                unsafe { *e = DROPEFFECT_MOVE }; // the source hears "moved" only when it was
            }
            unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), super::WM_APP, WPARAM(0), LPARAM(0)); }
            return Ok(());
        }
        if paths.iter().all(|p| super::recycle::bin_item(p).is_some()) {
            unsafe { *e = DROPEFFECT_NONE }; // done here: the source must not delete anything
            self.notify_drop(&o, pt, DROPEFFECT_NONE);
            let failed = paths.iter().filter(|p| super::recycle::restore_into(p, &to).is_err()).count();
            unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), super::WM_APP, WPARAM(0), LPARAM(0)); }
            return if failed == 0 { Ok(()) } else { Err(E_FAIL.into()) };
        }
        if super::drop_effect::shortcut(k.0, allowed.0) == DROPEFFECT_LINK.0 {
            if paths.is_empty() {
                self.notify_drop(&o, pt, DROPEFFECT_NONE);
                return Ok(());
            }
            let mut made = false;
            for p in &paths {
                match create_shortcut(p, &to) {
                    Ok(_) => made = true,
                    Err(e) => super::warn(self.main as *mut c_void, &e),
                }
            }
            if made {
                unsafe { *e = DROPEFFECT_LINK };
                self.notify_drop(&o, pt, DROPEFFECT_LINK);
                unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), super::WM_APP, WPARAM(0), LPARAM(0)); }
            } else {
                self.notify_drop(&o, pt, DROPEFFECT_NONE);
            }
            return Ok(());
        }
        let eff = transfer(k, allowed, &paths, &to);
        let copy = eff == DROPEFFECT_COPY;
        let paths = to_do(paths, &to, copy);
        if paths.is_empty() || eff == DROPEFFECT_NONE {
            unsafe { *e = DROPEFFECT_NONE };
            self.notify_drop(&o, pt, DROPEFFECT_NONE);
            return Ok(());
        }
        self.notify_drop(&o, pt, eff);
        if super::undo::shell_paste(self.main as *mut c_void, !copy, &paths, &to) {
            unsafe { *e = eff }; // the source hears what was done only when it was
        }
        unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), super::WM_APP, WPARAM(0), LPARAM(0)); }
        Ok(())
    }
}

/// Creates a `.lnk` shortcut to `src` in folder `dest` and returns the file it made (#1017).
pub fn create_shortcut(src: &Path, dest: &Path) -> std::result::Result<PathBuf, String> {
    let name = src.file_name().ok_or_else(|| "no file name".to_string())?.to_string_lossy();
    let lnk = super::jobs::free_name(dest, &format!("{name} - Shortcut.lnk"), false);
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let src_w = wide(src);
    let dir_w = src.parent().map(wide);
    let lnk_w = wide(&lnk);
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.message())?;
        link.SetPath(PCWSTR(src_w.as_ptr())).map_err(|e| e.message())?;
        if let Some(d) = dir_w.as_ref() {
            let _ = link.SetWorkingDirectory(PCWSTR(d.as_ptr()));
        }
        link.cast::<IPersistFile>().map_err(|e| e.message())?.Save(PCWSTR(lnk_w.as_ptr()), true).map_err(|e| e.message())?;
    }
    Ok(lnk)
}

pub fn register_drop(list: *mut c_void, main: isize) -> Result<()> {
    let helper = unsafe { CoCreateInstance::<_, IDropTargetHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok() };
    let t: IDropTarget = DropT { main, own: list as isize, dragged: Default::default(), pin: Default::default(), pin_ok: Default::default(), lit: std::cell::Cell::new(-1), helper, virtual_files: Default::default() }.into();
    unsafe { RegisterDragDrop(HWND(list), &t) }
}

/// Files dropped onto a tab go into that tab's folder; held over another tab for a moment, that tab opens, so they
/// can be dropped into its list (or a second window's) instead.
#[implement(IDropTarget)]
struct TabDrop { main: isize, chrome: isize, dragged: RefCell<Vec<PathBuf>> }

thread_local! { static OVER: std::cell::Cell<Option<(usize, std::time::Instant)>> = const { std::cell::Cell::new(None) }; }

impl TabDrop {
    /// The tab under the drag and its folder, when something can be dropped there (not into an open archive).
    fn target(&self, pt: &POINTL) -> Option<(usize, PathBuf)> {
        let mut p = windows_sys::Win32::Foundation::POINT { x: pt.x, y: pt.y };
        let i = unsafe {
            windows_sys::Win32::Graphics::Gdi::ScreenToClient(self.chrome as _, &mut p);
            super::ui::tab_at(self.chrome as _, p.x, p.y)?
        };
        let dir = super::ST.with(|c| c.try_borrow().ok().and_then(|s| s.tabs.get(i).map(|t| t.dir.clone())))?;
        dir.is_dir().then_some((i, dir))
    }

    fn over(&self, k: MODIFIERKEYS_FLAGS, pt: &POINTL, allowed: DROPEFFECT) -> DROPEFFECT {
        let Some((i, to)) = self.target(pt) else {
            OVER.set(None);
            return DROPEFFECT_NONE;
        };
        let active = super::ST.with(|c| c.try_borrow().map_or(i, |s| s.active));
        match OVER.get() {
            Some((j, since)) if j == i => {
                if i != active && since.elapsed().as_millis() > 700 {
                    // the tab opens under the pointer, like a browser's
                    unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), super::ui::WM_UI, WPARAM(1), LPARAM(i as isize)); }
                    OVER.set(None);
                }
            }
            _ => OVER.set(Some((i, std::time::Instant::now()))),
        }
        let link = DROPEFFECT(super::drop_effect::shortcut(k.0, allowed.0));
        if link != DROPEFFECT_NONE { link } else { transfer(k, allowed, &self.dragged.borrow(), &to) }
    }
}

impl IDropTarget_Impl for TabDrop_Impl {
    fn DragEnter(&self, o: Ref<'_, IDataObject>, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        *self.dragged.borrow_mut() = o.ok().and_then(hdrop_paths).unwrap_or_default();
        unsafe { *e = self.over(k, pt, *e) };
        Ok(())
    }
    fn DragOver(&self, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> { unsafe { *e = self.over(k, pt, *e) }; Ok(()) }
    fn DragLeave(&self) -> Result<()> { OVER.set(None); Ok(()) }
    fn Drop(&self, o: Ref<'_, IDataObject>, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        OVER.set(None);
        let allowed = unsafe { *e };
        unsafe { *e = DROPEFFECT_NONE };
        let Some((_, to)) = self.target(pt) else { return Ok(()) };
        let paths = hdrop_paths(o.ok()?)?;
        if super::drop_effect::shortcut(k.0, allowed.0) == DROPEFFECT_LINK.0 {
            let mut made = false;
            for p in &paths {
                match create_shortcut(p, &to) {
                    Ok(_) => made = true,
                    Err(e) => super::warn(self.main as *mut c_void, &e),
                }
            }
            if made {
                unsafe { *e = DROPEFFECT_LINK };
                unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), super::WM_APP, WPARAM(0), LPARAM(0)); }
            }
            return Ok(());
        }
        // a folder never goes into itself
        let eff = transfer(k, allowed, &paths, &to);
        let copy = eff == DROPEFFECT_COPY;
        let paths: Vec<PathBuf> = to_do(paths, &to, copy).into_iter().filter(|p| !to.starts_with(p)).collect();
        if paths.is_empty() || eff == DROPEFFECT_NONE { return Ok(()); }
        if super::undo::shell_paste(self.main as *mut c_void, !copy, &paths, &to) {
            unsafe { *e = eff };
        }
        unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), WM_APP, WPARAM(0), LPARAM(0)); }
        Ok(())
    }
}

pub fn register_tab_drop(chrome: *mut c_void, main: isize) -> Result<()> {
    let t: IDropTarget = TabDrop { main, chrome: chrome as isize, dragged: Default::default() }.into();
    unsafe { RegisterDragDrop(HWND(chrome), &t) }
}

#[cfg(test)]
mod drop_tests {
    use std::path::PathBuf;

    #[test]
    fn only_programs_take_dropped_files() {
        assert!(super::takes_files(&PathBuf::from(r"C:\a\tool.EXE")));
        for name in ["notes.txt", "page.hta", "run.vbs", "setup.msi", "noext"] {
            assert!(!super::takes_files(&PathBuf::from(name)), "{name}");
        }
    }

    #[test]
    fn dropped_files_become_quoted_arguments() {
        let paths = [PathBuf::from(r"C:\a b\one.txt"), PathBuf::from(r"D:\two.txt")];
        assert_eq!(super::drop_args(&paths), r#""C:\a b\one.txt" "D:\two.txt""#);
    }

    #[test]
    fn alt_drop_creates_a_shortcut_with_a_free_name() {
        use windows::{core::{PCWSTR, Interface}, Win32::{System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoInitializeEx, IPersistFile, COINIT_APARTMENTTHREADED, STGM_READ}, UI::Shell::{IShellLinkW, ShellLink}}};
        use std::ptr;
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let base = std::env::temp_dir().join(format!("rx-shortcut-{}", std::process::id()));
        let (dest, src) = (base.join("dest"), base.join("src dir"));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::create_dir_all(&src).unwrap();
        let file = src.join("a file.txt");
        std::fs::write(&file, "x").unwrap();
        let a = super::create_shortcut(&file, &dest).unwrap();
        assert_eq!(a.file_name().unwrap(), "a file.txt - Shortcut.lnk");
        let b = super::create_shortcut(&file, &dest).unwrap();
        assert_eq!(b.file_name().unwrap(), "a file.txt - Shortcut (2).lnk");
        unsafe {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            l.cast::<IPersistFile>().unwrap().Load(PCWSTR(super::wide(&a).as_ptr()), STGM_READ).unwrap();
            let mut buf = [0u16; 1024];
            l.GetPath(&mut buf, ptr::null_mut(), 0).unwrap();
            let n = buf.iter().position(|&c| c == 0).unwrap();
            // GetPath can return the 8.3 short form (RUNNER~1), so compare resolved paths.
            let got = std::fs::canonicalize(String::from_utf16_lossy(&buf[..n])).unwrap();
            let want = std::fs::canonicalize(&file).unwrap();
            assert_eq!(got, want);
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_drop_that_changes_nothing_is_skipped() {
        let p = |s: &str| PathBuf::from(s);
        let to = p(r"C:\a");
        assert!(super::to_do(vec![p(r"C:\a")], &p(r"C:\a\child"), true).is_empty());
        let list = || vec![p(r"C:\a"), p(r"C:\a\x.txt"), p(r"C:\b\y.txt")];
        assert_eq!(super::to_do(list(), &to, false), [p(r"C:\b\y.txt")]);
        assert_eq!(super::to_do(list(), &to, true), [p(r"C:\a\x.txt"), p(r"C:\b\y.txt")]); // Ctrl: a copy next to it
    }

    #[test]
    fn ctrl_copies_and_shift_moves_like_explorer() {
        let (c, d) = (PathBuf::from(r"C:\a\x.txt"), PathBuf::from(r"D:\b"));
        let any = super::DROPEFFECT(super::DROPEFFECT_COPY.0 | super::DROPEFFECT_MOVE.0);
        let effect = |keys, to: &PathBuf| super::transfer(super::MODIFIERKEYS_FLAGS(keys), any, std::slice::from_ref(&c), to);
        let copies = |keys, to: &PathBuf| effect(keys, to) == super::DROPEFFECT_COPY;
        assert!(copies(0, &d)); // another drive copies
        assert!(!copies(0, &PathBuf::from(r"C:\b"))); // the same drive moves
        assert!(copies(8, &PathBuf::from(r"C:\b"))); // Ctrl
        assert!(!copies(4, &d)); // Shift
        assert!(effect(12, &d) == super::DROPEFFECT_NONE); // both ask for a shortcut: never a transfer
    }

    #[test]
    fn paste_data_object_transfers_virtual_rdp_files() {
        use windows::{core::*, Win32::{Foundation::*, System::{Com::*, DataExchange::RegisterClipboardFormatW, Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock}, Ole::*}, UI::Shell::*}};

        #[implement(IDataObject)]
        struct VirtualFiles {
            cf_desc: u16,
            cf_contents: u16,
            cf_effect: u16,
            items: Vec<(String, bool, Vec<u8>)>,
        }

        impl IDataObject_Impl for VirtualFiles_Impl {
            fn GetData(&self, f: *const FORMATETC) -> Result<STGMEDIUM> {
                unsafe {
                    let f = &*f;
                    if f.cfFormat == self.cf_desc && (f.tymed & TYMED_HGLOBAL.0 as u32) != 0 {
                        let header = size_of::<u32>();
                        let elem = size_of::<FILEDESCRIPTORW>();
                        let hg = GlobalAlloc(GMEM_MOVEABLE, header + elem * self.items.len())?;
                        let base = GlobalLock(hg) as *mut u8;
                        std::ptr::write_unaligned(base as *mut u32, self.items.len() as u32);
                        for (i, (name, is_dir, data)) in self.items.iter().enumerate() {
                            let mut fd: FILEDESCRIPTORW = std::mem::zeroed();
                            fd.dwFlags = (FD_ATTRIBUTES.0 | FD_FILESIZE.0) as u32;
                            fd.dwFileAttributes = if *is_dir { 0x10 } else { 0x80 };
                            fd.nFileSizeLow = data.len() as u32;
                            let mut buf = [0u16; 260];
                            for (dst, src) in buf.iter_mut().zip(name.encode_utf16()) {
                                *dst = src;
                            }
                            fd.cFileName = buf;
                            std::ptr::write_unaligned(base.add(header + i * elem) as *mut FILEDESCRIPTORW, fd);
                        }
                        let _ = GlobalUnlock(hg);
                        return Ok(STGMEDIUM {
                            tymed: TYMED_HGLOBAL.0 as u32,
                            u: STGMEDIUM_0 { hGlobal: hg },
                            pUnkForRelease: std::mem::ManuallyDrop::new(None),
                        });
                    }
                    if f.cfFormat == self.cf_contents && (f.tymed & TYMED_ISTREAM.0 as u32) != 0 {
                        let idx = usize::try_from(f.lindex).map_err(|_| Error::from(DV_E_LINDEX))?;
                        let (_, _, data) = self.items.get(idx).ok_or_else(|| Error::from(DV_E_LINDEX))?;
                        let stm = SHCreateMemStream(Some(data)).ok_or_else(|| Error::from(E_OUTOFMEMORY))?;
                        return Ok(STGMEDIUM {
                            tymed: TYMED_ISTREAM.0 as u32,
                            u: STGMEDIUM_0 { pstm: std::mem::ManuallyDrop::new(Some(stm)) },
                            pUnkForRelease: std::mem::ManuallyDrop::new(None),
                        });
                    }
                    if f.cfFormat == self.cf_effect && (f.tymed & TYMED_HGLOBAL.0 as u32) != 0 {
                        let hg = GlobalAlloc(GMEM_MOVEABLE, 4)?;
                        *(GlobalLock(hg) as *mut u32) = DROPEFFECT_COPY.0;
                        let _ = GlobalUnlock(hg);
                        return Ok(STGMEDIUM {
                            tymed: TYMED_HGLOBAL.0 as u32,
                            u: STGMEDIUM_0 { hGlobal: hg },
                            pUnkForRelease: std::mem::ManuallyDrop::new(None),
                        });
                    }
                    Err(DV_E_FORMATETC.into())
                }
            }
            fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> { Err(E_NOTIMPL.into()) }
            fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {
                unsafe {
                    let f = &*f;
                    let ok = (f.cfFormat == self.cf_desc && (f.tymed & TYMED_HGLOBAL.0 as u32) != 0)
                        || (f.cfFormat == self.cf_contents && (f.tymed & TYMED_ISTREAM.0 as u32) != 0 && (f.lindex == -1 || (f.lindex >= 0 && (f.lindex as usize) < self.items.len())))
                        || (f.cfFormat == self.cf_effect && (f.tymed & TYMED_HGLOBAL.0 as u32) != 0);
                    if ok { S_OK } else { DV_E_FORMATETC }
                }
            }
            fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
                unsafe { if !out.is_null() { (*out).ptd = std::ptr::null_mut(); } }
                DATA_S_SAMEFORMATETC
            }
            fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> { Ok(()) }
            fn EnumFormatEtc(&self, dir: u32) -> Result<IEnumFORMATETC> {
                if dir != DATADIR_GET.0 as u32 {
                    return Err(E_NOTIMPL.into());
                }
                let fmts = [
                    FORMATETC { cfFormat: self.cf_desc, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 },
                    FORMATETC { cfFormat: self.cf_contents, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_ISTREAM.0 as u32 },
                    FORMATETC { cfFormat: self.cf_effect, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 },
                ];
                unsafe { SHCreateStdEnumFmtEtc(&fmts) }
            }
            fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<'_, IAdviseSink>) -> Result<u32> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
            fn DUnadvise(&self, _: u32) -> Result<()> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
            fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
        }

        unsafe { let _ = OleInitialize(None); }
        let dir = std::env::temp_dir().join(format!("rust-explorer-rdp-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let data: IDataObject = unsafe {
            VirtualFiles {
                cf_desc: RegisterClipboardFormatW(w!("FileGroupDescriptorW")) as u16,
                cf_contents: RegisterClipboardFormatW(w!("FileContents")) as u16,
                cf_effect: RegisterClipboardFormatW(w!("Preferred DropEffect")) as u16,
                items: vec![
                    ("hello.txt".into(), false, b"from rdp".to_vec()),
                    ("sub".into(), true, vec![]),
                    (r"sub\nested.txt".into(), false, b"nested payload".to_vec()),
                ],
            }.into()
        };

        // Verify IFileOperation::CopyItems alone rejects virtual FileGroupDescriptorW data (reproduces #617)
        let copy_items_hr = unsafe {
            let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).unwrap();
            let dest = super::item(&dir).unwrap();
            fo.CopyItems(&data, &dest)
        };
        assert!(copy_items_hr.is_err(), "expected IFileOperation::CopyItems to reject virtual FileGroupDescriptorW data");

        // Verify paste_data_object succeeds and materializes both files and subdirectories
        super::paste_data_object(HWND::default(), &data, &dir).expect("paste_data_object should transfer virtual files");
        assert_eq!(std::fs::read(dir.join("hello.txt")).unwrap(), b"from rdp");
        assert_eq!(std::fs::read(dir.join("sub").join("nested.txt")).unwrap(), b"nested payload");

        // Verify non-file virtual data objects (e.g. plain text / URLs) are not pasted as files
        let empty_data: IDataObject = VirtualFiles {
            cf_desc: 0,
            cf_contents: 0,
            cf_effect: 0,
            items: vec![],
        }.into();
        assert!(!super::has_virtual_files(&empty_data));
        assert!(super::paste_data_object(HWND::default(), &empty_data, &dir).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What a drop reads from a FileGroupDescriptorW: names, folders, sizes and times, and nothing past a short block.
    #[test]
    fn descriptors_read_back() {
        use super::super::zipx::Picked;
        let p = |rel: &str, dir: bool, size: u64, time: (u16, u16)| Picked { rel: rel.into(), entry: None, dir, size, time };
        let bytes = super::descriptors(&[p("dir", true, 0, (0, 0x21)), p("dir/sub/a.txt", false, 5_000_000_000, (0x6000, 0x5A21))]).unwrap();
        let got = super::parse_descriptors(&bytes);
        assert_eq!(got.iter().map(|i| (i.name.as_str(), i.dir, i.size)).collect::<Vec<_>>(), [("dir", true, None), (r"dir\sub\a.txt", false, Some(5_000_000_000))]);
        assert!(got[0].time.is_none() && got[1].time.is_some());
        assert_eq!(super::parse_descriptors(&bytes[..bytes.len() - 1]).len(), 1, "a cut-off block gives what is whole");
        assert!(super::parse_descriptors(&[1, 0]).is_empty());
    }

    /// A zip drag as a target sees it: the descriptors, and each file's data read through its stream.
    #[test]
    fn a_zip_drag_hands_over_virtual_files() {
        use super::*;
        let d = std::env::temp_dir().join(format!("rx-zipdrag-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let big: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7 % 251) as u8).collect(); // more than one queued chunk
        std::fs::write(d.join("big.bin"), &big).unwrap();
        std::fs::write(d.join("s.txt"), "small").unwrap();
        let z = d.join("a.zip");
        let mut w = super::super::zipx::Writer::new(std::fs::File::create(&z).unwrap());
        w.add_prepared(super::super::zipx::prepare("dir/sub/big.bin".into(), &d.join("big.bin")).unwrap()).unwrap();
        w.add_prepared(super::super::zipx::prepare("dir/s.txt".into(), &d.join("s.txt")).unwrap()).unwrap();
        w.finish().unwrap();
        let items = super::super::zipx::pick_some(&z, &["dir".to_string()]).unwrap();
        let data: IDataObject = ZipData { h: 0, arc: z.clone(), names: vec!["dir".into()], items, real: RefCell::new(None), kept: RefCell::new(vec![]) }.into();
        unsafe {
            let mut m = data.GetData(&format(clip_format(CFSTR_FILEDESCRIPTORW), TYMED_HGLOBAL, -1)).unwrap();
            let p = GlobalLock(m.u.hGlobal) as *const u8;
            let n = *(p as *const u32) as usize;
            let fds = std::slice::from_raw_parts(p.add(4) as *const FILEDESCRIPTORW, n);
            let got: Vec<(String, bool, u64)> = fds.iter().map(|f| {
                let name = f.cFileName;
                let len = name.iter().position(|&c| c == 0).unwrap();
                (String::from_utf16_lossy(&name[..len]), f.dwFileAttributes & 0x10 != 0, (f.nFileSizeHigh as u64) << 32 | f.nFileSizeLow as u64)
            }).collect();
            let _ = GlobalUnlock(m.u.hGlobal);
            ReleaseStgMedium(&mut m);
            assert_eq!(got, [("dir".into(), true, 0), (r"dir\s.txt".into(), false, 5), (r"dir\sub".into(), true, 0), (r"dir\sub\big.bin".into(), false, 3_000_000)]);
            let read_all = |i: i32| -> Vec<u8> {
                let mut m = data.GetData(&format(clip_format(CFSTR_FILECONTENTS), TYMED_ISTREAM, i)).unwrap();
                let s = (*m.u.pstm).clone().unwrap();
                let (mut out, mut buf) = (vec![], vec![0u8; 100_000]);
                loop {
                    let mut n = 0u32;
                    s.Read(buf.as_mut_ptr() as _, buf.len() as u32, Some(&mut n)).ok().unwrap();
                    if n == 0 { break; }
                    out.extend_from_slice(&buf[..n as usize]);
                }
                ReleaseStgMedium(&mut m);
                out
            };
            assert_eq!(read_all(1), b"small");
            assert!(read_all(3) == big, "the big file comes out whole");
            assert!(data.GetData(&format(clip_format(CFSTR_FILECONTENTS), TYMED_ISTREAM, 0)).is_err(), "a folder has no contents");
            assert_eq!(data.QueryGetData(&format(CF_HDROP.0, TYMED_HGLOBAL, -1)), S_OK, "real files on request");
            let huge = vec![super::super::zipx::Picked { rel: "huge.bin".into(), entry: None, dir: false, size: 300 << 20, time: (0, 0x21) }];
            let big: IDataObject = ZipData { h: 0, arc: z.clone(), names: vec!["huge.bin".into()], items: huge, real: RefCell::new(None), kept: RefCell::new(vec![]) }.into();
            assert_ne!(big.QueryGetData(&format(CF_HDROP.0, TYMED_HGLOBAL, -1)), S_OK, "no temp copy of a big selection");
            assert!(big.GetData(&format(CF_HDROP.0, TYMED_HGLOBAL, -1)).is_err());
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
