//! The window module's loader.
//!   arasaka-inject --watch     elevated, from the arasaka-winfx task, until the shell sets the stop event: loads the
//!                              module, elevated programs included, into each program the user starts from a shell
//!                              and into each one that shows a captioned window, when `games::Filter::leave_start`
//!                              and `leave_ancestry` let it have it
//!   arasaka-inject32 --load N  loads the 32-bit module into process N (the 64-bit loader cannot)
//! Both run from ArasakaOS's folder in Program Files and refuse any other.
#![windows_subsystem = "windows"]
use arasaka_winfx::{
    LOADED_PREFIX, STOP_EVENT, WATCHER,
    games::{self, Ancestor, Filter, Leave},
    inject, trust, wide,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::mpsc,
    time::{Duration, Instant},
};
use windows_sys::{
    Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation},
    Win32::{
        Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER, ERROR_MORE_DATA, FILETIME, GetLastError, HANDLE, STILL_ACTIVE, HWND, INVALID_HANDLE_VALUE, LPARAM, UNICODE_STRING, WAIT_OBJECT_0},
        UI::{
            Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
            WindowsAndMessaging::{
                CHILDID_SELF, DispatchMessageW, EVENT_OBJECT_SHOW, EnumWindows, GA_PARENT, GWL_EXSTYLE, GWL_STYLE, GetAncestor, GetDesktopWindow, GetWindowLongPtrW, GetWindowThreadProcessId, IsWindowVisible, MSG,
                MsgWaitForMultipleObjects, OBJID_WINDOW, PM_REMOVE, PeekMessageW, QS_ALLINPUT, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WS_CAPTION, WS_CHILD, WS_EX_TOOLWINDOW,
            },
        },
        Storage::{
            FileSystem::{GetLogicalDrives, QueryDosDeviceW, SYNCHRONIZE},
            Packaging::Appx::GetPackageFullName,
        },
        System::{
            Registry::{HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegEnumValueW, RegSetValueExW},
            RemoteDesktop::ProcessIdToSessionId,
        },
        Security::{EqualSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser},
        System::{
            Diagnostics::{Etw::*, ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS}},
            Threading::{
                CreateMutexW, GetCurrentProcess, GetCurrentProcessId, GetExitCodeProcess, GetProcessTimes, INFINITE, OpenEventW, OpenMutexW, OpenProcess, OpenProcessToken, PROCESS_CREATE_THREAD, PROCESS_NAME_WIN32, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
                PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE, QueryFullProcessImageNameW,
            },
        },
    },
    core::GUID,
};

/// Microsoft-Windows-Kernel-Process: its ProcessStart event, id 1, under the process keyword.
const KERNEL_PROCESS: GUID = GUID::from_u128(0x22fb2cd6_0e7b_422b_a0c7_2fad1fd0e716);
const PROCESS_START: u16 = 1;
const KEYWORD_PROCESS: u64 = 0x10;
const SESSION: &str = "ArasakaOS-WinFx";
/// Kilobytes per buffer, and how many: small, so the events are handed over quickly, and enough for a burst of starts.
const BUFFER_KB: u32 = 4;
const BUFFERS: u32 = 16;
/// How long the starts of a process and of its parents may take to arrive: the session flushes each second.
const SETTLE: Duration = Duration::from_secs(2);
const LOAD_RIGHTS: u32 = PROCESS_CREATE_THREAD | PROCESS_VM_OPERATION | PROCESS_VM_WRITE | PROCESS_VM_READ | PROCESS_QUERY_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE;

fn main() {
    let Some(dir) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.to_path_buf())).filter(|d| trust::admin_only(d)) else { std::process::exit(2) };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--load", pid] => pid.parse().ok().map_or(2, |pid| load_one(&dir, pid)),
        ["--watch"] => watch(dir),
        _ => 2,
    };
    std::process::exit(code);
}

fn load_one(dir: &Path, pid: u32) -> i32 {
    unsafe {
        let p = OpenProcess(LOAD_RIGHTS, 0, pid);
        if p.is_null() {
            return 1;
        }
        let r = inject::load(dir, p, pid);
        CloseHandle(p);
        r.is_err() as i32
    }
}

/// The user this watcher runs as, elevated or not: only their programs get the module.
struct Me(Vec<u8>);

fn token_user(process: HANDLE) -> Option<Vec<u8>> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut buf = vec![0u8; 256];
        let mut len = 0;
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), buf.len() as u32, &mut len) != 0;
        CloseHandle(token);
        ok.then_some(buf)
    }
}

impl Me {
    fn owns(&self, process: HANDLE) -> bool {
        token_user(process).is_some_and(|other| unsafe { EqualSid((*(self.0.as_ptr() as *const TOKEN_USER)).User.Sid, (*(other.as_ptr() as *const TOKEN_USER)).User.Sid) != 0 })
    }
}

fn image(process: HANDLE) -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    (unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) } != 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
}

fn loaded(pid: u32) -> bool {
    let m = unsafe { OpenMutexW(SYNCHRONIZE, 0, wide(&format!("{LOADED_PREFIX}{pid}")).as_ptr()) };
    !m.is_null() && unsafe { CloseHandle(m) } != 0
}

/// The command line `p` was started with; `None` when it cannot be read.
fn command_line(p: HANDLE) -> Option<String> {
    const LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
    let mut buf = vec![0u64; 512];
    loop {
        let mut len = 0;
        let st = unsafe { NtQueryInformationProcess(p, ProcessCommandLineInformation, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut len) };
        if st == LENGTH_MISMATCH && (len as usize) > buf.len() * 8 {
            buf = vec![0u64; (len as usize).div_ceil(8)];
            continue;
        }
        if st < 0 {
            return None;
        }
        let s = unsafe { &*(buf.as_ptr() as *const UNICODE_STRING) };
        return Some(if s.Buffer.is_null() { String::new() } else { String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(s.Buffer, s.Length as usize / 2) }) });
    }
}

/// Whether `p` runs as a packaged app: it has a package's identity.
fn packaged(p: HANDLE) -> bool {
    let mut len = 0;
    unsafe { GetPackageFullName(p, &mut len, null_mut()) == ERROR_INSUFFICIENT_BUFFER }
}

fn created(p: HANDLE) -> u64 {
    let mut t = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let [c, e, k, u] = &mut t;
    unsafe { GetProcessTimes(p, c, e, k, u) };
    u64::from(c.dwHighDateTime) << 32 | u64::from(c.dwLowDateTime)
}

/// Each running process's parent.
fn parents() -> HashMap<u32, u32> {
    let mut out = HashMap::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..std::mem::zeroed() };
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok {
            out.insert(e.th32ProcessID, e.th32ParentProcessID);
            ok = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    out
}

/// How far up the chain of parents a program is judged.
const GENERATIONS: usize = 8;

/// What the watcher knows of a process it judged or saw start.
#[derive(PartialEq)]
struct Known {
    born: u64,
    parent: u32,
    /// Its exe's file name.
    name: String,
    /// Left alone as a store, a launcher, a game, what one of them or an unknown process started, or not judged: so is
    /// all it starts.
    refused: bool,
}

/// What the watcher knows of the processes it judged or saw start, by id. A launcher that exits once its game runs
/// leaves no parent to judge the game by: what it was is kept while what it started runs, and outlives the watcher in
/// `Store`.
#[derive(Default)]
struct Verdicts {
    known: HashMap<u32, Known>,
    store: Option<Store>,
}

impl Verdicts {
    /// With what `store` kept, forgetting those of processes no longer running nor started by one in `parents`, and
    /// what was let through of the processes gone: their ids may since have been taken by processes never seen.
    fn new(store: Option<Store>, parents: &HashMap<u32, u32>) -> Self {
        let mut known = store.as_ref().map(Store::load).unwrap_or_default();
        if !parents.is_empty() {
            known.retain(|id, k| {
                let keep = k.refused || parents.contains_key(id);
                if !keep && let Some(store) = &store {
                    store.remove(*id);
                }
                keep
            });
        }
        let mut v = Self { known, store };
        v.prune(parents);
        v
    }

    /// Keeps what is known of `pid`, forgetting the processes that neither run in `parents` nor started one running,
    /// directly or through others gone.
    fn keep(&mut self, pid: u32, k: Known, parents: &HashMap<u32, u32>) {
        self.prune(parents);
        if let Some(store) = &self.store
            && self.known.get(&pid) != Some(&k)
        {
            store.put(pid, &k);
        }
        self.known.insert(pid, k);
    }

    fn prune(&mut self, parents: &HashMap<u32, u32>) {
        // no snapshot of the processes says nothing of which are gone
        if parents.is_empty() {
            return;
        }
        // walked apart from the running ids: one taken since by a process not kept still leads to the chain it held
        let mut walked = HashSet::new();
        for &first in parents.values() {
            let mut up = first;
            while walked.insert(up) {
                match self.known.get(&up) {
                    Some(k) => up = k.parent,
                    None => break,
                }
            }
        }
        let Self { known, store } = self;
        known.retain(|id, _| {
            let keep = parents.contains_key(id) || walked.contains(id);
            if !keep && let Some(store) = store {
                store.remove(*id);
            }
            keep
        });
    }

    /// Keeps what the start of `pid` tells, unless it was judged. One gone is known by its name, refused when `left`, as
    /// `gone_refused` tells; one still running that could not be judged, or a service's, is refused, so that nothing
    /// older kept under its id stands for it.
    fn started(&mut self, pid: u32, s: &Start, gone: bool, left: bool, parents: &HashMap<u32, u32>) {
        if self.knows(pid, s.born) {
            return;
        }
        let name = file_name(&s.image);
        let refused = !gone || left || s.session == 0;
        self.keep(pid, Known { born: s.born, parent: s.parent, name, refused }, parents);
    }

    /// Whether `pid`, created at `born`, was judged or seen to start.
    fn knows(&self, pid: u32, born: u64) -> bool {
        self.known.get(&pid).is_some_and(|k| k.born == born)
    }

    /// Whether `pid`, created at `born`, was refused.
    fn refused(&self, pid: u32, born: u64) -> bool {
        self.known.get(&pid).is_some_and(|k| k.born == born && k.refused)
    }

    /// The process gone that held `pid`, when it may have started one created at `born`.
    fn gone(&self, pid: u32, born: u64) -> Option<&Known> {
        self.known.get(&pid).filter(|k| k.born <= born)
    }
}

/// Where the verdicts are kept for the watchers to come: a key only administrators write, gone when the system restarts
/// as the process ids it holds do. One value per process: its id, then its creation time and name, and for one not
/// refused `|` and its parent, a character no file name holds.
struct Store(HKEY);

const STORE: &str = r"SOFTWARE\ArasakaOS-WinFx";

impl Drop for Store {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

impl Store {
    fn open(root: HKEY, path: &str) -> Option<Self> {
        let mut key = null_mut();
        let r = unsafe { RegCreateKeyExW(root, wide(path).as_ptr(), 0, null(), REG_OPTION_VOLATILE, KEY_QUERY_VALUE | KEY_SET_VALUE, null(), &mut key, null_mut()) };
        (r == 0).then_some(Self(key))
    }

    fn load(&self) -> HashMap<u32, Known> {
        let mut out = HashMap::new();
        for i in 0.. {
            let (mut name, mut data) = ([0u16; 16], [0u16; 300]);
            let (mut name_len, mut data_len, mut kind) = (name.len() as u32, (data.len() * 2) as u32, 0);
            match unsafe { RegEnumValueW(self.0, i, name.as_mut_ptr(), &mut name_len, null(), &mut kind, data.as_mut_ptr().cast(), &mut data_len) } {
                0 => {}
                ERROR_MORE_DATA => continue,
                _ => break,
            }
            let text = String::from_utf16_lossy(&data[..(data_len as usize / 2).min(data.len())]);
            let pid = String::from_utf16_lossy(&name[..(name_len as usize).min(name.len())]).parse().ok();
            let entry = text.trim_end_matches('\0').split_once(' ').and_then(|(born, rest)| {
                let (name, parent) = match rest.split_once('|') {
                    Some((name, parent)) => (name, Some(parent.parse().ok()?)),
                    None => (rest, None),
                };
                Some(Known { born: born.parse().ok()?, parent: parent.unwrap_or(0), name: name.to_owned(), refused: parent.is_none() })
            });
            if let (REG_SZ, Some(pid), Some(k)) = (kind, pid, entry) {
                out.insert(pid, k);
            }
        }
        out
    }

    fn put(&self, pid: u32, k: &Known) {
        let data = wide(&if k.refused { format!("{} {}", k.born, k.name) } else { format!("{} {}|{}", k.born, k.name, k.parent) });
        unsafe { RegSetValueExW(self.0, wide(&pid.to_string()).as_ptr(), 0, REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32) };
    }

    fn remove(&self, pid: u32) {
        unsafe { RegDeleteValueW(self.0, wide(&pid.to_string()).as_ptr()) };
    }
}

/// What runs as process `id`: its exe, when it was created, whether it runs in the services' session and whether as a
/// packaged app.
fn running(id: u32) -> Option<(PathBuf, u64, bool, bool)> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if p.is_null() {
            return None;
        }
        let (exe, when, ended, app) = (image(p), created(p), exited(p), packaged(p));
        CloseHandle(p);
        if ended {
            return None;
        }
        let mut session = u32::MAX;
        ProcessIdToSessionId(id, &mut session);
        Some((exe?, when, session == 0, app))
    }
}

/// Whether `p` has exited, its object only held open.
fn exited(p: HANDLE) -> bool {
    let mut code = 0;
    unsafe { GetExitCodeProcess(p, &mut code) != 0 && code != STILL_ACTIVE as u32 }
}

/// The processes that started `pid`, created at `born`, its parent first, as `running` finds them or as known when
/// gone: a parent id taken since by a younger process is the one gone. A parent gone that was never judged ends the
/// chain as refused, since nothing tells what it was. At most `generations` of them.
fn ancestors(mut pid: u32, mut born: u64, parents: &HashMap<u32, u32>, verdicts: &Verdicts, running: impl Fn(u32) -> Option<(PathBuf, u64, bool, bool)>, generations: usize) -> Vec<Ancestor> {
    let mut out = Vec::new();
    let mut up = parents.get(&pid).copied();
    while out.len() < generations {
        let Some(id) = up else {
            out.push(Ancestor { exe: PathBuf::new(), services: false, packaged: false, refused: true });
            break;
        };
        if id == 0 || id == pid {
            break;
        }
        if let Some((exe, when, services, packaged)) = running(id).filter(|r| r.1 <= born) {
            let refused = verdicts.refused(id, when);
            out.push(Ancestor { exe, services, packaged, refused });
            if refused {
                break;
            }
            (pid, born, up) = (id, when, parents.get(&id).copied());
            continue;
        }
        let Some(k) = verdicts.gone(id, born) else {
            out.push(Ancestor { exe: PathBuf::new(), services: false, packaged: false, refused: true });
            break;
        };
        out.push(Ancestor { exe: PathBuf::from(&k.name), services: false, packaged: false, refused: k.refused });
        if k.refused {
            break;
        }
        (pid, born, up) = (id, k.born, Some(k.parent));
    }
    out
}

/// What the ProcessStart event tells of a process.
struct Start {
    born: u64,
    parent: u32,
    session: u32,
    /// Its exe, as the kernel names it.
    image: String,
}

/// Why a process is looked at.
enum Seen {
    Started(Start),
    Window,
    /// A window held until the starts around it were judged, of the process created at this time.
    Held(u64),
}

/// The process id and the start a ProcessStart event of `version` carries in `data`. Version 3 added
/// sequence numbers after both ids, and the token's elevation and mandatory label, a SID, before the image name.
fn start_event(version: u8, data: &[u8]) -> Option<(u32, Start)> {
    let u32_at = |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?));
    let u64_at = |at: usize| Some(u64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?));
    let (born, parent, session, image) = match version {
        0 => (4, 12, 16, 20),
        1 | 2 => (4, 12, 16, 24),
        _ => {
            const LABEL: usize = 48;
            // revision 1, then the count of 4-byte sub-authorities after the 8-byte head
            let (revision, subs) = (*data.get(LABEL)?, *data.get(LABEL + 1)? as usize);
            (revision == 1).then_some(())?;
            (12, 20, 32, LABEL + 8 + 4 * subs)
        }
    };
    let name: Vec<u16> = data.get(image..)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    Some((u32_at(0)?, Start { born: u64_at(born)?, parent: u32_at(parent)?, session: u32_at(session)?, image: String::from_utf16_lossy(&name) }))
}

/// The file name of an exe path, as the kernel or Win32 writes it.
fn file_name(path: &str) -> String {
    path.rsplit('\\').next().unwrap_or_default().to_owned()
}

/// The parents `all` with what a start `seen` of `pid` tells: a process started a moment ago may be missing from them, and
/// one gone since may have left its id to another.
fn with_start(mut all: HashMap<u32, u32>, pid: u32, seen: &Seen) -> HashMap<u32, u32> {
    if let Seen::Started(s) = seen {
        all.insert(pid, s.parent);
    }
    all
}

/// What the watcher judges with.
struct Watch<'a> {
    dir: &'a Path,
    me: &'a Me,
    filter: Filter,
    verdicts: Verdicts,
    windir: PathBuf,
}

/// Whether the process open, created at `born`, is the one `seen`: a start or a held window may come late, its id
/// taken since by another process.
fn same(seen: &Seen, born: u64) -> bool {
    match seen {
        Seen::Started(s) => s.born == born,
        Seen::Held(b) => *b == born,
        Seen::Window => true,
    }
}

impl Watch<'_> {
    /// Loads the module into process `pid` when it is the user's, still without it, and the filter lets it have it: a
    /// process none of the user's shells started gets it only once it shows a window, and one refused as a starter
    /// never. A window of a process whose start is not judged yet is held: its process's creation time is returned, and
    /// it comes back as `Seen::Held` once the starts of its parents are in. A start is kept for what it starts.
    fn consider(&mut self, pid: u32, seen: &Seen) -> Option<u64> {
        // one snapshot of the processes at most
        let snapshot = std::cell::OnceCell::new();
        let snap = || snapshot.get_or_init(|| with_start(parents(), pid, seen));
        unsafe {
            // anti-cheats watch for write and thread rights: only a process judged to get the module is opened with them
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            let mut gone = if p.is_null() { GetLastError() == ERROR_INVALID_PARAMETER } else { exited(p) };
            let mut hold = None;
            if !p.is_null() {
                let born = created(p);
                gone |= !same(seen, born);
                let mut session = u32::MAX;
                if !gone && matches!(seen, Seen::Window) && !self.verdicts.knows(pid, born) {
                    hold = Some(born);
                } else if !gone && ProcessIdToSessionId(pid, &mut session) != 0 && session == SESSION_ID.load(std::sync::atomic::Ordering::Relaxed) && self.me.owns(p) {
                    let has = loaded(pid);
                    // one with the module is still judged once, for what it starts
                    if !(has && self.verdicts.knows(pid, born)) && self.judge(p, pid, born, seen, snap()) && !has {
                        // opened while `p` still holds the id, so it is the same process
                        load_one(self.dir, pid);
                    }
                }
                CloseHandle(p);
            }
            if let Seen::Started(s) = seen
                && !self.verdicts.knows(pid, s.born)
            {
                let verdicts = &self.verdicts;
                let parent = || ancestors(pid, s.born, snap(), verdicts, running, 1).pop();
                let left = gone && gone_refused(&mut self.filter, win32_path(&s.image).as_deref(), &self.windir, parent);
                self.verdicts.started(pid, s, gone, left, snap());
            }
            hold
        }
    }

    /// Whether process `pid`, open as `p` and created at `born`, may get the module, what it is kept for what it starts.
    fn judge(&mut self, p: HANDLE, pid: u32, born: u64, seen: &Seen, parents: &HashMap<u32, u32>) -> bool {
        let (Some(exe), Some(line)) = (image(p), command_line(p)) else { return false };
        if self.verdicts.refused(pid, born) {
            return false;
        }
        let verdicts = &self.verdicts;
        let leave = self.filter.leave_process(&exe, &line, packaged(p), &self.windir, || ancestors(pid, born, parents, verdicts, running, GENERATIONS));
        let refused = refuses(&mut self.filter, &leave, || ancestors(pid, born, parents, verdicts, running, 1).pop());
        let name = file_name(&exe.to_string_lossy());
        self.verdicts.keep(pid, Known { born, parent: parents.get(&pid).copied().unwrap_or(0), name, refused }, parents);
        match leave {
            None => true,
            Some(Leave::Unknown) => !refused && matches!(seen, Seen::Window | Seen::Held(_)),
            Some(_) => false,
        }
    }
}

/// Whether a process left alone as `leave` is refused for what it starts: by what it is, or, for a system, console or
/// unknown one, by its `parent`, as a launcher may open a game through explorer or a packaged app's alias.
fn refuses(filter: &mut Filter, leave: &Option<Leave>, parent: impl FnOnce() -> Option<Ancestor>) -> bool {
    match leave {
        Some(Leave::Game(_) | Leave::Launcher(_) | Leave::StartedBy(_)) => true,
        Some(Leave::System | Leave::Console | Leave::Unknown) => parent().is_some_and(|a| filter.passes_on(&a)),
        _ => false,
    }
}

/// Whether a process gone before it was judged is refused for what it starts, as judging it would have by its `exe`
/// and its `parent`, and when its exe cannot be told.
fn gone_refused(filter: &mut Filter, exe: Option<&Path>, windir: &Path, parent: impl FnOnce() -> Option<Ancestor>) -> bool {
    exe.is_none_or(|exe| {
        let leave = filter.leave_start(exe, "", windir);
        refuses(filter, &leave, parent)
    })
}

/// Where `path` lies below `dir`, case aside: the rest of it, from its separator.
fn below<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    let rest = path.get(dir.len()..)?;
    (!dir.is_empty() && path.get(..dir.len())?.eq_ignore_ascii_case(dir) && rest.starts_with('\\')).then_some(rest)
}

/// The Win32 path of an exe the kernel names by its device, as `\Device\HarddiskVolume3\Games\x.exe`.
fn win32_path(image: &str) -> Option<PathBuf> {
    let drives = unsafe { GetLogicalDrives() };
    let devices = (0..26u8).filter(|i| drives & (1 << i) != 0).filter_map(|i| {
        let letter = format!("{}:", (b'A' + i) as char);
        let mut device = [0u16; 260];
        let n = unsafe { QueryDosDeviceW(wide(&letter).as_ptr(), device.as_mut_ptr(), device.len() as u32) } as usize;
        // the first of its null-separated targets
        let device = String::from_utf16_lossy(&device[..n.min(device.len())]).split('\0').next()?.to_owned();
        Some((letter, device))
    });
    win32_of(image, devices)
}

/// `win32_path` with the drives' `devices`, each a letter and its device; a share is named by its UNC path.
fn win32_of(image: &str, mut devices: impl Iterator<Item = (String, String)>) -> Option<PathBuf> {
    if let Some(rest) = below(image, r"\Device\Mup") {
        return Some(PathBuf::from(format!(r"\{rest}")));
    }
    devices.find_map(|(letter, device)| below(image, &device).map(|rest| PathBuf::from(format!("{letter}{rest}"))))
}

/// A window held until the starts heard around it are judged: its process, created at `born`, and when it was seen.
struct Held {
    pid: u32,
    born: u64,
    at: Instant,
}

/// Holds a window once per process.
fn hold(later: &mut Vec<Held>, pid: u32, born: u64, at: Instant) {
    if !later.iter().any(|h| h.pid == pid && h.born == born) {
        later.push(Held { pid, born, at });
    }
}

/// What to judge next: every event already `heard` comes first, so the starts of a held window's parents are judged
/// before it, then the first window held `SETTLE`. Otherwise how long until one is, if any.
fn next(heard: Option<(u32, Seen)>, later: &mut Vec<Held>, now: Instant) -> Result<(u32, Seen), Option<Duration>> {
    if let Some(step) = heard {
        return Ok(step);
    }
    if let Some(i) = later.iter().position(|h| now.duration_since(h.at) >= SETTLE) {
        let h = later.swap_remove(i);
        return Ok((h.pid, Seen::Held(h.born)));
    }
    Err(later.iter().map(|h| (h.at + SETTLE).saturating_duration_since(now)).min())
}

/// Judges what is heard, for as long as the watcher runs.
fn judge_all(dir: &Path, me: &Me, rx: &mpsc::Receiver<(u32, Seen)>) {
    let mut watch = Watch { dir, me, filter: Filter::new(), verdicts: Verdicts::new(Store::open(HKEY_LOCAL_MACHINE, STORE), &parents()), windir: games::windir() };
    let mut later = Vec::new();
    loop {
        let (pid, seen) = match next(rx.try_recv().ok(), &mut later, Instant::now()) {
            Ok(step) => step,
            Err(wait) => match rx.recv_timeout(wait.unwrap_or(Duration::MAX)) {
                Ok(step) => step,
                Err(_) => continue,
            },
        };
        if let Some(born) = watch.consider(pid, &seen) {
            hold(&mut later, pid, born, Instant::now());
        }
    }
}

/// A shown top-level app window with a caption.
fn captioned(h: HWND) -> bool {
    unsafe {
        let (st, ex) = (GetWindowLongPtrW(h, GWL_STYLE) as u32, GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
        IsWindowVisible(h) != 0 && st & WS_CAPTION == WS_CAPTION && st & WS_CHILD == 0 && ex & WS_EX_TOOLWINDOW == 0 && GetAncestor(h, GA_PARENT) == GetDesktopWindow()
    }
}

fn owner(h: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, &mut pid) };
    pid
}

/// The processes that show a captioned app window now: the only ones the module goes into when the watcher starts.
fn windowed() -> Vec<u32> {
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> i32 {
        if captioned(h) {
            let out = unsafe { &mut *(lp as *mut Vec<u32>) };
            let pid = owner(h);
            if !out.contains(&pid) {
                out.push(pid);
            }
        }
        1
    }
    let mut out: Vec<u32> = Vec::new();
    unsafe { EnumWindows(Some(each), (&raw mut out) as LPARAM) };
    out
}

#[repr(C)]
struct Properties {
    p: EVENT_TRACE_PROPERTIES,
    name: [u16; 64],
}

fn properties() -> Properties {
    let mut pr: Properties = unsafe { std::mem::zeroed() };
    pr.p.Wnode.BufferSize = size_of::<Properties>() as u32;
    pr.p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    pr.p.Wnode.ClientContext = 1;
    pr.p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    pr.p.BufferSize = BUFFER_KB;
    pr.p.MinimumBuffers = BUFFERS;
    pr.p.MaximumBuffers = BUFFERS;
    pr.p.FlushTimer = 1;
    pr.p.LoggerNameOffset = size_of::<EVENT_TRACE_PROPERTIES>() as u32;
    pr
}

fn stop_session() {
    let mut pr = properties();
    unsafe { ControlTraceW(CONTROLTRACE_HANDLE::default(), wide(SESSION).as_ptr(), &mut pr.p, EVENT_TRACE_CONTROL_STOP) };
}

static STARTS: std::sync::OnceLock<mpsc::Sender<(u32, Seen)>> = std::sync::OnceLock::new();
static SESSION_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);

unsafe extern "system" fn on_record(r: *mut EVENT_RECORD) {
    let r = unsafe { &*r };
    let d = &r.EventHeader.EventDescriptor;
    if d.Id != PROCESS_START || r.UserData.is_null() {
        return;
    }
    let data = unsafe { std::slice::from_raw_parts(r.UserData as *const u8, r.UserDataLength as usize) };
    // the services' starts too, so that one gone is known for what it started
    if let Some((pid, start)) = start_event(d.Version, data)
        && (start.session == 0 || start.session == SESSION_ID.load(std::sync::atomic::Ordering::Relaxed))
        && let Some(tx) = STARTS.get()
    {
        let _ = tx.send((pid, Seen::Started(start)));
    }
}

unsafe extern "system" fn on_shown(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj == OBJID_WINDOW && child == CHILDID_SELF as i32 && captioned(h)
        && let Some(tx) = STARTS.get()
    {
        let _ = tx.send((owner(h), Seen::Window));
    }
}

/// The trace of the processes started from now on: none when Windows has no session left for it, or refuses it.
fn follow_starts() -> Option<PROCESSTRACE_HANDLE> {
    unsafe {
        // a session left by a watcher that was killed
        stop_session();
        let mut pr = properties();
        let mut control = CONTROLTRACE_HANDLE::default();
        if StartTraceW(&mut control, wide(SESSION).as_ptr(), &mut pr.p) != 0 {
            return None;
        }
        let mut name = wide(SESSION);
        let mut log: EVENT_TRACE_LOGFILEW = std::mem::zeroed();
        log.LoggerName = name.as_mut_ptr();
        log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        log.Anonymous2.EventRecordCallback = Some(on_record);
        let enabled = EnableTraceEx2(control, &KERNEL_PROCESS, EVENT_CONTROL_CODE_ENABLE_PROVIDER, TRACE_LEVEL_INFORMATION as u8, KEYWORD_PROCESS, 0, 0, null()) == 0;
        let trace = enabled.then(|| OpenTraceW(&mut log)).filter(|t| t.Value != u64::MAX);
        if trace.is_none() {
            stop_session();
        }
        trace
    }
}

fn watch(dir: PathBuf) -> i32 {
    unsafe {
        let stop = OpenEventW(SYNCHRONIZE, 0, wide(STOP_EVENT).as_ptr());
        let Some(me) = token_user(GetCurrentProcess()).map(Me) else { return 1 };
        if stop.is_null() {
            return 1;
        }
        // held until this process ends: the shell starts a watcher again when none runs
        CreateMutexW(null(), 0, wide(WATCHER).as_ptr());
        let mut session = 0;
        ProcessIdToSessionId(GetCurrentProcessId(), &mut session);
        SESSION_ID.store(session, std::sync::atomic::Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        let _ = STARTS.set(tx);
        std::thread::spawn(move || judge_all(&dir, &me, &rx));
        // without the starts, the windows shown are enough: a program whose starter is gone unjudged is then refused
        let trace = follow_starts();
        let reader = trace.map(|t| std::thread::spawn(move || ProcessTrace(&t, 1, null(), null())));
        // the windows shown, heard on this thread's messages
        let hook = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, null_mut(), Some(on_shown), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        // the programs already showing a window get it too, once no window shown from now on can be missed: their
        // windows take the frame, their next commands play
        if let Some(tx) = STARTS.get() {
            for pid in windowed() {
                let _ = tx.send((pid, Seen::Window));
            }
        }
        while MsgWaitForMultipleObjects(1, &stop, 0, INFINITE, QS_ALLINPUT) == WAIT_OBJECT_0 + 1 {
            let mut m: MSG = std::mem::zeroed();
            while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&m);
            }
        }
        UnhookWinEvent(hook);
        if let (Some(trace), Some(reader)) = (trace, reader) {
            stop_session();
            CloseTrace(trace);
            let _ = reader.join();
        }
        CloseHandle(stop);
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(born: u64, parent: u32, name: &str, refused: bool) -> Known {
        Known { born, parent, name: name.into(), refused }
    }

    #[test]
    fn without_the_starts_a_starter_gone_refuses() {
        let shell = |id: u32| (id == 1).then(|| (PathBuf::from(r"C:\ArasakaOS\arasaka-shell.exe"), 10, false, false));
        let none = Verdicts::default();
        let direct = ancestors(3, 30, &HashMap::from([(3, 1), (1, 0)]), &none, shell, GENERATIONS);
        assert!(direct.iter().all(|a| !a.refused), "started by the shell that runs");
        let orphan = ancestors(3, 30, &HashMap::from([(3, 2), (2, 1), (1, 0)]), &none, shell, GENERATIONS);
        assert!(orphan.last().is_some_and(|a| a.refused), "by one gone that nothing tells of");
    }

    #[test]
    fn a_launcher_gone_still_refuses_what_it_started() {
        let mut v = Verdicts::default();
        // the launcher 10 runs and starts the game 20
        let running = HashMap::from([(10, 1), (20, 10)]);
        v.keep(10, known(100, 1, "Battle.net.exe", true), &running);
        v.keep(20, known(200, 10, "Wow.exe", true), &running);
        v.keep(30, known(300, 1, "app.exe", false), &running);
        assert!(v.refused(20, 200) && !v.refused(20, 201) && !v.refused(30, 300));
        // the launcher exits: the game's parent is gone, and was refused
        let gone = v.gone(10, 200).expect("the launcher is kept while its game runs");
        assert!(gone.refused && gone.name == "Battle.net.exe");
        assert!(v.gone(10, 50).is_none(), "younger than the process it would have started");
        let later = HashMap::from([(20, 10), (40, 1)]);
        v.keep(40, known(400, 1, "x.exe", false), &later);
        assert!(v.gone(10, 200).is_some() && !v.known.contains_key(&30), "kept while a child runs, else forgotten");
        v.keep(50, known(500, 1, "y.exe", false), &HashMap::from([(50, 1)]));
        assert_eq!(v.known.len(), 1, "nothing of what no longer runs");
    }

    #[test]
    fn a_gone_chain_is_kept_while_its_last_child_runs() {
        let mut v = Verdicts::default();
        // 10 started 20, which started 30; 10 and 20 are gone
        v.keep(10, known(100, 1, "Battle.net.exe", true), &HashMap::new());
        v.keep(20, known(200, 10, "Agent.exe", false), &HashMap::from([(10, 1), (20, 10)]));
        v.keep(30, known(300, 20, "Wow.exe", false), &HashMap::from([(30, 20)]));
        assert!(v.known.contains_key(&10) && v.known.contains_key(&20));
        let none = |_| None;
        let chain = ancestors(30, 300, &HashMap::from([(30, 20)]), &v, none, GENERATIONS);
        assert_eq!(chain.iter().map(|a| (a.exe.to_string_lossy().into_owned(), a.refused)).collect::<Vec<_>>(), [("Agent.exe".into(), false), ("Battle.net.exe".into(), true)]);
    }

    #[test]
    fn a_parent_gone_and_never_judged_refuses() {
        let v = Verdicts::default();
        let parents = HashMap::from([(20, 10)]);
        let chain = ancestors(20, 200, &parents, &v, |_| None, GENERATIONS);
        assert!(chain.len() == 1 && chain[0].refused, "nothing tells what started it");
        let chain = ancestors(20, 200, &HashMap::new(), &v, |_| None, GENERATIONS);
        assert!(chain.len() == 1 && chain[0].refused, "no parent in the snapshot");
        // its id taken since by a younger shell: still the one gone that counts
        let shell = |_| Some((PathBuf::from(r"C:\Windows\explorer.exe"), 300, false, false));
        assert!(ancestors(20, 200, &parents, &v, shell, GENERATIONS)[0].refused);
        let mut v = Verdicts::default();
        v.keep(10, known(100, 1, "rs-launcher.exe", false), &HashMap::from([(10, 1), (20, 10)]));
        let chain = ancestors(20, 200, &HashMap::from([(20, 10), (1, 0)]), &v, |id| (id == 1).then(|| (PathBuf::from(r"C:\Windows\explorer.exe"), 50, false, false)), GENERATIONS);
        assert_eq!(chain.len(), 2, "a shell known gone, and what started it");
        assert!(chain[0].exe == Path::new("rs-launcher.exe") && !chain[0].refused && !chain[0].services, "judged by the filter as the user's shell");
    }

    #[test]
    fn a_refused_parent_still_running_refuses_what_it_starts() {
        let mut v = Verdicts::default();
        // Battle.net 10 starts the agent 20, refused, then exits; a younger process takes the id 10 and is kept
        v.keep(10, known(100, 1, "Battle.net.exe", true), &HashMap::from([(10, 1), (20, 10)]));
        v.keep(20, known(200, 10, "Agent.exe", true), &HashMap::from([(10, 1), (20, 10)]));
        let parents = HashMap::from([(10, 1), (20, 10), (30, 20)]);
        v.keep(10, known(500, 1, "app.exe", false), &parents);
        let running = |id| match id {
            10 => Some((PathBuf::from(r"C:\App\app.exe"), 500, false, false)),
            20 => Some((PathBuf::from(r"C:\Games\Agent.exe"), 200, false, false)),
            _ => None,
        };
        let chain = ancestors(30, 300, &parents, &v, running, GENERATIONS);
        assert!(chain.len() == 1 && chain[0].refused && chain[0].exe.ends_with("Agent.exe"));
        assert_eq!(Filter::with(Vec::new()).leave_ancestry(&chain, false), Some(Leave::StartedBy("Agent.exe".into())));
    }

    #[test]
    fn a_start_heard_late_never_overrides_a_verdict_and_fails_closed() {
        let start = |born, session, image: &str| Start { born, parent: 1, session, image: image.into() };
        let parents = HashMap::from([(1, 0), (30, 1), (31, 1), (32, 1), (34, 1)]);
        let mut v = Verdicts::default();
        v.keep(30, known(300, 1, "game.exe", true), &parents);
        v.started(30, &start(300, 1, r"\Device\HarddiskVolume3\Games\game.exe"), true, false, &parents);
        assert!(v.refused(30, 300), "judged a game on its window, gone when its start is heard");
        v.started(31, &start(310, 1, r"\Device\HarddiskVolume3\Tools\tool.exe"), false, false, &parents);
        assert!(v.refused(31, 310), "running but not judged");
        v.started(32, &start(320, 1, r"\Device\HarddiskVolume3\Games\Vodka Launcher.exe"), true, true, &parents);
        assert!(v.refused(32, 320), "gone, refused as judging would have");
        v.started(33, &start(330, 0, r"\Device\HarddiskVolume3\Vendor\agent.exe"), true, false, &parents);
        assert!(v.refused(33, 330), "a service's");
        v.started(35, &start(350, 1, r"\Device\HarddiskVolume3\Tools\setup.exe"), true, false, &parents);
        assert!(v.knows(35, 350) && !v.refused(35, 350), "gone: known by its start");
        // an older process let through under the id a service takes since
        v.keep(34, known(100, 1, "app.exe", false), &parents);
        v.started(34, &start(340, 0, r"\Device\HarddiskVolume3\Windows\System32\svchost.exe"), false, false, &parents);
        assert!(v.gone(34, 400).is_some_and(|k| k.refused && k.born == 340), "what it starts is not judged by the older one");
    }

    #[test]
    fn a_browser_is_judged_through_its_launcher_gone() {
        // explorer 1 starts librewolf.exe 10, which starts the browser 20 suspended and exits before it is judged
        let mut v = Verdicts::default();
        let parents = HashMap::from([(1, 0), (20, 10)]);
        let start = Start { born: 100, parent: 1, session: 1, image: r"\Device\HarddiskVolume3\LibreWolf\librewolf.exe".into() };
        v.started(10, &start, true, false, &parents);
        let explorer = |id| (id == 1).then(|| (PathBuf::from(r"C:\Windows\explorer.exe"), 50, false, false));
        let chain = ancestors(20, 200, &parents, &v, explorer, GENERATIONS);
        assert_eq!(chain.iter().map(|a| (a.exe.to_string_lossy().into_owned(), a.refused)).collect::<Vec<_>>(), [("librewolf.exe".into(), false), (r"C:\Windows\explorer.exe".into(), false)]);
        let mut f = Filter::with(Vec::new());
        assert_eq!(f.leave_ancestry(&chain, false), None);
        // and so when its exe is judged
        let root = std::env::temp_dir().join(format!("inject-wolf-{}", std::process::id()));
        let wolf = root.join(r"LibreWolf\librewolf.exe");
        std::fs::create_dir_all(wolf.parent().unwrap()).unwrap();
        // the smallest header the subsystem is read from, of a windowed program
        let mut pe = vec![0u8; 1024];
        pe[..2].copy_from_slice(b"MZ");
        pe[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        pe[0x80 + 24 + 68] = 2;
        std::fs::write(&wolf, pe).unwrap();
        let left = gone_refused(&mut f, Some(&wolf), &games::windir(), || explorer(1).map(|(exe, _, services, packaged)| Ancestor { exe, services, packaged, refused: false }));
        std::fs::remove_dir_all(&root).unwrap();
        assert!(!left);
    }

    #[test]
    fn a_process_gone_unjudged_is_refused_as_judging_would() {
        let (mut f, windir) = (Filter::with(Vec::new()), Path::new(r"C:\Windows"));
        let of = |exe: &str, refused| Some(Ancestor { exe: PathBuf::from(exe), services: false, packaged: false, refused });
        let explorer = Path::new(r"C:\Windows\explorer.exe");
        assert!(gone_refused(&mut f, Some(explorer), windir, || of(r"C:\Steam\steam.exe", false)), "explorer a launcher opened");
        assert!(gone_refused(&mut f, Some(explorer), windir, || of("Agent.exe", true)), "explorer what a launcher started opened");
        assert!(!gone_refused(&mut f, Some(explorer), windir, || of(r"C:\Windows\System32\userinit.exe", false)), "the user's explorer");
        assert!(!gone_refused(&mut f, Some(explorer), windir, || of("", true)), "started by one nothing tells of");
        assert!(gone_refused(&mut f, Some(Path::new(r"D:\Games\Vodka\vodka-launcher.exe")), windir, || None), "a launcher by its exe");
        assert!(gone_refused(&mut f, None, windir, || None), "an exe that cannot be told");
        // the transient explorer Steam opens a game through, gone before its start is judged
        let mut v = Verdicts::default();
        let parents = HashMap::from([(1, 0), (10, 1), (20, 10)]);
        v.keep(1, known(50, 0, "steam.exe", true), &parents);
        let left = gone_refused(&mut f, Some(explorer), windir, || ancestors(10, 100, &parents, &v, |_| None, 1).pop());
        v.started(10, &Start { born: 100, parent: 1, session: 1, image: r"\Device\HarddiskVolume3\Windows\explorer.exe".into() }, true, left, &parents);
        let chain = ancestors(20, 200, &parents, &v, |_| None, GENERATIONS);
        assert_eq!(f.leave_ancestry(&chain, false), Some(Leave::StartedBy("explorer.exe".into())));
    }

    #[test]
    fn a_packaged_app_a_launcher_opens_is_refused() {
        let mut f = Filter::with(Vec::new());
        let parent = |exe: &str, services| Some(Ancestor { exe: PathBuf::from(exe), services, packaged: false, refused: false });
        assert!(refuses(&mut f, &Some(Leave::Unknown), || parent(r"C:\Playnite\Playnite.DesktopApp.exe", false)), "an app execution alias a launcher runs");
        assert!(!refuses(&mut f, &Some(Leave::Unknown), || parent(r"C:\Windows\System32\svchost.exe", true)), "activated by Windows");
        assert!(!refuses(&mut f, &None, || unreachable!()));
        for shell in [r"C:\Program Files\ArasakaOS\arasaka-shell.exe", r"C:\Windows\explorer.exe"] {
            assert!(!refuses(&mut f, &Some(Leave::Unknown), || parent(shell, false)), "{shell}");
        }
    }

    #[test]
    fn a_start_names_its_parent_even_once_its_id_is_taken() {
        let start = Seen::Started(Start { born: 100, parent: 1, session: 1, image: String::new() });
        assert_eq!(with_start(HashMap::from([(10, 7)]), 10, &start)[&10], 1, "the id taken since by a process 7 started");
        assert_eq!(with_start(HashMap::new(), 10, &start)[&10], 1, "missing from the snapshot");
        assert_eq!(with_start(HashMap::from([(10, 7)]), 10, &Seen::Window)[&10], 7);
    }

    #[test]
    fn a_kernel_path_names_a_share_or_a_drive() {
        let devices = || [("C:".to_owned(), r"\Device\HarddiskVolume3".to_owned()), ("D:".into(), r"\Device\HarddiskVolume30".into())].into_iter();
        assert_eq!(win32_of(r"\Device\HarddiskVolume30\Games\x.exe", devices()), Some(PathBuf::from(r"D:\Games\x.exe")));
        assert_eq!(win32_of(r"\Device\Mup\server\share\x.exe", devices()), Some(PathBuf::from(r"\\server\share\x.exe")));
        assert_eq!(win32_of(r"\Device\HarddiskVolume7\x.exe", devices()), None, "a volume mounted in a folder");
    }

    #[test]
    fn a_late_start_or_window_is_of_its_own_process_only() {
        let start = Seen::Started(Start { born: 100, parent: 1, session: 1, image: String::new() });
        assert!(same(&start, 100) && !same(&start, 300), "its id taken since");
        assert!(same(&Seen::Held(100), 100) && !same(&Seen::Held(100), 300));
        assert!(same(&Seen::Window, 300));
    }

    #[test]
    fn a_kernel_path_is_read_below_its_device() {
        assert_eq!(below(r"\Device\HarddiskVolume3\Games\x.exe", r"\Device\HarddiskVolume3"), Some(r"\Games\x.exe"));
        assert_eq!(below(r"\device\harddiskvolume3\x.exe", r"\Device\HarddiskVolume3"), Some(r"\x.exe"));
        assert_eq!(below(r"\Device\HarddiskVolume30\x.exe", r"\Device\HarddiskVolume3"), None);
        assert_eq!(below(r"\Device\Mup\server\x.exe", ""), None);
        let me = std::env::current_exe().unwrap();
        let drive = me.to_string_lossy()[..2].to_owned();
        let mut device = [0u16; 260];
        let n = unsafe { QueryDosDeviceW(wide(&drive).as_ptr(), device.as_mut_ptr(), device.len() as u32) } as usize;
        let device = String::from_utf16_lossy(&device[..n]).split('\0').next().unwrap().to_owned();
        let kernel = format!("{device}{}", &me.to_string_lossy()[2..]);
        assert_eq!(win32_path(&kernel).map(|p| p.to_string_lossy().to_lowercase()), Some(me.to_string_lossy().to_lowercase()));
    }

    #[test]
    fn what_is_heard_comes_before_a_held_window() {
        let t = Instant::now();
        let mut later = Vec::new();
        hold(&mut later, 7, 70, t);
        hold(&mut later, 7, 70, t + Duration::from_millis(500));
        hold(&mut later, 7, 71, t + Duration::from_secs(1));
        assert_eq!(later.len(), 2, "once per process, a reused id is another");
        assert!(matches!(next(None, &mut later, t + Duration::from_secs(1)), Err(Some(w)) if w == Duration::from_secs(1)), "until the first falls due");
        let due = t + SETTLE;
        assert!(matches!(next(Some((9, Seen::Window)), &mut later, due), Ok((9, Seen::Window))), "a queued event first");
        assert!(matches!(next(None, &mut later, due), Ok((7, Seen::Held(70)))), "then the window due, with its process's creation time");
        assert!(matches!(next(None, &mut later, due), Err(Some(w)) if w == Duration::from_secs(1)));
        assert!(matches!(next(None, &mut later, due + Duration::from_secs(1)), Ok((7, Seen::Held(71)))));
        assert!(matches!(next(None, &mut later, due), Err(None)), "nothing held");
    }

    #[test]
    fn a_process_exited_but_held_open_is_gone() {
        let mut child = std::process::Command::new("cmd").args(["/c", "exit"]).spawn().expect("spawn");
        assert!(!exited(unsafe { GetCurrentProcess() }));
        child.wait().expect("wait");
        // `child` still holds its process open
        let p = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, child.id()) };
        assert!(!p.is_null() && exited(p));
        unsafe { CloseHandle(p) };
        assert!(running(child.id()).is_none(), "known as gone, by what was kept of it");
    }

    #[test]
    fn a_gone_chain_behind_a_reused_id_is_kept() {
        let mut v = Verdicts::default();
        // 10 started 20 and exited, as did its own parent 5; the id 10 is taken since by a process never kept
        v.keep(5, known(50, 1, "Battle.net.exe", true), &HashMap::new());
        v.keep(10, known(100, 5, "Agent.exe", false), &HashMap::new());
        v.keep(20, known(200, 10, "game.exe", false), &HashMap::from([(10, 1), (20, 10)]));
        assert!(v.known.contains_key(&5), "still where the chain of 20 leads");
    }

    fn event(version: u8, label_subs: u8) -> Vec<u8> {
        let mut d = Vec::new();
        let name: Vec<u8> = r"\Device\HarddiskVolume3\Games\Battle.net.exe".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        d.extend(42u32.to_le_bytes());
        if version >= 3 {
            d.extend(7u64.to_le_bytes());
        }
        d.extend(0x01DB_0000_1234_5678u64.to_le_bytes());
        d.extend(9u32.to_le_bytes());
        if version >= 3 {
            d.extend(8u64.to_le_bytes());
        }
        d.extend(2u32.to_le_bytes());
        if version >= 1 {
            d.extend(0u32.to_le_bytes());
        }
        if version >= 3 {
            d.extend(1u32.to_le_bytes());
            d.extend(0u32.to_le_bytes());
            d.extend([1, label_subs, 0, 0, 0, 0, 0, 16]);
            d.extend((0..label_subs).flat_map(|_| 0x2000u32.to_le_bytes()));
        }
        d.extend(name);
        d.extend(0u32.to_le_bytes());
        d
    }

    #[test]
    fn the_start_event_is_read_by_its_version() {
        for version in [0, 1, 2, 3, 4] {
            let (pid, s) = start_event(version, &event(version, 1)).expect("read");
            assert_eq!((pid, s.session, s.born, s.parent), (42, 2, 0x01DB_0000_1234_5678, 9), "version {version}");
            assert_eq!(file_name(&s.image), "Battle.net.exe", "version {version}");
        }
        assert!(start_event(3, &event(3, 2)).is_some_and(|(_, s)| s.image.ends_with("Battle.net.exe")), "a label of any length");
        assert!(start_event(3, &event(3, 1)[..40]).is_none(), "cut short");
        assert!(start_event(0, &[]).is_none());
    }

    #[test]
    fn verdicts_outlive_the_watcher() {
        use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteKeyW};
        /// Deletes the test key however the test ends; declared first, so dropped after every `Store` holding it.
        struct Scratch(String);
        impl Drop for Scratch {
            fn drop(&mut self) {
                unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, wide(&self.0).as_ptr()) };
            }
        }
        let scratch = Scratch(format!(r"Software\ArasakaOS-WinFx-Test-{}", std::process::id()));
        let path = &scratch.0;
        let running = HashMap::from([(10, 1), (20, 10), (40, 10), (41, 40)]);
        {
            let mut v = Verdicts::new(Store::open(HKEY_CURRENT_USER, &path), &running);
            v.keep(10, known(100, 1, "Battle.net.exe", true), &running);
            v.keep(20, known(200, 10, "Wow.exe", true), &running);
            v.keep(30, known(300, 1, "app.exe", false), &running);
            v.keep(20, known(250, 10, "Wow.exe", true), &running);
            v.keep(40, known(400, 10, "librewolf.exe", false), &running);
            v.keep(41, known(410, 40, "librewolf.exe", false), &running);
            // a value an older watcher wrote: a refusal
            v.store.as_ref().expect("open").put(50, &known(500, 0, "Old.exe", true));
        }
        let later = HashMap::from([(20, 10), (41, 40), (50, 1)]);
        let v = Verdicts::new(Store::open(HKEY_CURRENT_USER, &path), &later);
        assert!(v.refused(20, 250) && !v.refused(20, 200), "the last of each id");
        assert!(v.gone(10, 250).is_some_and(|k| k.refused && k.name == "Battle.net.exe"));
        assert!(v.known.get(&41).is_some_and(|k| !k.refused && k.parent == 40 && k.born == 410), "what was let through and runs, with its parent");
        assert!(!v.known.contains_key(&40), "what was let through and is gone: its id may stand for another since");
        let chain = ancestors(41, 410, &later, &v, |_| None, GENERATIONS);
        assert!(chain.len() == 1 && chain[0].refused);
        assert!(v.refused(50, 500) && v.known[&50].name == "Old.exe");
        assert!(!v.known.contains_key(&30), "what no longer runs is forgotten");
        drop(v);
        let v = Verdicts::new(Store::open(HKEY_CURRENT_USER, &path), &HashMap::new());
        assert_eq!(v.known.len(), 4, "no snapshot of the processes forgets nothing");
        drop(v);
        let v = Verdicts::new(Store::open(HKEY_CURRENT_USER, &path), &HashMap::from([(99, 1)]));
        assert!(v.known.is_empty());
        let after = Store::open(HKEY_CURRENT_USER, &path).expect("open").load();
        assert!(after.is_empty(), "what no longer runs is dropped from the store too");
    }
}
