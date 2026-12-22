// rust-explorer [path] [--new-window] — file manager window (Explorer replacement).
// Virtual list (LVS_OWNERDATA, only visible rows are asked for text/icon), system icons, tabs,
// IFileOperation (recycle bin / undo / elevation prompts), real shell context menu with submenus, OLE drag and drop.
// Keys: Enter open, Backspace up, F2 rename, Del / Ctrl+D recycle, Ctrl+Z undo, Ctrl+Y redo, Ctrl+C/X/V copy/cut/paste,
// Ctrl+N new folder, Ctrl+T new tab, Ctrl+W close tab/window, Ctrl+Tab switch tabs, Ctrl+M thumbnails, Ctrl+L/F4 address bar,
// Ctrl+F or "? terms" in the bar = instant search through the rs service, right click / Menu key = shell context menu.
// Look: topbar's palette, painted tabs / toolbar / address pill and status line (src/ui.rs), own title bar (winrust-common's caption) and dark list.
// Clipboard is the system one (Ctrl+C/X/V interoperate with Explorer). Also: Alt+Left/Right back/forward, Alt+Up up,
// Alt+Enter properties, F5 refresh, Ctrl+H hidden files, click a column header to sort, right click on empty space = folder menu,
// middle click on a folder = open it in a new tab. Like Explorer: Ctrl+wheel steps the thumbnail size (below the smallest:
// details), Ctrl+Shift+1..4 / 6 pick a thumbnail size / details (on the desktop: Ctrl+wheel and Ctrl+Shift+2..4 set the icon size).
// F3 search, Alt+D address bar, Shift+drag moves.
// shortcuts: std::fs listing (not FindFirstFileEx large fetch), icons are extension-based (exe/lnk/ico/url/scr
// per file) and synchronous (thumbnails: four background threads, 96px, no disk cache), internal copy/cut clipboard, silent rename errors,
// search blocks the UI while it waits for the service (no async), the service pipe is admin-only so run as admin,
// drops always land in the current folder (not on a folder row), tabs remember only the folder (no selection/scroll).
// upgrade: each of those one at a time; then register as the folder-open handler.
// rust-explorer --desktop  - the desktop for rs-shell: borderless bottom-most color-keyed window with the Desktop folders
//   (user + public) as big icons over the wallpaper it paints itself (without explorer nothing else does): reads the BMP
//   that rs-shell converts into %LOCALAPPDATA%\rs-shell\wallpaper.bmp, "fill" style, scaled once at start.
//   shortcuts: wallpaper is loaded once (changing it needs a restart), icon labels are always white, no background menu /
//   drag-to-position / auto-arrange, items from the public desktop can't be renamed.
#![windows_subsystem = "windows"]
use std::{cell::RefCell, env, fs, os::windows::fs::MetadataExt, path::{Path, PathBuf}, ptr, sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed}};
use winrust_common::{lang, Lang, t, tf, THIS_PC, is_this_pc_address};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::{InvalidateRect, ScreenToClient}, System::LibraryLoader::GetModuleHandleW, UI::{Controls::*, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::{GetCapture, GetFocus, GetKeyState, IsWindowEnabled, ReleaseCapture, SetCapture, SetFocus, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RETURN, VK_RWIN, VK_SHIFT}, Shell::*, WindowsAndMessaging::*}};

mod handlers;
use handlers::*;
mod zipx; // our own ZIP engine (deflate, inflate, container)
mod jobs; // our own copier, ZIP packer, ZIP/7z unpacker (background, progress in the status line)
mod shellwin; // registers the window as a shell window: "Show in folder" from other apps selects the file
mod classic; // the desktop hands Explorer's own folder windows (explorer.exe /select) over to us (#342)
mod menu; // the folder's own menu, painted in our colours
mod preview; // the picture next to the pointer over pictures and videos
mod power; // the desktop's Alt+F4: shut down, restart, sleep, sign out
mod arasaka; // the Arasaka shell's palette and typeface: the one place colours and face come from
mod ui; // the look: painted tabs / toolbar / address pill / status line, dark theme
mod pins;
mod recycle; // rust-explorer --bin: the Recycle Bin window (restore, delete, empty) without Explorer
mod desk_icons; // high-DPI shell icons (SHIL_EXTRALARGE / SHIL_JUMBO) and drag ghost bitmaps
mod desk_alpha; // unified 32-bit ARGB dirty-rect desktop compositor (live wallpapers + static)
mod desk_metrics; // icon / cell / label numbers for the desktop size presets (pure, tested without Windows)
mod places;
mod desktop;
mod layouts; // desktop icon history, manual checkpoints and undo restore
mod listing;
mod actions;
mod undo; // Ctrl+Z / Ctrl+Y: undo and redo file operations made through this window
mod menus;
mod openwith; // "Open with…": Windows' picker, else our own list of the file type's programs (#667)
mod appchooser; // the "Choose an app" window of "Open with…": every app that can open the file, a search field, "Browse…" last
mod drop_effect;
mod startup;
mod navigate;
mod finding;
mod edits;
mod clipcue; // the cue on files waiting on the clipboard: cut = dimmed icon, copy = outline (#681)
mod bench; // the render bench's snapshots of the window and the bin
mod mount; // disk images mounted without Explorer
mod ns; // shell: and ::{CLSID} addresses, Control Panel pages, without Explorer
mod watch; // the open folder follows its changes (shell notifications; a poll where they cannot be had)
use places::*;
use desktop::*;
use listing::*;
use actions::*;
use undo::*;
use menus::*;
use startup::*;
pub(crate) use navigate::*;
use finding::*;
use edits::*;

static DESKTOP: AtomicBool = AtomicBool::new(false);
fn desk() -> bool { DESKTOP.load(Relaxed) }
/// Closed while a job ran: the window stays, says so in the status line (Esc still cancels) and goes away when the job
/// ends (WM_JOB), not mid-file.
static CLOSING: AtomicBool = AtomicBool::new(false);
const CLR_NONE: isize = 0xFFFF_FFFF; // list background / text background: let the parent's wallpaper show through
thread_local! { static WALL: std::cell::Cell<(isize, i32, i32)> = const { std::cell::Cell::new((0, 0, 0)) }; } // (HBITMAP, w, h)
/// The virtual screen (every monitor): x, y, width, height. The desktop window covers it so each monitor gets its wallpaper.
fn virt() -> (i32, i32, i32, i32) {
    unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)) }
}

/// Thumbnail edge in physical pixels; Ctrl+wheel steps it through THUMB_SIZES.
static THUMB_PX: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(96);
fn thumb() -> i32 { THUMB_PX.load(Relaxed) }
/// Ctrl+wheel steps of the thumbnail view in logical pixels, smallest first (Explorer: medium 48, large 96, extra large 256).
const THUMB_SIZES: [i32; 8] = [48, 64, 80, 96, 128, 160, 192, 256];
fn thumb_size_file() -> PathBuf { icons_marker().with_file_name("folder-thumb-size.txt") }
/// Present: folder windows open in the thumbnail view, as last picked (#849).
fn thumbs_marker() -> PathBuf { icons_marker().with_file_name("folder-thumbs") }
/// The size last picked, in logical pixels; 64 by default (the fixed 96 px of before on a 150% screen).
fn saved_thumb_size() -> i32 {
    fs::read_to_string(thumb_size_file()).ok().and_then(|s| s.trim().parse().ok()).filter(|v| THUMB_SIZES.contains(v)).unwrap_or(64)
}
const GROUP_HEAD_PAD: i32 = 20; // top padding of the grouped icon view's pictures, so its 36 px date heading clears them
thread_local! {
    /// Thumbnail view: the file-type icon shown until an item's picture arrives, per system icon -> its thumbnail-list index.
    static THUMB_ICONS: RefCell<std::collections::HashMap<i32, i32>> = RefCell::new(std::collections::HashMap::new());
}

/// The thumbnail list's copy of system icon `sys` (made once per listing and size), shown while the item's picture
/// loads, as Explorer does. Not under an ST borrow: making the icon can pump messages (#722).
fn thumb_icon(himl: isize, sys: i32) -> Option<i32> {
    if sys < 0 || himl == 0 { return None; }
    if let Some(i) = THUMB_ICONS.with_borrow(|m| m.get(&sys).copied()) { return Some(i); }
    let i = unsafe {
        let bmp = desk_icons::icon_hbitmap(sys, thumb());
        if bmp.is_null() { return None; }
        let i = ImageList_Add(himl as _, bmp as _, ptr::null_mut());
        windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp as _);
        i
    };
    (i >= 0).then(|| { THUMB_ICONS.with_borrow_mut(|m| { m.insert(sys, i); }); i })
}
const WM_THUMB: u32 = WM_APP + 2; // worker -> UI: wp = Box<(era, row, HBITMAP)>
static GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0); // bumped on every new listing; stale thumbnails are dropped
const WM_ICON: u32 = WM_APP + 13; // worker -> UI: wp = Box<(era, row, system image index)>
/// A row's icon to read off the window's thread: (era, row, path, is a folder, the icon shown meanwhile).
type IconAsk = (u32, usize, PathBuf, bool, i32);
static ICON_TX: std::sync::OnceLock<std::sync::mpsc::Sender<IconAsk>> = std::sync::OnceLock::new();
const WM_GO: u32 = WM_APP + 1; // address bar: Enter (wp 13) / Esc (wp 27)
static EDIT_OLD: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static LABEL_OLD: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0); // the rename box (only one exists at a time)

/// The Recycle Bin's shell address: the name of its row on the desktop.
const BIN: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";
/// Whether the bin holds anything: 0 not known yet, 1 empty, 2 full. Asked off the UI thread (a big bin is slow to count).
static BIN_FULL: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
thread_local! { static BIN_SHOWN: std::cell::Cell<u8> = const { std::cell::Cell::new(0) }; }
const WM_BINCHANGED: u32 = WM_APP + 14; // bin watcher -> desktop: BIN_FULL was counted again
const WM_WALLCHANGED: u32 = WM_APP + 15; // registry watcher -> desktop: the wallpaper's key was written; wp 1 = its BMP is made
const WM_FROMZIP: u32 = WM_APP + 16; // from_zip worker -> UI: wp = Box<(Result<Vec<PathBuf>, String>, FromZip)>
const WM_NETDONE: u32 = WM_APP + 17; // network scan worker -> UI: the Network folder's list is in
struct Row { name: String, dir: bool, size: u64, time: u64, icon: i32, thumb: i32, hdr: bool, grp: i8 } // time: FILETIME ticks; thumb: -2 not asked, -1 asked, >=0 image-list index; grp: date group 0..7

/// Back / forward trail of visited folders (one for the whole window, not per tab).
#[derive(Default)]
struct Hist { v: Vec<PathBuf>, pos: usize }
impl Hist {
    fn visit(&mut self, p: PathBuf) {
        if self.v.get(self.pos) == Some(&p) { return; }
        self.v.truncate(self.pos + usize::from(!self.v.is_empty())); // a new visit drops the forward trail
        self.v.push(p);
        self.pos = self.v.len() - 1;
    }
    fn back(&mut self) -> Option<PathBuf> { if self.pos > 0 { self.pos -= 1; Some(self.v[self.pos].clone()) } else { None } }
    fn forward(&mut self) -> Option<PathBuf> { if self.pos + 1 < self.v.len() { self.pos += 1; Some(self.v[self.pos].clone()) } else { None } }
}

// list: the active list (details / plain icon view, or glist when grouped icons are on); main_list: the virtual list;
// glist: the grouped icon view (non-virtual, so the system list view can draw and fold its date groups)
struct State { list: HWND, main_list: HWND, glist: HWND, grouped_icons: bool, collapsed: u8, hidden: [Vec<Row>; 8], tab: HWND, edit: HWND, dir: PathBuf, rows: Vec<Row>, labels: Vec<String>, thumbs: bool, himl: isize, ghiml: isize, tabs: Vec<PathBuf>, active: usize, hist: Hist }
thread_local! {
    static ST: RefCell<State> = const { RefCell::new(State { list: 0 as _, main_list: 0 as _, glist: 0 as _, grouped_icons: false, collapsed: 0, hidden: [const { Vec::new() }; 8], tab: 0 as _, edit: 0 as _, dir: PathBuf::new(), rows: vec![], labels: vec![], thumbs: false, himl: 0, ghiml: 0, tabs: vec![], active: 0, hist: Hist { v: vec![], pos: 0 } }) };
}
static SORT_COL: AtomicUsize = AtomicUsize::new(0); // 0 name, 1 size, 2 modified
static SORT_ASC: AtomicBool = AtomicBool::new(true);
static SHOW_HIDDEN: AtomicBool = AtomicBool::new(false); // Ctrl+H
static NAV: AtomicBool = AtomicBool::new(false); // loading from the back / forward trail: do not record it again
const WM_NAV: u32 = WM_APP + 3; // wp: 1 back, 2 forward, 3 properties, 4 up, 5 address bar (sent from the message loop for Alt+key)
const WM_DESKCHANGED: u32 = WM_APP + 9; // something appeared or vanished on the desktop
const WM_DIRSIZE: u32 = WM_APP + 7; // folder-size worker -> UI: wp = Box<(era, folder name, bytes)> (#147)
const WM_SELECT: u32 = WM_APP + 8; // wp = Box<String>: the row to select once the window is up (started with /select)
const WM_TAB: u32 = WM_APP + 10; // wp = Box<String>: "folder\0file to select" from another rust-explorer that gave way to this window
const WM_RETRY: u32 = WM_APP + 11; // a rename refused for bad characters: explain and reopen its editor (#683)
const TAB_MAGIC: usize = 0x5258_5441; // WM_COPYDATA's dwData for it
const WM_JOB: u32 = WM_APP + 5; // jobs.rs worker finished: wp = Box<jobs::JobDone> (the error and optional undo record)
const WM_LABEL_FULL: u32 = WM_APP + 40; // rename box in the thumbnail view: lp = Box<(Vec<u16>, usize)> whole name + stem length
const WM_NET: u32 = WM_APP + 41; // network share login worker -> UI: wp = Box<(path, reached)> (#23)

fn row(name: String, m: Option<&fs::Metadata>) -> Row {
    Row { name, dir: m.is_some_and(|m| m.is_dir()), size: m.map_or(0, |m| m.len()), time: m.map_or(0, |m| m.last_write_time()), icon: -1, thumb: -2, hdr: false, grp: -1 }
}

// ---------- grouping by date ("Group by date" in the folder's menu): Today, Yesterday, Earlier this week, ... ----------

const DAY: i64 = 864_000_000_000; // FILETIME ticks per day


static THUMBS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false); // thumbnail view: big icons instead of the details columns

const MENU_ZIP: u32 = 0x9001;
const MENU_EXTRACT: u32 = 0x9002;
const MENU_PIN: u32 = 0x9003;
const MENU_RENAME: u32 = 0x9004;
const MENU_CMD: u32 = 0x9005;
const MENU_TERM: u32 = 0x9006;
const MENU_CODE: u32 = 0x9007;
const MENU_CMD_ADMIN: u32 = 0x9008;
const MENU_PS_ADMIN: u32 = 0x9009;
const MENU_OPEN: u32 = 0x9010;
const MENU_OPEN_WITH: u32 = 0x9011;
const MENU_CUT: u32 = 0x9012;
const MENU_COPY: u32 = 0x9013;
const MENU_COPY_PATH: u32 = 0x9014;
const MENU_DELETE: u32 = 0x9015;
const MENU_PROPERTIES: u32 = 0x9016;
const MENU_MORE: u32 = 0x9017;
const MENU_WALLPAPER: u32 = 0x9018;
const MENU_LOCATION: u32 = 0x9019;
const MENU_OPEN_TAB: u32 = 0x901A;
const MENU_DOCK: u32 = 0x900A;
const MENU_GROUP: u32 = 0x900B;


#[cfg(test)]
#[test]
fn this_pc_addresses_and_navigation_stay_in_the_supported_drive_view() {
    for alias in [THIS_PC, "SHELL:mycomputerfolder", "::{20d04fe0-3aea-1069-a2d8-08002b30309d}", "shell:::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"] {
        assert!(is_this_pc_address(alias));
    }
    for other in ["shell:ControlPanelFolder", "shell:RecycleBinFolder", "shell:MyComputerFolder\\", r"C:\"] {
        assert!(!is_this_pc_address(other));
    }
    assert_eq!(up_target(Path::new(r"C:\")), Some(THIS_PC.into()));
    assert_eq!(up_target(Path::new(THIS_PC)), None);
}

thread_local!(static SEEN_CHANGE: std::cell::Cell<Option<std::time::SystemTime>> = const { std::cell::Cell::new(None) });

/// Wallpaper for the desktop window.
mod wall {
    use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*, UI::WindowsAndMessaging::{IMAGE_BITMAP, LR_LOADFROMFILE, LoadImageW}};

    /// The part of a bw x bh picture that "fill" shows on a cw x ch screen: centered, cropped to the screen's aspect.
    /// (x, y, w, h) in the picture.
    pub fn fill_src(bw: i32, bh: i32, cw: i32, ch: i32) -> (i32, i32, i32, i32) {
        let (sw, sh) = if bw as i64 * ch as i64 > bh as i64 * cw as i64 { (bh * cw / ch.max(1), bh) } else { (bw, bw * ch / cw.max(1)) };
        ((bw - sw) / 2, (bh - sh) / 2, sw, sh)
    }

    /// Every monitor's rectangle, relative to the virtual screen's top-left (vx, vy).
    pub fn monitors(vx: i32, vy: i32) -> Vec<RECT> {
        unsafe extern "system" fn each(_: HMONITOR, _: HDC, r: *mut RECT, lp: isize) -> i32 {
            unsafe { (*(lp as *mut Vec<RECT>)).push(*r) };
            1
        }
        let mut v: Vec<RECT> = Vec::new();
        unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut v as *mut _ as isize) };
        v.iter().map(|r| RECT { left: r.left - vx, top: r.top - vy, right: r.right - vx, bottom: r.bottom - vy }).collect()
    }

    /// The BMP for the whole virtual screen (vx, vy, cw x ch): scaled with "fill" onto each monitor on its own, so a second
    /// monitor of another size or aspect gets a whole picture too. 0 = no wallpaper file.
    pub fn load(vx: i32, vy: i32, cw: i32, ch: i32) -> isize {
        let Some(base) = winrust_common::env_dir("LOCALAPPDATA") else { return 0 };
        let path: Vec<u16> = format!(r"{}\rs-shell\wallpaper.bmp", base.display()).encode_utf16().chain([0]).collect();
        unsafe {
            let src = LoadImageW(std::ptr::null_mut(), path.as_ptr(), IMAGE_BITMAP, 0, 0, LR_LOADFROMFILE);
            if src.is_null() { return 0; }
            let mut bm: BITMAP = std::mem::zeroed();
            GetObjectW(src, size_of::<BITMAP>() as i32, &mut bm as *mut _ as _);
            let screen = GetDC(std::ptr::null_mut());
            let dst = CreateCompatibleBitmap(screen, cw, ch);
            let (sdc, ddc) = (CreateCompatibleDC(screen), CreateCompatibleDC(screen));
            let (o1, o2) = (SelectObject(sdc, src), SelectObject(ddc, dst));
            PatBlt(ddc, 0, 0, cw, ch, BLACKNESS); // the gaps between monitors of different heights
            SetStretchBltMode(ddc, HALFTONE);
            let mut mons = monitors(vx, vy);
            if mons.is_empty() { mons.push(RECT { left: 0, top: 0, right: cw, bottom: ch }); }
            for m in mons {
                let (mw, mh) = (m.right - m.left, m.bottom - m.top);
                let (sx, sy, sw, sh) = fill_src(bm.bmWidth, bm.bmHeight, mw, mh);
                StretchBlt(ddc, m.left, m.top, mw, mh, sdc, sx, sy, sw, sh, SRCCOPY);
            }
            SelectObject(sdc, o1); SelectObject(ddc, o2);
            DeleteDC(sdc); DeleteDC(ddc); ReleaseDC(std::ptr::null_mut(), screen); DeleteObject(src);
            dst as isize
        }
    }

    pub fn paint(dc: HDC, bmp: isize, cw: i32, ch: i32) {
        unsafe {
            let m = CreateCompatibleDC(dc);
            let old = SelectObject(m, bmp as _);
            BitBlt(dc, 0, 0, cw, ch, m, 0, 0, SRCCOPY);
            SelectObject(m, old);
            DeleteDC(m);
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn fill_crops_to_the_screen_aspect() {
            assert_eq!(super::fill_src(1920, 1080, 1920, 1080), (0, 0, 1920, 1080));
            assert_eq!(super::fill_src(1920, 1080, 1080, 1080), (420, 0, 1080, 1080)); // square screen: the sides go
            assert_eq!(super::fill_src(1920, 1080, 2560, 1080), (0, 135, 1920, 810)); // ultrawide: top and bottom go
            assert_eq!(super::fill_src(100, 100, 0, 0).2, 100); // no division by zero
        }
    }
}

/// Shell integration through COM (windows crate): file operations, context menu, drag and drop.
mod sh {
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
        fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
        fn PostDeleteItem(&self, _: u32, psiitem: Ref<IShellItem>, hrdelete: HRESULT, psinewlycreated: Ref<IShellItem>) -> Result<()> {
            if hrdelete.is_ok() {
                if let Ok(it) = psiitem.ok() {
                    if let Some(p) = unsafe { name_of(it, SIGDN_DESKTOPABSOLUTEPARSING) } { self.deleted.lock().unwrap().push(PathBuf::from(p)); }
                }
                if let Ok(it) = psinewlycreated.ok() {
                    if let Some(p) = unsafe { name_of(it, SIGDN_DESKTOPABSOLUTEPARSING) } { self.new_items.lock().unwrap().push(PathBuf::from(p)); }
                }
            }
            Ok(())
        }
        fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
        fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
        fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> { Ok(()) }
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
    pub fn delete_recycle(h: *mut c_void, from: &[PathBuf]) -> DeleteResult {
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
                let sink: IFileOperationProgressSink = DeleteSink { new_items: new_items.clone(), deleted: deleted.clone() }.into();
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
    /// Four threads: a folder seen for the first time has its pictures made one by one by their handlers (3D models,
    /// videos, folders made of their contents), and with one thread the last one waited for all the others.
    pub fn start_thumbs(main: isize) -> std::sync::mpsc::Sender<(u32, usize, PathBuf)> {
        let (tx, rx) = std::sync::mpsc::channel::<(u32, usize, PathBuf)>();
        let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
        for _ in 0..4 {
            let rx = rx.clone();
            std::thread::spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                loop {
                    let next = rx.lock().map(|r| r.recv());
                    let Ok(Ok((era, row, path))) = next else { break };
                    if era != super::GEN.load(std::sync::atomic::Ordering::Relaxed) { continue; }
                    let norm = PathBuf::from(path.to_string_lossy().replace('/', "\\"));
                    let t = super::thumb();
                    let Ok(f) = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(PCWSTR(wide(&norm).as_ptr()), None) else { continue };
                    let Ok(bmp) = f.GetImage(SIZE { cx: t, cy: t }, SIIGBF_BIGGERSIZEOK) else { continue };
                    let padded = pad(bmp.0, t);
                    windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp.0 as _);
                    if padded.is_null() { continue; }
                    let b = Box::new((era, row, padded as isize));
                    let _ = PostMessageW(Some(HWND(main as *mut c_void)), super::WM_THUMB, WPARAM(Box::into_raw(b) as usize), LPARAM(0));
                }
            });
        }
        tx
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

    fn selection_ui<T: Interface>(h: HWND, paths: &[PathBuf], desktop: bool) -> Result<T> {
        unsafe {
            let mut abs = Pidls(vec![]);
            for p in paths {
                abs.0.push(SHGetIDListFromObject(&item(p)?)?);
            }
            if desktop && paths.windows(2).any(|p| p[0].parent() != p[1].parent()) {
                // User and Public Desktop files have different filesystem parents. Binding a Public Desktop
                // child ID to the first item's folder can target another file with the same name.
                // Full PIDLs remain relative to their common virtual Desktop parent.
                let ids: Vec<*const ITEMIDLIST> = abs.0.iter().map(|p| p.cast_const()).collect();
                return SHGetDesktopFolder()?.GetUIObjectOf(h, &ids, None);
            }
            let parent: IShellFolder = SHBindToParent(abs.0[0], None)?;
            let kids: Vec<*const ITEMIDLIST> = abs.0.iter().map(|&p| ILFindLastID(p) as *const _).collect();
            parent.GetUIObjectOf(h, &kids, None)
        }
    }

    const CMIC_MASK_ASYNCOK: u32 = 0x0010_0000;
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

    /// Dialogs the shell opens for a command ("Open with" > choose another app, Properties) can land partly off screen on some
    /// setups. For a few seconds after the command, any new window that sticks out of its monitor is moved back inside.
    pub(crate) fn keep_on_screen(before: Vec<isize>) {
        std::thread::spawn(move || unsafe {
            for _ in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(150));
                for h in top_windows().into_iter().filter(|h| !before.contains(h)) {
                    let h = HWND(h as *mut c_void);
                    let mut r = RECT::default();
                    if !IsWindowVisible(h).as_bool() || IsZoomed(h).as_bool() || GetWindowRect(h, &mut r).is_err() || r.right <= r.left { continue; }
                    let mut mi = windows::Win32::Graphics::Gdi::MONITORINFO { cbSize: size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32, ..Default::default() };
                    let mon = windows::Win32::Graphics::Gdi::MonitorFromWindow(h, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST);
                    if !windows::Win32::Graphics::Gdi::GetMonitorInfoW(mon, &mut mi).as_bool() { continue; }
                    let a = mi.rcWork;
                    if r.right - r.left > a.right - a.left || r.bottom - r.top > a.bottom - a.top { continue; } // maximized-like: not a stray dialog
                    let x = r.left.min(a.right - (r.right - r.left)).max(a.left);
                    let y = r.top.min(a.bottom - (r.bottom - r.top)).max(a.top);
                    if (x, y) != (r.left, r.top) {
                        let _ = SetWindowPos(h, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                    }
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

    unsafe fn invoke_shell_verb(cm: &IContextMenu, hwnd: HWND, id: i32, pt: POINT) -> Result<()> {
        let ci = CMINVOKECOMMANDINFOEX {
            cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: CMIC_MASK_PTINVOKE | CMIC_MASK_ASYNCOK,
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
                invoke_shell_verb(&cm, hwnd, id, pt)?;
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
                let _ = invoke_shell_verb(&cm, HWND(main_raw as *mut c_void), id, pt);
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

    #[implement(IDropTarget)]
    struct DropT { main: isize, own: isize, dragged: std::cell::RefCell<Vec<PathBuf>>, pin: std::cell::Cell<bool>, pin_ok: std::cell::Cell<bool>, lit: std::cell::Cell<isize>, helper: Option<IDropTargetHelper> }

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
        fn target(&self, pt: &POINTL) -> Option<PathBuf> {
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
                    return Some(h.1).filter(|p| !super::this_pc(p));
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
            let row = super::ST.with_borrow(|st| usize::try_from(i).ok().and_then(|i| st.rows.get(i)).filter(|r| (r.dir || r.name == super::BIN) && !r.hdr).map(|r| st.dir.join(&r.name)));
            // a folder that is being dragged is no target for itself
            let row = row.filter(|t| !self.dragged.borrow().contains(t));
            self.light(if row.is_some() { i } else { -1 });
            if super::in_zip() { return None; } // nothing can be dropped into an archive
            row.or_else(|| {
                let dir = super::cur_dir();
                (!super::this_pc(&dir)).then_some(dir)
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
                    Some(to) if super::is_bin(&to) => {
                        if self.dragged.borrow().is_empty() { DROPEFFECT_NONE } else { DROPEFFECT(DROPEFFECT_MOVE.0 & (*e).0) }
                    }
                    Some(to) => transfer(k, *e, &self.dragged.borrow(), &to),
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
            if !super::is_bin(&to) && super::jobs::busy() && read_descriptors(o.ok()?).is_ok_and(|i| !i.is_empty()) {
                super::jobs::note(super::arasaka::tr("An operation is in progress, drop again once it has finished", "Une opération est en cours, redéposez quand elle sera terminée"));
                unsafe { *e = DROPEFFECT_NONE };
                self.notify_drop(&o, pt, DROPEFFECT_NONE);
                return Ok(());
            }
            // virtual files first: a source that offers both (our own zip drag) would otherwise unpack to the temp folder
            if !super::is_bin(&to) && self.receive_virtual(o.ok()?, &to) {
                unsafe { *e = DROPEFFECT_COPY };
                self.notify_drop(&o, pt, DROPEFFECT_COPY);
                return Ok(());
            }
            let paths = hdrop_paths(o.ok()?)?;
            if super::is_bin(&to) {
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

    pub fn register_drop(list: *mut c_void, main: isize) -> Result<()> {
        let helper = unsafe { CoCreateInstance::<_, IDropTargetHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok() };
        let t: IDropTarget = DropT { main, own: list as isize, dragged: Default::default(), pin: Default::default(), pin_ok: Default::default(), lit: std::cell::Cell::new(-1), helper }.into();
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
            let dir = super::ST.with(|c| c.try_borrow().ok().and_then(|s| s.tabs.get(i).cloned()))?;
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
            transfer(k, allowed, &self.dragged.borrow(), &to)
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
}

/// The desktop's own logic: icons stay where the user puts them (positions saved per name), dropping one onto a folder
/// icon moves it into the folder, and a host window for Wallpaper Engine (it draws behind the icons).
mod desk {
    #![allow(unsafe_op_in_unsafe_fn)]
    use super::*;
    use std::{cell::Cell, collections::{HashMap, HashSet}};
    use windows_sys::Win32::Graphics::Gdi::{FillRect, HDC, ScreenToClient};

    pub const SPAWN_WORKERW: u32 = 0x052C; // what wallpaper apps send to "Progman" to get a window behind the icons

    thread_local! {
        static DRAG_FROM: Cell<Option<(i32, i32)>> = const { Cell::new(None) }; // our own icon drag: where it started (list coords)
        static DROP_AT: Cell<Option<(i32, i32)>> = const { Cell::new(None) }; // ...and where it was dropped (screen coords)
        static WORKERW: Cell<isize> = const { Cell::new(0) };
    }

    /// The live-wallpaper window follows the desktop's size (monitors added, removed or resized).
    pub unsafe fn size_workerw(cw: i32, ch: i32) {
        let ww = WORKERW.get() as HWND;
        if !ww.is_null() && IsWindow(ww) != 0 {
            MoveWindow(ww, 0, 0, cw, ch, 1);
        }
    }

    pub fn pos_file() -> PathBuf {
        winrust_common::env_dir("APPDATA").unwrap_or_default().join(r"rust-explorer\desktop-icons.txt")
    }

    /// Saved icon positions: name -> (x, y), from the top left of the primary monitor's icon area.
    fn saved() -> HashMap<String, (i32, i32)> {
        fs::read_to_string(pos_file()).unwrap_or_default().lines().filter_map(|l| {
            let mut p = l.splitn(3, '\t');
            Some((p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.to_string()))
        }).map(|(x, y, n): (i32, i32, String)| (n, (x, y))).collect()
    }

    fn names() -> Vec<String> { ST.with_borrow(|st| st.rows.iter().map(|r| r.name.clone()).collect()) }

    /// Where the primary monitor's icon area starts in list pixels. Positions are relative to it, so a monitor plugged in on
    /// the left or a bar on top does not shift the saved icons.
    fn origin() -> (i32, i32) {
        let (vx, vy, ..) = virt();
        (-vx + desk_sides().0, -vy + desk_top())
    }

    /// How far right of its cell an icon-view item's position lies: the list view puts the item's icon, not its cell, where
    /// it is told, and centres the cell on the icon. Without this the cells of the primary's first column start left of
    /// the monitor, and the tile and the label are drawn on the monitor next to it.
    pub(super) fn cell_inset(cell_w: i32, icon_w: i32) -> i32 { ((cell_w - icon_w) / 2).max(0) }

    fn inset(list: HWND) -> i32 {
        let cell_w = (put(list, LVM_GETITEMSPACING, 0, 0) as u32 & 0xFFFF) as i32;
        let il = put(list, LVM_GETIMAGELIST, LVSIL_NORMAL as usize, 0);
        let (mut iw, mut ih) = (0, 0);
        // no image list yet: the list view sizes its icons like the system does
        if il == 0 || unsafe { ImageList_GetIconSize(il as _, &mut iw, &mut ih) } == 0 { iw = unsafe { GetSystemMetrics(SM_CXICON) }; }
        cell_inset(cell_w, iw)
    }

    /// The cell an item is on, relative to the primary monitor's icon area.
    fn pos(list: HWND, i: usize) -> (i32, i32) {
        let mut p = POINT { x: 0, y: 0 };
        put(list, LVM_GETITEMPOSITION, i, &mut p as *mut _ as isize);
        let o = origin();
        (p.x - o.0 - inset(list), p.y - o.1)
    }

    fn set_pos(list: HWND, i: usize, (x, y): (i32, i32)) {
        let o = origin();
        let p = POINT { x: x + o.0 + inset(list), y: y + o.1 };
        put(list, LVM_SETITEMPOSITION32, i, &p as *const _ as isize);
    }

    pub fn snapshot(list: HWND) -> (String, Vec<String>) {
        let names = names();
        if names.is_empty() || put(list, LVM_GETITEMCOUNT, 0, 0) as usize != names.len() { return (String::new(), Vec::new()); }
        let lines: String = names.iter().enumerate().map(|(i, n)| { let (x, y) = pos(list, i); format!("{x}\t{y}\t{n}\n") }).collect();
        (lines, names)
    }

    pub fn save(list: HWND) {
        let (text, _) = snapshot(list);
        if !text.is_empty() { layouts::persist(list, &text); }
    }

    // Like relayout, do not pin a temporary fit while a monitor is unavailable.
    pub fn temporary_fit(list: HWND, names: &[String]) -> bool {
        let (g, old) = (Grid::of(list), saved());
        let mut taken = HashSet::new();
        names.iter().filter_map(|n| old.get(n)).any(|&p| g.cell(p).is_none_or(|c| !taken.insert(c)))
    }

    /// The work area of the monitor at `m`; both in desktop window coordinates, (vx, vy) = the virtual screen's corner.
    fn work_area(m: RECT, (vx, vy): (i32, i32)) -> RECT {
        use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect};
        let screen = RECT { left: m.left + vx, top: m.top + vy, right: m.right + vx, bottom: m.bottom + vy };
        let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if unsafe { GetMonitorInfoW(MonitorFromRect(&screen, MONITOR_DEFAULTTONEAREST), &mut mi) } == 0 { return m; }
        let r = mi.rcWork;
        RECT { left: r.left - vx, top: r.top - vy, right: r.right - vx, bottom: r.bottom - vy }
    }

    /// The icon grid: cell size, and the cells that lie wholly on a monitor, in the order new icons take them.
    struct Grid { cx: i32, cy: i32, cells: Vec<(i32, i32)> }

    impl Grid {
        fn of(list: HWND) -> Grid {
            let s = put(list, LVM_GETITEMSPACING, 0, 0) as u32;
            let (cx, cy) = (((s & 0xFFFF) as i32).max(1), ((s >> 16) as i32).max(1));
            let (vx, vy, ..) = virt();
            let o = origin();
            let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
            // the primary monitor first, without the bar's strips; of the others their work area (topbar has a bar there too)
            let (l, r) = desk_sides();
            let mut areas = vec![(0, 0, sw - l - r, sh - desk_top() - desk_bottom())];
            areas.extend(super::wall::monitors(vx, vy).iter().filter(|m| (m.left, m.top) != (-vx, -vy)).map(|m| {
                let w = work_area(*m, (vx, vy));
                (w.left - o.0, w.top - o.1, w.right - o.0, w.bottom - o.1)
            }));
            Grid::new(cx, cy, &areas)
        }
        /// `areas`: (left, top, right, bottom), the primary one first.
        fn new(cx: i32, cy: i32, areas: &[(i32, i32, i32, i32)]) -> Grid {
            let mut cells = vec![];
            for &(l, t, r, b) in areas {
                for c in (l + cx - 1).div_euclid(cx)..r.div_euclid(cx) {
                    cells.extend(((t + cy - 1).div_euclid(cy)..b.div_euclid(cy)).map(|row| (c, row)));
                }
            }
            Grid { cx, cy, cells }
        }
        fn nearest(&self, (x, y): (i32, i32)) -> (i32, i32) { ((x + self.cx / 2).div_euclid(self.cx), (y + self.cy / 2).div_euclid(self.cy)) }
        /// Nearest cell to a position; None if it is on no monitor (one was unplugged or got smaller).
        fn cell(&self, p: (i32, i32)) -> Option<(i32, i32)> {
            Some(self.nearest(p)).filter(|c| self.cells.contains(c))
        }
        fn at(&self, (c, r): (i32, i32)) -> (i32, i32) { (c * self.cx, r * self.cy) }
        /// Free cell nearest to `want`; with no wish the first free one going down the columns, like Windows.
        fn free(&self, taken: &HashSet<(i32, i32)>, want: Option<(i32, i32)>) -> (i32, i32) {
            let mut all = self.cells.iter().copied().filter(|c| !taken.contains(c));
            match want {
                Some((wc, wr)) => all.min_by_key(|&(c, r)| (c - wc).pow(2) + (r - wr).pow(2)),
                None => all.next(),
            }
            .unwrap_or((0, 0))
        }
    }

    /// Fills the (non-virtual) desktop list with `n` rows and puts every icon on its saved cell, new ones on free cells.
    pub fn fill(list: HWND, n: usize) {
        layouts::on_first_fill(list);
        for i in 0..n {
            let mut it: LVITEMW = unsafe { std::mem::zeroed() };
            it.mask = LVIF_TEXT | LVIF_IMAGE;
            it.iItem = i as i32;
            it.pszText = usize::MAX as *mut u16; // LPSTR_TEXTCALLBACKW: text and icon come from LVN_GETDISPINFO
            it.iImage = -1; // I_IMAGECALLBACK
            put(list, LVM_INSERTITEMW, 0, &it as *const _ as isize);
        }
        relayout(list);
        unsafe { desk_alpha::request_render(list) };
    }

    pub fn relayout(list: HWND) {
        let names = names();
        // not filled yet: saving now would wipe the saved positions
        if names.is_empty() || put(list, LVM_GETITEMCOUNT, 0, 0) as usize != names.len() { return; }
        let (g, old) = (Grid::of(list), saved());
        let mut taken = HashSet::new();
        let mut later = vec![];
        for (i, name) in names.iter().enumerate() {
            match old.get(name).and_then(|&p| g.cell(p)).filter(|c| !taken.contains(c)) {
                Some(c) => { taken.insert(c); set_pos(list, i, g.at(c)); }
                None => later.push(i),
            }
        }
        // a screen not settled yet (boot) must not overwrite the saved layout (#288)
        let only_new = !later.is_empty() && later.iter().all(|&i| !old.contains_key(&names[i]));
        for i in later {
            let c = g.free(&taken, None);
            taken.insert(c);
            set_pos(list, i, g.at(c));
        }
        if only_new { save(list); }
        unsafe { desk_alpha::request_render(list) };
    }

    // ---------- moving icons ----------

    /// Our own drag of desktop icons starts (`from` in list coordinates).
    pub fn drag_start(from: (i32, i32)) { DRAG_FROM.set(Some(from)); DROP_AT.set(None); }
    /// Moves icons that OLE cannot drag: waits for the button, then places them.
    pub fn drag_icon(h: HWND, list: HWND) {
        let first = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        let sys_idx = usize::try_from(first).map_or(-1, row_icon);
        unsafe {
            SetCapture(h as _);
            let mut m: MSG = std::mem::zeroed();
            while std::ptr::eq(GetCapture(), h) && GetMessageW(&mut m, 0 as _, 0, 0) > 0 {
                if m.message == WM_LBUTTONUP { break; }
                if m.message == WM_MOUSEMOVE && sys_idx >= 0 {
                    let mut pt: POINT = std::mem::zeroed();
                    GetCursorPos(&mut pt); ScreenToClient(list, &mut pt);
                    desk_alpha::set_drag_ghost(list, Some((sys_idx, pt.x, pt.y)));
                }
                DispatchMessageW(&m);
            }
            ReleaseCapture();
            desk_alpha::set_drag_ghost(list, None);
        }
        drag_end(h, list);
    }
    pub fn dragging() -> bool { DRAG_FROM.get().is_some() }
    /// Called by the drop target: the drag ended on the desktop itself at screen point `at`.
    pub fn dropped_here(at: (i32, i32)) { DROP_AT.set(Some(at)); }

    /// After the drag: on a folder icon (not one of the dragged) the selection moves into that folder; anywhere else the
    /// icons move by the drag distance, snapped to the grid, each to the nearest free cell. true = handled here.
    pub fn drag_end(h: HWND, list: HWND) -> bool {
        let Some(from) = DRAG_FROM.take() else { return false };
        // normally our drop target recorded where it ended; over a live wallpaper OLE never reaches it (the wallpaper window of
        // another process is under the pointer), so then: the pointer is over our desktop window = the drop was on the desktop
        let at = DROP_AT.take().or_else(|| unsafe {
            let mut c = POINT { x: 0, y: 0 };
            GetCursorPos(&mut c);
            (GetAncestor(WindowFromPoint(c), GA_ROOT) == h).then_some((c.x, c.y))
        });
        let Some(at) = at else { return false };
        let mut pt = POINT { x: at.0, y: at.1 };
        unsafe { ScreenToClient(list, &mut pt) };
        let (_, _, paths) = selected();
        let mut sel = vec![];
        let mut i = -1isize;
        loop {
            i = put(list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
            if i < 0 { break; }
            sel.push(i as usize);
        }
        // onto a folder icon
        let mut ht: LVHITTESTINFO = unsafe { std::mem::zeroed() };
        ht.pt = pt;
        let tgt = put(list, LVM_HITTEST, 0, &mut ht as *mut _ as isize);
        if tgt >= 0 && !sel.contains(&(tgt as usize)) {
            let target = ST.with_borrow(|st| st.rows.get(tgt as usize).filter(|r| r.dir || r.name == BIN).map(|r| st.dir.join(&r.name)));
            if let Some(t) = target.filter(|_| !paths.is_empty()) {
                if is_bin(&t) { delete_in_background(h, &paths); } // onto the Recycle Bin icon: into the bin
                else { move_to(h, &paths, &t); }
                unsafe { PostMessageW(h, WM_APP, 0, 0) }; // reload: the moved icons are gone from here
                return true;
            }
        }
        let g = Grid::of(list);
        let n = put(list, LVM_GETITEMCOUNT, 0, 0).max(0) as usize;
        let mut taken: HashSet<(i32, i32)> = (0..n).filter(|i| !sel.contains(i)).filter_map(|i| g.cell(pos(list, i))).collect();
        let (dx, dy) = (pt.x - from.0, pt.y - from.1);
        for &i in &sel {
            let (x, y) = pos(list, i);
            // taken, or off every monitor: the nearest free cell
            let c = g.cell((x + dx, y + dy)).filter(|c| !taken.contains(c)).unwrap_or_else(|| g.free(&taken, Some(g.nearest((x + dx, y + dy)))));
            taken.insert(c);
            set_pos(list, i, g.at(c));
        }
        save(list);
        unsafe { desk_alpha::request_render(list) };
        true
    }

    // ---------- Wallpaper Engine (and other live wallpapers) ----------
    //
    // They look for the "Progman" window (our desktop's class), send it 0x052C and place their window into the
    // "WorkerW" child behind the icons. While WorkerW holds a live wallpaper the icon list switches to a 32-bit
    // premultiplied ARGB layered surface (UpdateLayeredWindowIndirect) so icons, shadowed labels, and marquee
    // selection composite cleanly without color-key halos or click-through breakage.

    pub unsafe fn spawn_workerw(h: HWND) {
        if WORKERW.get() != 0 && IsWindow(WORKERW.get() as HWND) != 0 { SetTimer(h, 9, 150, None); return; }
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(h, &mut r);
        let ww = CreateWindowExW(0, w("WorkerW").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE, 0, 0, r.right, r.bottom, h, 0 as _, GetModuleHandleW(ptr::null()), ptr::null());
        SetWindowPos(ww, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); // under the icon list
        WORKERW.set(ww as isize);
        SetTimer(h, 9, 150, None);
    }

    /// Checks for visible children inside WorkerW and updates live-alpha mode + non-fullscreen widget cutouts.
    pub unsafe fn check_live(h: HWND, list: HWND) {
        let ww = WORKERW.get() as HWND;
        let (mut live, mut cutouts) = (false, vec![]);
        if !ww.is_null() && IsWindow(ww) != 0 {
            let (vx, vy, ..) = virt();
            let mons = super::wall::monitors(vx, vy);
            let mut child = GetWindow(ww, GW_CHILD);
            while !child.is_null() {
                if IsWindowVisible(child) != 0 {
                    live = true;
                    let mut wr: RECT = std::mem::zeroed();
                    if GetWindowRect(child, &mut wr) != 0 && wr.right > wr.left && wr.bottom > wr.top {
                        let (mut tl, mut br) = (POINT { x: wr.left, y: wr.top }, POINT { x: wr.right, y: wr.bottom });
                        ScreenToClient(h, &mut tl); ScreenToClient(h, &mut br);
                        let cr = RECT { left: tl.x, top: tl.y, right: br.x, bottom: br.y };
                        if !mons.iter().any(|&m| desk_alpha::covers_monitor(cr, m)) { cutouts.push(cr); }
                    }
                }
                child = GetWindow(child, GW_HWNDNEXT);
            }
        }
        desk_alpha::set_live(h, list, live, cutouts);
    }

    /// The desktop's static picture background. false = none to paint.
    pub unsafe fn erase(dc: HDC, _h: HWND) -> bool {
        let (bmp, cw, ch) = WALL.get();
        if bmp != 0 { wall::paint(dc, bmp, cw, ch); true } else { false }
    }

    /// Route context-menu keys on the desktop's native list without intercepting the rename editor.
    pub unsafe fn context_key(msg: &MSG) -> bool {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_APPS, VK_F10, VK_SHIFT};
        let down = matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN);
        if !down && !matches!(msg.message, WM_KEYUP | WM_SYSKEYUP) { return false; }
        let vk = msg.wParam as u16;
        if vk != VK_APPS && !(vk == VK_F10 && GetKeyState(VK_SHIFT as i32) < 0) { return false; }

        let list = ST.with_borrow(|st| st.list);
        let desktop = GetParent(list);
        if msg.hwnd != list && msg.hwnd != desktop { return false; }
        if down && msg.lParam & (1 << 30) == 0 {
            SendMessageW(desktop, WM_CONTEXTMENU, msg.hwnd as usize, -1);
        }
        true
    }

    /// The desktop's own context menu. An empty click is not an item click even if a previous selection remains.
    pub unsafe fn context_menu(h: HWND, list: HWND, lp: LPARAM) {
        use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
        let (row, at) = if lp == -1 {
            let mut row = -1;
            if IsWindowVisible(list) != 0 {
                row = put(list, LVM_GETNEXTITEM, usize::MAX, (LVNI_FOCUSED | LVNI_SELECTED) as isize);
                if row < 0 { row = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize); }
            }
            let mut rc = RECT { left: LVIR_LABEL as i32, ..Default::default() };
            let mut at = POINT { x: ui::sc(12), y: desk_top() };
            if row >= 0 && put(list, LVM_GETITEMRECT, row as usize, &mut rc as *mut _ as isize) != 0 {
                at = POINT { x: rc.left, y: rc.bottom };
                ClientToScreen(list, &mut at);
            } else {
                ClientToScreen(h, &mut at);
            }
            (row, at)
        } else {
            let at = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
            let mut hit = LVHITTESTINFO { pt: at, ..Default::default() };
            ScreenToClient(list, &mut hit.pt);
            let row = if IsWindowVisible(list) != 0 {
                let index = put(list, LVM_HITTEST, 0, &mut hit as *mut _ as isize);
                if hit.flags & (LVHT_ONITEMICON | LVHT_ONITEMLABEL | LVHT_ONITEMSTATEICON) != 0 { index } else { -1 }
            } else { -1 };
            (row, at)
        };
        if row < 0 {
            bg_menu(h, Some(at));
        } else if ST.with_borrow(|st| st.rows.get(row as usize).is_some_and(|r| r.name == BIN)) {
            let _ = sh::show(h, &[BIN.into()], &[], Some(at), false);
        } else {
            if put(list, LVM_GETITEMSTATE, row as usize, LVIS_SELECTED as isize) == 0 {
                let mut item = LVITEMW { stateMask: LVIS_SELECTED | LVIS_FOCUSED, ..Default::default() };
                put(list, LVM_SETITEMSTATE, usize::MAX, &item as *const _ as isize);
                item.state = LVIS_SELECTED | LVIS_FOCUSED;
                put(list, LVM_SETITEMSTATE, row as usize, &item as *const _ as isize);
            }
            let (_, dir, paths) = selected();
            if !paths.is_empty() { item_menu(h, &dir, &paths, Some(at)); }
        }
    }

    /// WorkerW without a wallpaper in it shows the picture wallpaper, like the desktop behind it.
    pub unsafe extern "system" fn workerw_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        // the arrow over the desktop: neither this window nor a live wallpaper's window in it (Wallpaper Engine's) has a
        // cursor of its own, so the one left from the logon (the hourglass) stayed there for good
        if m == WM_SETCURSOR && (lp & 0xffff) as u32 == HTCLIENT {
            SetCursor(LoadCursorW(ptr::null_mut(), IDC_ARROW));
            return 1;
        }
        if m == WM_ERASEBKGND {
            let (bmp, cw, ch) = WALL.get();
            if bmp != 0 { wall::paint(wp as _, bmp, cw, ch); } else { let mut r: RECT = std::mem::zeroed(); GetClientRect(h, &mut r); FillRect(wp as _, &r, windows_sys::Win32::Graphics::Gdi::GetSysColorBrush(1) as _); }
            return 1;
        }
        DefWindowProcW(h, m, wp, lp)
    }

    #[cfg(test)]
    mod tests {
        use super::Grid;
        use std::collections::HashSet;

        #[test]
        fn grid_cells() {
            let g = Grid::new(100, 90, &[(0, 0, 500, 360)]);
            assert_eq!(g.cell((0, 0)), Some((0, 0)));
            assert_eq!(g.cell((149, 44)), Some((1, 0))); // rounds to the nearest cell
            assert_eq!(g.cell((900, 0)), None); // off the grid
            let mut taken: HashSet<_> = [(0, 0), (0, 1)].into();
            assert_eq!(g.free(&taken, None), (0, 2)); // down the first column first
            taken.insert((2, 2));
            assert_eq!(g.free(&taken, Some((2, 2))), (1, 2)); // nearest free to the wish (ties: lowest)
        }

        #[test]
        fn grid_spans_monitors() {
            // primary 200x180, one monitor left of it that does not start on a cell edge
            let g = Grid::new(100, 90, &[(0, 0, 200, 180), (-250, 0, -10, 90)]);
            assert_eq!(g.cell((-200, 0)), Some((-2, 0)));
            assert_eq!(g.cell((-300, 0)), None); // that cell would stick out of the left monitor
            assert_eq!(g.cell((200, 0)), None); // right of the primary there is nothing
            let mut taken = HashSet::new();
            for want in [(0, 0), (0, 1), (1, 0), (1, 1), (-2, 0)] {
                assert_eq!(g.free(&taken, None), want); // the primary fills first
                taken.insert(want);
            }
        }

        #[test]
        fn first_column_tiles_stay_on_the_primary() {
            // a monitor left of the primary: the primary's icon area starts at list x 1920, and nothing clips at that edge
            let left = 1920;
            for (icon, cell) in [(32, 76), (40, 76), (48, 78), (64, 92), (72, 117), (96, 156)] {
                // the list view puts the icon where it is told and centres the tile on it
                let cx = left + super::cell_inset(cell, icon) + icon / 2;
                let (tile, ..) = crate::desk_alpha::compute_tile_rect(cx, 100, icon, cell, 98, 20, 6, 5, 6, 10_000, 10_000);
                assert!(tile.left >= left, "{icon}px icon in a {cell}px cell: tile starts at {}, left of {left}", tile.left);
                assert!(tile.right <= left + cell, "{icon}px icon in a {cell}px cell: tile ends past its cell");
            }
        }
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if m == winrust_common::fg::WM_FORCE { winrust_common::fg::take_foreground(h); return 0; }
        if !desk() && let Some(r) = winrust_common::caption::message(h, m, wp, lp) { return r; }
        if !desk() && m != WM_NULL && m == pins::changed_msg() {
            if wp != h as usize { ui::nav_refresh_pins(); }
            return 0;
        }
        if !desk() && m == WM_ACTIVATE {
            let active = (wp & 0xffff) != WA_INACTIVE as usize;
            if active { ui::nav_refresh_pins(); }
            watch::activated(h, active);
        }
        let style_changed = m == winrust_common::style::msg();
        let windows_changed = (m == WM_THEMECHANGED || (m == WM_SETTINGCHANGE && wp == 0))
            && winrust_common::style::refresh_windows_look();
        if style_changed || windows_changed {
            // the topbar switched the WinRust style: take it now (the desktop's list keeps its see-through colours)
            if style_changed && desk() { winrust_common::style::reload(); } // a folder window's caption::message read it
            if desk() { refit_desktop(h); InvalidateRect(h, ptr::null(), 1); } else { ui::restyle(h); winrust_common::icons::apply(h, 1); }
            return 0;
        }
        match m {
            WM_CREATE => on_create(h),
            WM_DPICHANGED => {
                let old = ui::sc(96) as isize;
                let dpi = (wp & 0xFFFF) as isize;
                if dpi == 0 || dpi == old { return 0; }
                let (list, main_list) = ST.with_borrow(|st| (st.list, st.main_list));
                ui::set_dpi(dpi as u32);
                if desk() {
                    // The desktop spans the virtual screen, independently of the suggested window rectangle.
                    apply_icon_size(list);
                    place_desk_list(list);
                    InvalidateRect(list, ptr::null(), 1);
                } else {
                    let widths = [0, 1, 2, 3].map(|i| put(main_list, LVM_GETCOLUMNWIDTH, i, 0));
                    ui::restyle(h);
                    let r = &*(lp as *const RECT);
                    SetWindowPos(h, ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                    ui::layout_children(h);
                    // Layout normally fills the Name column; across a DPI change, scale the user's actual widths instead.
                    for (i, width) in widths.into_iter().enumerate() {
                        put(main_list, LVM_SETCOLUMNWIDTH, i, (width * dpi + old / 2) / old);
                    }
                }
                0
            }
            // the bar came, went or changed size (it sets the work area), or the screen changed: the icon list follows
            WM_SETTINGCHANGE | WM_DISPLAYCHANGE if desk() => {
                if m == WM_DISPLAYCHANGE {
                    reload_wall(); // monitors came, went or changed resolution: each one gets its picture again
                    let (vx, vy, vw, vh) = virt();
                    SetWindowPos(h, HWND_BOTTOM, vx, vy, vw, vh, SWP_NOACTIVATE); // WM_SIZE lays out
                    desk_alpha::invalidate_wallpaper(ST.with_borrow(|st| st.list));
                    InvalidateRect(h, ptr::null(), 1);
                } else if wp == SPI_SETDESKWALLPAPER as usize {
                    follow_wallpaper(h);
                } else if wp == SPI_SETWORKAREA as usize {
                    place_desk_list(ST.with_borrow(|st| st.list));
                }
                refit_desktop(h);
                0
            }
            // mouse buttons 4 / 5 (and keyboard media keys) arrive as APPCOMMAND_BROWSER_BACKWARD / _FORWARD
            0x0319 if !desk() && matches!((lp >> 16) & 0x7FF, 1 | 2) => { nav(h, (lp >> 16) & 0x7FF == 1); 1 }
            // the list reports its button downs here: middle click on a folder row opens it in a new tab
            WM_PARENTNOTIFY if !desk() && (wp & 0xFFFF) as u32 == WM_MBUTTONDOWN => {
                let list = ST.with_borrow(|st| st.list);
                let mut pt: POINT = std::mem::zeroed();
                GetCursorPos(&mut pt);
                if WindowFromPoint(pt) == list {
                    ScreenToClient(list, &mut pt);
                    let mut ht: LVHITTESTINFO = std::mem::zeroed();
                    ht.pt = pt;
                    let i = put(list, LVM_SUBITEMHITTEST, 0, &mut ht as *mut _ as isize);
                    let dir = ST.with_borrow(|st| usize::try_from(i).ok().and_then(|i| st.rows.get(i)).filter(|r| r.dir && !r.hdr).map(|r| st.dir.join(&r.name)));
                    if let Some(d) = dir { tab_open(d); }
                }
                0
            }
            WM_SIZE => {
                let list = ST.with_borrow(|st| st.list);
                if !desk() { watch::sized(h, wp == SIZE_MINIMIZED as usize); }
                if desk() {
                    let (cw, ch) = ((lp & 0xFFFF) as i32, ((lp >> 16) & 0xFFFF) as i32);
                    place_desk_list(list);
                    desk::size_workerw(cw, ch);
                    desk::check_live(h, list);
                } else {
                    ui::layout_children(h);
                    InvalidateRect(h, ptr::null(), 0);
                }
                0
            }
            WM_PAINT | WM_PRINTCLIENT if !desk() => { ui::paint_main(h, winrust_common::look::printed(m, wp)); 0 }
            WM_COPYDATA if !desk() => {
                let c = &*(lp as *const windows_sys::Win32::System::DataExchange::COPYDATASTRUCT);
                if c.dwData != TAB_MAGIC || c.lpData.is_null() || CLOSING.load(Relaxed) { return 0; } // closing: the sender opens its own window
                let s: Vec<u16> = std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize).as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
                // later: a slow folder must not hold up the sender
                PostMessageW(h, WM_TAB, Box::into_raw(Box::new(String::from_utf16_lossy(&s))) as usize, 0);
                1
            }
            WM_TAB => {
                let s = Box::from_raw(wp as *mut String);
                if let Some((dir, name)) = parse_tab(s.strip_suffix('\0').unwrap_or(&s)) {
                    tab_new();
                    load(h, dir);
                    if let Some(n) = name { select_row(&n); }
                    if IsIconic(h) != 0 { ShowWindow(h, SW_RESTORE); }
                    winrust_common::fg::force(h); // a plain SetForegroundWindow is refused when the asking app is not in front (#272)
                }
                0
            }
            ui::WM_UI => on_ui(h, wp, lp),
            // WM_DEVICECHANGE: a drive came or went (device tree changed, arrival, removal): debounce so bus resets don't stall (#186)
            0x0219 if !desk() && matches!(wp, 0x0007 | 0x8000 | 0x8004) => { SetTimer(h, 9, 400, None); 1 }
            0x0219 if desk() && matches!(wp, 0x8000 | 0x8004) => { winrust_common::recycle::rescan(); 1 } // the bin watch follows the drives
            WM_ERASEBKGND if desk() && desk::erase(wp as _, h) => 1,
            WM_WINDOWPOSCHANGING if desk() => { // the desktop never rises above other windows
                let wp = &mut *(lp as *mut WINDOWPOS);
                wp.hwndInsertAfter = HWND_BOTTOM;
                wp.flags |= SWP_NOACTIVATE;
                0
            }
            WM_DRAWITEM | WM_MEASUREITEM if menu::message(h, m, lp) => 1,
            WM_INITMENUPOPUP => {
                let result = sh::menu_msg(m, wp, lp);
                sh::strip_system_zip(windows::Win32::UI::WindowsAndMessaging::HMENU(wp as _));
                if menu::themed_shell_active() { menu::init_shell_popup(wp as HMENU); }
                result.unwrap_or_else(|| DefWindowProcW(h, m, wp, lp))
            }
            WM_MENUCHAR if menu::themed_shell_active() => sh::menu_msg(m, wp, lp).filter(|&r| r != 0)
                .or_else(|| menu::menu_char(lp as HMENU, wp as u16))
                .unwrap_or_else(|| DefWindowProcW(h, m, wp, lp)),
            WM_DRAWITEM | WM_MEASUREITEM => sh::menu_msg(m, wp, lp)
                .unwrap_or_else(|| DefWindowProcW(h, m, wp, lp)),
            WM_NOTIFY => on_notify(h, lp),
            WM_SETFOCUS => { SetFocus(ST.with_borrow(|st| st.list)); 0 }
            WM_APP => { reload(h); 0 }
            WM_RETRY => { retry_rename(h); 0 }
            WM_NETDONE => {
                if sh::is_network(&cur_dir()) { reload(h); }
                ui::status_dirty(h);
                0
            }
            WM_SELECT => { select_row(&Box::from_raw(wp as *mut String)); 0 }
            WM_NET => {
                let (p, ok) = *Box::from_raw(wp as *mut (PathBuf, bool));
                if ok { load(h, p); } else {
                    warn(h, &tf!("Не удалось открыть «{}»", "Couldn't open \u{201C}{}\u{201D}", ja: "「{}」を開けませんでした", pt: "Não foi possível abrir \u{201C}{}\u{201D}", zh: "无法打开「{}」", es: "No se pudo abrir «{}»", de: "„{}“ konnte nicht geöffnet werden", fr: "Impossible d’ouvrir « {} »", tr: "\u{201C}{}\u{201D} açılamadı", tw: "無法開啟「{}」", p.to_string_lossy()));
                }
                0
            }
            shellwin::WM_SHELL_SELECT => { shell_select(h as isize, *Box::from_raw(lp as *mut PathBuf)); 0 }
            WM_FROMZIP => {
                match *Box::from_raw(wp as *mut (Result<Vec<PathBuf>, String>, FromZip)) {
                    (Err(e), _) => warn(h, &e),
                    (Ok(mut v), FromZip::Open) => activate(h, v.remove(0), false),
                    (Ok(v), FromZip::Copy) => { let _ = sh::clip_set(h, &v, false); }
                }
                0
            }
            WM_JOB => {
                let done = *Box::from_raw(wp as *mut jobs::JobDone);
                if done.invalidate_undo { record_unsupported(); }
                else if let Some(undo) = done.undo { record(undo); }
                let closing = CLOSING.load(Relaxed);
                if !closing {
                    reload(h);
                    ui::status_dirty(h);
                }
                if let Some(e) = done.err { MessageBoxW(h, w(&e).as_ptr(), w("WinRust Explorer").as_ptr(), MB_ICONWARNING); }
                if closing { DestroyWindow(h); }
                0
            }
            WM_NAV => {
                match wp {
                    1 => nav(h, true),
                    2 => nav(h, false),
                    3 if showing_drives() => {
                        let list = ST.with_borrow(|s| s.list);
                        if let Some(drive) = drive_at(put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize)) { properties(&drive); }
                    }
                    3 => { let (_, dir, sel) = selected(); properties(&sel.first().cloned().unwrap_or(dir)); }
                    5 => address_focus(),
                    _ => if let Some(p) = up_target(&cur_dir()) { load(h, p) },
                }
                0
            }
            WM_DIRSIZE => {
                let (era, name, n) = *Box::from_raw(wp as *mut (u32, String, u64));
                if era == GEN.load(Relaxed) {
                    let (list, row) = ST.with_borrow_mut(|st| (st.list, st.rows.iter_mut().position(|r| r.dir && r.name == name).inspect(|&i| st.rows[i].size = n)));
                    if let Some(i) = row { put(list, LVM_REDRAWITEMS, i, i as isize); }
                }
                0
            }
            WM_ICON => {
                let (era, row, icon) = *Box::from_raw(wp as *mut (u32, usize, i32));
                if era == GEN.load(Relaxed) {
                    let list = ST.with_borrow_mut(|st| { if let Some(r) = st.rows.get_mut(row) { r.icon = icon; } st.list });
                    put(list, LVM_REDRAWITEMS, row, row as isize);
                }
                0
            }
            WM_THUMB => {
                let (era, row, bmp) = *Box::from_raw(wp as *mut (u32, usize, isize));
                let (list, himl, ghiml, grouped) = ST.with_borrow(|st| (st.list, st.himl, st.ghiml, st.grouped_icons));
                // a picture made for the size before a Ctrl+wheel step does not fit the new image list
                let mut bm: windows_sys::Win32::Graphics::Gdi::BITMAP = std::mem::zeroed();
                windows_sys::Win32::Graphics::Gdi::GetObjectW(bmp as _, size_of::<windows_sys::Win32::Graphics::Gdi::BITMAP>() as i32, &mut bm as *mut _ as _);
                if era == GEN.load(std::sync::atomic::Ordering::Relaxed) && bm.bmWidth == thumb() {
                    // the grouped icon view has its own taller image list, which leaves room above the picture for the heading
                    let idx = if grouped {
                        let gb = sh::pad_group(bmp as _);
                        let i = if gb.is_null() { -1 } else { ImageList_Add(ghiml as _, gb as _, ptr::null_mut()) };
                        if !gb.is_null() { windows_sys::Win32::Graphics::Gdi::DeleteObject(gb as _); }
                        i
                    } else {
                        ImageList_Add(himl as _, bmp as _, ptr::null_mut())
                    };
                    let ok = idx >= 0 && ST.with_borrow_mut(|st| st.rows.get_mut(row).map(|r| r.thumb = idx).is_some());
                    if ok { put(list, LVM_REDRAWITEMS, row, row as isize); }
                }
                windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp as _);
                0
            }
            WM_GO => {
                let (edit, list) = ST.with_borrow(|st| (st.edit, st.list));
                if wp == VK_RETURN as usize {
                    let mut buf = vec![0u16; GetWindowTextLengthW(edit) as usize + 1];
                    let n = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32) as usize;
                    let text = String::from_utf16_lossy(&buf[..n]);
                    let text = text.trim().trim_matches('"');
                    let query = if ui::asking() { Some(text.trim_start_matches('?')) } else { text.strip_prefix('?') };
                    if let Some(q) = query {
                        if !q.trim().is_empty() { search(h, q.trim()); SetFocus(list); return 0; } // keep the query in the bar
                    } else if is_this_pc_address(text) || text.eq_ignore_ascii_case(pc_label()) {
                        load(h, THIS_PC.into());
                    } else {
                        open_path(h, PathBuf::from(text));
                    }
                }
                SetWindowTextW(edit, w(&address_text(&cur_dir())).as_ptr()); // also undoes a bad path / Esc
                SetFocus(list);
                0
            }
            WM_CONTEXTMENU if desk() => {
                desk::context_menu(h, ST.with_borrow(|st| st.list), lp);
                0
            }
            WM_TIMER if !desk() && wp == 9 => {
                KillTimer(h, 9);
                jobs::clear_seek_cache();
                ui::nav_refresh();
                if showing_drives() { reload(h); }
                0
            }
            WM_DESKCHANGED => { SetTimer(h, 8, 300, None); 0 } // debounce
            WM_CLIPBOARDUPDATE => { PostMessageW(h, clipcue::WM_CLIPCUE, 0, 0); 0 }
            clipcue::WM_CLIPCUE => { clipcue::refresh(); 0 }
            WM_TIMER if wp == MOVE_TIMER => { finish_move(h); 0 }
            WM_TIMER if !desk() && wp == watch::POLL_TIMER => { refresh_if_changed(h); 0 }
            WM_TIMER if !desk() && wp == watch::SETTLE_TIMER => { watch::settle(h); 0 }
            watch::WM_FOLDERCHANGED if !desk() => { watch::changed(h, wp, lp); 0 }
            // waits out a drag or an open name box
            WM_TIMER if desk() && wp == 8 => {
                if !desk::dragging() && put(ST.with_borrow(|st| st.list), LVM_GETEDITCONTROL, 0, 0) == 0 {
                    KillTimer(h, 8);
                    reload(h);
                }
                0
            }
            desk::SPAWN_WORKERW if desk() => { desk::spawn_workerw(h); 0 }
            WM_TIMER if desk() && wp == 9 => { KillTimer(h, 9); desk::check_live(h, ST.with_borrow(|st| st.list)); 0 }
            WM_TIMER if desk() && wp == classic::TIMER => {
                if !classic::tick() {
                    KillTimer(h, classic::TIMER);
                }
                0
            }
            WM_TIMER if desk() && wp == 7 => { desk::check_live(h, ST.with_borrow(|st| st.list)); 0 }
            WM_BINCHANGED => { follow_bin(ST.with_borrow(|st| st.list)); 0 }
            WM_WALLCHANGED => { if wp == 1 { show_new_wall(h) } else { follow_wallpaper(h) } 0 }
            // Alt+F4 on the desktop or its icon list (Windows passes it up to us) ends up here. Like Explorer's desktop it
            // offers to shut down; DefWindowProcW would destroy the desktop, wallpaper and icons included (#189)
            WM_CLOSE if desk() => { power::ask(); 0 }
            WM_CLOSE if defer_move_close() => 0,
            WM_CLOSE if jobs::busy() => {
                CLOSING.store(true, Relaxed);
                ui::status_dirty(h);
                0
            }
            WM_DESTROY => { GEN.fetch_add(1, Relaxed); if !desk() { watch::stop(h); } if !desk() && GetWindowLongW(h, GWL_STYLE) as u32 & WS_OVERLAPPEDWINDOW != 0 { save_place(h); } windows_sys::Win32::System::DataExchange::RemoveClipboardFormatListener(h); shellwin::revoke(); PostQuitMessage(0); 0 }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }
}

/// Named shell locations arrive as `::{GUID}` or `shell:...`, not file-system paths.
fn namespace_target() -> Option<String> {
    env::args().skip(1).find_map(|a| {
        let t = a.trim_matches('"').rsplit(',').next().unwrap_or("").to_string(); // `/e,::{...}`
        let l = t.to_lowercase();
        (l.starts_with("::{") || l.starts_with("shell:")).then_some(t)
    })
}

/// `--bin`, or the Recycle Bin's own address (`::{645FF040-...}`, `shell:RecycleBinFolder`) from Start, search or a shortcut.
fn bin_wanted() -> bool {
    env::args().any(|a| a == "--bin") || namespace_target().is_some_and(|t| { let l = t.to_lowercase(); l.contains("645ff040-5081-101b-9f08-00aa002f954e") || l.ends_with("recyclebinfolder") })
}

/// Mounts the disk image `p` and opens its drive in the file manager. An attach that needs an administrator asks
/// through UAC; an image attached already keeps its drive and is opened as it is.
fn mount_open(p: &Path) {
    let attached = match mount::attach(p) {
        Err(e) if mount::needs_admin(e) => runas_wait(&format!("--mount \"{}\"", p.display())) == Some(0),
        _ => true,
    };
    match attached.then(|| mount::letter(p)).flatten() {
        Some(l) => { let _ = std::process::Command::new(winrust_common::file_manager().unwrap_or_else(|| env::current_exe().unwrap_or_default())).arg(format!("{l}:\\")).spawn(); }
        None => warn(ptr::null_mut(), t!("Образ диска не удалось подключить", "The disk image could not be mounted", fr: "L'image disque n'a pas pu être montée")),
    }
}

/// This exe with `args` as administrator (UAC asks), waited for: its exit code, None when refused.
fn runas_wait(args: &str) -> Option<u32> {
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    let (f, a, v) = (w(&env::current_exe().ok()?.to_string_lossy()), w(args), w("runas"));
    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_NOCLOSEPROCESS;
    sei.lpVerb = v.as_ptr(); sei.lpFile = f.as_ptr(); sei.lpParameters = a.as_ptr(); sei.nShow = SW_HIDE;
    if unsafe { ShellExecuteExW(&mut sei) } == 0 || sei.hProcess.is_null() { return None; }
    let mut code = 1;
    unsafe { WaitForSingleObject(sei.hProcess, INFINITE); GetExitCodeProcess(sei.hProcess, &mut code); CloseHandle(sei.hProcess); }
    Some(code)
}

fn focus_is_text_input(root: HWND) -> bool {
    unsafe {
        let focus = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus();
        if focus.is_null() || (focus != root && IsChild(root, focus) == 0) { return false; }
        let mut class = [0u16; 64];
        let n = GetClassNameW(focus, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        let cls = String::from_utf16_lossy(&class[..n.min(class.len())]).to_ascii_lowercase();
        cls == "edit" || cls.starts_with("richedit") || cls == "scintilla"
    }
}

/// The window over its whole monitor without caption and border; again = back where it was.
unsafe fn toggle_fullscreen(h: HWND) { unsafe {
    thread_local! { static WAS: std::cell::Cell<Option<WINDOWPLACEMENT>> = const { std::cell::Cell::new(None) }; }
    let style = GetWindowLongW(h, GWL_STYLE) as u32;
    if style & WS_OVERLAPPEDWINDOW != 0 {
        let mut place: WINDOWPLACEMENT = std::mem::zeroed();
        place.length = size_of::<WINDOWPLACEMENT>() as u32;
        let mut mi: windows_sys::Win32::Graphics::Gdi::MONITORINFO = std::mem::zeroed();
        mi.cbSize = size_of_val(&mi) as u32;
        use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
        if GetWindowPlacement(h, &mut place) == 0 || GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
            return;
        }
        WAS.set(Some(place));
        SetWindowLongW(h, GWL_STYLE, (style & !WS_OVERLAPPEDWINDOW) as i32);
        let r = mi.rcMonitor;
        SetWindowPos(h, HWND_TOP, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
    } else if let Some(place) = WAS.take() {
        SetWindowLongW(h, GWL_STYLE, (style | WS_OVERLAPPEDWINDOW) as i32);
        SetWindowPlacement(h, &place);
        SetWindowPos(h, ptr::null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
    }
}}

fn main() {
    // an elevated copy asked by mount_open: it attaches the image and ends
    if env::args().nth(1).as_deref() == Some("--mount") {
        let code = env::args().nth(2).map_or(windows_sys::Win32::Foundation::ERROR_INVALID_PARAMETER, |p| mount::attach(Path::new(&p)).err().unwrap_or(0));
        std::process::exit(code as i32);
    }
    // the copy gets the user's own environment: under the render bench it would leave the sandbox
    if !winrust_common::bench::on() && winrust_common::launch::drop_admin() {
        return;
    }
    if env::args().nth(1).as_deref() == Some("--settings") {
        return winrust_common::settings::open_and_wait(&env::args().nth(2).unwrap_or_default());
    }
    // a disk image handed over (RustyFiles' double click, a shortcut): mounted here, not by shell32's verb
    if let Some(img) = env::args().nth(1).map(PathBuf::from).filter(|p| p.is_file() && mount::kind(p).is_some()) {
        return mount_open(&img);
    }
    let bin = bin_wanted();
    if let Some(t) = namespace_target().filter(|t| !bin && !is_this_pc_address(t)) {
        sh::init();
        let me = env::current_exe().unwrap_or_default();
        const HOP: &str = "RX_NS_HOP";
        match ns::guard(ns::resolve(&t), env::var_os(HOP).is_some()) {
            ns::Place::Folder(p) => { let _ = std::process::Command::new(me).arg(p).spawn(); }
            ns::Place::Ours(arg) => { let _ = std::process::Command::new(me).arg(arg).spawn(); }
            ns::Place::Settings(uri) => winrust_common::settings::open_and_wait(uri),
            ns::Place::Applet(cpl) => { let _ = std::process::Command::new("rundll32.exe").arg(format!("shell32.dll,Control_RunDLL {cpl}")).env(HOP, "1").spawn(); }
            ns::Place::Link(uri) => {
                unsafe { env::set_var(HOP, "1") }; // inherited by what the shell starts for it; this process ends here
                unsafe { ShellExecuteW(ptr::null_mut(), ptr::null(), w(uri).as_ptr(), ptr::null(), ptr::null(), SW_SHOWNORMAL) };
            }
        }
        return;
    }
    let desktop = env::args().nth(1).as_deref() == Some("--desktop");
    let _desktop_guard = if desktop {
        match claim_desktop_instance() {
            Some(g) => Some(g),
            None => return,
        }
    } else {
        None
    };
    let new_window = env::args().skip(1).any(|arg| arg == "--new-window");
    if !bin && !new_window && !desktop && single_marker().exists() && give_to_open_window() { return; }
    sh::init();
    unsafe {
        // DPI awareness is declared in the manifest. The screen DPI is just the startup default.
        ui::init_scale();
        ui::gdiplus_start();
        arasaka::load_fonts();
        ui::dark_mode();
        InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES });
        if bin { sh::init(); return recycle::run(); } // OLE: for dragging out
        let inst = GetModuleHandleW(ptr::null());
        let cls = w("RustExplorer");
        if desktop {
            // a Progman window of ours up before Explorer's kept a sign-in Explorer from becoming the shell (no Settings, no Win+I)
            winrust_common::settings::wait_for_explorer(winrust_common::settings::EXPLORER_WAIT);
        }
        // desktop without a wallpaper file shows black, not window white
        // desktop: COLOR_BACKGROUND, the user's solid colour when there is no picture, never black (#108, #111)
        let bg = if desktop { windows_sys::Win32::Graphics::Gdi::GetSysColorBrush(1) as _ } else { windows_sys::Win32::Graphics::Gdi::CreateSolidBrush(ui::pal().bg) };
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(ui::proc), hInstance: inst, lpszClassName: w("RxChrome").as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), ..std::mem::zeroed() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(ui::nav_proc), hInstance: inst, lpszClassName: w("RxNav").as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), ..std::mem::zeroed() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: cls.as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), hIcon: LoadIconW(inst, 1 as _), hbrBackground: bg, ..std::mem::zeroed() });
        let browser = if desktop {
            DESKTOP.store(true, Relaxed);
            // the whole screen: it paints the wallpaper too; the icon list sits above the bar (desk_top / desk_bottom)
            // class "Progman" like explorer's desktop, so Wallpaper Engine & co. find it; title "rs-desktop" tells it apart
            // from explorer's ("Program Manager") for rs-shell
            let pm = w("Progman");
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: pm.as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), hIcon: LoadIconW(inst, 1 as _), hbrBackground: bg, ..std::mem::zeroed() });
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(desk::workerw_proc), hInstance: inst, lpszClassName: w("WorkerW").as_ptr(), ..std::mem::zeroed() });
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(DefWindowProcW), hInstance: inst, lpszClassName: w("SHELLDLL_DefView").as_ptr(), ..std::mem::zeroed() });
            let (vx, vy, vw, vh) = virt(); // every monitor: the wallpaper reaches the secondary ones too (#67)
            let d = CreateWindowExW(WS_EX_TOOLWINDOW, pm.as_ptr(), w("rs-desktop").as_ptr(), WS_POPUP, vx, vy, vw, vh, 0 as _, 0 as _, inst, ptr::null());
            SetWindowPos(d, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            ptr::null_mut()
        } else {
            if let Some((c, a)) = fs::read_to_string(sort_file()).ok().as_deref().and_then(parse_sort) {
                SORT_COL.store(c, Relaxed); // the order the last window had (#218)
                SORT_ASC.store(a, Relaxed);
            }
            // where it was last closed, maximized again if it was (#71); a first start gets the default size
            let p = winrust_common::place::centered(ui::dp(ui::dims().window[0]), ui::dp(ui::dims().window[1]));
            let win = CreateWindowExW(0, cls.as_ptr(), ptr::null(), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, p.x, p.y, p.w, p.h, 0 as _, 0 as _, inst, ptr::null());
            winrust_common::icons::apply(win, 1);
            if let Some(out) = winrust_common::bench::snapshot_dir() { return bench::shoot(win, &out); }
            match saved_place() {
                // the same API that saved it: rcNormalPosition is in work-area coordinates, which CreateWindow does not use
                Some((max, r)) => {
                    let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
                    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
                    wp.showCmd = if max { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL } as u32;
                    wp.rcNormalPosition = r;
                    SetWindowPlacement(win, &wp);
                }
                None => { ShowWindow(win, SW_SHOWNORMAL); }
            }
            // a folder opened from another app came up behind the window in front: Windows refused it the foreground (#272)
            if IsIconic(win) == 0 && GetForegroundWindow() != win { winrust_common::fg::force(win); }
            win
        };
        let mut msg = std::mem::zeroed();
        while GetMessageW(&mut msg, 0 as _, 0, 0) > 0 {
            // Before translating or dispatching to the focused child: the list, address/search
            // edit and navigation all share this shortcut, but owned dialogs have their own root.
            if msg.message == WM_KEYDOWN && msg.wParam == b'W' as usize
                && !browser.is_null() && GetAncestor(msg.hwnd, GA_ROOT) == browser && IsWindowEnabled(browser) != 0
                && GetKeyState(VK_CONTROL as i32) < 0
                && [VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].into_iter().all(|vk| GetKeyState(vk as i32) >= 0)
            {
                if msg.lParam & (1 << 30) == 0 { tab_close(browser); } // only the first key-down, never auto-repeat
                continue;
            }
            // F11: the whole screen and back, as in Explorer (#779)
            if msg.message == WM_KEYDOWN && msg.wParam == 0x7A /* VK_F11 */ && msg.lParam & (1 << 30) == 0
                && !browser.is_null() && GetAncestor(msg.hwnd, GA_ROOT) == browser
            {
                toggle_fullscreen(browser);
                continue;
            }
            // Ctrl+wheel over the icons: bigger or smaller, as in Explorer (the list itself would only scroll)
            if msg.message == WM_MOUSEWHEEL && msg.wParam & 0x0008 != 0 && msg.hwnd == ST.with_borrow(|st| st.list) { // 8 = MK_CONTROL
                zoom(GetAncestor(msg.hwnd, GA_ROOT), (msg.wParam >> 16) as u16 as i16 as i32);
                continue;
            }
            if msg.message == WM_KEYDOWN && (msg.wParam == b'Z' as usize || msg.wParam == b'Y' as usize)
                && GetKeyState(VK_CONTROL as i32) < 0
                && [VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].into_iter().all(|vk| GetKeyState(vk as i32) >= 0)
            {
                let root = GetAncestor(msg.hwnd, GA_ROOT);
                let target = if !browser.is_null() { browser } else if desk() { FindWindowW(w("Progman").as_ptr(), w("rs-desktop").as_ptr()) } else { ptr::null_mut() };
                if !target.is_null() && root == target && IsWindowEnabled(target) != 0 && !focus_is_text_input(target) {
                    if msg.lParam & (1 << 30) == 0 {
                        if msg.wParam == b'Z' as usize { undo_last(target); } else { redo_last(target); }
                    } // first key-down only; edit boxes keep native text undo/redo
                    continue;
                }
            }
            if desk() && desk::context_key(&msg) { continue; }
            // Shift+F10 arrives as WM_SYSKEYDOWN, which the list never reports as LVN_KEYDOWN: open the same menu as VK_APPS.
            // Only the list or the window itself: while an edit has focus its own menu must stay untouched (#670).
            if !desk() && (msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN) && msg.wParam == 0x79 /* VK_F10 */
                && GetKeyState(VK_SHIFT as i32) < 0 && msg.lParam & (1 << 30) == 0
            {
                let list = ST.with_borrow(|st| st.list);
                let root = GetAncestor(msg.hwnd, GA_ROOT);
                if msg.hwnd == list || msg.hwnd == root { keyboard_menu(root, list); continue; }
            }
            // Alt+Left / Right / Up / Enter / D arrive as WM_SYSKEYDOWN at the list, which never reports them: handle them here
            if msg.message == WM_SYSKEYDOWN && !desk() {
                let act = match msg.wParam { 0x25 => 1, 0x27 => 2, 0x0D => 3, 0x26 => 4, 0x44 => 5, _ => 0 };
                if act != 0 { PostMessageW(GetAncestor(msg.hwnd, GA_ROOT), WM_NAV, act, 0); continue; }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    undo::wait_for_deletes();
}

#[cfg(test)]
mod tests {
    #[test]
    fn copy_as_path_quotes_each_on_its_own_line() {
        assert_eq!(super::path_text(&[r"C:\a b\x.txt".into(), r"C:\y".into()]), "\"C:\\a b\\x.txt\"\r\n\"C:\\y\"");
    }

    #[test]
    fn start_args_selects_files_and_folders_from_any_explorer_syntax() {
        let parse = |items: &[&str]| super::parse_start_target(items.iter().map(|s| s.to_string()));
        assert_eq!(
            parse(&["/select,C:\\Users\\Alice\\file.txt"]),
            (PathBuf::from("C:\\Users\\Alice"), Some("file.txt".into()))
        );
        assert_eq!(
            parse(&["/select", "C:\\Users\\Alice\\My Folder"]),
            (PathBuf::from("C:\\Users\\Alice"), Some("My Folder".into()))
        );
        assert_eq!(
            parse(&["/n", "/select,\"D:\\Media\\clip.mp4\""]),
            (PathBuf::from("D:\\Media"), Some("clip.mp4".into()))
        );
        assert_eq!(
            parse(&["/e,/select,D:\\Projects\\WinRust\\"]),
            (PathBuf::from("D:\\Projects"), Some("WinRust".into()))
        );
        assert_eq!(
            parse(&["--select=C:\\Program", "Files\\App\\app.exe"]),
            (PathBuf::from("C:\\Program Files\\App"), Some("app.exe".into()))
        );
        assert_eq!(parse(&["D:\\Folder\\"]), (PathBuf::from("D:\\Folder"), None));
        assert_eq!(parse(&["C:\\"]), (PathBuf::from("C:\\"), None));
    }

    #[test]
    fn new_window_keeps_the_default_folder_and_file_selection() {
        use std::path::PathBuf;
        let parse = |args: &[&str]| super::parse_start_target(args.iter().map(|a| (*a).to_string()));
        assert_eq!(parse(&["--new-window"]), (PathBuf::from(r"C:\"), None));
        assert_eq!(parse(&[r"D:\my folder", "--new-window"]), (PathBuf::from(r"D:\my folder"), None));
        assert_eq!(parse(&["--select", "Cargo.toml", "--new-window"]),
            (PathBuf::new(), Some("Cargo.toml".into())));
    }
    #[test]
    fn the_network_folder_is_virtual() {
        use std::path::{Path, PathBuf};
        use super::sh::{computer_address, is_network};
        assert!(is_network(Path::new("Network")) && !is_network(Path::new(r"C:\Network")));
        assert_eq!(computer_address(Path::new(r"Network\NAS")), Some(PathBuf::from(r"\\NAS")));
        assert_eq!(computer_address(Path::new("Network")), None);
        assert_eq!(computer_address(Path::new(r"C:\NAS")), None);
    }

    #[test]
    fn a_tab_request_names_the_folder_and_the_file() {
        assert_eq!(super::parse_tab("C:\\a\0b.txt"), Some(("C:\\a".into(), Some("b.txt".into()))));
        assert_eq!(super::parse_tab("C:\\a\0"), Some(("C:\\a".into(), None)));
        assert_eq!(super::parse_tab("\0b"), None);
        assert_eq!(super::parse_tab("junk"), None);
    }

    #[test]
    fn desktop_grid_reaches_the_bottom_row() {
        let cy = super::desktop_row_spacing(1038, 82);
        assert_eq!(cy, 79);
        assert_eq!(1038 / cy, 13);
        assert_eq!(super::desktop_row_spacing(120, 96), 96); // do not squeeze short views excessively
    }

    #[test]
    fn ctrl_wheel_steps_through_the_desktop_sizes() {
        use super::desktop_size_step as step;
        assert_eq!(step(100, true), 125);
        assert_eq!(step(125, true), 125); // stays at the ends
        assert_eq!(step(85, false), 75);
        assert_eq!(step(75, false), 75);
        assert_eq!(step(42, true), 125); // an unknown size counts as 100
    }

    #[test]
    fn a_wheel_step_needs_a_whole_notch() {
        use super::wheel_steps as steps;
        assert_eq!(steps(0, 120), (1, 0));
        assert_eq!(steps(0, -240), (-2, 0));
        assert_eq!(steps(0, 40), (0, 40)); // touchpad: a third of a notch
        assert_eq!(steps(80, 40), (1, 0));
        assert_eq!(steps(80, -40), (0, -40)); // the other way starts again
    }

    #[test]
    fn desktop_icons_render_in_a_custom_size_list() {
        unsafe {
            let _ = super::InitCommonControlsEx(&super::INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<super::INITCOMMONCONTROLSEX>() as u32,
                dwICC: super::ICC_LISTVIEW_CLASSES,
            });
            let list = super::ImageList_Create(27, 27, super::ILC_COLOR32 | super::ILC_MASK, 1, 1);
            assert_ne!(list, 0);
            super::DESK_IL.set(list as isize);
            let index = super::desktop_icon(0);
            assert!(index >= 0);
            let icon = super::ImageList_GetIcon(list, index, super::ILD_NORMAL);
            assert!(!icon.is_null());
            super::DestroyIcon(icon);
            super::ImageList_Destroy(list);
            super::DESK_IL.set(0);
        }
    }

    #[test]
    fn desktop_follows_the_bars_current_edge() {
        use winrust_common::style::{Side, Style};
        let top = super::RECT { left: 0, top: 0, right: 1920, bottom: 34 };
        let bottom = super::RECT { left: 0, top: 1046, right: 1920, bottom: 1080 };
        assert_eq!(super::bar_strips(Side::Top, Style::Normal, false, top, 1080), (34, 0));
        assert_eq!(super::bar_strips(Side::Bottom, Style::Normal, false, bottom, 1080), (0, 34));
        assert_eq!(super::bar_strips(Side::Bottom, Style::Tiling, false, top, 1080), (34, 0));
        assert_eq!(super::bar_strips(Side::Top, Style::Normal, true, top, 1080), (0, 0));
    }

    #[test]
    fn typing_a_name_finds_the_row_not_the_first_one() {
        let rows = [None, Some("Apps"), Some("Documentos"), Some("docs.txt"), None, Some("Música"), Some("zip")];
        let at = |i: usize| rows[i].map(str::to_string);
        let find = |start, typed| super::find_row(rows.len(), start, typed, at);
        assert_eq!(find(0, "z"), Some(6)); // used to land on row 0
        assert_eq!(find(0, "DOC"), Some(2)); // case is ignored
        assert_eq!(find(3, "doc"), Some(3)); // the search starts at the given row ...
        assert_eq!(find(4, "doc"), Some(2)); // ... and wraps round to the top
        assert_eq!(find(0, "mú"), Some(5)); // accents are plain characters
        assert_eq!(find(0, "x"), None); // no match: the selection stays
        assert_eq!(find(0, ""), None);
        assert_eq!(find(99, "a"), Some(1)); // a stale start row is clamped
        assert_eq!(super::find_row(0, 0, "a", |_| None), None);
    }

    #[test]
    fn window_place_parses_and_rejects_junk() {
        let (max, r) = super::parse_place("max 10 20 1010 680").unwrap();
        assert!(max);
        assert_eq!((r.left, r.top, r.right, r.bottom), (10, 20, 1010, 680));
        assert!(!super::parse_place("normal -1900 5 -900 700").unwrap().0); // a monitor left of the primary
        assert!(super::parse_place("max 0 0 50 50").is_none()); // collapsed
        assert!(super::parse_place("max 0 0 800").is_none());
        assert!(super::parse_place("big 0 0 800 600").is_none());
        assert!(super::parse_place("").is_none());
        assert_eq!(super::parse_sort("1 0\n"), Some((1, false)));
        assert_eq!(super::parse_sort("3 1"), Some((3, true)));
        assert!(super::parse_sort("9 1").is_none() && super::parse_sort("").is_none());
    }

    #[test]
    fn a_zip_opens_like_a_folder_and_gives_real_files() {
        let d = std::env::temp_dir().join(format!("rx-zipview-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("f.txt"), "hello").unwrap();
        let z = d.join("a.zip");
        let mut w = zipx::Writer::new(fs::File::create(&z).unwrap());
        w.add_prepared(zipx::prepare("inner/f.txt".into(), &d.join("f.txt")).unwrap()).unwrap();
        w.add_prepared(zipx::prepare("top.txt".into(), &d.join("f.txt")).unwrap()).unwrap();
        w.finish().unwrap();
        let names = |dir: &PathBuf| rows_of(dir).unwrap().into_iter().map(|r| format!("{}{}", r.name, if r.dir { "/" } else { "" })).collect::<Vec<_>>();
        assert_eq!(names(&z), ["inner/", "top.txt"]); // folders first
        assert_eq!(names(&z.join("inner")), ["f.txt"]);
        assert!(rows_of(&d.join("nothing.zip")).is_none());
        let paths = [z.join("inner").join("f.txt"), z.join("top.txt")];
        let (arc, inner) = zip_names(&paths).unwrap();
        let real = materialize(&arc, &inner, &AtomicBool::new(false)).unwrap();
        assert!(materialize(&arc, &inner, &AtomicBool::new(true)).is_err(), "stopped");
        assert!(real.iter().all(|p| p.is_file() && fs::read_to_string(p).unwrap() == "hello"), "{real:?}");
        assert!(zip_names(&[d.join("f.txt")]).is_none(), "ordinary files stay as they are");
        assert!(zip_names(&[z.join("top.txt"), d.join("f.txt")]).is_none(), "mixed selections are not archive selections");
        let _ = fs::remove_dir_all(&d);
        let _ = fs::remove_dir_all(real[0].parent().unwrap());
    }

    /// By hand (needs the real shell): `cargo test -p rust-explorer system_zip -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn system_zip_is_not_in_the_menu() {
        sh::init();
        let f = std::env::temp_dir().join("rx-menu-dump.txt");
        std::fs::write(&f, "x").unwrap();
        let menu = sh::menu_dump(std::slice::from_ref(&f));
        let _ = std::fs::remove_file(f);
        println!("{}", menu.join("
"));
        assert!(menu.iter().any(|l| l.contains("Se&nd to") || l.contains("Send to") || l.contains("&Delete") || l.contains("Delete")), "the menu is there");
        if let Some(n) = sh::system_zip_name() { assert!(!menu.iter().any(|l| l.trim().starts_with(&n)), "{n} should be gone"); }
    }

    use super::*;

    fn r(name: &str, dir: bool, size: u64, time: u64) -> Row { Row { name: name.into(), dir, size, time, icon: -1, thumb: -2 , hdr: false, grp: -1 } }
    fn names(v: &[Row]) -> Vec<&str> { v.iter().map(|r| r.name.as_str()).collect() }

    /// A folder name full of what cmd and PowerShell treat as code: both consoles must land in it and run nothing else.
    #[test]
    fn admin_consoles_take_any_folder_name_literally() {
        use std::os::windows::process::CommandExt;
        assert_eq!(ps_cd("a’b'c"), "Set-Location -LiteralPath 'a’’b''c'"); // the console output below is ASCII only
        // the long form: CI's temp folder is a short name (RUNNER~1), which PowerShell prints expanded
        let tmp = fs::canonicalize(env::temp_dir()).unwrap().to_string_lossy().trim_start_matches(r"\\?\").to_string();
        let d = PathBuf::from(tmp).join(format!("rx {} a&b'c;d%PATH%e (f)^g!h$i`j", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let sys = PathBuf::from(env::var_os("SystemRoot").unwrap()).join("System32");
        let ds = d.to_string_lossy().into_owned();
        let out = std::process::Command::new(sys.join("cmd.exe")).creation_flags(0x0800_0000).raw_arg(format!("{} && cd", cmd_args(&ds))).stdin(std::process::Stdio::null()).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).lines().find(|l| !l.trim().is_empty()).map(str::trim), Some(ds.as_str()));
        let out = std::process::Command::new(sys.join(r"WindowsPowerShell\v1.0\powershell.exe")).creation_flags(0x0800_0000)
            .raw_arg(format!("-NoProfile -Command \"{}; (Get-Location).Path\"", ps_cd(&ds)))
            .stdin(std::process::Stdio::null()).output().unwrap();
        let _ = fs::remove_dir(&d);
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), ds);
        assert!(!console_dir(Path::new(r"Portable devices\Phone")) && !console_dir(&d.join(super::BIN)));
    }

    #[test]
    fn copy_as_path_quotes_every_selection_and_joins_with_crlf() {
        assert_eq!(path_text(&[]), "");
        assert_eq!(path_text(&[PathBuf::from(r"C:\Users\me\note.txt")]), r#""C:\Users\me\note.txt""#);
        assert_eq!(
            path_text(&[
                PathBuf::from(r"C:\Program Files\WinRust\topbar.exe"),
                PathBuf::from(r"D:\日本語\doc 1.pdf"),
            ]),
            "\"C:\\Program Files\\WinRust\\topbar.exe\"\r\n\"D:\\日本語\\doc 1.pdf\"",
        );
    }

    #[test]
    fn desktop_rows_show_file_names_without_shortcut_extensions() {
        assert_eq!(shown_name(r"C:\Users\Public\Desktop\Steam.lnk", true), "Steam");
        assert_eq!(shown_name("Notes.txt", true), "Notes.txt");
        assert_eq!(shown_name(super::BIN, true), "Корзина");
        assert_eq!(shown_name(r"C:\x\Game.URL", true), "Game");
        assert_eq!(shown_name(r"C:\x\Steam.lnk", false), r"C:\x\Steam.lnk");
    }

    #[test]
    fn folders_first_then_by_the_chosen_column() {
        let mut v = vec![r("b.txt", false, 5, 1), r("A", true, 0, 2), r("a.txt", false, 9, 3)];
        sort_rows(&mut v, 0, true, false);
        assert_eq!(names(&v), ["A", "a.txt", "b.txt"]);
        sort_rows(&mut v, 3, false, false); // biggest first, the folder still on top
        assert_eq!(names(&v), ["A", "a.txt", "b.txt"]);
        sort_rows(&mut v, 1, true, false); // oldest first
        assert_eq!(names(&v), ["A", "b.txt", "a.txt"]);
    }

    #[test]
    fn search_hit_paths_sort_by_file_name() {
        let mut v = vec![r("C:\\z\\b.txt", false, 1, 1), r("D:\\a\\a.txt", false, 1, 1)];
        sort_rows(&mut v, 0, true, false);
        assert_eq!(names(&v), ["D:\\a\\a.txt", "C:\\z\\b.txt"]);
    }

    #[test]
    fn numbers_in_names_sort_by_value_like_explorer() {
        let mut v: Vec<Row> = ["10", "2", "1", "100", "11", "01", "1-10", "1-2", "a10", "a2", "a1", "b", "A", "img10", "img2", "file 10", "file 2", "x.txt", "x (1).txt"].iter().map(|n| r(n, false, 0, 0)).collect();
        sort_rows(&mut v, 0, true, false);
        assert_eq!(names(&v), ["01", "1", "1-2", "1-10", "2", "10", "11", "100", "A", "a1", "a2", "a10", "b", "file 2", "file 10", "img2", "img10", "x (1).txt", "x.txt"]);
        sort_rows(&mut v, 0, false, false); // newest first: the same order reversed
        assert_eq!(names(&v), ["x.txt", "x (1).txt", "img10", "img2", "file 10", "file 2", "b", "a10", "a2", "a1", "A", "100", "11", "10", "2", "1-10", "1-2", "1", "01"]);
    }

    /// `StrCmpLogicalW` answers in a circle for these ("11" < "²" < "9" < "11"): the order depended on where the rows started, or the sort panicked.
    #[test]
    fn names_with_superscript_digits_have_one_order() {
        let all: Vec<String> = (0..40).flat_map(|i| [format!("{i}.txt"), format!("{i} m².txt"), format!("²{i}.txt"), format!("{i}²{}.txt", 40 - i)]).collect();
        let sorted = |by: usize| {
            let mut v: Vec<Row> = (0..all.len()).map(|i| r(&all[(i * by + by) % all.len()], false, 0, 0)).collect();
            sort_rows(&mut v, 0, true, false);
            v.into_iter().map(|r| r.name).collect::<Vec<_>>()
        };
        let one = sorted(1);
        assert_eq!(one.len(), 160);
        for by in [3, 7, 11, 13, 17, 19, 23, 159] { assert_eq!(sorted(by), one); } // none shares a factor with 160: every name once
        let mut v: Vec<Row> = ["zoo", "\u{e9}t\u{e9} 10", "eta", "\u{e9}t\u{e9} 2", ""].iter().map(|n| r(n, false, 0, 0)).collect();
        sort_rows(&mut v, 0, true, false);
        assert_eq!(names(&v), ["", "eta", "\u{e9}t\u{e9} 2", "\u{e9}t\u{e9} 10", "zoo"]);
        let (a, b) = ("a".repeat(5000) + "2", "a".repeat(5000) + "10"); // longer than the first buffer
        assert!(name_key(&a) < name_key(&b) && !name_key(&a).is_empty());
    }

    #[test]
    fn date_groups_follow_the_calendar() {
        // a Wednesday: the week starts on Monday the 14th, the month on the 1st, last month on the 1st before it, the year on Jan 1st
        let c = BucketCtx { today: 1000, off: 0, week_start: 998, last_week_start: 991, month_start: 990, prev_month_start: 965, year_start: 900 };
        assert_eq!([1001, 1000, 999, 998, 995, 997, 991, 990, 989, 965, 964, 900, 899].map(|d| bucket_of_day(d, &c)), [0, 0, 1, 2, 3, 3, 3, 4, 5, 5, 6, 6, 7]);
        // the same bucket on a Monday: Sunday the 6th is already last week, Saturday the 5th and earlier this month
        let monday = BucketCtx { today: 1000, week_start: 1000, last_week_start: 993, ..c };
        assert_eq!(bucket_of_day(998, &monday), 3);
        assert_eq!(bucket_of_day(993, &monday), 3);
        assert_eq!(bucket_of_day(992, &monday), 4);
    }

    #[test]
    fn date_headings_gather_rows_into_their_groups_and_fold_away() {
        bucket_refresh();
        let c = BCTX.get();
        let at = |day: i64| (day * DAY - c.off) as u64; // local midnight of that day, as FILETIME ticks
        let mut v = vec![r("today", false, 0, at(c.today)), r("yesterday", false, 0, at(c.today - 1)), r("old", false, 0, at(c.today - 400))];
        let hidden = insert_headers(&mut v, 0);
        assert_eq!(names(&v), ["?Сегодня", "today", "?Вчера", "yesterday", "?Давно", "old"]);
        assert!(hidden.iter().all(|h| h.is_empty()));
        let mut v = vec![r("a", false, 0, at(c.today)), r("b", false, 0, at(c.today)), r("c", false, 0, at(c.today - 1))];
        let hidden = insert_headers(&mut v, 1); // the Today group starts folded
        assert_eq!(names(&v), ["?Сегодня", "?Вчера", "c"]);
        assert_eq!(names(&hidden[0]), ["a", "b"]);
    }

    #[test]
    fn history_goes_back_and_forward_and_a_new_visit_drops_the_forward_trail() {
        let mut h = Hist::default();
        for p in ["a", "b", "c"] { h.visit(p.into()); }
        assert_eq!(h.back(), Some("b".into()));
        assert_eq!(h.back(), Some("a".into()));
        assert_eq!(h.back(), None);
        assert_eq!(h.forward(), Some("b".into()));
        h.visit("x".into()); // from b: c is no longer ahead
        assert_eq!(h.forward(), None);
        assert_eq!(h.back(), Some("b".into()));
        h.visit("x".into()); h.visit("x".into()); // same folder twice is one step
        assert_eq!(h.v.len(), 3);
    }

    #[test]
    fn type_and_size_read_like_explorers() {
        // the tests run in Russian (lang!() in a test build), like Explorer's own Type column
        assert_eq!(type_text("x", true), "Папка с файлами");
        assert_eq!(type_text("a.txt", false), "Файл TXT");
        assert_eq!(type_text("C:\\d\\b.tar.gz", false), "Файл GZ");
        assert_eq!(type_text(".gitignore", false), "Файл"); // a dot file has no extension
        assert_eq!(type_text("Makefile", false), "Файл");
        assert_eq!(size_text(1), "1 KB");
        assert_eq!(size_text(2048), "2 KB");
        assert_eq!(size_text(5 << 20), "5.0 MB");
        assert_eq!(size_text(3 << 30), "3.00 GB");
    }

    #[test]
    fn dates_are_formatted_and_zero_is_blank() {
        assert_eq!(date_text(0), "");
        let t = date_text(132_000_000_000_000_000); // some day in 2019, local time zone
        assert!(t.len() == 16 && t.starts_with("20"), "{t}");
    }
}

#[cfg(test)]
mod search_tests {
    #[test]
    fn local_search_finds_names_below_the_folder() {
        let d = std::env::temp_dir().join(format!("rx-search-test-{}", std::process::id()));
        std::fs::create_dir_all(d.join(r"sub\deep")).unwrap();
        for f in [r"Report.txt", r"sub\notes.md", r"sub\deep\REPORT-2.pdf"] { std::fs::write(d.join(f), "x").unwrap(); }
        let (rows, cut, flipped) = super::local_search(&d, "report");
        let (wrong, _, was_flipped) = super::local_search(&d, "кузщке"); // "report" typed in the Russian layout
        let mut names: Vec<String> = rows.iter().map(|r| std::path::Path::new(&r.name).file_name().unwrap().to_string_lossy().into_owned()).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(names, ["REPORT-2.pdf", "Report.txt"]); // any case, any depth, absolute paths
        assert!(!cut && !flipped);
        assert!(was_flipped && wrong.len() == 2);
    }

    #[test]
    fn layout_flip_both_ways() {
        assert_eq!(super::flip_layout("сфкпщ"), "cargo");
        assert_eq!(super::flip_layout("ljrevtyns"), "документы");
        assert_eq!(super::flip_layout("Ыфму"), "Save");
    }
}

#[cfg(test)]
mod folder_change_tests {
    #[test]
    fn a_new_file_moves_the_folders_time() {
        let d = std::env::temp_dir().join(format!("winrust-changed-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let before = super::changed_at(&d);
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::write(d.join("new.txt"), "x").unwrap();
        let after = super::changed_at(&d);
        let _ = std::fs::remove_dir_all(&d);
        assert_ne!(before, after);
    }
}
