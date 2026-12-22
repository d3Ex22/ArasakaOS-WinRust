//! The sizes shown under the recycle bin and downloads tiles.
use std::{
    os::windows::{fs::MetadataExt, io::AsRawHandle},
    sync::{Mutex, atomic::AtomicBool},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM},
        Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_SIZE, FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification},
        System::Threading::{INFINITE, WaitForSingleObject},
        UI::{
            Shell::{SHEmptyRecycleBinW, SHQUERYRBINFO, SHQueryRecycleBinW},
            WindowsAndMessaging::PostMessageW,
        },
    },
    core::HSTRING,
};

/// The size of the bin's contents as Explorer writes it, or that it is empty.
pub fn human(b: u64) -> String {
    if b == 0 { crate::lang::tr(crate::lang::EMPTY).into() } else { crate::lang::size(b) }
}

pub fn bin() -> String {
    let mut q = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    if unsafe { SHQueryRecycleBinW(None, &mut q) }.is_ok() { human(q.i64Size as u64) } else { String::new() }
}

/// The bin's size as last read by `read_bin`.
pub static BIN: Mutex<String> = Mutex::new(String::new());

/// How long the first frame waits for the bin's size.
const FIRST_MS: u32 = 1000;

/// The bin's size for the first frame, or nothing when a drive is slow to answer: `msg` then brings it.
pub fn first_bin(to: HWND, msg: u32) -> String {
    if let Some(reading) = read_bin(to, msg) {
        unsafe { WaitForSingleObject(HANDLE(reading.as_raw_handle()), FIRST_MS) };
    }
    BIN.lock().unwrap().clone()
}

static READING: AtomicBool = AtomicBool::new(false);
static AGAIN: AtomicBool = AtomicBool::new(false);

/// Reads the bin's size on a thread, as it can wake every drive, then posts `msg` to `to`. One read at a time: a slow
/// one would otherwise run beside the next, and the last to end would set the size.
pub fn read_bin(to: HWND, msg: u32) -> Option<std::thread::JoinHandle<()>> {
    let to = to.0 as isize;
    crate::one_at_a_time(&READING, &AGAIN, move || {
        *BIN.lock().unwrap() = bin();
        unsafe {
            let _ = PostMessageW(Some(HWND(to as *mut _)), msg, WPARAM(1), LPARAM(0));
        }
    })
}

/// Posts `msg` to `to` once the bin's contents settle after a change, or after a drive came or went.
pub fn watch_bin(to: HWND, msg: u32) {
    let to = to.0 as isize;
    winrust_common::recycle::watch(move || unsafe {
        let _ = PostMessageW(Some(HWND(to as *mut _)), msg, WPARAM(0), LPARAM(0));
    });
}

/// Windows asks for confirmation, then deletes with its progress window: off the UI thread, then posts `msg` to `to`.
pub fn empty_bin(to: HWND, msg: u32) {
    let to = to.0 as isize;
    std::thread::spawn(move || unsafe {
        let _ = SHEmptyRecycleBinW(None, None, 0);
        let _ = PostMessageW(Some(HWND(to as *mut _)), msg, WPARAM(0), LPARAM(0));
    });
}

pub fn downloads_dir() -> String {
    winrust_common::arasaka::downloads().to_string_lossy().into_owned()
}

pub static DOWNLOADS: Mutex<String> = Mutex::new(String::new());

/// What the folder holds, without what Explorer hides as the system's own, such as its desktop.ini.
fn total(dir: &std::path::Path) -> u64 {
    let system = (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM).0;
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.metadata().ok().map(|m| (e, m)))
        .filter(|(_, m)| m.file_attributes() & system != system)
        .map(|(e, m)| if m.is_dir() { total(&e.path()) } else { m.len() })
        .sum()
}

/// Sums the downloads folder now and after each change in it, then posts `msg` to `to` when the size shown changed. A
/// folder that went, or its drive, is looked for again every few seconds: the watch of a deleted folder stays dead. A
/// folder there that cannot be watched, on a share without change notifications, is summed once until that changes.
pub fn watch_downloads(to: HWND, msg: u32) {
    let dir = downloads_dir();
    let to = to.0 as isize;
    let mut blind = false;
    std::thread::spawn(move || loop {
        let change = unsafe { FindFirstChangeNotificationW(&HSTRING::from(&dir), true, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE) };
        let unwatched = change.is_err() && std::path::Path::new(&dir).is_dir();
        while !(blind && unwatched) {
            let size = human(total(std::path::Path::new(&dir)));
            if *DOWNLOADS.lock().unwrap() != size {
                *DOWNLOADS.lock().unwrap() = size;
                unsafe {
                    let _ = PostMessageW(Some(HWND(to as *mut _)), msg, WPARAM(0), LPARAM(0));
                }
            }
            if !change.as_ref().is_ok_and(|&c| settled(c)) {
                break;
            }
        }
        blind = unwatched;
        if let Ok(c) = change {
            let _ = unsafe { FindCloseChangeNotification(c) };
        }
        std::thread::sleep(crate::config::GONE);
    });
}

/// Waits for a change in what `change` watches, then for 3 s without another: a download writes for a while. False
/// once the watch is dead.
fn settled(change: HANDLE) -> bool {
    unsafe {
        if WaitForSingleObject(change, INFINITE) != WAIT_OBJECT_0 {
            return false;
        }
        loop {
            if FindNextChangeNotification(change).is_err() {
                return false;
            }
            match WaitForSingleObject(change, 3000) {
                WAIT_OBJECT_0 => {}
                w => return w == WAIT_TIMEOUT,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_watch_of_a_folder_that_goes_ends() {
        let dir = std::env::temp_dir().join(format!("arasaka-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let change = unsafe { FindFirstChangeNotificationW(&HSTRING::from(dir.as_os_str()), true, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE) }.unwrap();
        std::fs::remove_dir(&dir).unwrap();
        assert!(!settled(change), "it is opened again, not waited on");
        let _ = unsafe { FindCloseChangeNotification(change) };
    }

    #[test]
    fn a_folder_holding_only_its_desktop_ini_is_empty() {
        let dir = std::env::temp_dir().join(format!("arasaka-total-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ini = dir.join("desktop.ini");
        std::fs::write(&ini, [0; 282]).unwrap();
        unsafe { windows::Win32::Storage::FileSystem::SetFileAttributesW(&HSTRING::from(ini.as_os_str()), FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) }.unwrap();
        assert_eq!(total(&dir), 0);
        std::fs::write(dir.join("hidden only"), [0; 7]).unwrap();
        unsafe { windows::Win32::Storage::FileSystem::SetFileAttributesW(&HSTRING::from(dir.join("hidden only").as_os_str()), FILE_ATTRIBUTE_HIDDEN) }.unwrap();
        assert_eq!(total(&dir), 7, "a file only hidden is the user's");
        unsafe { windows::Win32::Storage::FileSystem::SetFileAttributesW(&HSTRING::from(ini.as_os_str()), windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL) }.unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

