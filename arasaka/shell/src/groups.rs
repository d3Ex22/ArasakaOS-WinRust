//! The app groups of the desktop rail, read on a thread of their own with their icons. The files behind them, and the
//! changes made from the rail and the settings window, are in `winrust_common::groups`.
use std::{
    path::Path,
    sync::{Arc, Mutex, atomic::{AtomicIsize, Ordering::Relaxed}},
};
use windows::core::HSTRING;
use windows::Win32::{
    Foundation::{HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM},
    Storage::FileSystem::{FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification},
    System::{
        Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
        Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects},
    },
    UI::WindowsAndMessaging::PostMessageW,
};
pub use winrust_common::groups::*;

/// Icon size in the app menu, before scaling.
pub const ICON: f32 = 30.0;

/// The groups a `load` thread read, with the icon size they were drawn at.
pub static READY: Mutex<Option<(Vec<Group>, i32)>> = Mutex::new(None);

/// Wakes the `load` thread to read the groups again: order.json or icons.json changed.
static RELOAD: AtomicIsize = AtomicIsize::new(0);

pub fn reload() {
    let e = RELOAD.load(Relaxed);
    if e != 0 {
        let _ = unsafe { SetEvent(HANDLE(e as *mut _)) };
    }
}

/// Starts the thread that reads the groups and their icons; `msg` comes to `notify` each time they are ready.
pub fn load(px: i32, notify: HWND, msg: u32) {
    let notify = notify.0 as isize;
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let apps = apps();
        let (desktop, public) = desktops();
        let watch = |dir: &Path, deep: bool| unsafe { FindFirstChangeNotificationW(&HSTRING::from(dir.as_os_str()), deep, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME) }.ok();
        let Ok(event) = (unsafe { CreateEventW(None, false, false, None) }) else { return };
        RELOAD.store(event.0 as isize, Relaxed);
        // each entry's icon, by path and last change, so that one file more does not take every icon out again
        let mut known = std::collections::HashMap::new();
        loop {
            // opened again for each read: the watch of a deleted folder is dead, even once the folder is back
            let _ = std::fs::create_dir_all(&apps);
            let changes: Vec<HANDLE> = [Some(event), watch(&apps, true), watch(&desktop, false), watch(&public, false)].into_iter().flatten().collect();
            let mut groups = read(&apps, &desktop, &public, &read_order(&apps));
            let mut kept = std::collections::HashMap::new();
            for it in groups.iter_mut().flat_map(|g| g.items.iter_mut()) {
                let key = (it.path.clone(), std::fs::metadata(&it.path).and_then(|m| m.modified()).ok());
                // the bench's Internet shortcuts show their initial on every machine, whatever browser would lend them
                // its icon
                let fixed = crate::bench::on() && it.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("url"));
                it.pixels = known.remove(&key).or_else(|| if fixed { None } else { crate::icons::icon_pixels(&it.path.to_string_lossy(), px).ok().map(Arc::from) });
                if let Some(p) = &it.pixels {
                    kept.insert(key, p.clone());
                }
            }
            known = kept;
            *READY.lock().unwrap() = Some((groups, px));
            unsafe {
                let _ = PostMessageW(Some(HWND(notify as *mut _)), msg, WPARAM(0), LPARAM(0));
            }
            let mut woken = unsafe { WaitForMultipleObjects(&changes, false, INFINITE) };
            // a copy or a rename made elsewhere comes as a burst of changes; `reload` is called once a change is whole
            let dead = loop {
                if woken == WAIT_TIMEOUT || woken == WAIT_OBJECT_0 {
                    break false;
                }
                if changes[1..].iter().any(|&c| unsafe { FindNextChangeNotification(c) }.is_err()) {
                    break true;
                }
                woken = unsafe { WaitForMultipleObjects(&changes, false, 1500) };
            };
            for &c in &changes[1..] {
                let _ = unsafe { FindCloseChangeNotification(c) };
            }
            // closed first: a dead watch still holds its deleted folder, which cannot be made again meanwhile
            if dead {
                std::thread::sleep(crate::config::GONE);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Waits for the groups the thread reads next: the names in the group `dir`.
    fn next(dir: &Path) -> Vec<String> {
        let since = Instant::now();
        loop {
            if let Some((list, _)) = READY.lock().unwrap().take() {
                return list.into_iter().find(|g| g.dir == dir).map_or(Vec::new(), |g| g.items.into_iter().map(|i| i.name).collect());
            }
            assert!(since.elapsed() < Duration::from_secs(20), "nothing read");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn an_app_moved_to_another_group_shows_there_at_once() {
        let apps = apps();
        std::fs::create_dir_all(&apps).unwrap();
        let (from, to) = (create_group(&apps, "From").unwrap(), create_group(&apps, "To").unwrap());
        std::fs::write(from.join("Game.url"), "[InternetShortcut]\nURL=https://example.invalid/\n").unwrap();
        load(ICON as i32, HWND::default(), 0);
        assert_eq!(next(&from), ["Game"]);
        move_into(&apps, &from.join("Game.url"), &to, &[], 0).unwrap();
        let moved = Instant::now();
        reload();
        assert_eq!(next(&to), ["Game"]);
        assert!(moved.elapsed() < Duration::from_millis(1000), "{:?}", moved.elapsed());
        println!("shown after {:?}", moved.elapsed());
        assert!(winrust_common::SANDBOX);
        std::fs::remove_dir_all(&apps).unwrap();
        next(&apps);
        let back = create_group(&apps, "Back").unwrap();
        std::fs::write(back.join("Game.url"), "[InternetShortcut]\nURL=https://example.invalid/\n").unwrap();
        assert_eq!(next(&back), ["Game"], "the folder deleted then made again is watched");
    }
}
