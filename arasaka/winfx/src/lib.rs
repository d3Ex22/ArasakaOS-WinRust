//! The window module's contract: how arasaka-shell and the module living inside app processes talk, the frame style
//! they share, the contour windows draw (`contour`), and the trusted loading of the module (`trust`, `inject`) into
//! processes that are not games (`games`).
pub mod contour;
pub mod games;
pub mod hub;
pub mod inject;
pub mod motion;
pub mod trust;

/// Registered message, module -> shell: `wparam` an `event`, `lparam` the window (the process id for `READY`).
pub const MSG_EVENT: &str = "ArasakaOS.WinFx.Event";
/// Registered message, shell -> app window: `wparam` a `control`.
pub const MSG_CONTROL: &str = "ArasakaOS.WinFx.Control";
/// The shell's message-only window the modules post to.
pub const SHELL_CLASS: &str = "ArasakaOS.WinFx.Shell";
/// Written by the shell, read by the modules: the frame every window gets (`Style`). It outlives the shell in the programs
/// that hold the module, and a later shell writes on in it: another layout of `Style` takes another name.
pub const STYLE_MAP: &str = "Local\\ArasakaOS.WinFx.Style";
/// Written by the shell, read by the modules: the caption buttons' pictures (`buttons`). As lasting as `STYLE_MAP`.
pub const BUTTONS_MAP: &str = "Local\\ArasakaOS.WinFx.Buttons";
/// Room for the buttons' pictures: every set at the scales of a few screens. Committed, only the pages drawn take memory.
pub const BUTTONS_BYTES: usize = 16 << 20;
/// Set by the shell: the elevated watcher ends.
pub const STOP_EVENT: &str = "Local\\ArasakaOS.WinFx.Stop";
/// Held by the elevated watcher while it runs.
pub const WATCHER: &str = "Local\\ArasakaOS.WinFx.Watcher";
/// Made by the module once loaded, with the process id after it: a process is never loaded twice.
pub const LOADED_PREFIX: &str = "Local\\ArasakaOS.WinFx.Loaded.";
/// Held by the module while it acts, with the process id after it: gone once it quit or never started, the shell plays
/// that process's windows itself.
pub const HELD_PREFIX: &str = "Local\\ArasakaOS.WinFx.Held.";

pub mod event {
    /// The module is loaded and listening (`lparam` the process id).
    pub const READY: usize = 1;
    /// A captioned window was shown cloaked: the shell plays its opening, then `REVEAL`.
    pub const OPEN: usize = 2;
    /// A command waits for `PROCEED`; the window shows until `HIDE`.
    pub const MINIMIZE: usize = 3;
    pub const MAXIMIZE: usize = 4;
    pub const CLOSE: usize = 5;
    /// Restored from the taskbar or the dock: it stands cloaked at its place, the shell plays it in, then `REVEAL`.
    pub const RESTORE: usize = 6;
    /// The deferred maximize or restore ran: the window stands cloaked at its new place, then `REVEAL`.
    pub const PLACED: usize = 7;
    /// Uncloaked, by `REVEAL` or past its time: told only, as `READY`, `KEPT` and `LEFT`.
    pub const SHOWN: usize = 8;
    /// The close was refused, by the app or a "save changes?" dialog: the window is back.
    pub const KEPT: usize = 9;
    /// The window went borderless or fullscreen: the module left it for good.
    pub const LEFT: usize = 10;
    /// A captioned window that showed before the module came, or uncloaked: it gets its frame, its opening was missed.
    pub const LATE: usize = 11;
}

pub mod control {
    /// Cloaks the window, only while a command of its own waits: any process can post this.
    pub const HIDE: usize = 1;
    pub const PROCEED: usize = 2;
    pub const REVEAL: usize = 3;
    /// The style changed: the frame is painted again.
    pub const RESTYLE: usize = 4;
    /// The module lets go of every window of the process for good: the off switch.
    pub const QUIT: usize = 5;
    /// The window plays the focus again, as it does when it takes it: the settings' preview.
    pub const FOCUS: usize = 6;
    /// Posted by the module to its own window, whose command takes long: a program that asks something meanwhile hears it
    /// and shows, one that works does not.
    pub const ANSWERS: usize = 7;
}

pub mod flag {
    /// The module acts at all: off, it lets go of every window it holds (`control::QUIT`) and takes no new one.
    pub const ON: u32 = 1;
    /// The window animations: cloaked openings and deferred commands.
    pub const MOTION: u32 = 2;
    /// The frame's colours and corners.
    pub const FRAME: u32 = 4;
    /// The caption in glass: the system's backdrop behind it.
    pub const GLASS: u32 = 8;
    /// Our caption and buttons on classic windows, whose caption the system draws: never with `GLASS`.
    pub const BUTTONS: u32 = 16;
}

/// A colour left to the system.
pub const NONE: u32 = u32::MAX;

/// The frame style, in the shell's shared memory. Colours are COLORREF (0x00BBGGRR).
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Style {
    /// Bumped on each change: a module paints again what it painted with an older one.
    pub version: u32,
    pub flags: u32,
    /// The edge of the window in front, of the others.
    pub border: u32,
    pub border_inactive: u32,
    pub caption: u32,
    pub text: u32,
    pub text_inactive: u32,
    /// DWM_WINDOW_CORNER_PREFERENCE.
    pub corner: u32,
    /// DWM_SYSTEMBACKDROP_TYPE of a glass caption.
    pub backdrop: u32,
    /// The longest a window waits for the shell before acting alone.
    pub timeout_ms: u32,
    /// The contour each window draws at rest (`contour::*`), and how it plays the focus.
    pub contour: u32,
    pub focus: contour::Focus,
}

impl Default for Style {
    fn default() -> Self {
        Self { version: 0, flags: 0, border: NONE, border_inactive: NONE, caption: NONE, text: NONE, text_inactive: NONE, corner: 0, backdrop: 0, timeout_ms: 0, contour: contour::SYSTEM, focus: contour::Focus::default() }
    }
}

impl Style {
    pub fn has(&self, f: u32) -> bool {
        self.flags & flag::ON != 0 && self.flags & f == f
    }
}

/// The caption buttons' pictures, drawn by the shell in its theme, read by the modules: premultiplied BGRA cells,
/// top-down rows, with their true alpha, so that they sit on a coloured caption as on an app's glass.
pub mod buttons {
    /// Minimize, maximize, restore, close.
    pub const KINDS: usize = 4;
    pub const MINIMIZE: usize = 0;
    pub const MAXIMIZE: usize = 1;
    pub const RESTORE: usize = 2;
    pub const CLOSE: usize = 3;
    /// How far the pointer lights a button, in even steps from not at all to fully: a hover fades through them.
    pub const LIT: usize = 5;
    /// The light steps, then pressed, then in an inactive window.
    pub const STATES: usize = LIT + 2;
    pub const REST: usize = 0;
    pub const HOT: usize = LIT - 1;
    pub const DOWN: usize = LIT;
    pub const INACTIVE: usize = LIT + 1;
    /// The scales a picture can be drawn at, in percent: the shell draws those of the screens.
    pub const SCALES: [u32; 8] = [100, 125, 150, 175, 200, 250, 300, 400];
    /// The sets: the classic windows' captions on the frame's caption colour, the buttons the Windows App SDK draws for
    /// an app on its own dark bar, on its own light bar.
    pub const SETS: usize = 3;
    pub const CLASSIC: usize = 0;
    pub const DARK: usize = 1;
    pub const LIGHT: usize = 2;
    /// A Windows App SDK caption button at 100 %, in pixels.
    pub const APP_CELL: (u32, u32) = (46, 32);
    pub const BLACK: u32 = 0;
    pub const WHITE: u32 = 0x00FF_FFFF;

    /// Header of the map, followed by the cells.
    #[repr(C)]
    #[derive(Clone, Copy, Default, PartialEq, Debug)]
    pub struct Atlas {
        /// The `Style::version` it was drawn for: a module draws nothing from an older one.
        pub version: u32,
        /// How long the pointer's light takes to come or go, and a window's buttons to dim as it goes inactive.
        pub fade_ms: u32,
        pub dim_ms: u32,
        /// Per set and scale: a cell's width and height, the title's left margin, where its first cell starts, in
        /// pixels after the header. A cell 0 wide is not drawn at that scale.
        pub cells: [[Cell; SCALES.len()]; SETS],
        pub total: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default, PartialEq, Debug)]
    pub struct Cell {
        pub w: u32,
        pub h: u32,
        pub title_x: u32,
        pub at: u32,
    }

    /// Where the picture of `kind` in `state` starts within its scale's cells, in pixels.
    pub fn offset(c: &Cell, kind: usize, state: usize) -> u32 {
        c.at + (kind * STATES + state) as u32 * c.w * c.h
    }

    /// The byte where the picture of `kind` in `state` starts in a map of `len` bytes holding `a`: none when it would
    /// not fit, whatever the header says.
    pub fn span(a: &Atlas, c: &Cell, kind: usize, state: usize, len: usize) -> Option<usize> {
        if c.w == 0 || kind >= KINDS || state >= STATES {
            return None;
        }
        let px = (c.w as usize).checked_mul(c.h as usize)?;
        let start = (kind * STATES + state).checked_mul(px)?.checked_add(c.at as usize)?;
        let end = start.checked_add(px)?;
        let bytes = end.checked_mul(4)?.checked_add(size_of::<Atlas>())?;
        (end <= a.total as usize && bytes <= len).then(|| size_of::<Atlas>() + start * 4)
    }

    /// The widest and tallest cell a map may hold, in pixels.
    pub const MOST: u32 = 512;

    /// Whether every cell of `a` lies whole in a map of `len` bytes and none is larger than `MOST`.
    pub fn fits(a: &Atlas, len: usize) -> bool {
        let room = (a.total as usize).checked_mul(4).and_then(|b| b.checked_add(size_of::<Atlas>()));
        room.is_some_and(|r| r <= len)
            && a.cells.iter().flatten().all(|c| {
                c.w <= MOST && c.h <= MOST && (c.w == 0 || (c.w as usize * c.h as usize * KINDS * STATES).checked_add(c.at as usize).is_some_and(|end| end <= a.total as usize))
            })
    }

    /// The scale index nearest to `dpi`.
    pub fn scale_index(dpi: u32) -> usize {
        let pct = dpi * 100 / 96;
        (0..SCALES.len()).min_by_key(|&i| SCALES[i].abs_diff(pct)).unwrap_or(0)
    }

    /// The drawn scale of `cells` nearest to `pct` percent.
    pub fn nearest(cells: &[Cell; SCALES.len()], pct: u32) -> Option<usize> {
        (0..SCALES.len()).filter(|&i| cells[i].w > 0).min_by_key(|&i| SCALES[i].abs_diff(pct))
    }

    /// The cells laid out for `sizes` (per set and scale: width, height, title margin), and the pixels they take.
    pub fn layout(sizes: [[(u32, u32, u32); SCALES.len()]; SETS]) -> ([[Cell; SCALES.len()]; SETS], u32) {
        let mut at = 0;
        let mut cells = [[Cell::default(); SCALES.len()]; SETS];
        for (set, row) in sizes.into_iter().enumerate() {
            for (i, (w, h, title_x)) in row.into_iter().enumerate() {
                cells[set][i] = Cell { w, h, title_x, at };
                at += w * h * (KINDS * STATES) as u32;
            }
        }
        (cells, at)
    }

    /// The premultiplied pixel a picture drawn opaque over black (`k`) and over white (`w`) shows, as 0xAARRGGBB: what
    /// lets the backdrop through is what changes between the two.
    pub fn premultiply(k: u32, w: u32) -> u32 {
        let ch = |v: u32, s: u32| (v >> s) & 0xFF;
        let through = [0, 8, 16].iter().map(|&s| ch(w, s).saturating_sub(ch(k, s))).sum::<u32>() / 3;
        let a = 255 - through.min(255);
        let c = |s: u32| ch(k, s).min(a) << s;
        a << 24 | c(16) | c(8) | c(0)
    }

    /// Premultiplied pixels `a` and `b` mixed `k` of the way to `b`.
    pub fn mix(a: u32, b: u32, k: f32) -> u32 {
        let k = (k.clamp(0.0, 1.0) * 256.0) as u32;
        [0, 8, 16, 24].iter().fold(0, |out, &s| {
            let (x, y) = ((a >> s) & 0xFF, (b >> s) & 0xFF);
            out | ((x * (256 - k) + y * k) >> 8) << s
        })
    }

    /// Premultiplied pixel `p` laid on opaque colour `under` (COLORREF), as 0x00RRGGBB.
    pub fn over(p: u32, under: u32) -> u32 {
        let a = p >> 24;
        // COLORREF holds red low, the pixel holds it high
        let u = |s: u32| (under >> s) & 0xFF;
        let under = [u(0), u(8), u(16)];
        [16, 8, 0].iter().zip(under).fold(0, |out, (&s, b)| out | (((p >> s) & 0xFF) + b * (255 - a) / 255).min(255) << s)
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// How many bytes from `p`, at most `len`, lie in its own mapping and can be read: anyone in the session can make a
/// section of ours before the shell, its pages only reserved, where the first read would fault.
pub fn readable(p: *const std::ffi::c_void, len: usize) -> usize {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery};
    let start = p as usize;
    let (mut at, mut mapping) = (0, None);
    while at < len {
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { VirtualQuery((start + at) as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0
            || info.State != MEM_COMMIT
            || info.Protect & (PAGE_NOACCESS | PAGE_GUARD) != 0
            || *mapping.get_or_insert(info.AllocationBase) != info.AllocationBase
        {
            break;
        }
        match (info.BaseAddress as usize).checked_add(info.RegionSize) {
            Some(end) if end > start + at => at = end - start,
            _ => break,
        }
    }
    at.min(len)
}

/// A read view of the session's section `name`, its first `len` bytes or all of it for 0, with how many bytes from its
/// start can be read: none when it is absent or fewer than `need` can be. The section stays open for good: its name goes
/// with its last handle, and a shell started again would write in another one.
pub fn open_view(name: &str, len: usize, need: usize) -> Option<(*mut u8, usize)> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Memory::{FILE_MAP_READ, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile},
    };
    unsafe {
        let map = OpenFileMappingW(FILE_MAP_READ, 0, wide(name).as_ptr());
        if map.is_null() {
            return None;
        }
        let view = MapViewOfFile(map, FILE_MAP_READ, 0, 0, len);
        let p = view.Value.cast::<u8>();
        if p.is_null() {
            CloseHandle(map);
            return None;
        }
        let n = readable(p.cast(), if len == 0 { usize::MAX } else { len });
        if n < need.max(1) {
            UnmapViewOfFile(view);
            CloseHandle(map);
            return None;
        }
        Some((p, n))
    }
}

/// How many times a reader tries for a steady copy before giving up.
const TRIES: usize = 64;

/// A copy of `*p` taken while its first field, a version the writer marks while it writes, stayed the same and was
/// `settled`: never a copy torn by a write in progress. `None` when no steady copy came.
///
/// # Safety
/// `p` is readable and 4-byte aligned, and starts with a `u32`.
pub unsafe fn steady<T: Copy>(p: *const T, settled: impl Fn(u32) -> bool) -> Option<T> {
    use std::sync::atomic::{AtomicU32, Ordering, fence};
    let version = unsafe { &*p.cast::<AtomicU32>() };
    for _ in 0..TRIES {
        let v = version.load(Ordering::Acquire);
        if settled(v) {
            let copy = unsafe { p.read_volatile() };
            fence(Ordering::Acquire);
            if version.load(Ordering::Relaxed) == v {
                return Some(copy);
            }
        }
        std::hint::spin_loop();
    }
    None
}

/// The modules' style at `p`, read whole: a style is being written while its version is odd.
///
/// # Safety
/// `p` points to a mapped `Style`.
pub unsafe fn read_style(p: *const Style) -> Style {
    // a writer that died halfway leaves an odd version: its last copy is still the best there is
    let mut s = unsafe { steady(p, |v| v & 1 == 0).unwrap_or_else(|| p.read_volatile()) };
    if !s.focus.finite() {
        s.focus = contour::Focus::default();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_style_off_has_nothing() {
        let s = Style { flags: flag::MOTION | flag::FRAME, ..Style::default() };
        assert!(!s.has(flag::MOTION));
        let s = Style { flags: flag::ON | flag::MOTION, ..s };
        assert!(s.has(flag::MOTION) && !s.has(flag::FRAME));
    }

    #[test]
    fn the_button_cells_follow_each_other() {
        let mut sizes = [[(0, 0, 0); buttons::SCALES.len()]; buttons::SETS];
        sizes[buttons::CLASSIC][0] = (46, 32, 12);
        sizes[buttons::CLASSIC][2] = (69, 48, 18);
        sizes[buttons::DARK][0] = (46, 32, 0);
        let (cells, total) = buttons::layout(sizes);
        let per = (buttons::KINDS * buttons::STATES) as u32;
        assert_eq!(cells[buttons::CLASSIC][0], buttons::Cell { w: 46, h: 32, title_x: 12, at: 0 });
        assert_eq!(cells[buttons::CLASSIC][2].at, 46 * 32 * per);
        assert_eq!(cells[buttons::DARK][0].at, (46 * 32 + 69 * 48) * per);
        assert_eq!(total, (2 * 46 * 32 + 69 * 48) * per);
        assert_eq!(buttons::offset(&cells[0][0], buttons::CLOSE, buttons::INACTIVE), 46 * 32 * (per - 1));
        assert_eq!(buttons::scale_index(96), 0);
        assert_eq!(buttons::scale_index(144), 2);
        assert_eq!(buttons::scale_index(168), 3);
        assert_eq!(buttons::scale_index(384), 7);
        assert_eq!(buttons::nearest(&cells[buttons::CLASSIC], 200), Some(2));
        assert_eq!(buttons::nearest(&cells[buttons::LIGHT], 100), None);
    }

    #[test]
    fn a_picture_is_read_only_inside_its_map() {
        let mut sizes = [[(0, 0, 0); buttons::SCALES.len()]; buttons::SETS];
        sizes[buttons::DARK][0] = (4, 2, 0);
        let (cells, total) = buttons::layout(sizes);
        let a = buttons::Atlas { version: 1, cells, total, ..Default::default() };
        let c = cells[buttons::DARK][0];
        let len = size_of::<buttons::Atlas>() + total as usize * 4;
        let last = buttons::span(&a, &c, buttons::CLOSE, buttons::INACTIVE, len).unwrap();
        assert_eq!(last + 8 * 4, len);
        assert_eq!(buttons::span(&a, &c, buttons::CLOSE, buttons::INACTIVE, len - 1), None);
        let lying = buttons::Cell { at: total, ..c };
        assert_eq!(buttons::span(&a, &lying, 0, 0, usize::MAX), None);
        assert_eq!(buttons::span(&a, &cells[buttons::LIGHT][0], 0, 0, len), None);
    }

    #[test]
    fn a_forged_header_is_refused() {
        let per = (buttons::KINDS * buttons::STATES) as u32;
        let mut cells = [[buttons::Cell::default(); buttons::SCALES.len()]; buttons::SETS];
        let forged = buttons::Cell { w: 2_147_549_185, h: 4_294_836_226, title_x: 0, at: 0 };
        cells[buttons::DARK][0] = forged;
        let a = buttons::Atlas { version: 2, cells, total: 12, ..Default::default() };
        let len = size_of::<buttons::Atlas>() + 4096;
        assert!(!buttons::fits(&a, len));
        for kind in 0..buttons::KINDS {
            for state in 0..buttons::STATES {
                assert_eq!(buttons::span(&a, &forged, kind, state, len), None, "{kind} {state}");
            }
        }
        let giant = buttons::Cell { w: 2000, h: 2000, title_x: 0, at: 0 };
        cells[buttons::DARK][0] = giant;
        let a = buttons::Atlas { cells, total: 2000 * 2000 * per, ..a };
        assert!(!buttons::fits(&a, usize::MAX), "larger than any button");
        let most = buttons::Cell { w: buttons::MOST, h: buttons::MOST, title_x: 0, at: 0 };
        cells[buttons::DARK][0] = most;
        let a = buttons::Atlas { cells, total: buttons::MOST * buttons::MOST * per, ..a };
        let whole = size_of::<buttons::Atlas>() + a.total as usize * 4;
        assert!(buttons::fits(&a, whole) && !buttons::fits(&a, whole - 1));
        let past = buttons::Atlas { total: u32::MAX, ..a };
        assert!(!buttons::fits(&past, whole), "a total past the map");
    }

    #[test]
    fn a_copy_is_taken_only_between_writes() {
        let s = Style { version: 4, flags: flag::ON, ..Style::default() };
        assert_eq!(unsafe { read_style(&s) }, s);
        let writing = Style { version: 5, ..s };
        assert_eq!(unsafe { steady(&writing, |v| v & 1 == 0) }, None);
        assert_eq!(unsafe { read_style(&writing) }, writing, "a writer gone halfway leaves its last copy");
        let mut odd = s;
        odd.focus.pulse.k[3][1] = f32::NAN;
        assert_eq!(unsafe { read_style(&odd) }.focus, contour::Focus::default(), "a focus that is not all numbers plays nothing");
    }

    #[test]
    fn two_opaque_drawings_give_the_alpha() {
        use buttons::{BLACK, WHITE, mix, over, premultiply};
        // a plate of 0x204080 at 40 %
        let at = |under: u32, c: u32| ((under * 60 + c * 40) / 100) as u32;
        let (k, w) = (at(0, 0x20) << 16 | at(0, 0x40) << 8 | at(0, 0x80), at(255, 0x20) << 16 | at(255, 0x40) << 8 | at(255, 0x80));
        let p = premultiply(k, w);
        assert!((p >> 24).abs_diff(102) <= 1, "{p:08x}");
        assert_eq!(premultiply(BLACK, WHITE), 0);
        assert_eq!(premultiply(0x123456, 0x123456), 0xFF12_3456);
        // laid back on either backdrop, it is what was drawn there
        assert!(over(p, BLACK) & 0xFF <= k & 0xFF);
        let on_white = over(p, WHITE);
        for s in [0, 8, 16] {
            assert!(((on_white >> s) & 0xFF).abs_diff((w >> s) & 0xFF) <= 2, "{on_white:06x} {w:06x}");
        }
        assert_eq!(over(0, 0x0000_00FF), 0x00FF_0000, "a COLORREF's red is the pixel's red");
        assert_eq!(over(0xFF00_00FF, 0x0000_00FF), 0x0000_00FF);
        assert_eq!(mix(0, 0xFF00_00FF, 1.0), 0xFF00_00FF);
        assert_eq!(mix(0xFF00_00FF, 0, 0.0), 0xFF00_00FF);
        assert_eq!(mix(0, 0xFF00_00FF, 0.5) >> 24, 0x7F);
    }
}
