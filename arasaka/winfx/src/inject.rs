//! Loading the checked module into a process, and starting a program suspended so the module is there before its first
//! window. A 32-bit process gets the 32-bit module through the 32-bit loader, itself checked like the module.
use crate::trust::{self, Module, Refused};
use std::{
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
    System::{
        Diagnostics::Debug::WriteProcessMemory,
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx},
        SystemInformation::IMAGE_FILE_MACHINE_UNKNOWN,
        Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, CreateRemoteThread, GetExitCodeProcess, GetExitCodeThread, IsWow64Process2, PROCESS_INFORMATION, ResumeThread, STARTF_USESHOWWINDOW, STARTUPINFOW, TerminateProcess, WaitForSingleObject},
    },
};

/// The longest a load may take: the loader runs the process's own start-up first when it is suspended.
const LOAD_WAIT: Duration = Duration::from_secs(5);
/// Programs started suspended and not resumed yet.
static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug)]
pub enum Failed {
    Refused(Refused),
    /// A 64-bit process from the 32-bit loader.
    Arch,
    Win32(&'static str, u32),
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Failed::Refused(r) => write!(f, "module refused, {r}"),
            Failed::Arch => write!(f, "a 64-bit process cannot be loaded from a 32-bit one"),
            Failed::Win32(what, code) => write!(f, "{what} failed with error {code}"),
        }
    }
}

fn last(what: &'static str) -> Failed {
    Failed::Win32(what, unsafe { windows_sys::Win32::Foundation::GetLastError() })
}

/// Whether `process` runs as 32-bit on this 64-bit Windows.
// a handle is only passed on: one not valid makes the call fail, nothing is read through it
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn is_wow64(process: HANDLE) -> bool {
    let (mut machine, mut native) = (IMAGE_FILE_MACHINE_UNKNOWN, IMAGE_FILE_MACHINE_UNKNOWN);
    unsafe { IsWow64Process2(process, &mut machine, &mut native) != 0 && machine != IMAGE_FILE_MACHINE_UNKNOWN }
}

/// Loads the module from `dir` into `process` (id `pid`), which must allow creating a thread and writing its memory.
pub fn load(dir: &Path, process: HANDLE, pid: u32) -> Result<(), Failed> {
    let wow = is_wow64(process);
    if cfg!(target_pointer_width = "32") && !wow {
        return Err(Failed::Arch);
    }
    if cfg!(target_pointer_width = "64") && wow {
        return through_loader32(dir, pid);
    }
    let module = Module::open(dir, if wow { trust::MODULE_32 } else { trust::MODULE_64 }).map_err(Failed::Refused)?;
    remote_load(process, &module.path)
}

/// The 32-bit loader beside the module does the load, held unchanged while it runs.
fn through_loader32(dir: &Path, pid: u32) -> Result<(), Failed> {
    let loader = Module::open(dir, trust::LOADER_32).map_err(Failed::Refused)?;
    let mut cmd = crate::wide(&format!("\"{}\" --load {pid}", loader.path.display()));
    unsafe {
        let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..std::mem::zeroed() };
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        if CreateProcessW(null(), cmd.as_mut_ptr(), null(), null(), 0, CREATE_NO_WINDOW, null(), null(), &si, &mut pi) == 0 {
            return Err(last("starting the 32-bit loader"));
        }
        CloseHandle(pi.hThread);
        let done = WaitForSingleObject(pi.hProcess, LOAD_WAIT.as_millis() as u32) == WAIT_OBJECT_0;
        let mut code = 1u32;
        GetExitCodeProcess(pi.hProcess, &mut code);
        if !done {
            TerminateProcess(pi.hProcess, 1);
        }
        CloseHandle(pi.hProcess);
        if done && code == 0 { Ok(()) } else { Err(Failed::Win32("the 32-bit loader", code)) }
    }
}

fn remote_load(process: HANDLE, path: &Path) -> Result<(), Failed> {
    let text = crate::wide(&path.to_string_lossy());
    let len = text.len() * 2;
    unsafe {
        // kernel32 lies at the same address in every process of one architecture
        let load = GetProcAddress(GetModuleHandleW(crate::wide("kernel32.dll").as_ptr()), c"LoadLibraryW".as_ptr().cast()).ok_or_else(|| last("finding LoadLibraryW"))?;
        let mem = VirtualAllocEx(process, null(), len, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        if mem.is_null() {
            return Err(last("VirtualAllocEx"));
        }
        let r = (|| {
            if WriteProcessMemory(process, mem, text.as_ptr().cast(), len, null_mut()) == 0 {
                return Err(last("WriteProcessMemory"));
            }
            let start: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32 = std::mem::transmute(load);
            let thread = CreateRemoteThread(process, null(), 0, Some(start), mem, 0, null_mut());
            if thread.is_null() {
                return Err(last("CreateRemoteThread"));
            }
            let done = WaitForSingleObject(thread, LOAD_WAIT.as_millis() as u32) == WAIT_OBJECT_0;
            let mut code = 0u32;
            GetExitCodeThread(thread, &mut code);
            CloseHandle(thread);
            if !done {
                // the thread still uses the path: the memory stays
                return Err(Failed::Win32("LoadLibraryW did not return", 0));
            }
            if code == 0 { Err(Failed::Win32("LoadLibraryW in the process", 0)) } else { Ok(()) }
        })();
        if !matches!(r, Err(Failed::Win32("LoadLibraryW did not return", _))) {
            VirtualFreeEx(process, mem, 0, MEM_RELEASE);
        }
        r
    }
}

/// A program started suspended: dropped, it gets the module and runs.
struct Suspended {
    process: HANDLE,
    thread: HANDLE,
    pid: u32,
    module_dir: PathBuf,
}

// process and thread handles are valid on any thread
unsafe impl Send for Suspended {}

impl Drop for Suspended {
    fn drop(&mut self) {
        let _ = load(&self.module_dir, self.process, self.pid);
        unsafe {
            ResumeThread(self.thread);
            CloseHandle(self.thread);
            CloseHandle(self.process);
        }
        IN_FLIGHT.fetch_sub(1, SeqCst);
    }
}

/// Waits until every program `start` began runs: a caller about to end its process calls it, or they stay suspended.
pub fn settle() {
    settle_within(LOAD_WAIT + Duration::from_secs(1));
}

fn settle_within(max: Duration) {
    let since = Instant::now();
    while IN_FLIGHT.load(SeqCst) > 0 && since.elapsed() < max {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Starts `exe` with `args` in `dir` suspended, then loads the module from `module_dir` and lets it run, on a thread of
/// its own: the caller does not wait for the program's start-up. `show` is how its first window shows (`SW_*`), as a
/// shortcut sets it. `Err` carries the system error: 740 when the program asks for elevation.
pub fn start(exe: &str, args: &str, dir: Option<&str>, show: Option<u16>, module_dir: PathBuf) -> Result<(), u32> {
    let mut cmd = crate::wide(&if args.is_empty() { format!("\"{exe}\"") } else { format!("\"{exe}\" {args}") });
    let dir = dir.filter(|d| !d.is_empty()).map(crate::wide);
    let s = unsafe {
        let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, dwFlags: if show.is_some() { STARTF_USESHOWWINDOW } else { 0 }, wShowWindow: show.unwrap_or(0), ..std::mem::zeroed() };
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        if CreateProcessW(crate::wide(exe).as_ptr(), cmd.as_mut_ptr(), null(), null(), 0, CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT, null(), dir.as_ref().map_or(null(), |d| d.as_ptr()), &si, &mut pi) == 0 {
            return Err(windows_sys::Win32::Foundation::GetLastError());
        }
        IN_FLIGHT.fetch_add(1, SeqCst);
        Suspended { process: pi.hProcess, thread: pi.hThread, pid: pi.dwProcessId, module_dir }
    };
    // a thread that cannot be made drops `s` here: the load then runs on the caller's
    let _ = std::thread::Builder::new().spawn(move || drop(s));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settling_waits_for_the_starts_and_no_longer_than_its_bound() {
        settle_within(Duration::from_secs(5));
        IN_FLIGHT.fetch_add(1, SeqCst);
        let t = Instant::now();
        settle_within(Duration::from_millis(100));
        assert!(t.elapsed() >= Duration::from_millis(100), "a start still suspended is waited for");
        let resumed = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(50));
            IN_FLIGHT.fetch_sub(1, SeqCst);
        });
        let t = Instant::now();
        settle_within(Duration::from_secs(5));
        assert!(t.elapsed() < Duration::from_secs(2) && IN_FLIGHT.load(SeqCst) == 0, "done once it runs");
        resumed.join().unwrap();
    }
}
