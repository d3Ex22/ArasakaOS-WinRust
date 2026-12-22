//! The recycle bin watched without Explorer: its change-notify server ends with explorer.exe, so each drive's
//! `$Recycle.Bin` folder is watched directly. A watch is an open folder, which would keep its drive from being removed:
//! each one lets go when Windows asks to remove its drive.
use std::{
    cell::RefCell,
    ptr,
    sync::atomic::{AtomicIsize, Ordering::Relaxed},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM},
    Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW, GetLogicalDrives, OPEN_EXISTING, ReadDirectoryChangesW,
    },
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Threading::{CreateEventW, INFINITE, ResetEvent, SetEvent},
    },
    UI::WindowsAndMessaging::{
        CreateWindowExW, DBT_DEVICEQUERYREMOVE, DBT_DEVICEQUERYREMOVEFAILED, DBT_DEVICEREMOVECOMPLETE, DBT_DEVICEREMOVEPENDING, DBT_DEVTYP_HANDLE, DEV_BROADCAST_HANDLE,
        DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DispatchMessageW, HDEVNOTIFY, HWND_MESSAGE, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
        RegisterClassW, RegisterDeviceNotificationW, UnregisterDeviceNotification, WM_DEVICECHANGE, WNDCLASSW,
    },
};

/// The event `rescan` sets, 0 until `watch` runs.
static WAKE: AtomicIsize = AtomicIsize::new(0);
/// How long the bin must stay still before `changed` is called: a big delete changes many files.
const SETTLE_MS: u32 = 500;

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Fixed and removable drives, as `C:\`: those have a bin (network and optical drives have none).
pub fn drives() -> Vec<String> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| mask & (1 << i) != 0).map(|i| format!("{}:\\", (b'A' + i) as char)).filter(|d| matches!(unsafe { GetDriveTypeW(w(d).as_ptr()) }, 2 | 3)).collect()
}

/// An open folder and its pending change read, signalled on `ov.hEvent`.
struct Watch {
    drive: String,
    /// The drive's bin, else its root, watched until the bin appears with the first deletion there.
    bin: bool,
    dir: HANDLE,
    ov: Box<OVERLAPPED>,
    /// Only the signal matters: a change that overflows it still completes the read.
    buf: Box<[u32; 256]>,
    note: Note,
}

/// What Windows tells about a drive's removal, until dropped. It outlives the watch's folder: the outcome comes by it.
struct Note(HDEVNOTIFY);

impl Drop for Note {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { UnregisterDeviceNotification(self.0) };
        }
    }
}

impl Watch {
    /// Watches `path` of `drive`; `window` hears when the drive is asked to leave.
    fn open(drive: &str, path: &str, bin: bool, window: HWND) -> Option<Watch> {
        unsafe {
            let dir = CreateFileW(w(path).as_ptr(), FILE_LIST_DIRECTORY, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, ptr::null(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED, ptr::null_mut());
            if dir == INVALID_HANDLE_VALUE {
                return None;
            }
            let ov = Box::new(OVERLAPPED { hEvent: CreateEventW(ptr::null(), 1, 0, ptr::null()), ..std::mem::zeroed() });
            let mut note = ptr::null_mut();
            if !window.is_null() {
                let filter = DEV_BROADCAST_HANDLE { dbch_size: size_of::<DEV_BROADCAST_HANDLE>() as u32, dbch_devicetype: DBT_DEVTYP_HANDLE, dbch_handle: dir, ..Default::default() };
                note = RegisterDeviceNotificationW(window, (&filter as *const DEV_BROADCAST_HANDLE).cast(), DEVICE_NOTIFY_WINDOW_HANDLE);
            }
            let mut watch = Watch { drive: drive.into(), bin, dir, ov, buf: Box::new([0; 256]), note: Note(note) };
            watch.arm().then_some(watch)
        }
    }

    /// Asks for the next change; false when the folder can no longer be read.
    fn arm(&mut self) -> bool {
        let what = if self.bin { FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME } else { FILE_NOTIFY_CHANGE_DIR_NAME };
        let len = size_of_val(&*self.buf) as u32;
        unsafe {
            ResetEvent(self.ov.hEvent);
            ReadDirectoryChangesW(self.dir, self.buf.as_mut_ptr().cast(), len, self.bin.into(), what, ptr::null_mut(), &mut *self.ov, None) != 0
        }
    }

    /// Takes the finished read, then asks for the next change.
    fn rearm(&mut self) -> bool {
        let mut n = 0;
        unsafe { GetOverlappedResult(self.dir, &*self.ov, &mut n, 0) != 0 && self.arm() }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            // the read owns `ov` and `buf` until its cancellation completes
            let mut n = 0;
            if CancelIoEx(self.dir, &*self.ov) != 0 {
                GetOverlappedResult(self.dir, &*self.ov, &mut n, 1);
            }
            CloseHandle(self.dir);
            CloseHandle(self.ov.hEvent);
        }
    }
}

#[derive(Default)]
struct State {
    watches: Vec<Watch>,
    /// Drives Windows is removing: left unwatched until the removal is done or refused, or a drive comes or goes.
    leaving: Vec<(String, Note)>,
    /// The drives must be listed again.
    stale: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Calls `changed` on a thread of its own once the bin's contents settle after a change, or after a drive came or
/// went (see `rescan`).
pub fn watch(changed: impl Fn() + Send + 'static) {
    std::thread::spawn(move || unsafe {
        let wake = CreateEventW(ptr::null(), 0, 0, ptr::null());
        if wake.is_null() {
            return;
        }
        WAKE.store(wake as isize, Relaxed);
        let class = w("WinRustBinWatch");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(device_proc), lpszClassName: class.as_ptr(), ..std::mem::zeroed() });
        let window = CreateWindowExW(0, class.as_ptr(), ptr::null(), 0, 0, 0, 0, 0, HWND_MESSAGE, ptr::null_mut(), ptr::null_mut(), ptr::null());
        STATE.with_borrow_mut(|s| s.stale = true);
        let (mut due, mut first) = (false, true);
        loop {
            STATE.with_borrow_mut(|s| {
                if !s.stale {
                    return;
                }
                s.stale = false;
                s.watches.clear();
                for d in drives().into_iter().filter(|d| !s.leaving.iter().any(|l| l.0 == *d)) {
                    let bin = format!("{d}$Recycle.Bin");
                    let is_bin = std::path::Path::new(&bin).is_dir();
                    s.watches.extend(Watch::open(&d, if is_bin { &bin } else { &d }, is_bin, window));
                }
                // a drive or a bin came or went: the bin's size changed with it
                due |= !first;
                first = false;
            });
            let events: Vec<HANDLE> = STATE.with_borrow(|s| [wake].into_iter().chain(s.watches.iter().map(|w| w.ov.hEvent)).collect());
            let r = MsgWaitForMultipleObjects(events.len() as u32, events.as_ptr(), 0, if due { SETTLE_MS } else { INFINITE }, QS_ALLINPUT);
            let i = r.wrapping_sub(WAIT_OBJECT_0) as usize;
            if r == WAIT_TIMEOUT {
                due = false;
                changed();
            } else if i == 0 {
                STATE.with_borrow_mut(|s| {
                    s.leaving.clear();
                    s.stale = true;
                });
            } else if i < events.len() {
                STATE.with_borrow_mut(|s| {
                    let w = &mut s.watches[i - 1];
                    if !w.bin || !w.rearm() {
                        s.stale = true;
                    }
                });
                due = true;
            } else if i == events.len() {
                // the drive removal queries come as sent messages, answered here
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&msg);
                }
            } else {
                std::thread::sleep(Duration::from_secs(5));
                STATE.with_borrow_mut(|s| s.stale = true);
            }
        }
    });
}

/// Windows asks to remove a drive that a watch holds: the watch lets go before the answer, or the removal is refused.
unsafe extern "system" fn device_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg != WM_DEVICECHANGE || lp == 0 {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    let b = unsafe { &*(lp as *const DEV_BROADCAST_HANDLE) };
    if b.dbch_devicetype == DBT_DEVTYP_HANDLE {
        STATE.with_borrow_mut(|s| match wp as u32 {
            DBT_DEVICEQUERYREMOVE | DBT_DEVICEREMOVEPENDING => {
                if let Some(at) = s.watches.iter().position(|w| w.note.0 == b.dbch_hdevnotify) {
                    let mut w = s.watches.remove(at);
                    s.leaving.push((std::mem::take(&mut w.drive), std::mem::replace(&mut w.note, Note(ptr::null_mut()))));
                }
            }
            DBT_DEVICEQUERYREMOVEFAILED | DBT_DEVICEREMOVECOMPLETE => {
                s.watches.retain(|w| w.note.0 != b.dbch_hdevnotify);
                s.leaving.retain(|l| l.1.0 != b.dbch_hdevnotify);
                s.stale = true;
            }
            _ => {}
        });
    }
    1
}

/// A drive came or went: the watch lists them again.
pub fn rescan() {
    let h = WAKE.load(Relaxed);
    if h != 0 {
        unsafe { SetEvent(h as HANDLE) };
    }
}

/// A `$I` file: u64 version (1 up to Windows 8, 2 since Windows 10), u64 size, u64 FILETIME of the deletion, then the
/// original path: version 1 a fixed 260 chars, version 2 a u32 length (chars with the nul) and the chars.
pub fn parse_info(b: &[u8]) -> Option<(u64, u64, String)> {
    let u = |o: usize| b.get(o..o + 8).map(|s| u64::from_le_bytes(s.try_into().unwrap()));
    let (ver, size, time) = (u(0)?, u(8)?, u(16)?);
    let (start, n): (usize, usize) = match ver {
        1 => (24, 260),
        2 => (28, u32::from_le_bytes(b.get(24..28)?.try_into().ok()?) as usize),
        _ => return None,
    };
    let raw = b.get(start..start.checked_add(n.checked_mul(2)?)?)?;
    let chars: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    (!chars.is_empty()).then(|| (size, time, String::from_utf16_lossy(&chars)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::{System::Threading::WaitForSingleObject, UI::WindowsAndMessaging::DestroyWindow};

    fn open_alone(path: &str) -> HANDLE {
        unsafe { CreateFileW(w(path).as_ptr(), FILE_LIST_DIRECTORY, 0, ptr::null(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, ptr::null_mut()) }
    }

    #[test]
    fn a_watch_signals_a_change_and_lets_its_folder_go() {
        let dir = std::env::temp_dir().join(format!("winrust-bin-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.to_string_lossy().into_owned();
        let mut watch = Watch::open("", &path, true, ptr::null_mut()).expect("watch");
        assert_eq!(open_alone(&path), INVALID_HANDLE_VALUE);
        std::fs::write(dir.join("a"), b"x").unwrap();
        assert_eq!(unsafe { WaitForSingleObject(watch.ov.hEvent, 2000) }, WAIT_OBJECT_0);
        assert!(watch.rearm());
        drop(watch);
        // nothing holds the folder any more, as a drive asked to leave must not be held
        let h = open_alone(&path);
        assert_ne!(h, INVALID_HANDLE_VALUE);
        unsafe { CloseHandle(h) };
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_drive_asked_to_leave_is_let_go_then_listed_again_whatever_the_outcome() {
        let dir = std::env::temp_dir().join(format!("winrust-bin-leave-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.to_string_lossy().into_owned();
        let window = unsafe { CreateWindowExW(0, w("STATIC").as_ptr(), ptr::null(), 0, 0, 0, 0, 0, HWND_MESSAGE, ptr::null_mut(), ptr::null_mut(), ptr::null()) };
        let state = || STATE.with_borrow(|s| (s.watches.len(), s.leaving.iter().map(|l| l.0.clone()).collect::<Vec<_>>(), s.stale));
        for outcome in [DBT_DEVICEQUERYREMOVEFAILED, DBT_DEVICEREMOVECOMPLETE] {
            let watch = Watch::open("Q:\\", &path, true, window).expect("watch");
            let note = watch.note.0;
            assert!(!note.is_null());
            STATE.with_borrow_mut(|s| *s = State { watches: vec![watch], ..Default::default() });
            let tell = |event: u32| {
                let b = DEV_BROADCAST_HANDLE { dbch_devicetype: DBT_DEVTYP_HANDLE, dbch_hdevnotify: note, ..Default::default() };
                unsafe { device_proc(window, WM_DEVICECHANGE, event as WPARAM, &b as *const DEV_BROADCAST_HANDLE as LPARAM) }
            };
            assert_eq!(tell(DBT_DEVICEQUERYREMOVE), 1);
            assert_eq!(state(), (0, vec!["Q:\\".to_string()], false));
            STATE.with_borrow(|s| assert_eq!(s.leaving[0].1.0, note, "still registered: the outcome comes by it"));
            let h = open_alone(&path);
            assert_ne!(h, INVALID_HANDLE_VALUE, "the folder is let go");
            unsafe { CloseHandle(h) };
            tell(outcome);
            assert_eq!(state(), (0, vec![], true));
        }
        unsafe { DestroyWindow(window) };
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn v2(path: &str) -> Vec<u8> {
        let p: Vec<u16> = path.encode_utf16().chain([0]).collect();
        let mut b = [2u64, 1234, 99].iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        b.extend((p.len() as u32).to_le_bytes());
        b.extend(p.iter().flat_map(|c| c.to_le_bytes()));
        b
    }

    #[test]
    fn reads_info_files() {
        assert_eq!(parse_info(&v2(r"C:\Users\a\Отчёт.txt")), Some((1234, 99, r"C:\Users\a\Отчёт.txt".into())));
        let mut v1 = [1u64, 5, 7].iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        v1.extend(r"D:\x".encode_utf16().chain(std::iter::repeat(0)).take(260).flat_map(|c| c.to_le_bytes()));
        assert_eq!(parse_info(&v1), Some((5, 7, r"D:\x".into())));
        assert!(parse_info(&v2("")).is_none()); // no path
        assert!(parse_info(&v2(r"C:\a")[..30]).is_none()); // cut short
        assert!(parse_info(&[3u8; 40]).is_none()); // unknown version
    }
}
