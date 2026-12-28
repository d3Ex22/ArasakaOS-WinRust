//! Mirrored folders followed by change notifications: the desktop hears WM_DESKCHANGED when something in one appears,
//! vanishes or is renamed.
use super::*;
use std::sync::atomic::AtomicIsize;
use windows_sys::Win32::{Storage::FileSystem::*, System::Threading::*};

/// A wait takes 64 handles, one of them the wake event.
const MOST: usize = 63;
static WAKE: AtomicIsize = AtomicIsize::new(0); // set when the mirrored folders may be others

pub(crate) fn start(h: HWND) {
    let wake = unsafe { CreateEventW(ptr::null(), 0, 0, ptr::null()) } as isize;
    if wake == 0 { return; }
    WAKE.store(wake, Relaxed);
    let hw = h as isize;
    std::thread::spawn(move || while unsafe { watch(hw, wake as HANDLE) } {});
}

/// The fences were saved: a mirror may have come or gone.
pub(crate) fn again() {
    let wake = WAKE.load(Relaxed);
    if wake != 0 { unsafe { SetEvent(wake as HANDLE) }; }
}

/// Mirrored folders that can be watched: a handle on a removable drive would keep it from being ejected.
fn folders() -> Vec<PathBuf> {
    const REMOVABLE: u32 = 2;
    let mut v: Vec<PathBuf> = FENCES.lock().map(|f| f.iter().flat_map(|f| &f.sheets).filter_map(|s| s.folder.clone()).collect()).unwrap_or_default();
    v.sort();
    v.dedup();
    v.retain(|p| p.components().next().is_none_or(|root| unsafe { GetDriveTypeW(w(&format!("{}\\", root.as_os_str().to_string_lossy())).as_ptr()) } != REMOVABLE));
    v.truncate(MOST);
    v
}

/// Posts every change until the wake event asks for the folders again. False = the wait failed.
unsafe fn watch(hw: isize, wake: HANDLE) -> bool {
    unsafe {
        let mut handles = vec![wake];
        for dir in folders() {
            let c = FindFirstChangeNotificationW(w(&dir.to_string_lossy()).as_ptr(), 0, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME);
            if c != INVALID_HANDLE_VALUE { handles.push(c); }
        }
        let woken = loop {
            let i = WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, INFINITE) as usize;
            if i == 0 || i >= handles.len() { break i == 0; }
            PostMessageW(hw as HWND, WM_DESKCHANGED, 0, 0);
            if FindNextChangeNotification(handles[i]) == 0 { FindCloseChangeNotification(handles.remove(i)); }
        };
        for c in &handles[1..] { FindCloseChangeNotification(*c); }
        woken
    }
}
