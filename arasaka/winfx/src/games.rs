//! Which programs never get the module, decided from the exe, its command line and the processes that started it,
//! before its process is touched: for an anti-cheat, the load itself is the risk. Games are told from signals, not from
//! a list of games: anti-cheat components beside the exe, a game engine or store SDK beside it, the exe inside a store's
//! library. Left alone too: console programs; the system's processes, anything in Windows' folder but a few of its
//! tools and the two hosts that show other programs' windows; the helper processes of browsers and Electron apps; game
//! stores and launchers, and all they start; what a service or the system's hosts start, but packaged apps, which
//! Windows starts that way for the user, once they show a window; ours.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives},
    System::{
        Com::CoTaskMemFree,
        Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW},
        SystemInformation::GetSystemWindowsDirectoryW,
        WindowsProgramming::DRIVE_FIXED,
    },
    UI::Shell::{FOLDERID_ProgramData, SHGetKnownFolderPath},
};

/// Anti-cheat vendors' components, by the start of a file or folder name.
const ANTICHEAT: &[&str] = &["easyanticheat", "battleye", "beclient", "beservice", "start_protected_game", "eaanticheat", "gameguard", "xigncode", "anticheatexpert", "mhyprot", "faceit", "vanguard", "ace-base", "nprotect", "equ8", "punkbuster", "pnkbstr", "robloxplayerbeta.dll", "osu!auth"];
/// Engines and store SDKs only games ship, by the end of a file name.
const ENGINE: &[(&str, &str)] = &[
    ("unityplayer.dll", "Unity"),
    ("gameassembly.dll", "Unity"),
    ("-win64-shipping.exe", "Unreal"),
    ("-wingdk-shipping.exe", "Unreal"),
    ("steam_api64.dll", "Steamworks"),
    ("steam_api.dll", "Steamworks"),
    ("eossdk-win64-shipping.dll", "Epic Online Services"),
    ("eossdk-win32-shipping.dll", "Epic Online Services"),
    ("galaxy64.dll", "GOG Galaxy"),
    ("galaxy.dll", "GOG Galaxy"),
    ("microsoftgame.config", "Microsoft GDK"),
    ("bink2w64.dll", "Bink"),
    ("binkw64.dll", "Bink"),
    ("discord_game_sdk.dll", "Discord Game SDK"),
    ("binkw32.dll", "Bink"),
    ("bink2w32.dll", "Bink"),
    ("fmod.dll", "FMOD"),
    ("fmod64.dll", "FMOD"),
    ("fmodstudio.dll", "FMOD"),
    ("fmodstudio64.dll", "FMOD"),
    ("physxcommon_64.dll", "PhysX"),
    ("physx3common_x64.dll", "PhysX"),
    ("physx3_x64.dll", "PhysX"),
    ("data.win", "GameMaker"),
    ("love.dll", "LOVE"),
];
/// The system's processes and the shell's: never touched.
const SYSTEM: &[&str] = &[
    "dwm.exe", "csrss.exe", "winlogon.exe", "logonui.exe", "consent.exe", "lsass.exe", "services.exe", "smss.exe", "wininit.exe", "fontdrvhost.exe", "sihost.exe", "ctfmon.exe", "explorer.exe",
    "shellexperiencehost.exe", "startmenuexperiencehost.exe", "searchhost.exe", "textinputhost.exe", "lockapp.exe", "openconsole.exe", "werfault.exe",
    "arasaka-shell.exe", "arasaka-inject.exe", "arasaka-inject32.exe", "rs-shell.exe", "reshell.exe", "plugin-launcher.exe",
];
/// Windows' own tools with a classic captioned window, the only programs in Windows' folder that get the module.
const WINDOWS_TOOLS: &[&str] = &["notepad.exe", "mspaint.exe", "regedit.exe", "mmc.exe", "charmap.exe"];
/// Windows' hosts of other programs' windows: the old Store apps' frames and the classic consoles. Only from System32,
/// and only once they show a window.
const SHARED_HOSTS: &[&str] = &["applicationframehost.exe", "conhost.exe"];
/// The shells the user starts programs from: a program they started is judged by itself, not by what started the shell.
/// ShellAppRuntime starts what Windows' own Start and taskbar open.
const SHELLS: &[&str] = &["explorer.exe", "shellappruntime.exe", "arasaka-shell.exe", "rs-shell.exe", "reshell.exe", "topbar.exe", "rs-launcher.exe", "plugin-launcher.exe", "rust-explorer.exe"];
/// The system's hosts that start programs for services, tasks and COM, outside Windows' folder as well when renamed
/// copies run from elsewhere.
const HOSTS: &[&str] = &["services.exe", "svchost.exe", "wininit.exe", "sihost.exe", "taskhostw.exe", "dllhost.exe", "runtimebroker.exe", "backgroundtaskhost.exe", "wmiprvse.exe"];
/// Game stores and launchers whose exe names no signal gives away: each starts games, and each game it starts.
const STORES: &[&str] = &[
    "steam.exe", "steamwebhelper.exe", "epicgameslauncher.exe", "galaxyclient.exe", "eadesktop.exe", "origin.exe", "upc.exe", "ubisoftconnect.exe", "battle.net.exe", "riotclientservices.exe",
    "riotclientux.exe", "curseforge.exe", "overwolf.exe", "playnite.desktopapp.exe", "playnite.fullscreenapp.exe", "xboxpcapp.exe", "xboxapp.exe", "gamebar.exe", "winstore.app.exe",
    "itch.exe", "heroic.exe", "amazon games.exe", "amazon games ui.exe", "launchbox.exe", "bigbox.exe",
];
/// Command line marks of the helper processes of a multi-process program: Chromium, Electron, CEF and WebView2
/// renderers, GPU and utility processes and their crash handlers; Firefox's content processes; WebView2's own browser,
/// embedded in another program's window.
const HELPERS: &[&str] = &["--type=", "-contentproc", "--embedded-browser-webview", "--crashpad-handler"];
/// How long the store libraries read are trusted before being read again.
const LIBRARIES_FOR: Duration = Duration::from_secs(600);

fn wide(s: &str) -> Vec<u16> {
    crate::wide(s)
}

fn reg_sz(root: HKEY, key: &str, value: &str) -> Option<String> {
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(root, wide(key).as_ptr(), wide(value).as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len) };
    (r == 0).then(|| String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]))
}

fn subkeys(root: HKEY, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let mut h = std::ptr::null_mut();
        if RegOpenKeyExW(root, wide(key).as_ptr(), 0, KEY_READ, &mut h) != 0 {
            return out;
        }
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(h, i, name.as_mut_ptr(), &mut len, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&name[..len as usize]));
        }
        RegCloseKey(h);
    }
    out
}

/// The folders stores install games in, read from the stores' own configuration: Steam, Epic, GOG, Xbox.
fn libraries() -> Vec<PathBuf> {
    let mut libs = Vec::new();
    if let Some(steam) = reg_sz(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath") {
        let vdf = std::fs::read_to_string(Path::new(&steam).join(r"steamapps\libraryfolders.vdf")).unwrap_or_default();
        for line in vdf.lines().filter(|l| l.trim_start().starts_with("\"path\"")) {
            if let Some(p) = line.split('"').nth(3) {
                libs.push(Path::new(&p.replace(r"\\", r"\")).join(r"steamapps\common"));
            }
        }
    }
    let epic = program_data().map(|p| p.join(r"Epic\EpicGamesLauncher\Data\Manifests"));
    for f in epic.and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten() {
        let text = std::fs::read_to_string(f.path()).unwrap_or_default();
        if let Some(p) = text.split("\"InstallLocation\"").nth(1).and_then(|r| r.split('"').nth(1)) {
            libs.push(PathBuf::from(p.replace(r"\\", r"\")));
        }
    }
    for g in subkeys(HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\GOG.com\Games") {
        if let Some(p) = reg_sz(HKEY_LOCAL_MACHINE, &format!(r"SOFTWARE\WOW6432Node\GOG.com\Games\{g}"), "path") {
            libs.push(PathBuf::from(p));
        }
    }
    // the Xbox app installs on fixed drives only: a network or removable one is never touched
    let drives = unsafe { GetLogicalDrives() };
    for d in (b'C'..=b'Z').filter(|d| drives & 1 << (d - b'A') != 0) {
        let root = PathBuf::from(format!("{}:\\", d as char));
        if unsafe { GetDriveTypeW(crate::wide(&root.to_string_lossy()).as_ptr()) } == DRIVE_FIXED && root.join(".GamingRoot").exists() {
            libs.push(root.join("XboxGames"));
        }
    }
    libs
}

/// The libraries, read on a thread of their own.
fn read_soon() -> Option<Receiver<Vec<PathBuf>>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new().spawn(move || drop(tx.send(libraries()))).ok().map(|_| rx)
}

/// Folders that hold many programs: their listing says nothing about one of them.
const CONTAINERS: &[&str] = &["program files", "program files (x86)", "programdata", "windows", "users", "appdata", "local", "locallow", "roaming", "programs", "common", "steamapps"];

/// The folders a game ships in: up from the exe three levels at most, never a library, a folder of many programs, a
/// drive root or a folder right under it.
fn game_folders<'a>(exe: &'a Path, libs: &'a [PathBuf]) -> impl Iterator<Item = &'a Path> {
    exe.ancestors().skip(1).take(3).take_while(move |d| {
        let name = d.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        d.parent().and_then(Path::parent).is_some() && !CONTAINERS.contains(&name.as_str()) && !libs.iter().any(|l| l.as_path() == *d)
    })
}

/// What in `exe`'s folders marks a game.
fn marks(exe: &Path, libs: &[PathBuf]) -> Option<String> {
    // Godot's exported data, named after the exe
    let pck = exe.file_stem().map(|s| format!("{}.pck", s.to_string_lossy().to_lowercase()));
    for dir in game_folders(exe, libs) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if ANTICHEAT.iter().any(|a| name.starts_with(a)) {
                return Some(format!("anti-cheat {}", e.file_name().to_string_lossy()));
            }
            if let Some((_, engine)) = ENGINE.iter().find(|(m, _)| name.ends_with(m)) {
                return Some(engine.to_string());
            }
            if name == "engine" && e.path().join("Binaries").is_dir() {
                return Some("Unreal".into());
            }
            if pck.as_deref() == Some(name.as_str()) {
                return Some("Godot".into());
            }
            if name == "renpy" && e.path().is_dir() {
                return Some("Ren'Py".into());
            }
        }
    }
    None
}

/// The Windows subsystem of the exe's header: 2 for windowed programs, 3 for console ones.
fn subsystem(exe: &Path) -> Option<u16> {
    use std::io::Read;
    let mut head = [0u8; 1024];
    let n = std::fs::File::open(exe).ok()?.read(&mut head).ok()?;
    let at = u32::from_le_bytes(head.get(0x3C..0x40)?.try_into().ok()?) as usize;
    if &head[..2] != b"MZ" || head.get(at..at + 4)? != b"PE\0\0" || at + 24 + 70 > n {
        return None;
    }
    // the optional header follows the 20-byte file header; Subsystem sits at 68 in both PE32 and PE32+
    Some(u16::from_le_bytes(head[at + 24 + 68..at + 24 + 70].try_into().ok()?))
}

/// Why a program is left alone.
#[derive(Debug, PartialEq)]
pub enum Leave {
    Game(String),
    Console,
    System,
    Helper,
    Launcher(String),
    /// Started by a service, a system host, a store, a launcher or a game, named.
    StartedBy(String),
    /// No shell of the user among the processes still running that started it: it may have it once it shows a window.
    Unknown,
    /// The store libraries are still being read for a caller that does not wait for them: nothing is judged yet.
    Unread,
}

/// The helper processes of a multi-process program, told by their command line.
pub fn helper(command_line: &str) -> bool {
    let lower = command_line.to_lowercase();
    HELPERS.iter().any(|h| lower.contains(h))
}

fn name_of(exe: &Path) -> String {
    exe.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// A program in Windows' folder `windir` that is none of its classic tools.
pub fn system_place(exe: &Path, windir: &Path) -> bool {
    let (exe, dir) = (exe.to_string_lossy().to_lowercase(), windir.to_string_lossy().to_lowercase());
    let dir = dir.trim_end_matches('\\');
    exe.starts_with(&format!("{dir}\\")) && !WINDOWS_TOOLS.contains(&name_of(Path::new(&exe)).as_str())
}

/// One of Windows' hosts of other programs' windows, from its own folder.
pub fn shared_host(exe: &Path, windir: &Path) -> bool {
    let name = name_of(exe);
    SHARED_HOSTS.contains(&name.as_str()) && exe.to_string_lossy().eq_ignore_ascii_case(&windir.join("System32").join(&name).to_string_lossy())
}

/// Windows' folder, as Windows tells it: the elevated watcher takes none from the environment, the user's to write.
pub fn windir() -> PathBuf {
    let mut buf = [0u16; 260];
    let n = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() { PathBuf::from(r"C:\Windows") } else { PathBuf::from(String::from_utf16_lossy(&buf[..n])) }
}

/// The programs' shared data folder, as Windows tells it.
fn program_data() -> Option<PathBuf> {
    unsafe {
        let mut p = std::ptr::null_mut();
        let found = SHGetKnownFolderPath(&FOLDERID_ProgramData, 0, std::ptr::null_mut(), &mut p) == 0;
        let dir = found.then(|| PathBuf::from(String::from_utf16_lossy(std::slice::from_raw_parts(p, (0..).take_while(|&i| *p.add(i) != 0).count()))));
        CoTaskMemFree(p.cast());
        dir
    }
}

/// A game store, or a launcher by its name.
pub fn launcher(exe: &Path) -> Option<String> {
    let name = name_of(exe);
    (STORES.contains(&name.as_str()) || name.contains("launcher") && !SHELLS.contains(&name.as_str())).then(|| exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
}

/// One of the processes that started a program, its parent first: its exe, whether it runs in the services' session and
/// whether as a packaged app.
#[derive(Clone)]
pub struct Ancestor {
    /// Its exe, or only its name once gone, or nothing when what it was cannot be told.
    pub exe: PathBuf,
    pub services: bool,
    pub packaged: bool,
    /// Left alone as a store, a launcher, a game or what one of them started, or gone and never seen.
    pub refused: bool,
}

/// The test, with the store libraries kept a while.
pub struct Filter {
    libs: Vec<PathBuf>,
    read: Option<Instant>,
    /// Reading them can wait on a drive or a share: a caller that must not wait gets them from a thread.
    waits: bool,
    reading: Option<Receiver<Vec<PathBuf>>>,
    /// What marks each console program and each starter `passes_on` was asked about as a game, kept as long as the
    /// libraries: consoles start in bursts.
    games: HashMap<PathBuf, Option<String>>,
}

impl Default for Filter {
    fn default() -> Self {
        Self::new()
    }
}

impl Filter {
    pub fn new() -> Self {
        Self { libs: Vec::new(), read: None, waits: true, reading: None, games: HashMap::new() }
    }

    /// For a thread that must never wait for the libraries, as a window's: until they are read, every program it
    /// asks about is `Leave::Unread`. Their first reading starts now.
    pub fn unblocking() -> Self {
        Self { waits: false, reading: read_soon(), ..Self::new() }
    }

    /// With these libraries for good: for tests.
    pub fn with(libs: Vec<PathBuf>) -> Self {
        Self { libs, read: Some(Instant::now() + LIBRARIES_FOR * 1000), ..Self::new() }
    }

    /// Whether the libraries are known, read again once old.
    fn libraries_known(&mut self) -> bool {
        match self.reading.as_ref().map(Receiver::try_recv) {
            Some(Ok(libs)) => {
                (self.libs, self.read, self.reading) = (libs, Some(Instant::now()), None);
                self.games.clear();
            }
            Some(Err(TryRecvError::Disconnected)) => self.reading = None,
            _ => {}
        }
        if self.read.is_none_or(|t| t.elapsed() > LIBRARIES_FOR) {
            if self.waits {
                (self.libs, self.read) = (libraries(), Some(Instant::now()));
                self.games.clear();
            } else if self.reading.is_none() {
                self.reading = read_soon();
            }
        }
        self.read.is_some()
    }

    /// Why the process of `exe`, started with `command_line`, must not get the module; `None` when it may. `packaged`: it
    /// runs as a packaged app. `ancestry` gives the processes that started it, its parent first, as far as they are still
    /// running or known: asked only when what it is leaves the question open. `windir` is Windows' folder.
    pub fn leave_process(&mut self, exe: &Path, command_line: &str, packaged: bool, windir: &Path, ancestry: impl FnOnce() -> Vec<Ancestor>) -> Option<Leave> {
        match self.leave_start(exe, command_line, windir) {
            None => self.leave_ancestry(&ancestry(), packaged),
            // a console's window goes with the program it serves, its parent
            Some(Leave::Unknown) if name_of(exe) == "conhost.exe" => match self.leave_ancestry(&ancestry(), false) {
                Some(Leave::StartedBy(by)) => Some(Leave::StartedBy(by)),
                _ => Some(Leave::Unknown),
            },
            why => why,
        }
    }

    /// Whether a program left alone as a system or console one passes a refusal on to what it starts, by its `parent`: a
    /// store, a launcher, a game, or a process refused as one of them started, outside the services' session.
    pub fn passes_on(&mut self, parent: &Ancestor) -> bool {
        if parent.services {
            return false;
        }
        if parent.refused && !parent.exe.as_os_str().is_empty() || launcher(&parent.exe).is_some() {
            return true;
        }
        self.cached_game(&parent.exe).is_some()
    }

    /// Why a process that `leave_start` lets have the module, started by `ancestors`, must not get it.
    pub fn leave_ancestry(&mut self, ancestors: &[Ancestor], packaged: bool) -> Option<Leave> {
        // Windows starts every packaged app from a service host
        if packaged {
            return Some(Leave::Unknown);
        }
        for a in ancestors {
            let name = name_of(&a.exe);
            let user = !a.services && !a.refused;
            if user && SHELLS.contains(&name.as_str()) {
                return None;
            }
            let games = launcher(&a.exe).is_some() || self.game(&a.exe).is_some();
            // a packaged app of the user's, as Settings or Terminal, opens programs as a shell does
            if user && a.packaged && !games {
                return None;
            }
            let started = a.refused || a.services || HOSTS.contains(&name.as_str()) || games;
            if started {
                return Some(Leave::StartedBy(a.exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
            }
        }
        Some(Leave::Unknown)
    }

    /// Why the program `exe`, started with `command_line`, must not get the module whatever started it; `None` when it
    /// may. `windir` is Windows' folder.
    pub fn leave_start(&mut self, exe: &Path, command_line: &str, windir: &Path) -> Option<Leave> {
        if shared_host(exe, windir) {
            return Some(Leave::Unknown);
        }
        if system_place(exe, windir) {
            return Some(Leave::System);
        }
        if helper(command_line) {
            return Some(Leave::Helper);
        }
        if let Some(l) = launcher(exe) {
            return Some(Leave::Launcher(l));
        }
        self.leave(exe)
    }

    /// Why `exe` must not get the module, `None` when it may.
    pub fn leave(&mut self, exe: &Path) -> Option<Leave> {
        let name = exe.file_name()?.to_string_lossy().to_lowercase();
        if SYSTEM.contains(&name.as_str()) {
            return Some(Leave::System);
        }
        if subsystem(exe) != Some(2) {
            return Some(self.cached_game(exe).map_or(Leave::Console, Leave::Game));
        }
        if !self.libraries_known() {
            return Some(Leave::Unread);
        }
        self.game(exe).map(Leave::Game)
    }

    /// `game`, from what was found already while the libraries are the same.
    fn cached_game(&mut self, exe: &Path) -> Option<String> {
        if let Some(game) = self.games.get(exe) {
            return game.clone();
        }
        let game = self.game(exe);
        // known once the libraries are, as `game` only tells then
        if self.read.is_some() {
            self.games.insert(exe.to_path_buf(), game.clone());
        }
        game
    }

    /// What marks `exe` as a game, console or not: a store library holding it, or what ships beside it. Windows' folder
    /// holds none.
    fn game(&mut self, exe: &Path) -> Option<String> {
        let lower = exe.to_string_lossy().to_lowercase();
        if !self.libraries_known() || lower.starts_with(&format!("{}\\", windir().to_string_lossy().to_lowercase().trim_end_matches('\\'))) {
            return None;
        }
        if let Some(lib) = self.libs.iter().find(|l| lower.starts_with(&l.to_string_lossy().to_lowercase())) {
            return Some(format!("store library {}", lib.display()));
        }
        marks(exe, &self.libs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gui_exe(at: &Path) {
        // the smallest header `subsystem` reads: MZ, the PE offset, PE, a file header, the subsystem
        let mut b = vec![0u8; 1024];
        b[..2].copy_from_slice(b"MZ");
        b[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        b[0x80 + 24 + 68] = 2;
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, b).unwrap();
    }

    #[test]
    fn games_are_told_by_what_ships_beside_them() {
        let root = std::env::temp_dir().join(format!("winfx-games-{}", std::process::id()));
        let lib = root.join("lib");
        let mut f = Filter::with(vec![lib.clone()]);
        let app = root.join(r"Tools\App\app.exe");
        gui_exe(&app);
        assert_eq!(f.leave(&app), None);
        let ac = root.join(r"Shooter\Binaries\Win64\shooter.exe");
        gui_exe(&ac);
        std::fs::create_dir_all(root.join(r"Shooter\EasyAntiCheat")).unwrap();
        assert!(matches!(f.leave(&ac), Some(Leave::Game(w)) if w.contains("EasyAntiCheat")));
        let server = root.join(r"Shooter\Binaries\Win64\server.exe");
        std::fs::write(&server, b"MZ").unwrap();
        assert!(matches!(f.leave(&server), Some(Leave::Game(w)) if w.contains("EasyAntiCheat")), "a console game, or one whose header cannot be read");
        assert!(matches!(f.leave(&server), Some(Leave::Game(_))), "the same, found once");
        assert_eq!(f.leave(&root.join(r"Tools\App\cli.exe")), Some(Leave::Console));
        let unity = root.join(r"Indie\indie.exe");
        gui_exe(&unity);
        std::fs::write(root.join(r"Indie\UnityPlayer.dll"), b"").unwrap();
        assert_eq!(f.leave(&unity), Some(Leave::Game("Unity".into())));
        let stored = lib.join(r"Some Game\game.exe");
        gui_exe(&stored);
        assert!(matches!(f.leave(&stored), Some(Leave::Game(w)) if w.starts_with("store library")));
        for (exe, beside, why) in [
            (r"Roblox\version-1\RobloxPlayerBeta.exe", "RobloxPlayerBeta.dll", "anti-cheat RobloxPlayerBeta.dll"),
            (r"osu!\osu!.exe", "osu!auth.dll", "anti-cheat osu!auth.dll"),
            (r"Maker\maker.exe", "data.win", "GameMaker"),
            (r"Love\balls.exe", "love.dll", "LOVE"),
            (r"Godot\Knight.exe", "knight.pck", "Godot"),
        ] {
            let exe = root.join(exe);
            gui_exe(&exe);
            std::fs::write(exe.with_file_name(beside), b"").unwrap();
            assert_eq!(f.leave(&exe), Some(Leave::Game(why.into())), "{beside}");
        }
        let other = root.join(r"Godot\tool.exe");
        gui_exe(&other);
        assert_eq!(f.leave(&other), None, "a pack named after another exe");
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn leave_process(f: &mut Filter, exe: &Path, command_line: &str, ancestors: &[Ancestor], packaged: bool, windir: &Path) -> Option<Leave> {
        f.leave_process(exe, command_line, packaged, windir, || ancestors.to_vec())
    }

    fn of(exe: &str, services: bool) -> Ancestor {
        Ancestor { exe: PathBuf::from(exe), services, packaged: false, refused: false }
    }

    #[test]
    fn only_what_the_user_starts_gets_the_module() {
        let root = std::env::temp_dir().join(format!("winfx-pick-{}", std::process::id()));
        let windir = root.join("Windows");
        let mut f = Filter::with(Vec::new());
        let user = [of(r"C:\Windows\explorer.exe", false)];
        let claude = root.join(r"Claude\claude.exe");
        gui_exe(&claude);
        assert_eq!(leave_process(&mut f, &claude, r#""claude.exe""#, &user, false, &windir), None);
        assert_eq!(leave_process(&mut f, &claude, r#""claude.exe" --type=renderer --user-data-dir=x"#, &[of(claude.to_str().unwrap(), false)], false, &windir), Some(Leave::Helper));
        assert_eq!(leave_process(&mut f, &claude, r#""claude.exe" --type=gpu-process"#, &user, false, &windir), Some(Leave::Helper));
        let webview = root.join(r"EdgeWebView\msedgewebview2.exe");
        gui_exe(&webview);
        assert_eq!(leave_process(&mut f, &webview, r#""msedgewebview2.exe" --embedded-browser-webview=1 --webview-exe-name=x.exe"#, &user, false, &windir), Some(Leave::Helper));
        let wolf = root.join(r"LibreWolf\librewolf.exe");
        gui_exe(&wolf);
        assert_eq!(leave_process(&mut f, &wolf, r#""librewolf.exe""#, &user, false, &windir), None);
        assert_eq!(leave_process(&mut f, &wolf, r#""librewolf.exe" -contentproc --channel=1 tab"#, &[of(wolf.to_str().unwrap(), false)], false, &windir), Some(Leave::Helper));
        for sys in [r"System32\svchost.exe", r"System32\RuntimeBroker.exe", r"System32\dllhost.exe", r"System32\taskhostw.exe", r"System32\ShellHost.exe", r"SystemApps\ShellAppRuntime.exe", r"System32\DriverStore\FileRepository\x\RtkAudUService64.exe"] {
            let exe = windir.join(sys);
            gui_exe(&exe);
            assert_eq!(leave_process(&mut f, &exe, "", &user, false, &windir), Some(Leave::System), "{sys}");
        }
        let notepad = windir.join(r"System32\notepad.exe");
        gui_exe(&notepad);
        assert_eq!(leave_process(&mut f, &notepad, "notepad.exe", &user, false, &windir), None);
        let steam = root.join(r"Steam\steam.exe");
        gui_exe(&steam);
        assert_eq!(leave_process(&mut f, &steam, "", &user, false, &windir), Some(Leave::Launcher("steam.exe".into())));
        let vodka = root.join(r"Games\Vodka\vodka-launcher.exe");
        gui_exe(&vodka);
        assert_eq!(leave_process(&mut f, &vodka, "", &user, false, &windir), Some(Leave::Launcher("vodka-launcher.exe".into())));
        let game = root.join(r"Games\Vodka\vodka.exe");
        gui_exe(&game);
        assert_eq!(leave_process(&mut f, &game, "", &[of(vodka.to_str().unwrap(), false), of(r"C:\Windows\explorer.exe", false)], false, &windir), Some(Leave::StartedBy("vodka-launcher.exe".into())));
        let gone = Ancestor { exe: PathBuf::from("Battle.net.exe"), services: false, packaged: false, refused: true };
        assert_eq!(leave_process(&mut f, &game, "", &[gone], false, &windir), Some(Leave::StartedBy("Battle.net.exe".into())), "its launcher gone, still what a launcher started");
        let shooter = root.join(r"Games\Shooter\shooter.exe");
        gui_exe(&shooter);
        std::fs::create_dir_all(root.join(r"Games\Shooter\EasyAntiCheat")).unwrap();
        assert_eq!(leave_process(&mut f, &game, "", &[of(shooter.to_str().unwrap(), false), of(r"C:\Windows\explorer.exe", false)], false, &windir), Some(Leave::StartedBy("shooter.exe".into())), "what a game starts");
        for store in ["itch.exe", "heroic.exe", "Amazon Games.exe", "Amazon Games UI.exe", "LaunchBox.exe", "BigBox.exe", "Playnite.FullscreenApp.exe"] {
            let exe = root.join("Stores").join(store);
            gui_exe(&exe);
            assert_eq!(leave_process(&mut f, &exe, "", &user, false, &windir), Some(Leave::Launcher(store.into())));
            assert_eq!(leave_process(&mut f, &game, "", &[of(exe.to_str().unwrap(), false)], false, &windir), Some(Leave::StartedBy(store.into())));
        }
        let tool = root.join(r"Vendor\tray.exe");
        gui_exe(&tool);
        assert_eq!(leave_process(&mut f, &tool, "", &[of(r"C:\Vendor\container.exe", true)], false, &windir), Some(Leave::StartedBy("container.exe".into())));
        assert_eq!(leave_process(&mut f, &tool, "", &[of(r"C:\Windows\System32\svchost.exe", false)], false, &windir), Some(Leave::StartedBy("svchost.exe".into())));
        assert_eq!(leave_process(&mut f, &tool, "", &[of(claude.to_str().unwrap(), false), of(r"C:\Program Files\ArasakaOS\arasaka-shell.exe", false), of(r"C:\Windows\System32\svchost.exe", false)], false, &windir), None, "what the shell starts is the user's, whatever started the shell");
        assert_eq!(leave_process(&mut f, &tool, "", &[of(r"C:\Windows\SystemApps\ShellAppRuntime.exe", false), of(r"C:\Windows\System32\sihost.exe", false)], false, &windir), None);
        assert_eq!(leave_process(&mut f, &tool, "", &[], false, &windir), Some(Leave::Unknown));
        let untold = Ancestor { exe: PathBuf::new(), services: false, packaged: false, refused: true };
        assert_eq!(leave_process(&mut f, &tool, "", &[untold], false, &windir), Some(Leave::StartedBy(String::new())), "started by a process gone that nothing tells");
        assert_eq!(leave_process(&mut f, &tool, "", &[of("rs-launcher.exe", false)], false, &windir), None, "a shell gone, known by its name");
        let opened = Ancestor { refused: true, ..of(r"C:\Windows\explorer.exe", false) };
        assert_eq!(leave_process(&mut f, &tool, "", &[opened, of(vodka.to_str().unwrap(), false)], false, &windir), Some(Leave::StartedBy("explorer.exe".into())), "a game a launcher opens through explorer");
        let terminal = Ancestor { packaged: true, ..of(r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_1\WindowsTerminal.exe", false) };
        assert_eq!(leave_process(&mut f, &tool, "", &[terminal, of(r"C:\Windows\System32\svchost.exe", true)], false, &windir), None, "what a packaged app of the user's opens");
        let store = Ancestor { packaged: true, ..of(r"C:\Program Files\WindowsApps\Microsoft.GamingApp_1\XboxPcApp.exe", false) };
        assert_eq!(leave_process(&mut f, &tool, "", &[store, of(r"C:\Windows\System32\svchost.exe", true)], false, &windir), Some(Leave::StartedBy("XboxPcApp.exe".into())), "a packaged store is no shell");
        let packaged_service = Ancestor { packaged: true, ..of(r"C:\Program Files\WindowsApps\Vendor_1\agent.exe", true) };
        assert_eq!(leave_process(&mut f, &tool, "", &[packaged_service], false, &windir), Some(Leave::StartedBy("agent.exe".into())));
        assert!(f.passes_on(&of(vodka.to_str().unwrap(), false)) && f.passes_on(&of(shooter.to_str().unwrap(), false)), "a launcher or a game opening a program through explorer");
        assert!(f.passes_on(&Ancestor { refused: true, ..of("Agent.exe", false) }), "what a launcher started");
        assert!(!f.passes_on(&Ancestor { exe: PathBuf::new(), services: false, packaged: false, refused: true }), "never one nothing tells of");
        assert!(!f.passes_on(&Ancestor { refused: true, ..of(r"C:\Windows\System32\svchost.exe", true) }), "never a service");
        assert!(!f.passes_on(&of(r"C:\Windows\System32\userinit.exe", false)));
        assert_eq!(leave_process(&mut f, &tool, "", &[of(r"C:\Updater\update.exe", false)], false, &windir), Some(Leave::Unknown));
        let packaged = root.join(r"WindowsApps\Microsoft.WindowsNotepad_1\Notepad\Notepad.exe");
        gui_exe(&packaged);
        let dcom = [of(r"C:\Windows\System32\svchost.exe", true)];
        assert_eq!(leave_process(&mut f, &packaged, "", &dcom, true, &windir), Some(Leave::Unknown), "a packaged app once it shows a window");
        assert_eq!(leave_process(&mut f, &packaged, "", &dcom, false, &windir), Some(Leave::StartedBy("svchost.exe".into())), "what a service starts");
        let xbox = root.join(r"WindowsApps\Microsoft.GamingApp_1\XboxPcApp.exe");
        gui_exe(&xbox);
        assert_eq!(leave_process(&mut f, &xbox, "", &dcom, true, &windir), Some(Leave::Launcher("XboxPcApp.exe".into())), "a store, packaged or not");
        for (host, starters) in [("ApplicationFrameHost.exe", &dcom), ("conhost.exe", &user)] {
            let real = windir.join("System32").join(host);
            gui_exe(&real);
            assert_eq!(leave_process(&mut f, &real, "", starters, false, &windir), Some(Leave::Unknown), "{host} once it shows a window");
            let copy = root.join("Elsewhere").join(host);
            gui_exe(&copy);
            assert_eq!(leave_process(&mut f, &copy, "", &dcom, false, &windir), Some(Leave::StartedBy("svchost.exe".into())), "a copy of {host} is no host");
        }
        let conhost = windir.join(r"System32\conhost.exe");
        let server = root.join(r"Games\Shooter\server.exe");
        std::fs::write(&server, b"MZ").unwrap();
        assert_eq!(leave_process(&mut f, &conhost, "", &[of(server.to_str().unwrap(), false), of(r"C:\Windows\explorer.exe", false)], false, &windir), Some(Leave::StartedBy("server.exe".into())), "the console of a console game");
        assert_eq!(leave_process(&mut f, &conhost, "", &[of(r"C:\Tools\cli.exe", false), of(steam.to_str().unwrap(), false)], false, &windir), Some(Leave::StartedBy("steam.exe".into())), "the console of what a store started");
        let untold = Ancestor { exe: PathBuf::new(), services: false, packaged: false, refused: true };
        assert_eq!(leave_process(&mut f, &conhost, "", &[of(r"C:\Tools\cli.exe", false), untold], false, &windir), Some(Leave::StartedBy(String::new())));
        assert_eq!(leave_process(&mut f, &conhost, "", &dcom, false, &windir), Some(Leave::StartedBy("svchost.exe".into())), "a service's console");
        let service_host = windir.join(r"System32\svchost.exe");
        assert_eq!(leave_process(&mut f, &service_host, "", &dcom, true, &windir), Some(Leave::System), "packaged or not, the system stays out");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn what_the_shell_starts_is_judged_like_what_the_watcher_sees() {
        let root = std::env::temp_dir().join(format!("winfx-start-{}", std::process::id()));
        let windir = root.join("Windows");
        let mut f = Filter::with(Vec::new());
        let steam = root.join(r"Steam\steam.exe");
        gui_exe(&steam);
        assert_eq!(f.leave_start(&steam, "", &windir), Some(Leave::Launcher("steam.exe".into())));
        let mstsc = windir.join(r"System32\mstsc.exe");
        gui_exe(&mstsc);
        assert_eq!(f.leave_start(&mstsc, "", &windir), Some(Leave::System));
        let notepad = windir.join(r"System32\notepad.exe");
        gui_exe(&notepad);
        assert_eq!(f.leave_start(&notepad, "", &windir), None);
        let app = root.join(r"App\app.exe");
        gui_exe(&app);
        assert_eq!(f.leave_start(&app, "--type=renderer", &windir), Some(Leave::Helper));
        assert_eq!(f.leave_start(&app, "", &windir), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_window_thread_never_waits_for_the_libraries() {
        let root = std::env::temp_dir().join(format!("winfx-unread-{}", std::process::id()));
        let app = root.join(r"App\app.exe");
        gui_exe(&app);
        assert_eq!(Filter { waits: false, ..Filter::new() }.leave(&app), Some(Leave::Unread), "nothing read yet");
        let mut f = Filter::unblocking();
        let since = Instant::now();
        let mut why = f.leave(&app);
        while why == Some(Leave::Unread) && since.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(20));
            why = f.leave(&app);
        }
        assert_eq!(why, None, "judged once they are read");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn console_and_system_programs_are_left_alone() {
        let mut f = Filter::with(Vec::new());
        assert_eq!(f.leave(Path::new(r"C:\Windows\System32\cmd.exe")), Some(Leave::Console));
        assert_eq!(f.leave(Path::new(r"C:\Windows\System32\dwm.exe")), Some(Leave::System));
        assert_eq!(f.leave(Path::new(r"C:\Windows\System32\notepad.exe")), None);
    }
}
