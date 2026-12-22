//! The open folder follows its changes without polling: the shell tells the window (SHChangeNotifyRegister) and holds no
//! handle on the folder, so renaming a parent or ejecting the drive still works. Those notices come from the shell
//! Explorer's change server: without a shell Explorer (ArasakaOS, or WinRust once it replaced Explorer) a watch is never
//! told, and like a path with no ID list the folder's write time is polled instead: only while the window is in front,
//! with one refresh when it comes back, so a folder window at rest costs nothing.
use super::*;
use std::cell::Cell;
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;

/// Posted by the shell: wp = the notice, lp = our process id (SHCNRF_NewDelivery).
pub(super) const WM_FOLDERCHANGED: u32 = WM_APP + 18;
pub(super) const POLL_TIMER: usize = 11;
pub(super) const SETTLE_TIMER: usize = 13;
const POLL_MS: u32 = 1500;
const SETTLE_MS: u32 = 200; // a copy of many files is one reload, not one per file

const EVENTS: i32 = (SHCNE_CREATE | SHCNE_DELETE | SHCNE_MKDIR | SHCNE_RMDIR | SHCNE_RENAMEITEM | SHCNE_RENAMEFOLDER | SHCNE_UPDATEITEM | SHCNE_UPDATEDIR | SHCNE_ATTRIBUTES) as i32;

thread_local! {
    static ID: Cell<u32> = const { Cell::new(0) };
    static POLLING: Cell<bool> = const { Cell::new(false) };
    static PENDING: Cell<bool> = const { Cell::new(false) }; // a change came while the window was minimized
}

/// Watches `dir` for window `h`, in place of the folder shown before.
pub(super) fn follow(h: HWND, dir: &Path) {
    stop(h);
    if !followed(dir) { return; }
    let id = if shell_notices() { unsafe { register(h, dir) } } else { 0 };
    ID.set(id);
    POLLING.set(id == 0);
    poll(h, in_front(h));
}

fn in_front(h: HWND) -> bool {
    unsafe { GetForegroundWindow() == h }
}

/// Whether the folder's write time is polled now: a window without the shell's notices, while it is in front.
fn polls(polling: bool, minimized: bool, foreground: bool) -> bool {
    polling && !minimized && foreground
}

/// Starts or stops the poll as the window is now (`front`: it is the foreground window).
fn poll(h: HWND, front: bool) {
    unsafe {
        if polls(POLLING.get(), IsIconic(h) != 0, front) {
            SetTimer(h, POLL_TIMER, POLL_MS, None);
        } else {
            KillTimer(h, POLL_TIMER);
        }
    }
}

/// Whether a shell Explorer runs, whose change server sends the shell's notices.
fn shell_notices() -> bool {
    !winrust_common::proc::shell_explorers().is_empty()
}

/// WM_ACTIVATE. Coming to the front, a polled folder catches up on what changed meanwhile, and a watch whose Explorer has
/// gone since (WinRust replaces it after the sign-in) is never told again, so the folder is polled from now on.
pub(super) fn activated(h: HWND, active: bool) {
    if active && ID.get() != 0 && !shell_notices() { follow(h, &cur_dir()); }
    poll(h, active);
    if active && POLLING.get() && unsafe { IsIconic(h) } == 0 { unsafe { refresh_if_changed(h) }; }
}

/// Folders that follow their changes: not This PC, a zip, a phone or a network folder (a dead share would stall the window).
pub(super) fn followed(dir: &Path) -> bool {
    if this_pc(dir) || in_zip() || sh::is_portable(&dir.to_path_buf()) || dir.to_string_lossy().starts_with(r"\\") { return false; }
    let root: PathBuf = dir.components().take(2).collect();
    unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(w(&root.to_string_lossy()).as_ptr()) != 4 } // DRIVE_REMOTE
}

/// The shell's watch on `dir` (not its subfolders), 0 when it cannot watch it.
unsafe fn register(h: HWND, dir: &Path) -> u32 { unsafe {
    let pidl = ILCreateFromPathW(w(&dir.to_string_lossy()).as_ptr());
    if pidl.is_null() { return 0; }
    let entry = SHChangeNotifyEntry { pidl, fRecursive: 0 };
    let id = SHChangeNotifyRegister(h, SHCNRF_ShellLevel | SHCNRF_InterruptLevel | SHCNRF_NewDelivery, EVENTS, WM_FOLDERCHANGED, 1, &entry);
    ILFree(pidl);
    id
}}

/// Ends the watch: another folder, or the window closes.
pub(super) fn stop(h: HWND) {
    let id = ID.replace(0);
    unsafe {
        if id != 0 { SHChangeNotifyDeregister(id); }
        KillTimer(h, POLL_TIMER);
        KillTimer(h, SETTLE_TIMER);
    }
    POLLING.set(false);
    PENDING.set(false);
}

/// WM_FOLDERCHANGED: the shell's notice is released at once; the reload waits until the changes settle.
pub(super) fn changed(h: HWND, wp: WPARAM, lp: LPARAM) {
    unsafe {
        let (mut pidls, mut event): (*mut *mut ITEMIDLIST, i32) = (ptr::null_mut(), 0);
        let lock = SHChangeNotification_Lock(wp as HANDLE, lp as u32, &mut pidls, &mut event);
        if !lock.is_null() { SHChangeNotification_Unlock(lock); }
        if IsIconic(h) != 0 { PENDING.set(true); return; }
        SetTimer(h, SETTLE_TIMER, SETTLE_MS, None);
    }
}

/// SETTLE_TIMER: reload, unless a drag, a menu or a name box is open: the timer then tries again.
pub(super) fn settle(h: HWND) {
    if unsafe { refresh_now(h) } { unsafe { KillTimer(h, SETTLE_TIMER) }; }
}

/// WM_SIZE: the poll and the changes that came meanwhile wait while the window is minimized.
pub(super) fn sized(h: HWND, minimized: bool) {
    poll(h, in_front(h));
    unsafe {
        if !minimized && PENDING.replace(false) { SetTimer(h, SETTLE_TIMER, SETTLE_MS, None); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_window_in_front_polls() {
        assert!(polls(true, false, true));
        assert!(!polls(true, true, true), "minimized");
        assert!(!polls(true, false, false), "behind another window");
        assert!(!polls(false, false, true), "the shell's notices");
    }

    #[test]
    #[ignore = "needs a shell Explorer, whose change server sends the notices"]
    fn the_shell_tells_the_window_of_a_new_file() {
        let d = std::env::temp_dir().join(format!("winrust-watch-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        unsafe {
            let h = CreateWindowExW(0, w("STATIC").as_ptr(), ptr::null(), WS_POPUP, 0, 0, 0, 0, 0 as _, 0 as _, 0 as _, ptr::null());
            let id = register(h, &d);
            assert_ne!(id, 0);
            let f = d.join("new.txt");
            std::fs::write(&f, "x").unwrap();
            SHChangeNotify(SHCNE_CREATE as i32, SHCNF_PATHW | SHCNF_FLUSH, w(&f.to_string_lossy()).as_ptr().cast(), ptr::null());
            let start = std::time::Instant::now();
            let mut m: MSG = std::mem::zeroed();
            let mut told = false;
            while !told && start.elapsed() < std::time::Duration::from_secs(5) {
                if PeekMessageW(&mut m, h, WM_FOLDERCHANGED, WM_FOLDERCHANGED, PM_REMOVE) != 0 {
                    let lock = SHChangeNotification_Lock(m.wParam as HANDLE, m.lParam as u32, &mut ptr::null_mut(), &mut 0);
                    told = !lock.is_null();
                    SHChangeNotification_Unlock(lock);
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
            SHChangeNotifyDeregister(id);
            DestroyWindow(h);
            let _ = std::fs::remove_dir_all(&d);
            assert!(told);
        }
    }
}
