//! The shell's pictures of the caption buttons (`arasaka_winfx::buttons`), mapped once and read with every bound checked
//! against the map itself: anyone in the session can write it, so its header is never trusted.
use crate::style;
use arasaka_winfx::{
    BUTTONS_BYTES, BUTTONS_MAP,
    buttons::{self, Atlas, Cell, SCALES},
};
use std::{
    ptr::null_mut,
    sync::atomic::{
        AtomicPtr, AtomicUsize,
        Ordering::{Acquire, Relaxed, Release},
    },
};
use windows_sys::Win32::{
    System::Memory::{MEMORY_MAPPED_VIEW_ADDRESS, UnmapViewOfFile},
    UI::WindowsAndMessaging::USER_DEFAULT_SCREEN_DPI,
};

/// A fading button's frame time.
pub(crate) const FRAME_MS: u32 = 16;

static VIEW: AtomicPtr<u8> = AtomicPtr::new(null_mut());
static LEN: AtomicUsize = AtomicUsize::new(0);

pub(crate) struct Pictures {
    base: *const u8,
    len: usize,
    pub atlas: Atlas,
}

/// The pictures, when they are drawn for the style in force.
pub(crate) fn pictures() -> Option<Pictures> {
    let mut p = VIEW.load(Acquire);
    if p.is_null() {
        p = map()?;
    }
    unsafe { read(p, LEN.load(Relaxed), style().version) }
}

/// The shell's map, mapped once for the process.
fn map() -> Option<*mut u8> {
    let (p, len) = arasaka_winfx::open_view(BUTTONS_MAP, BUTTONS_BYTES, size_of::<Atlas>())?;
    LEN.store(len, Relaxed);
    match VIEW.compare_exchange(null_mut(), p, Release, Acquire) {
        Ok(_) => Some(p),
        Err(first) => {
            unsafe { UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: p.cast() }) };
            Some(first)
        }
    }
}

/// The pictures at `p`, `len` bytes, in place of the shell's map.
#[cfg(test)]
pub(crate) fn stand_in(p: *mut u8, len: usize) {
    LEN.store(len, Relaxed);
    VIEW.store(p, Release);
}

/// The pictures of the map at `base`, `len` bytes, when drawn for style `version` and laid out whole within it.
///
/// # Safety
/// `base` is readable for `len` bytes and 4-byte aligned.
unsafe fn read(base: *const u8, len: usize, version: u32) -> Option<Pictures> {
    if len < size_of::<Atlas>() {
        return None;
    }
    let atlas = unsafe { arasaka_winfx::steady(base.cast::<Atlas>(), |v| v != 0) }?;
    (atlas.version == version && buttons::fits(&atlas, len)).then_some(Pictures { base, len, atlas })
}

impl Pictures {
    /// The cell of `set` at the drawn scale nearest to `pct` percent.
    pub fn cell(&self, set: usize, pct: u32) -> Option<Cell> {
        let row = self.atlas.cells.get(set)?;
        buttons::nearest(row, pct).map(|i| row[i])
    }

    /// Whether `set` is drawn at any scale.
    pub fn has(&self, set: usize) -> bool {
        self.atlas.cells.get(set).is_some_and(|row| row.iter().any(|c| c.w > 0))
    }

    /// The premultiplied pixels of `kind` in `state` at cell `c`.
    pub fn picture(&self, c: &Cell, kind: usize, state: usize) -> Option<&[u32]> {
        let at = buttons::span(&self.atlas, c, kind, state, self.len)?;
        // the map starts on a page and every picture on a pixel: aligned
        Some(unsafe { std::slice::from_raw_parts(self.base.add(at).cast::<u32>(), c.w as usize * c.h as usize) })
    }
}

/// `dpi` as a scale in percent.
pub(crate) fn percent(dpi: u32) -> u32 {
    dpi * SCALES[0] / USER_DEFAULT_SCREEN_DPI
}

/// `src`, `w` by `h`, laid centred into `dst`, `dw` by `dh`, the rest clear.
pub(crate) fn centre(dst: &mut [u32], dw: usize, dh: usize, src: &[u32], w: usize, h: usize) {
    dst.fill(0);
    let (ox, oy) = ((dw as isize - w as isize) / 2, (dh as isize - h as isize) / 2);
    for y in 0..h {
        let ty = y as isize + oy;
        if ty < 0 || ty >= dh as isize {
            continue;
        }
        for x in 0..w {
            let tx = x as isize + ox;
            if tx >= 0 && tx < dw as isize {
                dst[ty as usize * dw + tx as usize] = src[y * w + x];
            }
        }
    }
}

/// A button's look between its pictures: how far the pointer lights it and its window going inactive dims it, each
/// moving toward its state at the pace the shell set.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(crate) struct Fade {
    lit: f32,
    dim: f32,
    state: usize,
    /// When it last moved, in ms; 0 never shown.
    at: u64,
}

fn step(v: &mut f32, to: f32, by: f32) {
    *v = if *v < to { (*v + by).min(to) } else { (*v - by).max(to) };
}

impl Fade {
    /// On toward `state` at `now` ms, at the pace of `a`: true while it still moves. Shown first, pressed or active
    /// again, it is there at once.
    pub fn toward(&mut self, state: usize, now: u64, a: &Atlas) -> bool {
        let (lit, dim) = (if matches!(state, buttons::HOT | buttons::DOWN) { 1.0 } else { 0.0 }, if state == buttons::INACTIVE { 1.0 } else { 0.0 });
        if self.at == 0 || state == buttons::DOWN {
            (self.lit, self.dim) = (lit, dim);
        } else if state != self.state {
            if dim < self.dim {
                self.dim = dim;
            }
        } else {
            let dt = now.saturating_sub(self.at) as f32;
            step(&mut self.lit, lit, dt / a.fade_ms.max(1) as f32);
            step(&mut self.dim, dim, dt / a.dim_ms.max(1) as f32);
        }
        (self.state, self.at) = (state, now.max(1));
        self.lit != lit || self.dim != dim
    }

    /// The picture it shows into `out`, from each state's (`pic`): false when one is missing.
    pub fn draw<'a>(&self, out: &mut [u32], pic: impl Fn(usize) -> Option<&'a [u32]>) -> bool {
        if self.state == buttons::DOWN {
            return pic(buttons::DOWN).is_some_and(|p| {
                out.copy_from_slice(&p[..out.len()]);
                true
            });
        }
        let l = self.lit * buttons::HOT as f32;
        let lo = (l.floor() as usize).min(buttons::HOT);
        let (Some(a), Some(b)) = (pic(lo), pic((lo + 1).min(buttons::HOT))) else { return false };
        let k = l - lo as f32;
        for (o, (&x, &y)) in out.iter_mut().zip(a.iter().zip(b)) {
            *o = buttons::mix(x, y, k);
        }
        if self.dim > 0.0 {
            let Some(d) = pic(buttons::INACTIVE) else { return false };
            for (o, &y) in out.iter_mut().zip(d) {
                *o = buttons::mix(*o, y, self.dim);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_laid_in_the_middle_of_its_cell() {
        let src = [1, 2, 3, 4];
        let mut dst = [9u32; 16];
        centre(&mut dst, 4, 4, &src, 2, 2);
        assert_eq!(dst, [0, 0, 0, 0, 0, 1, 2, 0, 0, 3, 4, 0, 0, 0, 0, 0]);
        let mut small = [9u32; 1];
        centre(&mut small, 1, 1, &src, 2, 2);
        assert_eq!(small, [1], "a picture larger than its cell is cut around the middle");
    }

    #[test]
    fn a_forged_header_gives_no_pictures() {
        let per = (buttons::KINDS * buttons::STATES) as u32;
        let mut map = vec![0u32; (size_of::<Atlas>() + 4096) / 4];
        let len = map.len() * 4;
        let mut put = |c: Cell, total: u32| {
            let mut cells = [[Cell::default(); SCALES.len()]; buttons::SETS];
            cells[buttons::DARK][0] = c;
            unsafe { map.as_mut_ptr().cast::<Atlas>().write(Atlas { version: 2, cells, total, ..Atlas::default() }) };
            map.as_ptr().cast::<u8>()
        };
        let small = Cell { w: 4, h: 2, title_x: 0, at: 0 };
        let at = put(small, 4 * 2 * per);
        let p = unsafe { read(at, len, 2) }.expect("a true header");
        assert_eq!(p.picture(&small, buttons::CLOSE, buttons::INACTIVE).map(<[u32]>::len), Some(8));
        assert!(unsafe { read(at, len, 4) }.is_none(), "drawn for another style");
        let at = put(Cell { w: 46, h: 32, title_x: 0, at: 0 }, 46 * 32 * per);
        assert!(unsafe { read(at, len, 2) }.is_none(), "pictures past the map's end");
        let at = put(Cell { w: 2_147_549_185, h: 4_294_836_226, title_x: 0, at: 0 }, 12);
        assert!(unsafe { read(at, len, 2) }.is_none(), "sizes that wrap");
        // only the header is read: the length claimed is never reached
        let at = put(Cell { w: 2000, h: 2000, title_x: 0, at: 0 }, u32::MAX);
        assert!(unsafe { read(at, usize::MAX, 2) }.is_none(), "a giant cell");
    }

    #[test]
    fn a_button_fades_toward_its_state() {
        let a = Atlas { fade_ms: 100, dim_ms: 400, ..Atlas::default() };
        let mut f = Fade::default();
        assert!(!f.toward(buttons::REST, 1000, &a), "shown first, at once");
        assert!(f.toward(buttons::HOT, 1000, &a), "the light starts where it was");
        assert_eq!(f.lit, 0.0);
        assert!(f.toward(buttons::HOT, 1050, &a));
        assert!((f.lit - 0.5).abs() < 1e-6);
        assert!(!f.toward(buttons::HOT, 1200, &a));
        assert_eq!(f.lit, 1.0);
        f.toward(buttons::INACTIVE, 1300, &a);
        assert!(f.toward(buttons::INACTIVE, 1400, &a));
        assert!((f.dim - 0.25).abs() < 1e-6 && f.lit == 0.0);
        assert!(!f.toward(buttons::REST, 1500, &a), "active again at once");
        assert_eq!(f.dim, 0.0);
        f.toward(buttons::DOWN, 1600, &a);
        assert_eq!(f.lit, 1.0);
    }

    #[test]
    fn a_fade_mixes_the_two_nearest_pictures() {
        let pics: Vec<Vec<u32>> = (0..buttons::STATES).map(|s| vec![(s as u32 * 40) << 24]).collect();
        let pic = |s: usize| Some(pics[s].as_slice());
        let mut out = [0u32];
        let f = Fade { lit: 0.375, dim: 0.0, state: buttons::HOT, at: 1 };
        assert!(f.draw(&mut out, pic));
        assert_eq!(out[0] >> 24, 60, "half way from the second step to the third");
        let f = Fade { lit: 0.0, dim: 1.0, state: buttons::INACTIVE, at: 1 };
        f.draw(&mut out, pic);
        assert_eq!(out[0] >> 24, buttons::INACTIVE as u32 * 40);
        assert!(!Fade { state: buttons::DOWN, ..f }.draw(&mut out, |_| None));
    }
}
