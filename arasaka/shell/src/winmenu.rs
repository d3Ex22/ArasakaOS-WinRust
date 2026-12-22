//! The rows Windows and the installed apps add to a right click on the desktop: NVIDIA App, New, Terminal, Git. Their
//! shell extensions are other people's DLLs, so they load into a copy of the shell, `--desktop-menu`, never here. It
//! lists the rows on its output, waits for the one picked on its input, runs it and ends; its input closing without a
//! pick, as when the menu closes or the shell dies, ends it at once.
use crate::{apps, lang};
use std::{
    collections::HashSet,
    ffi::OsString,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{ChildStdin, Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicI32, Ordering::Relaxed},
        mpsc,
    },
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::{
            Com::CoTaskMemFree,
            DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW},
            Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode},
            Ole::OleInitialize,
            Registry::{HKEY, HKEY_CLASSES_ROOT, KEY_READ, RegOpenKeyExW},
            Threading::{GetCurrentProcess, GetCurrentThreadId, TerminateProcess},
        },
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
            Shell::{
                BHID_SFUIObject, CMF_NORMAL, CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX, CSIDL_DESKTOP, DEFCONTEXTMENU, GCS_HELPTEXTW, GCS_VERBW, IContextMenu,
                IContextMenu2, IContextMenu3, IShellItem, SEE_MASK_NOASYNC, SEE_MASK_UNICODE, SHCreateDefaultContextMenu, SHCreateItemFromParsingName, SHCreateThreadRef, SHGetDesktopFolder, SHGetSpecialFolderLocation, SHSetInstanceExplorer, SHSetThreadRef, SIGDN_NORMALDISPLAY,
            },
            WindowsAndMessaging::{
                CreatePopupMenu, CreateWindowExW, DispatchMessageW, GetMenuItemCount, GetMenuItemInfoW, GetMessageW, HMENU, MENUITEMINFOW, MFS_GRAYED, MFT_SEPARATOR, MIIM_FTYPE, MIIM_ID, MIIM_STATE, MIIM_STRING,
                MIIM_SUBMENU, MSG, PostMessageW, PostThreadMessageW, SW_SHOWNORMAL, TranslateMessage, WINDOW_EX_STYLE, WM_APP, WM_INITMENUPOPUP, WM_NULL, WS_POPUP,
            },
        },
    },
    core::{HSTRING, Interface, PCSTR, PCWSTR, PSTR, PWSTR, Result, s, w},
};

/// The argument that runs the helper; `PASTE` after it pastes on the desktop instead of listing.
pub const HELPER_ARG: &str = "--desktop-menu";
const PASTE: &str = "paste";
/// The helper's rows wait in `take`.
pub const WM_WINROWS: u32 = WM_APP + 20;
/// The last line of the list.
const END: &str = "end";
/// An extension that keeps the list longer than this ends the helper: the menu keeps its own rows.
const TIME_LIMIT: Duration = Duration::from_secs(4);
const MOST_ROWS: usize = 96;
const MOST_CHARS: usize = 80;
const MOST_BYTES: u64 = 64 << 10;
const DEEPEST: usize = 3;
const FIRST_ID: u32 = 1;
const LAST_ID: u32 = 0x7FFF;
/// NVIDIA's extension answers Explorer only: its control panel, a Store app, gets its row from us.
const NVIDIA_PANEL: &str = r"shell:AppsFolder\NVIDIACorp.NVIDIAControlPanel_56jybvy8sckqj!NVIDIACorp.NVIDIAControlPanel";
const NVIDIA_ID: u32 = LAST_ID + 1;
/// The menu has these rows of its own.
const OURS: [&str; 3] = ["display", "personalize", "paste"];

/// A row, those of its submenu right after it, one deeper.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Row {
    depth: usize,
    pub off: bool,
    pub label: String,
}

static INBOX: Mutex<Option<Vec<Row>>> = Mutex::new(None);

pub fn take() -> Option<Vec<Row>> {
    INBOX.lock().unwrap().take()
}

/// The rows right under `parent`, the menu's own without one.
pub fn under(rows: &[Row], parent: Option<usize>) -> Vec<usize> {
    let (from, depth) = parent.map_or((0, 0), |p| (p + 1, rows[p].depth + 1));
    (from..rows.len()).take_while(|&i| rows[i].depth >= depth).filter(|&i| rows[i].depth == depth).collect()
}

/// `rows` from the one at `from`, no more than `room`: and where the rest starts, its row counted in `room`.
pub fn page(rows: &[usize], from: usize, room: usize) -> (&[usize], Option<usize>) {
    let left = &rows[from.min(rows.len())..];
    if left.len() <= room {
        return (left, None);
    }
    let shown = room.saturating_sub(1).max(1);
    (&left[..shown], Some(from + shown))
}

/// The helper of an open menu: dropped, it ends.
pub struct Helper(ChildStdin);

impl Helper {
    pub fn start(host: HWND) -> Option<Self> {
        let mut child = command()?.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().ok()?;
        let (input, output, host) = (child.stdin.take()?, child.stdout.take()?, host.0 as isize);
        std::thread::spawn(move || {
            if let Some(rows) = parse(BufReader::new(output.take(MOST_BYTES))) {
                *INBOX.lock().unwrap() = Some(rows);
                let _ = unsafe { PostMessageW(Some(HWND(host as *mut _)), WM_WINROWS, WPARAM(0), LPARAM(0)) };
            }
        });
        Some(Self(input))
    }

    /// Runs row `i` of `rows`, once the helper has its list if it is still reading.
    pub fn run(mut self, rows: &[Row], i: usize) {
        apps::let_forward();
        let _ = self.0.write_all(line(i, &rows[i]).as_bytes());
    }
}

fn command() -> Option<Command> {
    let mut c = Command::new(std::env::current_exe().ok()?);
    c.arg(HELPER_ARG).stderr(Stdio::null());
    Some(c)
}

/// The clipboard holds something a folder takes.
pub fn can_paste() -> bool {
    [w!("Shell IDList Array"), w!("FileNameW"), w!("FileGroupDescriptorW")].into_iter().any(|f| unsafe { IsClipboardFormatAvailable(RegisterClipboardFormatW(f)) }.is_ok())
}

pub fn paste() {
    apps::let_forward();
    if let Some(mut c) = command() {
        let _ = c.arg(PASTE).stdin(Stdio::null()).stdout(Stdio::null()).spawn();
    }
}

/// A row as the two sides write it, `n` its depth in the list and its place in a pick.
fn line(n: usize, row: &Row) -> String {
    format!("{n}\t{}\t{}\n", row.off as u8, row.label)
}

fn read_line(line: &str) -> Option<(usize, bool, String)> {
    let mut parts = line.splitn(3, '\t');
    let (n, off, label) = (parts.next()?.parse().ok()?, parts.next()? != "0", tidy(parts.next()?));
    (!label.is_empty()).then_some((n, off, label))
}

/// The list, none if it was cut short; what an extension writes on the same output is skipped.
fn parse(list: impl BufRead) -> Option<Vec<Row>> {
    let mut rows: Vec<Row> = Vec::new();
    for bytes in list.split(b'\n') {
        let bytes = bytes.ok()?;
        let text = String::from_utf8_lossy(&bytes);
        if text == END {
            return Some(rows);
        }
        let deepest = rows.last().map_or(0, |r| r.depth + 1).min(DEEPEST);
        if let Some((depth, off, label)) = read_line(&text).filter(|r| r.0 <= deepest && rows.len() < MOST_ROWS) {
            rows.push(Row { depth, off, label });
        }
    }
    None
}

/// The row picked: the menu may have shown the list of the time before.
fn find(rows: &[Row], pick: &str) -> Option<usize> {
    let (i, _, label) = read_line(pick.trim_end_matches('\n'))?;
    let is = |r: &Row| r.label == label && !r.off;
    if rows.get(i).is_some_and(is) { Some(i) } else { rows.iter().position(is) }
}

fn tidy(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(MOST_CHARS).collect::<String>().trim().to_string()
}

/// A menu's text without its accelerator and its shortcut.
fn label(text: &str) -> String {
    tidy(&lang::plain(text.split('\t').next().unwrap_or_default()))
}

fn text_of(buf: &[u16]) -> String {
    String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())])
}

/// The helper: other people's code runs from here on, and no way out waits for it.
pub fn helper() -> Result<()> {
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // the first message read ends the pointer's "starting" wheel
        let thread = GetCurrentThreadId();
        PostThreadMessageW(thread, WM_NULL, WPARAM(0), LPARAM(0))?;
        pump();
        OleInitialize(None)?;
        let owner = CreateWindowExW(WINDOW_EX_STYLE(0), w!("Static"), None, WS_POPUP, 0, 0, 0, 0, None, None, None, None)?;
        if std::env::args().any(|a| a == PASTE) {
            let _ = run_and_show(None, || paste_here(owner));
        } else {
            let _ = serve(owner, thread);
        }
    }
    quit()
}

fn quit() -> ! {
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
    std::process::exit(0)
}

unsafe fn pump() {
    unsafe {
        let mut msg = MSG::default();
        if GetMessageW(&mut msg, None, 0, 0).0 <= 0 {
            quit();
        }
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

unsafe fn serve(owner: HWND, thread: u32) -> Result<()> {
    static LISTED: AtomicBool = AtomicBool::new(false);
    let (tell, picked) = mpsc::channel();
    std::thread::spawn(move || {
        let mut pick = String::new();
        if !std::io::stdin().lock().read_line(&mut pick).is_ok_and(|n| n > 0) || tell.send(pick).is_err() {
            quit();
        }
        let _ = unsafe { PostThreadMessageW(thread, WM_NULL, WPARAM(0), LPARAM(0)) };
    });
    std::thread::spawn(|| {
        std::thread::sleep(TIME_LIMIT);
        if !LISTED.load(Relaxed) {
            quit();
        }
    });
    unsafe {
        let menu = desktop_menu(owner)?;
        let popup = CreatePopupMenu()?;
        menu.QueryContextMenu(popup, 0, FIRST_ID, LAST_ID, CMF_NORMAL).ok()?;
        let (mut rows, mut ids) = (Vec::new(), Vec::new());
        if let Some(label) = app_name(NVIDIA_PANEL) {
            rows.push(Row { depth: 0, off: false, label });
            ids.push(NVIDIA_ID);
        }
        walk(&menu, popup, 0, &mut rows, &mut ids);
        LISTED.store(true, Relaxed);
        let list: String = rows.iter().map(|r| line(r.depth, r)).chain([format!("{END}\n")]).collect();
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(list.as_bytes()).and_then(|_| out.flush());
        drop(out);
        let pick = loop {
            if let Ok(p) = picked.try_recv() {
                break p;
            }
            pump();
        };
        let Some(id) = find(&rows, &pick).map(|i| ids[i]).filter(|&id| id >= FIRST_ID) else { return Ok(()) };
        if id == NVIDIA_ID {
            apps::launch_now(NVIDIA_PANEL);
            return Ok(());
        }
        let verb = said(&menu, id, GCS_VERBW);
        run_and_show(verb, || invoke(&menu, owner, PCSTR((id - FIRST_ID) as usize as *const u8), PCWSTR((id - FIRST_ID) as usize as *const u16)))
    }
}

/// The name of a Store app, none when it is not installed.
fn app_name(target: &str) -> Option<String> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(target), None).ok()?;
        let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let label = name.to_string().ok().map(|n| tidy(&n));
        CoTaskMemFree(Some(name.0 as *const _));
        label.filter(|l| !l.is_empty())
    }
}

/// The menu of the desktop's background. Asking the desktop's folder for it leaves out some apps' rows from one time to
/// the next without Explorer; built from the two keys the rows are registered in, it has them all.
unsafe fn desktop_menu(owner: HWND) -> Result<IContextMenu> {
    unsafe {
        let mut keys = Vec::new();
        for name in [w!("DesktopBackground"), w!(r"Directory\Background")] {
            let mut key = HKEY::default();
            if RegOpenKeyExW(HKEY_CLASSES_ROOT, name, None, KEY_READ, &mut key).is_ok() {
                keys.push(key);
            }
        }
        let folder = SHGetSpecialFolderLocation(None, CSIDL_DESKTOP as i32)?;
        let mut of = DEFCONTEXTMENU { hwnd: owner, pidlFolder: folder, psf: std::mem::ManuallyDrop::new(Some(SHGetDesktopFolder()?)), cKeys: keys.len() as u32, aKeys: keys.as_ptr(), ..Default::default() };
        let menu = SHCreateDefaultContextMenu(&of);
        std::mem::ManuallyDrop::drop(&mut of.psf);
        CoTaskMemFree(Some(folder as *const _));
        menu
    }
}

/// Adds the rows of `popup` and their submenus, with each one's command, 0 for a submenu.
unsafe fn walk(menu: &IContextMenu, popup: HMENU, depth: usize, rows: &mut Vec<Row>, ids: &mut Vec<u32>) {
    for i in 0..unsafe { GetMenuItemCount(Some(popup)) }.max(0) {
        let mut buf = [0u16; 256];
        let mut item = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING,
            dwTypeData: PWSTR(buf.as_mut_ptr()),
            cch: buf.len() as u32,
            ..Default::default()
        };
        if unsafe { GetMenuItemInfoW(popup, i as u32, true, &mut item) }.is_err() || item.fType.contains(MFT_SEPARATOR) || rows.len() >= MOST_ROWS {
            continue;
        }
        let nested = !item.hSubMenu.is_invalid();
        let command = !nested && (FIRST_ID..=LAST_ID).contains(&item.wID);
        if command && unsafe { said(menu, item.wID, GCS_VERBW) }.is_some_and(|v| OURS.iter().any(|o| v.eq_ignore_ascii_case(o))) {
            continue;
        }
        // a row its extension draws itself has no text: its description stands in
        let label = Some(label(&text_of(&buf))).filter(|l| !l.is_empty()).or_else(|| command.then(|| unsafe { said(menu, item.wID, GCS_HELPTEXTW) }).flatten().map(|t| label(&t)));
        let Some(label) = label.filter(|l| !l.is_empty() && (nested || command)) else { continue };
        rows.push(Row { depth, off: item.fState.0 & MFS_GRAYED.0 != 0, label });
        ids.push(if nested { 0 } else { item.wID });
        if nested {
            let own = rows.len();
            if depth < DEEPEST {
                unsafe {
                    fill(menu, item.hSubMenu, i);
                    walk(menu, item.hSubMenu, depth + 1, rows, ids);
                }
            }
            if rows.len() == own {
                rows.pop();
                ids.pop();
            }
        }
    }
}

/// Has a submenu's extension fill it, as it does when one opens.
unsafe fn fill(menu: &IContextMenu, popup: HMENU, at: i32) {
    let (w, l) = (WPARAM(popup.0 as usize), LPARAM(at as isize));
    unsafe {
        if let Ok(m) = menu.cast::<IContextMenu3>() {
            let _ = m.HandleMenuMsg2(WM_INITMENUPOPUP, w, l, None);
        } else if let Ok(m) = menu.cast::<IContextMenu2>() {
            let _ = m.HandleMenuMsg(WM_INITMENUPOPUP, w, l);
        }
    }
}

/// What the menu says of command `id`: its verb or its description.
unsafe fn said(menu: &IContextMenu, id: u32, what: u32) -> Option<String> {
    let mut buf = [0u16; 256];
    unsafe { menu.GetCommandString((id - FIRST_ID) as usize, what, None, PSTR(buf.as_mut_ptr().cast()), buf.len() as u32 - 1) }.ok()?;
    Some(text_of(&buf)).filter(|t| !t.is_empty())
}

unsafe fn invoke(menu: &IContextMenu, owner: HWND, verb: PCSTR, wide: PCWSTR) -> Result<()> {
    apps::let_forward();
    let ci = CMINVOKECOMMANDINFOEX {
        cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
        fMask: SEE_MASK_UNICODE | SEE_MASK_NOASYNC,
        hwnd: owner,
        lpVerb: verb,
        lpVerbW: wide,
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { menu.InvokeCommand(&ci as *const _ as *const CMINVOKECOMMANDINFO) }
}

unsafe fn paste_here(owner: HWND) -> Result<()> {
    unsafe {
        let folder: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(desktop().as_path()), None)?;
        let menu: IContextMenu = folder.BindToHandler(None, &BHID_SFUIObject)?;
        menu.QueryContextMenu(CreatePopupMenu()?, 0, FIRST_ID, LAST_ID, CMF_NORMAL).ok()?;
        invoke(&menu, owner, s!("paste"), w!("paste"))
    }
}

/// Runs a command to its end, the threads it leaves behind included, then shows what it made on the desktop in the file
/// manager: the desktop itself draws no files. A new shortcut is still being filled in by its wizard.
unsafe fn run_and_show(verb: Option<String>, command: impl FnOnce() -> Result<()>) -> Result<()> {
    static THREADS: AtomicI32 = AtomicI32::new(0);
    let (dir, before) = (desktop(), names(&desktop()));
    unsafe {
        let mut held = None;
        SHCreateThreadRef(THREADS.as_ptr(), &mut held)?;
        SHSetThreadRef(held.as_ref())?;
        SHSetInstanceExplorer(held.as_ref());
        command()?;
        drop(held);
        while THREADS.load(Relaxed) > 0 {
            pump();
        }
    }
    if !verb.is_some_and(|v| v.eq_ignore_ascii_case("newlink"))
        && let Some(new) = names(&dir).difference(&before).next()
    {
        winrust_common::reveal(&dir.join(new).to_string_lossy());
    }
    Ok(())
}

fn desktop() -> std::path::PathBuf {
    winrust_common::groups::desktops().0
}

fn names(dir: &Path) -> HashSet<OsString> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(depth: usize, label: &str) -> Row {
        Row { depth, off: false, label: label.into() }
    }

    fn list() -> Vec<Row> {
        vec![row(0, "NVIDIA App"), row(0, "New"), row(1, "Folder"), row(1, "More"), row(2, "Text"), row(0, "Terminal")]
    }

    #[test]
    fn a_list_reads_back_as_written() {
        let mut rows = list();
        rows[2].off = true;
        let text: String = rows.iter().map(|r| line(r.depth, r)).chain(["end\n".into()]).collect();
        assert_eq!(parse(text.as_bytes()), Some(rows));
    }

    #[test]
    fn a_list_cut_short_is_none_and_noise_is_skipped() {
        assert_eq!(parse(&b"0\t0\tNew\n"[..]), None);
        assert_eq!(parse(&b""[..]), None);
        let noisy = b"loading\n0\t0\tNew\n9\t0\tToo deep\n1\t0\t\x07\n1\t0\t\xFFolder\nend\nafter\n";
        assert_eq!(parse(&noisy[..]), Some(vec![row(0, "New"), row(1, "\u{FFFD}older")]));
    }

    #[test]
    fn a_list_is_bounded() {
        let text = format!("{}end\n", format!("0\t0\t{}\n", "x".repeat(500)).repeat(500));
        let rows = parse(text.as_bytes()).unwrap();
        assert_eq!((rows.len(), rows[0].label.len()), (MOST_ROWS, MOST_CHARS));
    }

    #[test]
    fn labels_lose_accelerators_shortcuts_and_controls() {
        assert_eq!(label("Open Git Ba&sh here"), "Open Git Bash here");
        assert_eq!(label("&Paste\tCtrl+V"), "Paste");
        assert_eq!(label(" R&&D\u{1}\n"), "R&D");
        assert_eq!(label("\t"), "");
    }

    #[test]
    fn a_submenu_holds_the_rows_right_under_it() {
        let rows = list();
        assert_eq!(under(&rows, None), [0, 1, 5]);
        assert_eq!(under(&rows, Some(1)), [2, 3]);
        assert_eq!(under(&rows, Some(3)), [4]);
        assert!(under(&rows, Some(0)).is_empty() && under(&rows, Some(5)).is_empty() && under(&[], None).is_empty());
    }

    #[test]
    fn a_pick_from_an_older_list_is_found_by_its_label() {
        let (rows, pick) = (list(), |i, r: &Row| line(i, r));
        assert_eq!(find(&rows, &pick(5, &rows[5])), Some(5));
        assert_eq!(find(&rows, &pick(1, &rows[5])), Some(5));
        assert_eq!(find(&rows, &pick(0, &row(0, "Gone"))), None);
        assert_eq!(find(&rows, "junk"), None);
        let mut off = list();
        off[5].off = true;
        assert_eq!(find(&off, &pick(5, &rows[5])), None);
    }

    #[test]
    fn a_menu_taller_than_the_screen_goes_on_in_pages() {
        let rows: Vec<usize> = (0..10).collect();
        assert_eq!(page(&rows, 0, 10), (&rows[..], None));
        assert_eq!(page(&rows, 0, 4), (&rows[..3], Some(3)));
        assert_eq!(page(&rows, 3, 4), (&rows[3..6], Some(6)));
        assert_eq!(page(&rows, 6, 4), (&rows[6..], None));
        assert_eq!(page(&rows, 0, 0), (&rows[..1], Some(1)));
        assert_eq!(page(&[], 0, 4), (&[][..], None));
    }
}
