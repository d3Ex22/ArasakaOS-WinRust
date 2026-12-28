// rust-explorer [path] [--new-window] — file manager window (Explorer replacement).
// Virtual list (LVS_OWNERDATA, only visible rows are asked for text/icon), system icons, tabs,
// IFileOperation (recycle bin / undo / elevation prompts), real shell context menu with submenus, OLE drag and drop.
// Keys: Enter open, Backspace up, F2 rename, Del / Ctrl+D recycle, Ctrl+Z undo, Ctrl+Y redo, Ctrl+C/X/V copy/cut/paste,
// Ctrl+N new folder, Ctrl+T new tab, Ctrl+W close tab/window, Ctrl+Tab / Ctrl+Shift+Tab / Ctrl+1..9 switch tabs, Ctrl+M thumbnails, Ctrl+L/F4 address bar,
// Ctrl+F or "? terms" in the bar = instant search through the rs service, right click / Menu key = shell context menu.
// Look: topbar's palette, painted tabs / toolbar / address pill and status line (src/ui.rs), own title bar (winrust-common's caption) and dark list.
// Clipboard is the system one (Ctrl+C/X/V interoperate with Explorer). Also: Alt+Left/Right back/forward, Alt+Up up,
// Alt+Enter properties, F5 refresh, Ctrl+H hidden files, click a column header to sort, right click on empty space = folder menu,
// middle click on a folder = open it in a new tab. Like Explorer: Ctrl+wheel steps the thumbnail size (below the smallest:
// details), Ctrl+Shift+1..4 / 6 pick a thumbnail size / details (on the desktop: Ctrl+wheel and Ctrl+Shift+2..4 set the icon size).
// F3 search, Alt+D address bar, Shift+drag moves. Drag a tab along the bar to reorder tabs, drag it out of the bar to open that folder in a new window.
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
use std::{cell::RefCell, env, fs, os::windows::fs::MetadataExt, path::{Path, PathBuf}, ptr, sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed}};
use winrust_common::{lang, Lang, t, tf, THIS_PC, is_this_pc_address};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::{ClientToScreen, InvalidateRect, ScreenToClient}, System::LibraryLoader::GetModuleHandleW, UI::{Controls::*, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::{GetCapture, GetFocus, GetKeyState, IsWindowEnabled, ReleaseCapture, SetCapture, SetFocus, VK_ESCAPE, VK_RETURN}, Shell::*, WindowsAndMessaging::*}};
mod everything;
mod handlers;
use handlers::*;
mod zipx; // our own ZIP engine (deflate, inflate, container)
mod jobs; // our own copier, ZIP packer, ZIP/7z unpacker (background, progress in the status line)
mod in_use; mod exact; // exact: files whose name an ordinary path cannot say
mod progress; // the Windows 11 style file-operation dialog: percentage, speed, remaining time, Pause / Resume and Cancel
mod shellwin; // registers the window as a shell window: "Show in folder" from other apps selects the file
mod classic; // the desktop hands Explorer's own folder windows (explorer.exe /select) over to us (#342)
mod menu; // the folder's own menu, painted in our colours
mod preview; // the picture next to the pointer over pictures and videos
mod copy_conflicts;
mod task_dialog; mod checksum; // "SHA-256 checksum" of a file, compared with the one on the clipboard
mod power; // the desktop's Alt+F4: shut down, restart, sleep, sign out
mod arasaka; // the Arasaka shell's palette and typeface: the one place colours and face come from
mod ui; // the look: painted tabs / toolbar / address pill / status line, dark theme
mod pins; mod jump_list; mod labels; // jump_list: the pins in the taskbar's menu (#3238); labels: colour labels of folders, the "Favorites" of the left pane (#2191)
mod explorer_pins; // Windows Explorer's pinned Quick access folders, imported on first run (#1109)
mod recycle; // rust-explorer --bin: the Recycle Bin window (restore, delete, empty) without Explorer
mod desk_arrow; mod desk_icons; // high-DPI shell icons (SHIL_EXTRALARGE / SHIL_JUMBO) and drag ghost bitmaps; also the shortcut arrow
mod desk_alpha; // unified 32-bit ARGB dirty-rect desktop compositor (live wallpapers + static)
mod desk_thumbs; // desktop file thumbnails loaded in the background (#1109)
mod desk_metrics; // icon / cell / label numbers for the desktop size presets (pure, tested without Windows)
mod places;
mod slideshow; // Windows' desktop slideshow, moved on while Explorer is not there to do it (#1934)
mod desktop; mod fences; // desktop fences: resizable panels with sheets, folder mirrors, icon and list views
mod newfile; // "New" submenu: registry ShellNew file types with their icons, plus "New file type…"
mod layouts; // desktop icon history, manual checkpoints and undo restore
mod listing;
mod actions; mod ask_delete; mod icons_only; mod batch_rename; // the question before the Recycle Bin (#1931); Rename: the name box on one item, a window for several
mod undo; // Ctrl+Z / Ctrl+Y: undo and redo file operations made through this window
mod menus;
mod openwith; // "Open with…": Windows' picker, else our own list of the file type's programs (#667)
mod appchooser; // the "Choose an app" window of "Open with…": every app that can open the file, a search field, "Browse…" last
mod drop_effect;
mod startup; mod navigate;
mod rowicons; // the icons of the file list, read in the background
mod details; // the details pane on the right of the list (icon, name, type / size / location / date, Properties)
mod finding;
mod edits;
mod clipboard_file;
mod clipcue; // the cue on files waiting on the clipboard: cut = dimmed icon, copy = outline (#681)
mod bench; // the render bench's snapshots of the window and the bin
mod mount; // disk images mounted without Explorer
mod ns; // shell: and ::{CLSID} addresses, Control Panel pages, without Explorer
mod watch; // the open folder follows its changes (shell notifications; a poll where they cannot be had)
mod share; mod ownstyle; // ownstyle: the file manager's own theme (#1426)
mod thumbq; // which picture is made next: the rows on screen first
mod viewmode; mod compact; // compact (#1786): "Decrease space between items", spacing numbers, pure and tested
mod folder_dates; mod folders; // each folder's sort order, view and how often it is opened
mod wm; mod runtime_guard; // custom: crash breadcrumbs and a message pump that survives GetMessageW errors
use wm::{WM_DESKCHANGED, WM_DESTHUMB, WM_DIRSIZE, WM_GO, WM_JOB, WM_LABEL_FULL, WM_LOOK, WM_NAV, WM_NET, WM_PICTURE, WM_RENAMED, WM_RETRY, WM_SEARCH, WM_SELECT, WM_TAB, WM_TAB_DRAG, WM_TAB_DRAG_LEAVE, WM_TAB_MOVE, WM_THUMB};
use places::*;
use desktop::*;
use listing::*;
use actions::*;
use undo::*;
use menus::*;
use startup::*;
pub(crate) use navigate::*;
use rowicons::*;
use finding::*;
use edits::*;

mod state;
use state::*;
use state::CLR_NONE; // explicit: the UI globals also export a CLR_NONE
/// Wallpaper for the desktop window.
mod wall;
mod wndproc;
use wndproc::proc;
mod main_helpers;
use main_helpers::*;
#[cfg(test)]
mod main_tests;

/// Shell integration through COM (windows crate): file operations, context menu, drag and drop.
mod sh;

/// The desktop's own logic: icons stay where the user puts them (positions saved per name), dropping one onto a folder
/// icon moves it into the folder, and a host window for Wallpaper Engine (it draws behind the icons).
mod desk;

fn main() {
    // an elevated copy asked by mount_open: it attaches the image and ends
    if winrust_common::launch::args().nth(1).as_deref() == Some("--mount") {
        let code = winrust_common::launch::args().nth(2).map_or(ERROR_INVALID_PARAMETER, |p| mount::attach(Path::new(&p)).err().unwrap_or(0));
        std::process::exit(code as i32);
    }
    // the copy gets the user's own environment: under the render bench it would leave the sandbox
    if !winrust_common::bench::on() && winrust_common::launch::drop_admin() {
        return;
    }
    runtime_guard::install();
    if winrust_common::launch::args().nth(1).as_deref() == Some("--settings") {
        return winrust_common::settings::open_and_wait(&winrust_common::launch::args().nth(2).unwrap_or_default());
    }
    // a disk image handed over (RustyFiles' double click, a shortcut): mounted here, not by shell32's verb
    if let Some(img) = winrust_common::launch::args().nth(1).map(PathBuf::from).filter(|p| p.is_file() && mount::kind(p).is_some()) {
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
    let desktop = winrust_common::launch::args().nth(1).as_deref() == Some("--desktop");
    if !desktop && !bin && startup::forward_file_window() { return; }
    let _desktop_guard = if desktop {
        match claim_desktop_instance() {
            Some(g) => Some(g),
            None => return,
        }
    } else {
        None
    };
    let new_window = winrust_common::launch::args().skip(1).any(|arg| arg == "--new-window");
    if !bin && !new_window && !desktop && single_marker().exists() && startup::hand_over_start() { return; }
    sh::init();
    if !bin { pins::import_explorer_once(&pins::known_folders()); }
    unsafe {
        // DPI awareness is declared in the manifest. The screen DPI is just the startup default.
        ui::init_scale();
        ui::gdiplus_start(); ownstyle::load(); icons_only::reload();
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
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(details::proc), hInstance: inst, lpszClassName: w("RxDetails").as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), ..std::mem::zeroed() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: cls.as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), hIcon: LoadIconW(inst, 1 as _), hbrBackground: bg, ..std::mem::zeroed() });
        let browser = if desktop {
            DESKTOP.store(true, Relaxed);
            // the whole screen: it paints the wallpaper too; the icon list sits above the bar (desk_top / desk_bottom)
            // class "Progman" like explorer's desktop, so Wallpaper Engine & co. find it; title "rs-desktop" tells it apart
            // from explorer's ("Program Manager") for rs-shell
            let pm = w("Progman");
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: pm.as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), hIcon: LoadIconW(inst, 1 as _), hbrBackground: bg, ..std::mem::zeroed() });
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(desk::workerw_proc), hInstance: inst, lpszClassName: w("WorkerW").as_ptr(), ..std::mem::zeroed() });
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(desk::defview_proc), hInstance: inst, lpszClassName: w("SHELLDLL_DefView").as_ptr(), ..std::mem::zeroed() });
            let (vx, vy, vw, vh) = virt(); // every monitor: the wallpaper reaches the secondary ones too (#67)
            let d = CreateWindowExW(WS_EX_TOOLWINDOW, pm.as_ptr(), w("rs-desktop").as_ptr(), WS_POPUP, vx, vy, vw, vh, 0 as _, 0 as _, inst, ptr::null());
            SetWindowPos(d, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            ptr::null_mut()
        } else {
            // where it was last closed, maximized again if it was (#71); a first start gets the default size
            let p = winrust_common::place::centered(ui::dp(ui::dims().window[0]), ui::dp(ui::dims().window[1]));
            let win = CreateWindowExW(0, cls.as_ptr(), ptr::null(), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, p.x, p.y, p.w, p.h, 0 as _, 0 as _, inst, ptr::null());
            winrust_common::icons::apply(win, 1);
            if let Some(out) = winrust_common::bench::snapshot_dir() { return bench::shoot(win, &out); }
            ui::show_painted(win, || match saved_place() {
                // the same API that saved it: rcNormalPosition is in work-area coordinates, which CreateWindow does not use
                Some((max, r)) => {
                    let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
                    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
                    wp.showCmd = if max { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL } as u32;
                    wp.rcNormalPosition = r;
                    SetWindowPlacement(win, &wp);
                }
                None => { ShowWindow(win, SW_SHOWNORMAL); }
            });
            // a folder opened from another app came up behind the window in front: Windows refused it the foreground (#272)
            if IsIconic(win) == 0 && GetForegroundWindow() != win { winrust_common::fg::force(win); }
            jump_list::refresh(); win
        };
        let mut msg = std::mem::zeroed();
        while runtime_guard::next_message(&mut msg) {
            let list = ST.with_borrow(|st| st.list);
            // Before translating or dispatching to the focused child: the list, address/search
            // edit and navigation all share the close-tab and reopen-tab shortcuts, but owned dialogs have their own root
            // and bare/Shift-only bindings must not steal typing in text boxes.
            if (msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN)
                && !browser.is_null() && GetAncestor(msg.hwnd, GA_ROOT) == browser && IsWindowEnabled(browser) != 0
            {
                let mods = winrust_common::shortcuts::current_mods();
                if handlers::allow_close_tab_globally(msg.hwnd == list, mods)
                    && winrust_common::shortcuts::get(winrust_common::shortcuts::Action::ExplorerCloseTab).matches(mods, msg.wParam as u32)
                {
                    if msg.lParam & (1 << 30) == 0 { tab_close(browser); }
                    continue;
                }
                if handlers::allow_close_tab_globally(msg.hwnd == list, mods)
                    && winrust_common::shortcuts::get(winrust_common::shortcuts::Action::ExplorerReopenTab).matches(mods, msg.wParam as u32)
                {
                    if msg.lParam & (1 << 30) == 0 { tab_reopen(browser); }
                    continue;
                }
            }
            // F11 (configurable): the whole screen and back, as in Explorer (#779)
            if (msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN)
                && !browser.is_null() && GetAncestor(msg.hwnd, GA_ROOT) == browser
            {
                let mods = winrust_common::shortcuts::current_mods();
                let vk = msg.wParam as u32;
                if winrust_common::shortcuts::get(winrust_common::shortcuts::Action::ExplorerFullscreen).matches(mods, vk)
                    && handlers::allow_fullscreen_key(focus_is_text_input(browser), mods, vk)
                {
                    if msg.lParam & (1 << 30) == 0 {
                        toggle_fullscreen(browser);
                    }
                    continue;
                }
            }
            // ` opens Terminal in the folder shown; WM_CHAR already accounts for Shift and the layout, edit boxes are left alone
            if msg.message == WM_CHAR && msg.wParam == b'`' as usize && !msg.hwnd.is_null() {
                let list = ST.with_borrow(|st| st.list);
                let root = GetAncestor(list, GA_ROOT);
                let dir = cur_dir();
                if (msg.hwnd == list || desk() && msg.hwnd == root) && dir.is_absolute() && !this_pc(&dir) && !sh::is_portable(&dir) {
                    if msg.lParam & (1 << 30) == 0 { open_term(root, &dir); } // once per press
                    continue;
                }
            }
            if msg.message == WM_MOUSEWHEEL && folder_wheel(&msg) { continue; }
            if msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN {
                let mods = winrust_common::shortcuts::current_mods();
                let is_undo = winrust_common::shortcuts::get(winrust_common::shortcuts::Action::ExplorerUndo).matches(mods, msg.wParam as u32);
                let is_redo = winrust_common::shortcuts::get(winrust_common::shortcuts::Action::ExplorerRedo).matches(mods, msg.wParam as u32);
                if is_undo || is_redo {
                    let root = GetAncestor(msg.hwnd, GA_ROOT);
                    let target = if !browser.is_null() { browser } else if desk() { FindWindowW(w("Progman").as_ptr(), w("rs-desktop").as_ptr()) } else { ptr::null_mut() };
                    if !target.is_null() && root == target && IsWindowEnabled(target) != 0 && !focus_is_text_input(target) {
                        if msg.lParam & (1 << 30) == 0 {
                            if is_undo { undo_last(target); } else { redo_last(target); }
                        } // first key-down only; edit boxes keep native text undo/redo
                        continue;
                    }
                }
            }
            if desk() && desk::context_key(&msg) { continue; }
            // Shift+F10 arrives as WM_SYSKEYDOWN, which the list never reports as LVN_KEYDOWN: open the same menu as VK_APPS.
            // Only the list or the window itself: while an edit has focus its own menu must stay untouched (#670).
            if !desk() && (msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN) && msg.wParam == 0x79 /* VK_F10 */
                && msg.lParam & (1 << 30) == 0
            {
                let mods = winrust_common::shortcuts::current_mods();
                let shift_f10_free = !winrust_common::shortcuts::ALL.iter().any(|&a| {
                    a.tool() == winrust_common::shortcuts::Tool::Explorer
                        && winrust_common::shortcuts::get(a).matches(winrust_common::shortcuts::MOD_SHIFT, 0x79)
                });
                let root = GetAncestor(msg.hwnd, GA_ROOT);
                if mods == winrust_common::shortcuts::MOD_SHIFT && shift_f10_free && (msg.hwnd == list || msg.hwnd == root) {
                    keyboard_menu(root, list);
                    continue;
                }
            }
            if (msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN) && msg.hwnd == list {
                let mods = winrust_common::shortcuts::current_mods();
                if handlers::handle_list_key(GetAncestor(msg.hwnd, GA_ROOT), msg.wParam as u32, mods) {
                    continue;
                }
                if msg.message == WM_SYSKEYDOWN && !desk() && msg.wParam == 0x26 {
                    use winrust_common::shortcuts::{ALL, get, Action, Tool, MOD_ALT};
                    let alt_up_free = !ALL.iter().any(|&a| a.tool() == Tool::Explorer && get(a).matches(MOD_ALT, 0x26));
                    if !get(Action::ExplorerParent).is_none() && mods == MOD_ALT && alt_up_free {
                        PostMessageW(GetAncestor(msg.hwnd, GA_ROOT), WM_NAV, 4, 0);
                        continue;
                    }
                }
            } else if msg.message == WM_SYSKEYDOWN && !desk() {
                // Alt+Left / Right / Up / Enter / D arrive as WM_SYSKEYDOWN at the list, which never reports them: handle them here
                use winrust_common::shortcuts::{ALL, current_mods, get, Action, Tool, MOD_ALT};
                let (vk, mods) = (msg.wParam as u32, current_mods());
                let alt_d_free = !ALL.iter().any(|&a| a.tool() == Tool::Explorer && get(a).matches(MOD_ALT, 0x44));
                let alt_up_free = !ALL.iter().any(|&a| a.tool() == Tool::Explorer && get(a).matches(MOD_ALT, 0x26));
                let act = if get(Action::ExplorerBack).matches(mods, vk) {
                    1
                } else if get(Action::ExplorerForward).matches(mods, vk) {
                    2
                } else if get(Action::ExplorerProperties).matches(mods, vk) {
                    3
                } else if vk == 0x26 && mods == MOD_ALT && !get(Action::ExplorerParent).is_none() && alt_up_free {
                    4
                } else if vk == 0x44 && mods == MOD_ALT && alt_d_free {
                    5
                } else {
                    0
                };
                if act != 0 { PostMessageW(GetAncestor(msg.hwnd, GA_ROOT), WM_NAV, act, 0); continue; }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    undo::wait_for_deletes();
}
