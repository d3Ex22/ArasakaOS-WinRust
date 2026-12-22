//! The shell's end: the window the modules post to, the style they read, the stop of the elevated watcher.
use crate::{BUTTONS_BYTES, BUTTONS_MAP, HELD_PREFIX, MSG_CONTROL, MSG_EVENT, SHELL_CLASS, STOP_EVENT, STYLE_MAP, Style, WATCHER, buttons, control, flag, wide};
use std::{
    ptr::{null, null_mut},
    sync::atomic::{
        AtomicIsize, AtomicU32,
        Ordering::{Relaxed, Release},
        fence,
    },
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, GetLastError, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, RECT, TRUE, WPARAM},
    Graphics::Gdi::{BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, HDC, SelectObject},
    System::{
        LibraryLoader::GetModuleHandleW,
        Memory::{CreateFileMappingW, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READWRITE, UnmapViewOfFile},
        Threading::{CreateEventW, OpenMutexW, ResetEvent, SetEvent},
    },
    UI::WindowsAndMessaging::{CreateWindowExW, DefWindowProcW, DestroyWindow, EnumWindows, GetWindowThreadProcessId, HWND_MESSAGE, PostMessageW, RegisterClassW, RegisterWindowMessageW, WNDCLASSW},
};

/// The scheduled task that runs the elevated watcher, `arasaka-inject --watch`.
pub const TASK: &str = "arasaka-winfx";

/// The shell window the events go on to, as the same message.
static TARGET: AtomicIsize = AtomicIsize::new(0);
static EVENT_MSG: AtomicU32 = AtomicU32::new(0);

/// The message the modules' events come as: `wparam` the event, `lparam` the window.
pub fn event_msg() -> u32 {
    let m = EVENT_MSG.load(Relaxed);
    if m != 0 {
        return m;
    }
    let m = unsafe { RegisterWindowMessageW(wide(MSG_EVENT).as_ptr()) };
    EVENT_MSG.store(m, Relaxed);
    m
}

unsafe extern "system" fn hub_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg != 0 && msg == EVENT_MSG.load(Relaxed) {
        unsafe { PostMessageW(TARGET.load(Relaxed) as HWND, msg, wp, lp) };
        return 0;
    }
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}

const SYNCHRONIZE: u32 = 0x0010_0000;

/// Whether the module acts in process `pid`: an event about one of its windows can be believed.
pub fn held(pid: u32) -> bool {
    let m = unsafe { OpenMutexW(SYNCHRONIZE, 0, wide(&format!("{HELD_PREFIX}{pid}")).as_ptr()) };
    !m.is_null() && unsafe { CloseHandle(m) } != 0
}

/// Whether the mutex `name` exists, one this process may not open included.
fn exists(name: &str) -> bool {
    let m = unsafe { OpenMutexW(SYNCHRONIZE, 0, wide(name).as_ptr()) };
    if m.is_null() { unsafe { GetLastError() != ERROR_FILE_NOT_FOUND } } else { unsafe { CloseHandle(m) != 0 } }
}

pub fn pid_of(h: isize) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h as HWND, &mut pid) };
    pid
}

/// The system caption's height at `dpi` between the top edge line and the line under it, in the thinner frame of a
/// window that cannot be resized.
pub fn caption_height(dpi: u32) -> u32 {
    use windows_sys::Win32::UI::{HiDpi::GetSystemMetricsForDpi, WindowsAndMessaging::{SM_CXPADDEDBORDER, SM_CYCAPTION, SM_CYFIXEDFRAME}};
    let line = (dpi + 48) / 96;
    let m = |i| unsafe { GetSystemMetricsForDpi(i, dpi) }.max(0) as u32;
    (m(SM_CYFIXEDFRAME) + m(SM_CXPADDEDBORDER) + m(SM_CYCAPTION)).saturating_sub(2 * line).max(1)
}

/// How soon after its start the watcher is looked for, in seconds: a start asked while the one before still ends is
/// lost. Then how often.
const LOOK_S: (u32, u32) = (10, 60);

/// How often a watcher that is gone is started again: `MOST` times, given back once it was there `STEADY` looks in a row.
#[derive(Default)]
struct Revival {
    tries: u32,
    there: u32,
}

impl Revival {
    const MOST: u32 = 3;
    const STEADY: u32 = 10;

    /// One look at whether the watcher is there: true to start it.
    fn look(&mut self, there: bool) -> bool {
        self.there = if there { self.there + 1 } else { 0 };
        if self.there >= Self::STEADY {
            self.tries = 0;
        }
        let start = !there && self.tries < Self::MOST;
        self.tries += u32::from(start);
        start
    }
}

pub struct Hub {
    window: HWND,
    map: HANDLE,
    view: *mut Style,
    pictures: Option<(HANDLE, *mut u8)>,
    stop: HANDLE,
    control: u32,
    style: Style,
    watched: bool,
    look_in: u32,
    revival: Revival,
}

impl Drop for Hub {
    fn drop(&mut self) {
        unsafe {
            SetEvent(self.stop);
            DestroyWindow(self.window);
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.view.cast() });
            CloseHandle(self.map);
            CloseHandle(self.stop);
            if let Some((map, view)) = self.pictures {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: view.cast() });
                CloseHandle(map);
            }
        }
    }
}

impl Hub {
    /// Opened with the modules' events going on to window `target` (`event_msg`). The modules keep the style they
    /// read until `set`.
    pub fn new(target: isize) -> Option<Self> {
        unsafe {
            event_msg();
            TARGET.store(target, Relaxed);
            let class = wide(SHELL_CLASS);
            let wc = WNDCLASSW { lpfnWndProc: Some(hub_proc), hInstance: GetModuleHandleW(null()), lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
            RegisterClassW(&wc);
            let (map, view) = create_view(STYLE_MAP, size_of::<Style>())?;
            let view = view.cast::<Style>();
            let stop = CreateEventW(null(), TRUE, TRUE, wide(STOP_EVENT).as_ptr());
            let window = CreateWindowExW(0, class.as_ptr(), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), wc.hInstance, null());
            if stop.is_null() || window.is_null() {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: view.cast() });
                CloseHandle(map);
                CloseHandle(stop);
                DestroyWindow(window);
                return None;
            }
            // a module left from the shell before keeps reading the same memory: it starts from what it held
            let held = crate::read_style(view);
            let style = Style { version: held.version.wrapping_add(1) & !1, ..held };
            SetEvent(stop);
            Some(Self { window, map, view, pictures: None, stop, control: RegisterWindowMessageW(wide(MSG_CONTROL).as_ptr()), style, watched: false, look_in: 0, revival: Revival::default() })
        }
    }

    pub fn style(&self) -> Style {
        self.style
    }

    /// The style the modules take. Turned off, every module lets go and the watcher ends; true for the shell to start the
    /// watcher: it turned on, or the watcher it started is gone.
    pub fn set(&mut self, style: Style) -> bool {
        let on = style.flags & flag::ON != 0;
        unsafe {
            if on {
                ResetEvent(self.stop);
            } else {
                SetEvent(self.stop);
            }
        }
        let started = on && !(self.watched && exists(WATCHER));
        self.watched = on;
        if started {
            (self.look_in, self.revival) = (LOOK_S.0, Revival::default());
        }
        let was = self.style;
        if (Style { version: was.version, ..style }) != was {
            self.style = Style { version: was.version.wrapping_add(2).max(2), ..style };
            unsafe { publish(self.view, self.style) };
            self.broadcast(if on { control::RESTYLE } else { control::QUIT });
        }
        started
    }

    /// Counts a second: true when the watcher is to be looked for (`lost`).
    pub fn due(&mut self) -> bool {
        self.look_in = self.look_in.saturating_sub(1);
        let due = self.watched && self.look_in == 0;
        if due {
            self.look_in = LOOK_S.1;
        }
        due
    }

    /// Whether the watcher is gone, for the shell to start it again: never more than a few times in a row.
    pub fn lost(&mut self) -> bool {
        self.revival.look(exists(WATCHER))
    }

    /// The caption buttons drawn for the style set last. `sizes` gives per set and scale (`buttons::SETS`,
    /// `buttons::SCALES`) a cell's width, height and title margin, a width of 0 leaving that scale out; `fade` how long
    /// the light and the dimming take, in ms. `draw` paints a kind in a state of a set at a scale (1 for 100 %) into the
    /// cell `r` of `dc`, over colour `under`: each picture is drawn over black and over white, which gives its alpha.
    /// The modules hear of it only when a picture changed. False when the pictures do not fit.
    pub fn draw_buttons(&mut self, sizes: [[(u32, u32, u32); buttons::SCALES.len()]; buttons::SETS], fade: (u32, u32), draw: impl FnMut(HDC, RECT, usize, usize, usize, f32, u32)) -> bool {
        unsafe {
            if self.pictures.is_none() {
                self.pictures = create_view(BUTTONS_MAP, BUTTONS_BYTES);
            }
            let Some((_, view)) = self.pictures else { return false };
            let bytes = size_of::<buttons::Atlas>() + buttons::layout(sizes).1 as usize * 4;
            if bytes > BUTTONS_BYTES {
                return false;
            }
            let mut drawn = vec![0u32; bytes / 4];
            if !draw_pictures(drawn.as_mut_ptr().cast(), bytes, self.style.version, sizes, fade, draw) {
                return false;
            }
            if put_pictures(view, &drawn) {
                self.broadcast(control::RESTYLE);
            }
        }
        true
    }

    /// Whether the modules are on, and the watcher may run.
    pub fn watching(&self) -> bool {
        self.watched
    }

    /// Tells window `h` of a module `what` (`control`).
    pub fn tell(&self, h: isize, what: usize) {
        unsafe { PostMessageW(h as HWND, self.control, what, 0) };
    }

    /// Tells every window of every process holding the module.
    fn broadcast(&self, what: usize) {
        struct Ctx {
            control: u32,
            what: usize,
            seen: Vec<(u32, bool)>,
        }
        unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> i32 {
            let ctx = unsafe { &mut *(lp as *mut Ctx) };
            let pid = pid_of(h as isize);
            let held = match ctx.seen.iter().find(|s| s.0 == pid) {
                Some(s) => s.1,
                None => {
                    let held = held(pid);
                    ctx.seen.push((pid, held));
                    held
                }
            };
            if held {
                unsafe { PostMessageW(h, ctx.control, ctx.what, 0) };
            }
            TRUE
        }
        let mut ctx = Ctx { control: self.control, what, seen: Vec::new() };
        unsafe { EnumWindows(Some(each), (&raw mut ctx) as LPARAM) };
    }
}

/// The section `name` of `len` bytes, made or opened, and a writable view of it: none when the view cannot be written
/// whole, as in a section made before us with its pages only reserved.
fn create_view(name: &str, len: usize) -> Option<(HANDLE, *mut u8)> {
    unsafe {
        let map = CreateFileMappingW(INVALID_HANDLE_VALUE, null(), PAGE_READWRITE, 0, len as u32, wide(name).as_ptr());
        if map.is_null() {
            return None;
        }
        let view = MapViewOfFile(map, FILE_MAP_WRITE, 0, 0, len);
        if view.Value.is_null() || crate::readable(view.Value, len) < len {
            UnmapViewOfFile(view);
            CloseHandle(map);
            return None;
        }
        Some((map, view.Value.cast()))
    }
}

/// Writes style `s`, of an even version, at `view`: the version is odd meanwhile, so that a module never takes a torn
/// copy (`read_style`).
///
/// # Safety
/// `view` is a writable `Style`.
unsafe fn publish(view: *mut Style, s: Style) {
    let version = unsafe { &*view.cast::<AtomicU32>() };
    let writing = s.version.wrapping_sub(1);
    version.store(writing, Relaxed);
    fence(Release);
    unsafe { view.write_volatile(Style { version: writing, ..s }) };
    version.store(s.version, Release);
}

/// Puts the pictures `drawn` (`draw_pictures`) at `view`, where the modules read them: only what differs is written, the
/// same pictures being never away. False when they were there already.
///
/// # Safety
/// `view` is writable for the bytes of `drawn` and 4-byte aligned.
unsafe fn put_pictures(view: *mut u8, drawn: &[u32]) -> bool {
    unsafe {
        let version = &*view.cast::<AtomicU32>();
        let same = std::slice::from_raw_parts(view.cast::<u32>().add(1), drawn.len() - 1) == &drawn[1..];
        if same && version.load(Relaxed) == drawn[0] {
            return false;
        }
        if !same {
            version.store(0, Relaxed);
            fence(Release);
            view.cast::<u32>().add(1).copy_from_nonoverlapping(drawn[1..].as_ptr(), drawn.len() - 1);
        }
        version.store(drawn[0], Release);
    }
    true
}

/// Draws the pictures of the caption buttons into `view`, `len` bytes, as `buttons::Atlas` lays them out for `sizes`:
/// `draw` paints set, kind and state at a scale onto a backdrop, twice, so that the alpha comes out of the difference.
/// The header goes last; a module reads nothing while it is drawn.
///
/// # Safety
/// `view` is writable for `len` bytes.
pub unsafe fn draw_pictures(view: *mut u8, len: usize, version: u32, sizes: [[(u32, u32, u32); buttons::SCALES.len()]; buttons::SETS], fade: (u32, u32), mut draw: impl FnMut(HDC, RECT, usize, usize, usize, f32, u32)) -> bool {
    let (cells, total) = buttons::layout(sizes);
    let head = size_of::<buttons::Atlas>();
    let atlas = buttons::Atlas { version, fade_ms: fade.0, dim_ms: fade.1, cells, total };
    if !buttons::fits(&atlas, len) {
        return false;
    }
    unsafe {
        view.cast::<u32>().write_volatile(0);
        let dc = CreateCompatibleDC(null_mut());
        let mut black = Vec::new();
        for (set, row) in cells.iter().enumerate() {
            for (i, c) in row.iter().enumerate().filter(|(_, c)| c.w > 0 && c.h > 0) {
                let mut bmi: BITMAPINFO = std::mem::zeroed();
                bmi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: c.w as i32, biHeight: -(c.h as i32), biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
                let mut bits = null_mut();
                let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                if bmp.is_null() {
                    continue;
                }
                let old = SelectObject(dc, bmp);
                let r = RECT { left: 0, top: 0, right: c.w as i32, bottom: c.h as i32 };
                let px = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (c.w * c.h) as usize);
                let at = buttons::SCALES[i] as f32 / buttons::SCALES[0] as f32;
                for kind in 0..buttons::KINDS {
                    for state in 0..buttons::STATES {
                        draw(dc, r, set, kind, state, at, buttons::BLACK);
                        GdiFlush();
                        black.clear();
                        black.extend_from_slice(px);
                        draw(dc, r, set, kind, state, at, buttons::WHITE);
                        GdiFlush();
                        let to = view.add(head + buttons::offset(c, kind, state) as usize * 4).cast::<u32>();
                        for (j, (&k, &w)) in black.iter().zip(px.iter()).enumerate() {
                            to.add(j).write_unaligned(buttons::premultiply(k, w));
                        }
                    }
                }
                SelectObject(dc, old);
                DeleteObject(bmp);
            }
        }
        DeleteDC(dc);
        view.cast::<buttons::Atlas>().write_volatile(buttons::Atlas { version: 0, ..atlas });
        (*view.cast::<AtomicU32>()).store(version, Release);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_section_only_reserved_is_never_read() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, SEC_RESERVE, VirtualAlloc};
        let name = format!("Local\\ArasakaOS.WinFx.Test.Reserved.{}", std::process::id());
        let squat = unsafe { CreateFileMappingW(INVALID_HANDLE_VALUE, null(), PAGE_READWRITE | SEC_RESERVE, 0, 1 << 16, wide(&name).as_ptr()) };
        assert!(!squat.is_null());
        let held = unsafe { MapViewOfFile(squat, FILE_MAP_WRITE, 0, 0, 0) };
        assert!(crate::open_view(&name, 0, 1).is_none() && crate::open_view(&name, 64, 64).is_none());
        assert!(create_view(&name, 64).is_none(), "the shell refuses it too");
        assert!(!unsafe { VirtualAlloc(held.Value, 4096, MEM_COMMIT, PAGE_READWRITE) }.is_null());
        let (view, len) = crate::open_view(&name, 0, 4096).expect("its first page committed");
        assert_eq!(len, 4096, "only the committed page is read");
        assert_eq!(unsafe { view.read_volatile() }, 0);
        assert!(crate::open_view(&name, 0, 4097).is_none());
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: view.cast() });
            UnmapViewOfFile(held);
            CloseHandle(squat);
        }
        let name = format!("Local\\ArasakaOS.WinFx.Test.Committed.{}", std::process::id());
        let (map, view) = create_view(&name, 8192).expect("a section of its own");
        assert_eq!(crate::open_view(&name, 0, 8192).map(|v| v.1), Some(8192));
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: view.cast() });
            CloseHandle(map);
        }
    }

    #[test]
    fn a_section_keeps_its_name_once_a_module_reads_it() {
        let name = format!("Local\\ArasakaOS.WinFx.Test.Lasting.{}", std::process::id());
        let (map, view) = create_view(&name, 64).expect("a section of its own");
        let (read, _) = crate::open_view(&name, 64, 64).expect("read by a module");
        unsafe {
            view.write_volatile(7);
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: view.cast() });
            CloseHandle(map);
        }
        // the shell started again
        let (map, view) = create_view(&name, 64).expect("opened again");
        unsafe {
            assert_eq!(view.read_volatile(), 7, "the same section");
            view.write_volatile(8);
            assert_eq!(read.read_volatile(), 8, "the module reads what the new shell writes");
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: view.cast() });
            CloseHandle(map);
        }
    }

    #[test]
    fn a_watcher_gone_is_started_again_and_never_for_ever() {
        let mut r = Revival::default();
        assert!(!r.look(true));
        assert!(r.look(false), "gone");
        assert!(!r.look(true), "back");
        assert_eq!((0..20).filter(|_| r.look(false)).count() as u32, Revival::MOST - 1, "a task that keeps failing");
        assert_eq!((0..Revival::STEADY).filter(|_| r.look(true)).count(), 0);
        assert!(r.look(false), "it had held");
    }

    #[test]
    fn pictures_drawn_the_same_stay_as_they_are() {
        let mut sizes = [[(0, 0, 0); buttons::SCALES.len()]; buttons::SETS];
        sizes[buttons::CLASSIC][0] = (4, 3, 2);
        let bytes = size_of::<buttons::Atlas>() + buttons::layout(sizes).1 as usize * 4;
        let drawn = |version, fade| {
            let mut to = vec![0u32; bytes / 4];
            assert!(unsafe { draw_pictures(to.as_mut_ptr().cast(), bytes, version, sizes, (fade, 0), |_, _, _, _, _, _, _| {}) });
            to
        };
        let mut map = vec![0u32; bytes / 4 + 8];
        let mut put = |d: &[u32]| {
            let new = unsafe { put_pictures(map.as_mut_ptr().cast(), d) };
            assert!(map[..d.len()] == *d && map[d.len()..].iter().all(|&x| x == 0));
            new
        };
        assert!(put(&drawn(2, 100)));
        assert!(!put(&drawn(2, 100)), "nothing to tell");
        assert!(put(&drawn(4, 100)), "for another style");
        assert!(put(&drawn(4, 120)), "another look");
    }

    #[test]
    fn a_mutex_exists_as_long_as_it_is_held() {
        use windows_sys::Win32::System::Threading::CreateMutexW;
        let name = format!("Local\\ArasakaOS.WinFx.Test.Watcher.{}", std::process::id());
        assert!(!exists(&name));
        let m = unsafe { CreateMutexW(null(), 0, wide(&name).as_ptr()) };
        assert!(exists(&name));
        unsafe { CloseHandle(m) };
        assert!(!exists(&name));
    }

    #[test]
    fn a_module_loaded_but_quit_holds_nothing() {
        use windows_sys::Win32::System::Threading::CreateMutexW;
        let pid = u32::MAX - std::process::id();
        let marker = |prefix: &str| unsafe { CreateMutexW(null(), 0, wide(&format!("{prefix}{pid}")).as_ptr()) };
        let loaded = marker(crate::LOADED_PREFIX);
        assert!(!held(pid), "loaded once, the module may have quit since");
        let acting = marker(HELD_PREFIX);
        assert!(held(pid));
        unsafe { CloseHandle(acting) };
        assert!(!held(pid), "the module quit");
        unsafe { CloseHandle(loaded) };
    }

    #[test]
    fn a_published_style_reads_back_whole() {
        let mut view = Style::default();
        let s = Style { version: 6, flags: flag::ON | flag::FRAME, border: 0x0000_00FF, ..Style::default() };
        unsafe { publish(&mut view, s) };
        assert_eq!(view, s);
        assert_eq!(unsafe { crate::read_style(&view) }, s);
    }
}
