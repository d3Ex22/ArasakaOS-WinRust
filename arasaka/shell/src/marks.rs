//! What apps tell the taskbar about their windows, kept for the dock's tiles. ITaskbarList3 sends progress and overlay
//! icons to the task band the first Shell_TrayWnd names, which is ours (tray.rs); FlashWindowEx comes through the shell
//! hook. Also the pinned apps being started, until their first window shows.
use arasaka_ui::{Gpu, ID2D1Bitmap1, Instant};
use std::{
    cell::RefCell,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::{CopyIcon, DestroyIcon, GetForegroundWindow, HICON, PostMessageW, RegisterWindowMessageW, SendNotifyMessageW, WM_APP, WM_USER},
    },
    core::w,
};

/// ITaskbarList3's messages to the task band, the window in wParam: the progress value scaled to 0..=0xFFFF, the
/// progress state (TBPFLAG) and the overlay icon, a copy the sender destroys once the message returns.
pub const PROGRESS_VALUE: u32 = WM_USER + 64;
pub const PROGRESS_STATE: u32 = WM_USER + 65;
pub const OVERLAY: u32 = WM_USER + 79;
/// Posted to the shell's host window once something changed, until it is handled.
pub const WM_MARKS: u32 = WM_APP + 40;
/// The beat of the tiles that move: launching, indeterminate progress, a fresh request for attention.
pub const T_MARKS: usize = 40;
pub const BEAT_MS: u32 = 100;
/// A started app that shows no window by then is given up on.
pub const LAUNCH_LIMIT: Duration = Duration::from_secs(10);
/// A request for attention blinks four times, 300 ms on and 300 ms off, then stays lit until the window comes forward.
pub const BLINK: Duration = Duration::from_millis(2400);

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Progress {
    #[default]
    Off,
    Normal(u16),
    Paused(u16),
    Error(u16),
    /// Indeterminate.
    Busy,
}

impl Progress {
    fn value(self) -> u16 {
        match self {
            Progress::Normal(v) | Progress::Paused(v) | Progress::Error(v) => v,
            _ => 0,
        }
    }

    /// The same state at the dock's resolution: a tile's bar has fewer than 64 pixels, finer steps would repaint
    /// for nothing.
    fn coarse(self) -> Self {
        let q = |v: u16| ((v as u32 + 512) / 1024 * 1024).min(0xFFFF) as u16;
        match self {
            Progress::Normal(v) => Progress::Normal(q(v)),
            Progress::Paused(v) => Progress::Paused(q(v)),
            Progress::Error(v) => Progress::Error(q(v)),
            p => p,
        }
    }

    /// 0 to 1.
    pub fn done(self) -> f32 {
        self.value() as f32 / 65535.0
    }
}

#[derive(Default)]
struct Window {
    hwnd: isize,
    progress: Progress,
    /// Our copy of its overlay icon, 0 for none.
    icon: isize,
    flash: Option<Instant>,
}

impl Window {
    fn empty(&self) -> bool {
        self.progress == Progress::Off && self.icon == 0 && self.flash.is_none()
    }
}

/// What a dock tile shows besides its app.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Tile {
    pub windows: usize,
    pub progress: Progress,
    pub icon: isize,
    pub attention: Option<Instant>,
    pub launching: Option<Instant>,
}

impl Tile {
    /// The tile moves on the beat at `now`.
    pub fn moving(&self, now: Instant) -> bool {
        self.launching.is_some() || self.progress == Progress::Busy || self.attention.is_some_and(|t| now - t < BLINK + Duration::from_millis(BEAT_MS as u64))
    }
}

#[derive(Default)]
pub struct Marks {
    wins: Vec<Window>,
    launches: Vec<(String, Instant)>,
}

impl Marks {
    fn at(&mut self, h: isize) -> &mut Window {
        let i = self.wins.iter().position(|w| w.hwnd == h).unwrap_or_else(|| {
            self.wins.push(Window { hwnd: h, ..Default::default() });
            self.wins.len() - 1
        });
        &mut self.wins[i]
    }

    fn tidy(&mut self) {
        self.wins.retain(|w| !w.empty());
    }

    /// SetProgressState: TBPF_NOPROGRESS 0, INDETERMINATE 1, NORMAL 2, ERROR 4, PAUSED 8. True when it changed.
    pub fn state(&mut self, h: isize, flags: usize) -> bool {
        let w = self.at(h);
        let v = w.progress.value();
        let p = match flags {
            0 => Progress::Off,
            1 => Progress::Busy,
            4 => Progress::Error(v),
            8 => Progress::Paused(v),
            _ => Progress::Normal(v),
        };
        let changed = std::mem::replace(&mut w.progress, p) != p;
        self.tidy();
        changed
    }

    /// SetProgressValue: keeps a paused or failed state, turns no progress or an indeterminate one into a normal bar.
    pub fn value(&mut self, h: isize, v: u16) -> bool {
        let w = self.at(h);
        let p = match w.progress {
            Progress::Paused(_) => Progress::Paused(v),
            Progress::Error(_) => Progress::Error(v),
            _ => Progress::Normal(v),
        };
        std::mem::replace(&mut w.progress, p).coarse() != p.coarse()
    }

    /// SetOverlayIcon with our copy of the icon, 0 for none: gives back the one it replaces, to destroy.
    pub fn overlay(&mut self, h: isize, icon: isize) -> isize {
        let old = std::mem::replace(&mut self.at(h).icon, icon);
        self.tidy();
        old
    }

    /// HSHELL_FLASH. True when the window was not asking already.
    pub fn flash(&mut self, h: isize, now: Instant) -> bool {
        let w = self.at(h);
        let fresh = w.flash.is_none();
        w.flash.get_or_insert(now);
        fresh
    }

    /// The window came forward. True when it was asking for attention.
    pub fn calm(&mut self, h: isize) -> bool {
        let Some(w) = self.wins.iter_mut().find(|w| w.hwnd == h) else { return false };
        let was = w.flash.take().is_some();
        self.tidy();
        was
    }

    /// The window is gone: gives back its overlay icon, to destroy.
    pub fn forget(&mut self, h: isize) -> isize {
        let Some(i) = self.wins.iter().position(|w| w.hwnd == h) else { return 0 };
        self.wins.swap_remove(i).icon
    }

    /// A pinned app is being started.
    pub fn launch(&mut self, key: &str, now: Instant) {
        self.launches.retain(|(k, _)| k != key);
        self.launches.push((key.to_string(), now));
    }

    /// The tile of `windows`, those of entry `key` it shows, at `now`; `fg` is the window in front. `open`: the entry
    /// has a window on some screen, which ends its launch.
    pub fn tile(&mut self, key: &str, windows: &[isize], open: bool, fg: isize, now: Instant) -> Tile {
        self.launches.retain(|(k, t)| k != key || (!open && now - *t < LAUNCH_LIMIT));
        let mine = || self.wins.iter().filter(|w| windows.contains(&w.hwnd));
        Tile {
            windows: windows.len(),
            progress: mine().map(|w| w.progress).find(|p| *p != Progress::Off).unwrap_or_default().coarse(),
            icon: mine().map(|w| w.icon).find(|&i| i != 0).unwrap_or(0),
            attention: mine().filter(|w| w.hwnd != fg).filter_map(|w| w.flash).min(),
            launching: self.launches.iter().find(|(k, _)| k == key).map(|l| l.1),
        }
    }
}

thread_local! {
    static MARKS: RefCell<Marks> = RefCell::new(Marks::default());
    /// The overlay icons on the GPU, by our copy of the icon.
    static BADGES: RefCell<Vec<(isize, ID2D1Bitmap1)>> = const { RefCell::new(Vec::new()) };
    /// The windows already told their taskbar button exists.
    static GREETED: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
}

/// Lets go of what is kept on the graphics device.
pub fn forget() {
    BADGES.take();
}

static POSTED: AtomicBool = AtomicBool::new(false);

/// Tells the host once, however many changes come before it looks; a bar coming back into sight asks too, for the
/// tiles to be looked at again and the moving ones to get their beat back.
pub fn changed() {
    if !POSTED.swap(true, Relaxed) && unsafe { PostMessageW(Some(crate::host()), WM_MARKS, WPARAM(0), LPARAM(0)) }.is_err() {
        POSTED.store(false, Relaxed);
    }
}

/// The host is looking: the next change posts again.
pub fn taken() {
    POSTED.store(false, Relaxed);
}

fn drop_icon(icon: isize) {
    if icon != 0 {
        BADGES.with_borrow_mut(|b| b.retain(|x| x.0 != icon));
        unsafe {
            let _ = DestroyIcon(HICON(icon as *mut _));
        }
    }
}

/// A message to the task band: true when it was one of ITaskbarList3's we keep.
pub fn message(msg: u32, wp: WPARAM, lp: LPARAM) -> bool {
    let h = wp.0 as isize;
    let moved = match msg {
        PROGRESS_STATE => MARKS.with_borrow_mut(|m| m.state(h, lp.0 as usize)),
        PROGRESS_VALUE => MARKS.with_borrow_mut(|m| m.value(h, lp.0.clamp(0, 0xFFFF) as u16)),
        OVERLAY => {
            let mine = if lp.0 == 0 { 0 } else { unsafe { CopyIcon(HICON(lp.0 as *mut _)) }.map_or(0, |i| i.0 as isize) };
            drop_icon(MARKS.with_borrow_mut(|m| m.overlay(h, mine)));
            true
        }
        _ => return false,
    };
    if moved {
        changed();
    }
    true
}

/// A shell hook message: a request for attention, a window brought forward or gone.
pub fn shell(code: usize, h: HWND) {
    let h = h.0 as isize;
    let moved = match code {
        0x8006 => h != unsafe { GetForegroundWindow() }.0 as isize && MARKS.with_borrow_mut(|m| m.flash(h, Instant::now())),
        4 | 0x8004 => MARKS.with_borrow_mut(|m| m.calm(h)),
        2 => {
            let icon = MARKS.with_borrow_mut(|m| m.forget(h));
            drop_icon(icon);
            icon != 0
        }
        _ => false,
    };
    if moved {
        changed();
    }
}

pub fn launch(key: &str) {
    MARKS.with_borrow_mut(|m| m.launch(key, Instant::now()));
    changed();
}

/// Entry `key` was started from its tile and has shown no window yet.
pub fn launching(key: &str) -> bool {
    MARKS.with_borrow(|m| m.launches.iter().any(|(k, t)| k == key && t.elapsed() < LAUNCH_LIMIT))
}

pub fn tile(key: &str, windows: &[isize], open: bool, fg: isize, now: Instant) -> Tile {
    MARKS.with_borrow_mut(|m| m.tile(key, windows, open, fg, now))
}

/// The overlay icon `icon` as a bitmap, made once.
pub fn badge(gpu: &Gpu, icon: isize) -> Option<ID2D1Bitmap1> {
    use windows::{
        Win32::Graphics::Imaging::{GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom},
        core::Interface,
    };
    if icon == 0 {
        return None;
    }
    if let Some(b) = BADGES.with_borrow(|b| b.iter().find(|x| x.0 == icon).map(|x| x.1.clone())) {
        return Some(b);
    }
    let made = (|| unsafe {
        let wic = crate::wall::wic()?;
        let src = wic.CreateBitmapFromHICON(HICON(icon as *mut _))?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        gpu.dc.CreateBitmapFromWicBitmap(&conv.cast::<windows::Win32::Graphics::Imaging::IWICBitmapSource>()?, None)
    })()
    .ok()?;
    BADGES.with_borrow_mut(|b| b.push((icon, made.clone())));
    Some(made)
}

/// Tells each window new in `windows` that its taskbar button exists, as Explorer's taskbar does: many apps wait for
/// it before they send progress or an overlay icon. Explorer's own taskbar, when it runs, tells them itself.
pub fn greet(windows: impl Iterator<Item = HWND>) {
    static MSG: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    let all: Vec<isize> = windows.map(|h| h.0 as isize).collect();
    let fresh: Vec<isize> = GREETED.with_borrow(|g| all.iter().copied().filter(|h| !g.contains(h)).collect());
    if !fresh.is_empty() && crate::tray::task_band() {
        let msg = *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarButtonCreated")) });
        for h in fresh {
            unsafe {
                let _ = SendNotifyMessageW(HWND(h as *mut _), msg, WPARAM(0), LPARAM(0));
            }
        }
    }
    GREETED.with_borrow_mut(|g| *g = all);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_follows_state_and_value() {
        let mut m = Marks::default();
        assert!(m.value(1, 0x4000));
        assert_eq!(m.tile("a", &[1], true, 0, Instant::now()).progress, Progress::Normal(0x4000));
        assert!(m.state(1, 8));
        assert!(m.value(1, 0x8000));
        assert_eq!(m.tile("a", &[1], true, 0, Instant::now()).progress, Progress::Paused(0x8000));
        assert!(m.state(1, 4));
        assert_eq!(m.tile("a", &[1], true, 0, Instant::now()).progress, Progress::Error(0x8000));
        assert!(m.state(1, 1));
        assert!(!m.state(1, 1));
        assert!(m.value(1, 0x1000), "a value ends an indeterminate bar");
        assert_eq!(m.tile("a", &[1], true, 0, Instant::now()).progress, Progress::Normal(0x1000));
        assert!(m.state(1, 0));
        assert!(m.wins.is_empty(), "a window with nothing to show is not kept");
    }

    #[test]
    fn tiny_progress_steps_do_not_repaint() {
        let mut m = Marks::default();
        m.value(1, 0x4000);
        assert!(!m.value(1, 0x4001));
        assert!(m.value(1, 0x4800));
        m.value(1, 0xFFFF);
        assert_eq!(m.tile("a", &[1], true, 0, Instant::now()).progress, Progress::Normal(0xFFFF));
    }

    #[test]
    fn overlay_gives_back_what_it_replaces() {
        let mut m = Marks::default();
        assert_eq!(m.overlay(1, 10), 0);
        assert_eq!(m.overlay(1, 11), 10);
        assert_eq!(m.tile("a", &[2, 1], true, 0, Instant::now()).icon, 11);
        assert_eq!(m.overlay(1, 0), 11);
        assert!(m.wins.is_empty());
        m.overlay(3, 12);
        assert_eq!(m.forget(3), 12);
        assert_eq!(m.forget(3), 0);
    }

    #[test]
    fn attention_lasts_until_the_window_comes_forward() {
        let mut m = Marks::default();
        let t = Instant::now();
        assert!(m.flash(1, t));
        assert!(!m.flash(1, t + Duration::from_secs(1)), "a flash already shown is not news");
        let tile = m.tile("a", &[1], true, 0, t);
        assert_eq!(tile.attention, Some(t));
        assert!(tile.moving(t + Duration::from_millis(500)));
        assert!(!tile.moving(t + BLINK + Duration::from_secs(1)), "it blinks a while, then stays lit");
        assert_eq!(m.tile("a", &[1], true, 1, t).attention, None, "the window in front asks nothing");
        assert!(m.calm(1));
        assert!(!m.calm(1));
        assert!(m.wins.is_empty());
    }

    #[test]
    fn a_launch_ends_with_a_window_or_after_the_limit() {
        let mut m = Marks::default();
        let t = Instant::now();
        m.launch("p0|x", t);
        assert_eq!(m.tile("p0|x", &[], false, 0, t + Duration::from_secs(9)).launching, Some(t));
        assert_eq!(m.tile("p1|y", &[], false, 0, t).launching, None);
        assert_eq!(m.tile("p0|x", &[], false, 0, t + LAUNCH_LIMIT).launching, None);
        m.launch("p0|x", t);
        assert_eq!(m.tile("p0|x", &[5], true, 0, t).launching, None);
        assert!(m.launches.is_empty());
        m.launch("p0|x", t);
        assert_eq!(m.tile("p0|x", &[], true, 0, t).launching, None, "a window on another screen ends it too");
    }
}
