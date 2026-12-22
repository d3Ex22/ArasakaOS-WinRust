//! The notification area a shell hosts in its own "Shell_TrayWnd": what Shell_NotifyIcon sends it, and the clicks it
//! hands back to the apps. Shared by topbar and arasaka-shell; each keeps its icons and draws them its own way.
#![allow(unsafe_op_in_unsafe_fn)]
use std::cell::Cell;
use windows_sys::Win32::{
    Foundation::{HWND, LRESULT, POINT, WPARAM},
    UI::{Input::KeyboardAndMouse::GetDoubleClickTime, WindowsAndMessaging::*},
};

/// One tray icon, as its app registered it.
pub struct Icon {
    pub hwnd: HWND,
    pub uid: u32,
    pub guid: [u8; 16],
    /// The process that registered it.
    pub pid: u32,
    pub icon: HICON,
    /// The app's callback message; 0 = the icon takes no clicks.
    pub cb: u32,
    /// NOTIFYICON_VERSION: 4 and up get the v4 click messages.
    pub ver: u32,
    pub hidden: bool,
    pub tip: String,
    /// The app's exe file name, lower case.
    pub key: String,
}

/// COPYDATASTRUCT.
#[repr(C)]
pub struct Cds {
    pub dw: usize,
    pub cb: u32,
    pub p: *const u8,
}

/// Tells every app to register its tray icons again, with whichever Shell_TrayWnd it finds first.
pub unsafe fn announce() {
    let name: Vec<u16> = "TaskbarCreated".encode_utf16().chain([0]).collect();
    PostMessageW(HWND_BROADCAST, RegisterWindowMessageW(name.as_ptr()), 0, 0);
}

/// Explorer's volume, network and power icons ({7820AE73/74/75-23E3-4229-82C1-E41CB67D5B9C}): a shell draws those itself.
/// Its other icons (printer queue, Safely Remove Hardware, microphone in use) stay (#127).
pub fn own_icon(guid: &[u8; 16]) -> bool {
    matches!(guid[0], 0x73..=0x75) && guid[1..] == [0xAE, 0x20, 0x78, 0xE3, 0x23, 0x29, 0x42, 0x82, 0xC1, 0xE4, 0x1C, 0xB6, 0x7D, 0x5B, 0x9C]
}

/// Size of the NOTIFYICONDATA message `apply` reads.
pub const TRAY_DATA: usize = 964;

/// WM_COPYDATA (dwData 1, at least `TRAY_DATA` bytes) from Shell_NotifyIcon: u32 magic, u32 NIM_*, then the
/// platform-neutral NOTIFYICONDATA (32-bit handles): hWnd@12 uID@16 uFlags@20 callback@24 hIcon@28 tip@32 dwState@288
/// mask@292 version@808 guid@944. `exe_of` names a window's exe; `skip` drops a new icon by exe file name and guid.
/// Any process may send it (the host lets WM_COPYDATA through UIPI): a short one is dropped, since with panic = "abort"
/// one bad slice would end the shell (#423).
pub unsafe fn apply(t: &mut Vec<Icon>, d: &[u8], exe_of: impl Fn(HWND) -> String, skip: impl Fn(&str, &[u8; 16]) -> bool) {
    if d.len() < TRAY_DATA {
        return;
    }
    let u = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    let (op, flags, uid) = (u(4), u(20), u(16));
    let h = u(12) as i32 as isize as HWND;
    let guid: [u8; 16] = if flags & 0x20 != 0 { d[944..960].try_into().unwrap() } else { [0; 16] };
    if op == 0 && h.is_null() {
        return; // a click would post to the host's own queue
    }
    // A GUID icon is its GUID alone: H.NotifyIcon (Wave Link) modifies and deletes with hWnd = 0 and uID = 0.
    let pos = if guid != [0; 16] { t.iter().position(|x| x.guid == guid) } else { t.iter().position(|x| x.hwnd == h && x.uid == uid && x.guid == guid) };
    if guid != [0; 16] && pos.is_some_and(|i| !owns_guid(&t[i], h)) {
        return;
    }
    let i = match (op, pos) {
        (2, Some(i)) => {
            DestroyIcon(t.remove(i).icon);
            return;
        }
        (4, Some(i)) => {
            t[i].ver = u(808);
            return;
        }
        (0 | 1, Some(i)) => i,
        (0, None) => {
            let exe = exe_of(h);
            let n = exe.rsplit('\\').next().unwrap_or("");
            if skip(n, &guid) {
                return;
            }
            // the same process, uid and guid from a new window is the same icon (Intel Graphics Software makes a new
            // window on every TaskbarCreated, #799)
            let pid = window_pid(h);
            if let Some(j) = t.iter().position(|x| pid != 0 && x.uid == uid && x.guid == guid && window_pid(x.hwnd) == pid) {
                j
            } else {
                t.push(Icon { hwnd: h, uid, guid, pid, icon: std::ptr::null_mut(), cb: 0, ver: 0, hidden: false, tip: String::new(), key: n.to_string() });
                t.len() - 1
            }
        }
        _ => return, // a modify or delete of an icon we never saw
    };
    let x = &mut t[i];
    if !h.is_null() {
        // a new window: NIM_ADD or NIM_MODIFY carries it, maybe from a new process taking over a GUID whose owner is gone
        if x.hwnd != h {
            x.hwnd = h;
            x.pid = window_pid(h);
        }
        x.uid = uid;
    }
    if flags & 1 != 0 {
        x.cb = u(24);
    }
    if flags & 2 != 0 {
        let ic = CopyIcon(u(28) as i32 as isize as HICON);
        if !ic.is_null() {
            if !x.icon.is_null() {
                DestroyIcon(x.icon);
            }
            x.icon = ic;
        }
    }
    if flags & 4 != 0 {
        let w: Vec<u16> = d[32..288].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
        x.tip = String::from_utf16_lossy(&w);
    }
    if flags & 8 != 0 && u(292) & 1 != 0 {
        x.hidden = u(288) & 1 != 0; // NIS_HIDDEN
    }
}

/// The process that owns a window, 0 when it is gone.
unsafe fn window_pid(h: HWND) -> u32 {
    let mut pid = 0;
    GetWindowThreadProcessId(h, &mut pid);
    pid
}

/// A GUID icon belongs to the process that registered it, as in Explorer: another process may not take it over while
/// the owner lives. A GUID-only update names no window (wParam 0), so it cannot be checked and is let through.
unsafe fn owns_guid(x: &Icon, h: HWND) -> bool {
    if h.is_null() {
        return true;
    }
    let pid = window_pid(h);
    pid != 0 && (x.pid == pid || window_pid(x.hwnd) == 0)
}

/// Forgets the icons of apps that died without NIM_DELETE.
pub unsafe fn prune(t: &mut Vec<Icon>) {
    t.retain(|x| {
        let alive = IsWindow(x.hwnd) != 0;
        if !alive {
            DestroyIcon(x.icon);
        }
        alive
    });
}

/// WM_COPYDATA (dwData 3) from Shell_NotifyIconGetRect: u32 magic, u32 op, size, pad, hWnd@16 uID@20 guid@24.
/// Op 1 wants the icon's left / top, op 2 its width / height, packed in one LRESULT.
pub fn icon_query(d: &[u8]) -> Option<(u32, isize, u32, [u8; 16])> {
    let u = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    (d.len() >= 40).then(|| (u(4), u(16) as i32 as isize, u(20), d[24..40].try_into().unwrap()))
}

/// Tauri's tray library drops a click when Windows cannot say where the icon is (#316). None = not one of `t`.
// shortcut: answers with a spot of `size` px at the pointer (the click being handled), not the drawn slot
pub unsafe fn icon_rect(t: &[Icon], d: &[u8], size: i32) -> Option<LRESULT> {
    let (op, h, uid, guid) = icon_query(d)?;
    if !t.iter().any(|x| if guid != [0; 16] { x.guid == guid } else { x.hwnd as isize == h && x.uid == uid }) {
        return None;
    }
    let mut p: POINT = std::mem::zeroed();
    GetCursorPos(&mut p);
    let (a, b) = if op == 1 { (p.x - size / 2, p.y - size / 2) } else { (size, size) };
    Some(((a as u32 & 0xffff) | (b as u32) << 16) as i32 as LRESULT)
}

/// What ITaskbarList asks of the task band, applied to `skip`: DeleteTab (HSHELL_WINDOWDESTROYED for a window that lives
/// on) takes the window's button away, AddTab (HSHELL_WINDOWCREATED) gives it back. Closed windows are forgotten.
/// true = the window's button comes or goes.
pub fn taskband(skip: &mut Vec<HWND>, code: WPARAM, w: HWND, alive: impl Fn(HWND) -> bool) -> bool {
    skip.retain(|&x| alive(x));
    let had = skip.contains(&w);
    match code {
        2 if !had && alive(w) => skip.push(w),
        1 if had => skip.retain(|&x| x != w),
        _ => return false,
    }
    true
}

thread_local! {
    static LAST_CLICK: Cell<(usize, u32, u32)> = const { Cell::new((0, 0, 0)) }; // (icon window, icon id, tick) of the last left click
}

/// Posts the messages Explorer sends for a click on the icon; the app shows its own window or menu.
pub unsafe fn click(hwnd: HWND, uid: u32, cb: u32, ver: u32, left: bool) {
    if cb == 0 || hwnd.is_null() {
        return;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    AllowSetForegroundWindow(pid); // so the app can bring its popup menu to the front
    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    let post = |ev: u32| {
        if ver >= 4 {
            PostMessageW(hwnd, cb, ((pt.x as u32 & 0xffff) | (pt.y as u32) << 16) as usize, (ev | (uid & 0xffff) << 16) as isize);
        } else {
            PostMessageW(hwnd, cb, uid as usize, ev as isize);
        }
    };
    // the raw button messages always, plus NIN_SELECT / WM_CONTEXTMENU for version 4: many apps open only on the
    // button-up or the double click (Steam), so NIN_SELECT alone left them dead (#115)
    let now = windows_sys::Win32::System::SystemInformation::GetTickCount();
    let prev = if left { LAST_CLICK.replace((hwnd as usize, uid, now)) } else { (0, 0, 0) };
    let double = left && (prev.0, prev.1) == (hwnd as usize, uid) && now.wrapping_sub(prev.2) <= GetDoubleClickTime();
    if double {
        LAST_CLICK.set((0, 0, 0)); // a third click starts a new pair
    }
    if left {
        [WM_LBUTTONDOWN, WM_LBUTTONUP].into_iter().for_each(post);
        if ver >= 4 {
            post(0x400); // NIN_SELECT
        }
        if double {
            post(WM_LBUTTONDBLCLK);
        }
    } else {
        [WM_RBUTTONDOWN, WM_RBUTTONUP].into_iter().for_each(post);
        if ver >= 4 {
            post(WM_CONTEXTMENU);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_icon_rect_query() {
        // captured from Windows 11 26300
        let mut d = vec![0x23, 0x34, 0x75, 0x34, 2, 0, 0, 0, 0x20, 0, 0, 0, 0, 0, 0, 0, 0x10, 0x02, 0x36, 0, 7, 0, 0, 0];
        assert!(icon_query(&d).is_none());
        d.resize(40, 0);
        assert_eq!(icon_query(&d), Some((2, 0x360210, 7, [0; 16])));
    }

    #[test]
    fn delete_tab_hides_and_add_tab_brings_back() {
        let (a, b, gone) = (1 as HWND, 2 as HWND, 3 as HWND);
        let alive = |x: HWND| x != gone;
        let mut skip = vec![];
        assert!(taskband(&mut skip, 2, a, alive)); // DeleteTab
        assert!(!taskband(&mut skip, 2, a, alive)); // again (Tauri repeats it on TaskbarCreated): nothing new
        assert!(!taskband(&mut skip, 1, b, alive)); // AddTab of a window that kept its button
        assert!(!taskband(&mut skip, 2, gone, alive)); // a closed window
        assert!(!taskband(&mut skip, 4, a, alive)); // ActivateTab and the rest change nothing
        assert_eq!(skip, [a]);
        assert!(taskband(&mut skip, 1, a, alive)); // AddTab
        assert!(skip.is_empty());
        skip.push(gone);
        assert!(!taskband(&mut skip, 1, b, alive));
        assert!(skip.is_empty(), "closed windows are forgotten");
    }

    #[test]
    fn a_short_tray_message_is_dropped_not_a_crash() {
        // NIM_ADD with the guid flag set, cut short anywhere: nothing is read past the end, nothing is added
        let mut d = vec![0u8; TRAY_DATA];
        d[20] = 0x20; // NIF_GUID: the guid at 944..960 is read
        let mut t = vec![];
        for n in [0, 4, 20, 300, 812, 950, TRAY_DATA - 1] {
            unsafe { apply(&mut t, &d[..n], |_| String::new(), |_, _| false) };
        }
        assert!(t.is_empty());
    }

    #[test]
    fn adds_modifies_and_deletes_an_icon() {
        let mut d = vec![0u8; TRAY_DATA];
        let put = |d: &mut Vec<u8>, o: usize, v: u32| d[o..o + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut d, 4, 0); // NIM_ADD
        put(&mut d, 12, 0x1234);
        put(&mut d, 16, 7);
        put(&mut d, 20, 1 | 4); // NIF_MESSAGE | NIF_TIP
        put(&mut d, 24, 0x8001);
        d[32..36].copy_from_slice(&[b'H', 0, b'i', 0]);
        let mut t = vec![];
        unsafe { apply(&mut t, &d, |_| r"c:\x\app.exe".into(), |_, _| false) };
        assert_eq!((t.len(), t[0].cb, t[0].tip.as_str(), t[0].key.as_str()), (1, 0x8001, "Hi", "app.exe"));
        put(&mut d, 4, 1); // NIM_MODIFY
        put(&mut d, 20, 8); // NIF_STATE
        put(&mut d, 288, 1);
        put(&mut d, 292, 1);
        unsafe { apply(&mut t, &d, |_| String::new(), |_, _| false) };
        assert!(t[0].hidden);
        put(&mut d, 4, 2); // NIM_DELETE
        unsafe { apply(&mut t, &d, |_| String::new(), |_, _| false) };
        assert!(t.is_empty());
        put(&mut d, 4, 0);
        unsafe { apply(&mut t, &d, |_| r"c:\x\skip.exe".into(), |n, _| n == "skip.exe") };
        assert!(t.is_empty(), "skipped exe");
    }

    #[test]
    fn a_guid_whose_owner_is_gone_goes_to_the_new_process() {
        unsafe {
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let make = || CreateWindowExW(0, class.as_ptr(), std::ptr::null(), WS_POPUP, -28000, -24900, 10, 10, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
            let (a, b) = (make(), make());
            let add = |w: HWND| {
                let mut m = vec![0u8; TRAY_DATA];
                m[12..16].copy_from_slice(&(w as isize as i32).to_le_bytes());
                m[20..24].copy_from_slice(&0x20u32.to_le_bytes()); // NIF_GUID
                m[944..960].copy_from_slice(&[7; 16]);
                m
            };
            let mut t = vec![];
            apply(&mut t, &add(a), |_| String::new(), |_, _| false);
            t[0].pid = 1; // as if another process had registered it
            DestroyWindow(a);
            apply(&mut t, &add(b), |_| String::new(), |_, _| false);
            assert_eq!((t.len(), t[0].hwnd, t[0].pid), (1, b, std::process::id()));
            DestroyWindow(b);
        }
    }

    #[test]
    fn an_app_that_adds_its_icon_from_a_new_window_gets_one_icon() {
        unsafe {
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let make = || CreateWindowExW(0, class.as_ptr(), std::ptr::null(), WS_POPUP, -28000, -24900, 10, 10, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
            let (a, b) = (make(), make());
            let add = |w: HWND, uid: u32| {
                let mut m = vec![0u8; TRAY_DATA];
                m[12..16].copy_from_slice(&(w as isize as i32).to_le_bytes());
                m[16..20].copy_from_slice(&uid.to_le_bytes());
                m
            };
            let mut t = vec![];
            apply(&mut t, &add(a, 3), |_| String::new(), |_, _| false);
            apply(&mut t, &add(b, 3), |_| String::new(), |_, _| false);
            assert_eq!((t.len(), t[0].hwnd), (1, b), "same process and uid from a new window");
            apply(&mut t, &add(a, 4), |_| String::new(), |_, _| false);
            assert_eq!(t.len(), 2, "another uid");
            DestroyWindow(a);
            DestroyWindow(b);
        }
    }
}
