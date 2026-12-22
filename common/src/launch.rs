//! Starting things the way the shell does, without relying on Explorer being the shell.
//!
//! `explorer.exe <target>` is how WinRust hands most targets over: it starts paths, shortcuts, shell addresses and protocol
//! URIs (`ms-settings:`) with the desktop user's normal, unelevated token. A program is the exception — Explorer treats it
//! as a path to show, and when Explorer is not the shell (WinRust replaces it: see `rust-explorer`) the command only opens
//! a folder window and Windows never starts the program. That is why "Terminal" in the Win+X menu opened the file manager,
//! and why the installer's own "start it now" steps started nothing at all.
//!
//! [`program`] starts those the way Explorer would. From an elevated caller (the bar runs as admin, so does the installer)
//! the program gets the session's own token, borrowed from sihost.exe (or Explorer), so it can still ask UAC for more.
//! `runas /trustlevel:0x20000` made a "basic user" token out of the caller's admin one instead, and UAC cannot raise that:
//! an app opened from the bar that asked for admin rights got a copy without them, quietly (WinRust Disk relaunched
//! itself that way forever). Other callers keep `runas /trustlevel`; ShellExecuteExW is the last resort.

use std::{path::Path, process::Command};

/// CreateProcessW flag: no console window for the helper.
const NO_WINDOW: u32 = 0x0800_0000;

/// Set in the environment of the copy [`drop_admin`] starts.
const DROPPED: &str = "ARASAKA_DROPPED_ADMIN";
/// The longest command line CreateProcessWithTokenW takes, in UTF-16 units.
const TOKEN_CMDLINE: usize = 1024;

/// The extensions Explorer, not being the shell, opens as a folder instead of starting the program.
const PROGRAM_EXTS: [&str; 7] = ["exe", "com", "scr", "bat", "cmd", "msc", "cpl"];

fn ext_of(target: &str) -> String {
    match target.trim().trim_matches('"').rsplit_once('.') {
        Some((_, ext)) => ext.trim().to_ascii_lowercase(),
        None => String::new(),
    }
}

/// True for the targets [`program`] has to start itself: `wt.exe`, `taskmgr.exe`, `devmgmt.msc`, `powercfg.cpl`, a `.bat`.
pub fn is_program(target: &str) -> bool {
    let t = target.trim().trim_matches('"');
    if t.is_empty() || is_uri(t) {
        return false;
    }
    PROGRAM_EXTS.contains(&ext_of(t).as_str())
}

/// A protocol URI or a shell address: the shell's, even when its host name ends in `.com` like an exe would.
fn is_uri(t: &str) -> bool {
    if t.contains("://") || t.starts_with("::") {
        return true;
    }
    match t.find(':') {
        Some(i) if (1..8).contains(&i) && !(i == 1 && (t[i + 1..].starts_with('\\') || t[i + 1..].starts_with('/'))) => {
            t[..i].chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
        }
        _ => false,
    }
}

/// The applet path given to `control.exe`: a full path stays as it is, a bare name gets System32.
fn cpl_target(target: &str) -> String {
    if target.contains(['\\', '/', ':']) {
        target.to_string()
    } else {
        format!("{}\\System32\\{}", std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()), target)
    }
}

/// A bare program name resolves to System32 when it exists there (`taskmgr.exe` from the Win+X menu):
/// CreateProcessWithTokenW and runas need a real file path (#1000).
fn exe_target(target: &str) -> String {
    if target.contains(['\\', '/', ':']) {
        return target.to_string();
    }
    let full = format!("{}\\System32\\{}", std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()), target);
    if Path::new(&full).is_file() { full } else { target.to_string() }
}

/// Starts a program with the desktop user's normal token, without a UAC prompt: true when something was started.
/// `runas` starts executables only (it cannot pass them arguments), so the console and control-panel files go through the
/// shell's own association, which is also where their elevation comes from.
/// `control.exe appwiz.cpl` finds the applet in System32 and hosts it the way the Run box does; a bare `.cpl` file
/// handed to ShellExecuteW has no "open" verb on Windows 11 (SE_ERR_NOASSOC, returns 31), so it is mapped to `control.exe`.
pub fn program(target: &str) -> bool {
    use std::os::windows::process::CommandExt;
    let target = target.trim().trim_matches('"');
    if target.is_empty() {
        return false;
    }
    if ext_of(target) == "cpl" {
        // keep the applet path as the argument: `control.exe "C:\\Windows\\System32\\appwiz.cpl"` works for a full path too
        let cpl = cpl_target(target);
        if elevated() && as_session_user(&format!("\"control.exe\" \"{cpl}\""), false) {
            return true;
        }
        if shell_execute_args("control.exe", &cpl) {
            return true;
        }
    }
    // without admin rights there is nothing to drop, and the "basic user" token of runas keeps Firefox-family
    // browsers from starting
    if elevated() && matches!(ext_of(target).as_str(), "exe" | "com" | "scr") {
        let exe = exe_target(target);
        return as_session_user(&format!("\"{exe}\""), false)
            || Command::new("runas").args(["/trustlevel:0x20000", &exe]).creation_flags(NO_WINDOW).spawn().is_ok();
    }
    let ext = ext_of(target);
    if matches!(ext.as_str(), "bat" | "cmd" | "msc") && elevated() {
        // never with the caller's admin rights: no ShellExecute fallback here
        let line = script_line(&exe_target("cmd.exe"), &exe_target(target), ext == "msc");
        return as_session_user(&line, false) || Command::new("runas").args(["/trustlevel:0x20000", &line]).creation_flags(NO_WINDOW).spawn().is_ok();
    }
    shell_execute(target)
}

/// cmd.exe runs a batch file; a console file goes through `start`, the shell, which asks UAC for mmc as usual.
fn script_line(cmd: &str, file: &str, console_file: bool) -> String {
    if console_file { format!("\"{cmd}\" /d /c start \"\" \"{file}\"") } else { format!("\"{cmd}\" /d /s /c \"\"{file}\"\"") }
}

/// Starts an executable with arguments using the desktop user's normal token.
pub fn executable_args(exe: &Path, args: &[&str]) -> bool {
    use std::{os::windows::process::CommandExt, process::Stdio};
    if elevated() {
        let mut cmdline = quoted_arg(&exe.to_string_lossy());
        for arg in args {
            cmdline.push(' ');
            cmdline.push_str(&quoted_arg(arg));
        }
        return as_session_user(&cmdline, false)
            || Command::new("runas").args(["/trustlevel:0x20000", &cmdline]).creation_flags(NO_WINDOW).spawn().is_ok();
    }
    Command::new(exe).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok()
}

/// The longest command line CreateProcess takes is 32767 UTF-16 units with its closing NUL; this leaves room.
const MAX_CMDLINE: usize = 32_000;

fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Keep the shortcut's arguments intact, including profiles and quoted paths.
fn shortcut_line(exe: &str, args: &str) -> String {
    let mut line = quoted_arg(exe);
    if !args.trim().is_empty() {
        line.push(' ');
        line.push_str(args.trim());
    }
    line
}

/// Shift+click starts one instance, even with no files. A non-program shortcut goes to the shell as a shortcut,
/// never as the executable its icon may have come from. Neither path falls back to the elevated bar's own token.
pub fn new_instance(exe: &str, args: &str, shortcut: &str) -> bool {
    if !exe.is_empty() && start_line(&shortcut_line(exe, args), exe, args) {
        return true;
    }
    !shortcut.is_empty() && executable_args(Path::new("explorer.exe"), &[shortcut])
}

/// The command lines that start `exe` with `args` (what its shortcut passes, as the shortcut has it) on each of `files`,
/// the way Windows opens what is dropped on a program's button. A long drop is split into several lines so none goes over
/// the limit; one file is never split. No files, no line.
pub fn file_command_lines(exe: &str, args: &str, files: &[String]) -> Vec<String> {
    let head = shortcut_line(exe, args);
    let mut lines = Vec::new();
    let (mut line, mut n) = (head.clone(), 0);
    for file in files {
        let q = quoted_arg(file);
        if n > 0 && units(&line) + 1 + units(&q) > MAX_CMDLINE {
            lines.push(std::mem::replace(&mut line, head.clone()));
            n = 0;
        }
        line.push(' ');
        line.push_str(&q);
        n += 1;
    }
    if n > 0 {
        lines.push(line);
    }
    lines
}

/// Opens `files` with the program `exe` (and the `args` its shortcut passes), as a drop on its taskbar button does, using the
/// desktop user's normal token: from an elevated bar the app must not come up elevated with a file that was dragged in from
/// a normal window. True when something was started.
pub fn open_files_with(exe: &str, args: &str, files: &[String]) -> bool {
    let mut started = false;
    for line in file_command_lines(exe, args, files) {
        started |= start_line(&line, exe, &line_params(&line));
    }
    started
}

/// What follows the program in a command line made by `file_command_lines`.
fn line_params(line: &str) -> String {
    // the head is `"exe"` plus the shortcut's arguments; the parameters for ShellExecute are everything after the exe
    line.strip_prefix('"').and_then(|r| r.find('"').map(|i| r[i + 1..].trim().to_string())).unwrap_or_default()
}

fn start_line(line: &str, exe: &str, params: &str) -> bool {
    use std::os::windows::process::CommandExt;
    if elevated() {
        // never the bar's own rights, and no ShellExecute fallback (it would start an app that wants admin silently elevated)
        return as_session_user(line, false) || Command::new("runas").args(["/trustlevel:0x20000", line]).creation_flags(NO_WINDOW).spawn().is_ok();
    }
    // an app that asks for admin rights cannot be created with CreateProcessW; the shell starts it (and asks UAC)
    create_process(line) || shell_execute_args(exe, params)
}

/// CreateProcessW on a complete command line, with the caller's own token.
fn create_process(line: &str) -> bool {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW},
    };
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let mut cmd: Vec<u16> = line.encode_utf16().chain([0]).collect();
        let ok = CreateProcessW(std::ptr::null(), cmd.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, 0, std::ptr::null(), std::ptr::null(), &si, &mut pi) != 0;
        if ok {
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
        }
        ok
    }
}

/// [`executable_args`] with the arguments as one command line, kept as written (a jump list task's own, such as
/// `--incognito` or `--profile-directory="Profile 1"`), again with the desktop user's normal token.
pub fn executable_cmdline(exe: &Path, args: &str) -> bool {
    use std::{os::windows::process::CommandExt, process::Stdio};
    if args.trim().is_empty() {
        return executable_args(exe, &[]);
    }
    if elevated() {
        let cmdline = format!("{} {args}", quoted_arg(&exe.to_string_lossy()));
        return as_session_user(&cmdline, false)
            || Command::new("runas").args(["/trustlevel:0x20000", &cmdline]).creation_flags(NO_WINDOW).spawn().is_ok();
    }
    Command::new(exe).raw_arg(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok()
}

/// Windows doubles backslashes before a literal quote or the closing quote of an argument.
fn quoted_arg(arg: &str) -> String {
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in arg.chars() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        out.extend(std::iter::repeat_n('\\', if c == '"' { 2 * slashes + 1 } else { slashes }));
        out.push(c);
        slashes = 0;
    }
    out.extend(std::iter::repeat_n('\\', 2 * slashes));
    out.push('"');
    out
}

/// Starts this program again, with the same arguments, under the session's own token when it has admin rights: an
/// elevated app that opens a folder starts the file manager with its rights, and a double-click there would start
/// anything with them, without UAC asking. True when the unelevated copy started and this one is to end. The copy never
/// starts another, whatever its token says: with UAC off, an admin token may not read as elevated.
pub fn drop_admin() -> bool {
    if std::env::var_os(DROPPED).is_some() {
        // what the copy starts in turn may drop its own rights
        unsafe { std::env::remove_var(DROPPED) };
        return false;
    }
    elevated() && std::env::current_exe().is_ok_and(|exe| {
        let line = unsafe {
            let at = windows_sys::Win32::System::Environment::GetCommandLineW();
            String::from_utf16_lossy(std::slice::from_raw_parts(at, (0..).take_while(|&i| *at.add(i) != 0).count()))
        };
        as_session_user(&format!("\"{}\" {}", exe.display(), args_of(&line)), true)
    })
}

/// The arguments of command line `line`, as written: the program name ends at its closing quote, or else at the first
/// space, and holds no escapes.
fn args_of(line: &str) -> &str {
    let rest = match line.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').map_or("", |(_, r)| r),
        None => line.split_once([' ', '\t']).map_or("", |(_, r)| r),
    };
    rest.trim_start()
}

/// This process really has admin rights: the Administrators group is on. The "basic user" token says it is elevated too
/// (High integrity), but there the group is deny-only.
fn elevated() -> bool {
    unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
}

/// Starts `cmdline` with the token of the session's own shell host (sihost.exe, always there and never elevated; Explorer
/// when it is missing): the token a program started from the desktop gets. Needs an elevated caller (CreateProcessWithTokenW
/// wants SeImpersonatePrivilege). `relaunch`: the copy of [`drop_admin`], never with an elevated token, as UAC turned off
/// gives sihost, and marked with `DROPPED`. False when nothing was started, as for a line too long to pass on whole.
fn as_session_user(cmdline: &str, relaunch: bool) -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        Security::{DuplicateTokenEx, SecurityImpersonation, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY, TokenPrimary},
        System::{
            Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
            Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock},
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{CREATE_UNICODE_ENVIRONMENT, CreateProcessWithTokenW, OpenProcess, OpenProcessToken, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW},
        },
    };
    const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    if !fits(&wide(cmdline)) {
        return false;
    }
    unsafe {
        let mut mine = 0u32;
        ProcessIdToSessionId(std::process::id(), &mut mine);
        // the donors in this session, sihost first
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap as isize == -1 {
            return false;
        }
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut donors: Vec<(u8, u32)> = vec![];
        let mut more = Process32FirstW(snap, &mut pe) != 0;
        while more {
            let name = String::from_utf16_lossy(&pe.szExeFile[..pe.szExeFile.iter().position(|&c| c == 0).unwrap_or(0)]).to_lowercase();
            let rank = match name.as_str() {
                "sihost.exe" => Some(0),
                "explorer.exe" => Some(1),
                _ => None,
            };
            let mut s = u32::MAX;
            if let Some(r) = rank
                && ProcessIdToSessionId(pe.th32ProcessID, &mut s) != 0
                && s == mine
            {
                donors.push((r, pe.th32ProcessID));
            }
            more = Process32NextW(snap, &mut pe) != 0;
        }
        CloseHandle(snap);
        donors.sort();
        let dir = std::env::var("USERPROFILE").map(|d| wide(&d)).unwrap_or_else(|_| vec![0]);
        for (_, pid) in donors {
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if p.is_null() {
                continue;
            }
            let (mut tok, mut prim): (HANDLE, HANDLE) = (std::ptr::null_mut(), std::ptr::null_mut());
            let got = OpenProcessToken(p, TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY, &mut tok) != 0;
            CloseHandle(p);
            if !got {
                continue;
            }
            if relaunch && crate::proc::token_elevated(tok) {
                CloseHandle(tok);
                continue;
            }
            let dup = DuplicateTokenEx(tok, MAXIMUM_ALLOWED, std::ptr::null(), SecurityImpersonation, TokenPrimary, &mut prim) != 0;
            CloseHandle(tok);
            if !dup {
                continue;
            }
            // the user's own environment, as CreateProcessWithTokenW makes it when given none, marked
            let mut block = std::ptr::null_mut();
            let env = (relaunch && CreateEnvironmentBlock(&mut block, prim, 0) != 0).then(|| {
                let at = block as *const u16;
                let len = if *at == 0 { 0 } else { (0..).find(|&i| *at.add(i) == 0 && *at.add(i + 1) == 0).map_or(0, |i| i + 1) };
                let env = with_var(std::slice::from_raw_parts(at, len), &format!("{DROPPED}=1"));
                DestroyEnvironmentBlock(block);
                env
            });
            if relaunch && env.is_none() {
                CloseHandle(prim);
                continue;
            }
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = size_of::<STARTUPINFOW>() as u32;
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let mut cmd = wide(cmdline);
            let env_at = env.as_ref().map_or(std::ptr::null(), |e| e.as_ptr().cast());
            let ok = CreateProcessWithTokenW(prim, 0, std::ptr::null(), cmd.as_mut_ptr(), CREATE_UNICODE_ENVIRONMENT, env_at, dir.as_ptr(), &si, &mut pi) != 0;
            CloseHandle(prim);
            if ok {
                CloseHandle(pi.hProcess);
                CloseHandle(pi.hThread);
                return true;
            }
        }
        false
    }
}

/// Command line `cmd`, NUL included, is short enough for CreateProcessWithTokenW: a longer one would not start the
/// program as asked.
fn fits(cmd: &[u16]) -> bool {
    cmd.len() <= TOKEN_CMDLINE + 1
}

/// The environment block of `entries` (each ending in a NUL) and `var`.
fn with_var(entries: &[u16], var: &str) -> Vec<u16> {
    entries.iter().copied().chain(var.encode_utf16()).chain([0, 0]).collect()
}

/// The shell's own "open" association: the last resort, and the normal way for `.msc` / `.bat`.
fn shell_execute(target: &str) -> bool {
    shell_execute_args(target, "")
}

/// `shell_run("open", file, args)`: true when the shell started it.
fn shell_execute_args(file: &str, args: &str) -> bool {
    shell_run("open", file, args, "", windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL)
}

/// The shell's `verb` on `file`, with `args` and in `dir` unless empty; `show` is a `SW_*`. True when it started. The
/// start is over when it returns, so the calling thread may end right after; a failure shows no dialog.
pub fn shell_run(verb: &str, file: &str, args: &str, dir: &str, show: i32) -> bool {
    use windows_sys::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, file, args_w, dir_w) = (wide(verb), wide(file), wide(args), wide(dir));
    let given = |s: &str, w: &[u16]| if s.is_empty() { std::ptr::null() } else { w.as_ptr() };
    unsafe {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            lpVerb: verb.as_ptr(),
            lpFile: file.as_ptr(),
            lpParameters: given(args, &args_w),
            lpDirectory: given(dir, &dir_w),
            nShow: show,
            ..std::mem::zeroed()
        };
        ShellExecuteExW(&mut info) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::{DROPPED, TOKEN_CMDLINE, args_of, cpl_target, drop_admin, exe_target, file_command_lines, fits, is_program, line_params, shortcut_line, with_var};

    #[test]
    fn new_instance_keeps_shortcut_arguments_without_an_empty_file() {
        let exe = r"C:\Program Files\App\App.exe";
        assert_eq!(shortcut_line(exe, ""), r#""C:\Program Files\App\App.exe""#);
        let args = r#"--profile-directory="Profile 1" --new-window"#;
        assert_eq!(shortcut_line(exe, args), r#""C:\Program Files\App\App.exe" --profile-directory="Profile 1" --new-window"#);
    }

    #[test]
    fn what_is_not_there_is_not_started() {
        let gone = std::env::temp_dir().join("arasaka-not-there.exe");
        assert!(!super::shell_run("open", &gone.to_string_lossy(), "", "", 0));
    }

    #[test]
    fn a_relaunched_copy_never_relaunches() {
        unsafe { std::env::set_var(DROPPED, "1") };
        assert!(!drop_admin(), "marked: stays, whatever its token");
        assert!(std::env::var_os(DROPPED).is_none(), "what it starts is not marked");
    }

    #[test]
    fn the_copy_gets_the_user_environment_and_the_mark() {
        let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(with_var(&w("A=1\0B=2\0"), "M=1"), w("A=1\0B=2\0M=1\0\0"));
        assert_eq!(with_var(&[], "M=1"), w("M=1\0\0"));
    }

    #[test]
    fn a_line_too_long_is_not_cut() {
        assert!(fits(&vec![b'a' as u16; TOKEN_CMDLINE + 1]), "1024 units and the NUL");
        assert!(!fits(&vec![b'a' as u16; TOKEN_CMDLINE + 2]));
        let line = format!("\"C:\\{}\"", "𝄞".repeat(600));
        let wide: Vec<u16> = line.encode_utf16().chain([0]).collect();
        assert!(line.chars().count() < TOKEN_CMDLINE && !fits(&wide), "counted in UTF-16 units");
    }

    #[test]
    fn a_relaunch_keeps_the_arguments_as_written() {
        assert_eq!(args_of(r#""C:\Program Files\ArasakaOS\rust-explorer.exe" /select,"C:\a b\c.txt""#), r#"/select,"C:\a b\c.txt""#);
        assert_eq!(args_of(r#"rust-explorer.exe  "C:\""#), r#""C:\""#);
        assert_eq!(args_of(r#""C:\x y\rust-explorer.exe""#), "");
        assert_eq!(args_of("rust-explorer.exe"), "");
    }

    #[test]
    fn scripts_are_quoted_for_cmd() {
        assert_eq!(super::script_line("c.exe", r"C:\a b\x.bat", false), r#""c.exe" /d /s /c ""C:\a b\x.bat"""#);
        assert_eq!(super::script_line("c.exe", "x.msc", true), r#""c.exe" /d /c start "" "x.msc""#);
    }

    #[test]
    fn programs_are_told_from_shell_targets() {
        for p in ["wt.exe", "taskmgr.exe", r"C:\Windows\System32\taskmgr.exe", "devmgmt.msc", "powercfg.cpl"] {
            assert!(is_program(p), "{p} is a program");
        }
        // these go through explorer.exe like before: it hands them to the shell without needing to be the shell
        for p in ["shell:MyComputerFolder", "ms-settings:", "https://example.com", r"C:\Users", "app.lnk", "regedit"] {
            assert!(!is_program(p), "{p} is not a program");
        }
    }

    #[test]
    fn bare_program_names_resolve_to_system32() {
        let p = exe_target("taskmgr.exe");
        assert!(p.to_lowercase().ends_with(r"\system32\taskmgr.exe"), "{p}");
        assert_eq!(exe_target(r"C:\Windows\System32\taskmgr.exe"), r"C:\Windows\System32\taskmgr.exe");
        assert_eq!(exe_target("no-such-winrust-tool.exe"), "no-such-winrust-tool.exe");
    }

    #[test]
    fn cpl_targets_become_control_args() {
        // the Start list holds C:\Windows\System32\appwiz.cpl; the shell has no "open" verb for a raw .cpl, so it
        // must go to control.exe (see program()): a full path stays as it is, a bare name gets System32
        assert_eq!(cpl_target("appwiz.cpl").to_lowercase(), r"C:\Windows\System32\appwiz.cpl".to_lowercase());
        assert_eq!(cpl_target(r"C:\Windows\System32\appwiz.cpl"), r"C:\Windows\System32\appwiz.cpl");
        assert_eq!(cpl_target(r"D:\tools\test.cpl"), r"D:\tools\test.cpl");
    }

    #[test]
    fn dropped_files_follow_the_program_and_its_arguments() {
        let files = vec![r"C:\Users\me\a b.txt".to_string(), r"D:\x\".to_string()];
        let lines = file_command_lines(r"c:\app\app.exe", r#"--profile-directory="Profile 1""#, &files);
        assert_eq!(lines, vec![r#""c:\app\app.exe" --profile-directory="Profile 1" "C:\Users\me\a b.txt" "D:\x\\""#.to_string()]);
        assert_eq!(line_params(&lines[0]), r#"--profile-directory="Profile 1" "C:\Users\me\a b.txt" "D:\x\\""#);
    }

    #[test]
    fn no_files_no_command_line() {
        assert!(file_command_lines(r"c:\app\app.exe", "", &[]).is_empty());
    }

    #[test]
    fn a_long_drop_is_split_below_the_limit_and_loses_no_file() {
        let files: Vec<String> = (0..2000).map(|i| format!(r"C:\some\folder\with\a\long\path\file number {i}.txt")).collect();
        let lines = file_command_lines(r"c:\app\app.exe", "", &files);
        assert!(lines.len() > 1, "2000 files cannot fit one command line");
        assert!(lines.iter().all(|l| l.encode_utf16().count() <= 32_000));
        let count: usize = lines.iter().map(|l| l.matches("file number").count()).sum();
        assert_eq!(count, files.len());
    }

    #[test]
    fn one_huge_file_name_is_not_split() {
        let file = format!(r"C:\{}.txt", "x".repeat(33_000));
        let lines = file_command_lines(r"c:\app\app.exe", "", &[file, "second.txt".to_string()]);
        assert_eq!(lines.len(), 2, "each of the two goes on its own line");
    }
}
