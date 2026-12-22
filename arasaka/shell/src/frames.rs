//! Other programs' window frames in the theme: dark caption, square corners, and an edge that turns red on the window
//! in front, fading in over a few steps, all drawn by DWM. The windows held by the window module get their frame and
//! contour from it; the file manager and the windows with our caption draw their own frame and are left alone.
use crate::{apps, boot::held, slots::{self, Prim}};
use arasaka_winfx::{Style, contour, flag, motion as real};
use arasaka_ui::{D2D_RECT_F, Gpu, Ink, Instant, Piece, Pose, SMOOTH, Surface, motion::{self, ARRIVE, Bezier, LEAVE, SETTLE}, rect, rgba, v};
use winrust_common::{style::mix, theme::{self, Element, SkinDims, Slot, WinFxDims, uneven}};
use std::{collections::HashMap, sync::atomic::{AtomicBool, Ordering::Relaxed}};
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Dwm::{DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_RECTSOURCE, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMSBT_TRANSIENTWINDOW, DwmRegisterThumbnail, DwmSetWindowAttribute, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties, DWMWINDOWATTRIBUTE},
    UI::WindowsAndMessaging::{GWL_STYLE, GetWindowLongPtrW, HWND_TOPMOST, IsWindow, IsWindowVisible, IsZoomed, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, WS_CAPTION, WS_CHILD},
};

pub const T_FRAME: usize = 22;
pub const STEP_MS: u32 = 25;
const STEPS: u32 = 7;
// COLORREF, 0x00BBGGRR, from the frame element's look: the caption one colour with ours.
fn red() -> u32 { winrust_common::theme::of(winrust_common::theme::Element::Frame).roles.accent }
fn dim() -> u32 { mix(caption(), text(), 0.2) }
fn caption() -> u32 { winrust_common::caption::bg() }
fn text() -> u32 { winrust_common::theme::of(winrust_common::theme::Element::Frame).roles.text }

/// The overlay is hidden again, its motion played.
pub const T_WINFX: usize = 56;
/// A window's live picture flies on: each frame while it does.
pub const T_FLIGHT: usize = 9;

/// The pointer moves or sizes a window: a maximized one dragged off its place is no window being restored.
static DRAGGING: AtomicBool = AtomicBool::new(false);

pub fn set_dragging(on: bool) {
    DRAGGING.store(on, Relaxed);
}

pub fn dragging() -> bool {
    DRAGGING.load(Relaxed)
}

/// What another program's window did, its frames on the screen.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way {
    Open(RECT),
    Close(RECT),
    /// From the window to its tile.
    Minimize(RECT, RECT),
    /// From its tile to the window.
    Restore(RECT, RECT),
    Maximize(RECT, RECT),
}

impl Way {
    pub fn slot(self) -> Slot {
        match self {
            Way::Open(_) => Slot::WinOpen,
            Way::Close(_) => Slot::WinClose,
            Way::Minimize(..) | Way::Restore(..) => Slot::WinMinimize,
            Way::Maximize(..) => Slot::WinMaximize,
        }
    }

    /// Where it starts and where it ends.
    fn ends(self) -> (RECT, RECT) {
        match self {
            Way::Open(r) | Way::Close(r) => (r, r),
            Way::Minimize(a, b) | Way::Restore(a, b) | Way::Maximize(a, b) => (a, b),
        }
    }

    /// The window's own frame, the one that has to be large enough.
    pub fn window(self) -> RECT {
        match self {
            Way::Restore(_, r) => r,
            w => w.ends().0,
        }
    }
}

/// Another program's window opening, closing, minimized, restored or maximized: theirs can be neither hidden nor scaled
/// from here, so an overlay that takes no input plays the motion over it, all of it on the compositor.
pub struct WinFx {
    pub win: HWND,
    root: Surface,
    /// The window's live picture while it flies to its tile or back, the ghost it follows, since when and for how long.
    flight: Option<(isize, Piece, Instant, f32)>,
    /// The burst of windows going on: when it began and how many played.
    burst: (Instant, u32),
    /// A window cloaked by the module, played on its own pixels.
    real: Option<Real>,
}

/// A window's real picture playing a motion: its thumbnails, the shots they show, and what the window is told at the end.
struct Real {
    h: isize,
    then: usize,
    way: real::Way,
    variant: &'static str,
    dims: real::Dims,
    thumbs: Vec<isize>,
    shots: Vec<real::Shot>,
    since: Instant,
    ms: f32,
    told: bool,
}

impl Drop for WinFx {
    fn drop(&mut self) {
        self.land();
    }
}

impl WinFx {
    pub fn new(gpu: &Gpu, win: HWND) -> windows::core::Result<Self> {
        Ok(Self { win, root: gpu.surface(win, 1, 1)?, flight: None, burst: (Instant::now(), 0), real: None })
    }

    /// Plays `way` over window `over` on a screen at `scale`: how long until `hide`, `None` when nothing plays.
    pub fn play(&mut self, gpu: &Gpu, way: Way, over: HWND, scale: f32) -> windows::core::Result<Option<u32>> {
        let look = theme::of(Element::Frame);
        let d = look.winfx();
        let Some(p) = slots::of(way.slot()).filter(|p| p.prim != Prim::Fade) else { return Ok(None) };
        let own = way.window();
        if ((own.right - own.left).min(own.bottom - own.top) as f32) < d.least {
            return Ok(None);
        }
        let now = Instant::now();
        if (now - self.burst.0).as_secs_f32() * 1000.0 > d.burst.1 {
            self.burst = (now, 0);
        }
        if self.burst.1 >= d.burst.0 {
            return Ok(None);
        }
        self.burst.1 += 1;
        self.hide(gpu)?;
        let (a, b) = way.ends();
        let room = (d.room * scale).round() as i32;
        let area = RECT { left: a.left.min(b.left) - room, top: a.top.min(b.top) - room, right: a.right.max(b.right) + room, bottom: a.bottom.max(b.bottom) + room };
        let here = |r: RECT| rect((r.left - area.left) as f32, (r.top - area.top) as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
        let kit = Kit::new(gpu, &look, d, scale, seed(own))?;
        let ms = p.ms * d.slow[way.slot() as usize - Slot::WinOpen as usize];
        let (pieces, ghost) = match way {
            Way::Open(r) => (kit.open(p.variant, here(r))?, None),
            Way::Close(r) => (kit.close(p.variant, here(r))?, None),
            Way::Minimize(r, t) => kit.fly(p.variant, here(r), here(t))?,
            Way::Restore(t, r) => {
                let (pieces, ghost) = kit.fly(p.variant, here(r), here(t))?;
                // the window, already back, hides under its ghost until it lands there
                let cover = track(Ink::Colour(kit.plate), &[(0.0, here(r), 1.0), (1.0, here(r), 1.0)], None, FLAT);
                (std::iter::once(cover).chain(pieces.into_iter().map(backward)).collect(), ghost.map(backward))
            }
            Way::Maximize(a, b) => (kit.grow(p.variant, here(a), here(b))?, None),
        };
        gpu.pieces(&self.root, &pieces, ms, 0.0)?;
        unsafe { SetWindowPos(self.win, Some(HWND_TOPMOST), area.left, area.top, area.right - area.left, area.bottom - area.top, SWP_NOACTIVATE | SWP_SHOWWINDOW)? };
        if let Some(ghost) = ghost.filter(|_| !over.is_invalid() && !crate::bench::on())
            && let Ok(t) = unsafe { DwmRegisterThumbnail(self.win, over) }
        {
            self.flight = Some((t, ghost, now, ms));
            self.fly();
        }
        Ok(Some(ms as u32))
    }

    /// Whether a live picture flies, to be placed on each frame.
    pub fn flying(&self) -> bool {
        self.flight.is_some() || self.real.is_some()
    }

    /// The live picture placed over its ghost for this frame: true while it still flies.
    pub fn fly(&mut self) -> bool {
        if let Some(r) = &mut self.real {
            let k = (r.since.elapsed().as_secs_f32() * 1000.0 / r.ms).min(1.0);
            r.place(k);
            return k < 1.0;
        }
        let Some((t, ghost, since, ms)) = &self.flight else { return false };
        let k = (since.elapsed().as_secs_f32() * 1000.0 / ms).min(1.0);
        let (r, show) = stands(ghost, k);
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
            rcDestination: RECT { left: r.left.round() as i32, top: r.top.round() as i32, right: r.right.round() as i32, bottom: r.bottom.round() as i32 },
            opacity: (show.clamp(0.0, 1.0) * 255.0) as u8,
            fVisible: (show > 0.0 && r.right > r.left && r.bottom > r.top).into(),
            ..Default::default()
        };
        unsafe {
            let _ = DwmUpdateThumbnailProperties(*t, &props);
        }
        k < 1.0
    }

    /// Window `h`, cloaked by the module, plays `way` on its own pixels on a screen at `scale`; at the end it is told
    /// `then`. How long it plays, `None` when its slot is off: it is told at once.
    pub fn play_real(&mut self, gpu: &Gpu, way: Way, h: HWND, scale: f32, then: usize) -> windows::core::Result<Option<u32>> {
        let d = theme::of(Element::Frame).winfx();
        let Some(p) = slots::of(way.slot()).filter(|p| p.prim != Prim::Fade) else { return Ok(None) };
        let ms = p.ms * d.slow[way.slot() as usize - Slot::WinOpen as usize];
        self.hide(gpu)?;
        let room = (d.room * scale).round() as i32;
        let (a, b) = way.ends();
        let area = RECT { left: a.left.min(b.left) - room, top: a.top.min(b.top) - room, right: a.right.max(b.right) + room, bottom: a.bottom.max(b.bottom) + room };
        let here = |r: RECT| real::Rect::at((r.left - area.left) as f32, (r.top - area.top) as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
        let dims = real_dims(&d, scale, seed(way.window()));
        let way = match way {
            Way::Open(r) => real::Way::Open(here(r)),
            Way::Close(r) => real::Way::Close(here(r)),
            Way::Minimize(r, t) => real::Way::Minimize(here(r), here(t)),
            Way::Restore(t, r) => real::Way::Restore(here(t), here(r)),
            Way::Maximize(a, b) => real::Way::Maximize(here(a), here(b)),
        };
        let mut thumbs = Vec::new();
        for _ in 0..real::count(p.variant, way, &dims) {
            match unsafe { DwmRegisterThumbnail(self.win, h) } {
                Ok(t) => thumbs.push(t),
                Err(_) => break,
            }
        }
        let mut r = Real { h: h.0 as isize, then, way, variant: p.variant, dims, thumbs, shots: Vec::new(), since: Instant::now(), ms, told: false };
        r.place(0.0);
        self.real = Some(r);
        unsafe { SetWindowPos(self.win, Some(HWND_TOPMOST), area.left, area.top, area.right - area.left, area.bottom - area.top, SWP_NOACTIVATE | SWP_SHOWWINDOW)? };
        Ok(Some(ms as u32))
    }

    /// The window playing on its own pixels toward a place it keeps: opening, restoring, maximized or back from it.
    pub fn staying(&self) -> Option<HWND> {
        self.real.as_ref().filter(|r| !matches!(r.way, real::Way::Close(_) | real::Way::Minimize(..))).map(|r| HWND(r.h as *mut _))
    }

    /// The live pictures of the window playing on its own pixels.
    pub fn pictures(&self) -> usize {
        self.real.as_ref().map_or(0, |r| r.thumbs.len())
    }

    /// The window played on its pixels reached its end: it stands there, and is told what it was to be told, once.
    pub fn settle(&mut self) -> Option<(isize, usize)> {
        let r = self.real.as_mut().filter(|r| !r.told)?;
        r.place(1.0);
        r.told = true;
        Some((r.h, r.then))
    }

    /// The live picture goes.
    fn land(&mut self) {
        if let Some(r) = self.real.take() {
            for t in r.thumbs {
                unsafe {
                    let _ = DwmUnregisterThumbnail(t);
                }
            }
        }
        if let Some((t, ..)) = self.flight.take() {
            unsafe {
                let _ = DwmUnregisterThumbnail(t);
            }
        }
    }

    /// Hidden, with nothing left on the compositor.
    pub fn hide(&mut self, gpu: &Gpu) -> windows::core::Result<()> {
        self.land();
        let _ = unsafe { ShowWindow(self.win, SW_HIDE) };
        gpu.whole(&self.root)
    }
}

impl Real {
    /// The thumbnails as the motion has them at `k`.
    fn place(&mut self, k: f32) {
        real::shots(self.variant, self.way, k, &self.dims, &mut self.shots);
        let px = |v: f32| v.round() as i32;
        for (i, &t) in self.thumbs.iter().enumerate() {
            let props = match self.shots.get(i).filter(|s| s.alpha > 0.0 && s.dst.w() >= 1.0 && s.dst.h() >= 1.0 && s.src.w() > 0.0 && s.src.h() > 0.0) {
                // the source is in the window's visible frame, as DWM sizes its thumbnail
                Some(s) => DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_OPACITY | DWM_TNP_VISIBLE | DWM_TNP_SOURCECLIENTAREAONLY,
                    rcDestination: RECT { left: px(s.dst.left), top: px(s.dst.top), right: px(s.dst.right), bottom: px(s.dst.bottom) },
                    rcSource: RECT { left: px(s.src.left), top: px(s.src.top), right: px(s.src.right), bottom: px(s.src.bottom) },
                    opacity: (s.alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
                    fVisible: true.into(),
                    fSourceClientAreaOnly: false.into(),
                },
                None => DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_VISIBLE, fVisible: false.into(), ..Default::default() },
            };
            unsafe {
                let _ = DwmUpdateThumbnailProperties(t, &props);
            }
        }
    }
}

/// A window's own way to tear, from where it stands.
fn seed(r: RECT) -> usize {
    (r.left ^ r.top.rotate_left(u16::BITS)) as usize
}

/// How the glitch tears a window, `seed` telling one window's from another's.
fn signal(d: &WinFxDims, seed: usize) -> real::Signal {
    let (run, lone) = theme::global().effects().signal;
    real::Signal { slices: d.slices, least: d.slice_least, run, lone, seed }
}

/// The theme's numbers for the motions on real pixels, lengths at `scale`.
fn real_dims(d: &WinFxDims, scale: f32, seed: usize) -> real::Dims {
    real::Dims {
        bands: d.bands,
        band_from: d.band_from,
        band_lag: d.band_lag,
        band_len: d.band_len,
        band_stray: d.stray.1,
        trail: d.trail,
        scan: d.scan,
        smear: d.smear * scale,
        smear_long: d.smear_long,
        smear_light: d.data_light,
        ahead: d.ahead,
        signal: signal(d, seed),
        stray: d.stray.0,
        drop: d.drop,
        steps: d.steps,
        fringe: d.echo,
        crt: d.crt,
        line: d.line * scale,
        dot: d.dot * scale,
        overshoot: d.overshoot,
        shimmer: d.shimmer,
        fly: d.fly,
        squash: d.squash,
        echoes: d.echoes,
        echo_lag: d.echo_lag,
        echo_light: d.echo_light,
        jump: d.jump,
        morph: d.morph,
        flash: d.land * scale,
        flash_light: d.flash_light,
    }
}

/// What the window module gives other programs' windows: nothing when it is off, else the frame in the theme, the
/// motions when any of their slots plays, the caption in glass when asked; and how long a window waits for us at most.
pub fn module_style() -> Style {
    let s = theme::setup();
    if crate::bench::on() || !s.window_module() {
        return Style::default();
    }
    let d = theme::of(Element::Frame).winfx();
    let slots = [Slot::WinOpen, Slot::WinClose, Slot::WinMinimize, Slot::WinMaximize];
    let longest = slots.iter().zip(d.slow).filter_map(|(&slot, slow)| slots::of(slot).map(|p| p.ms * slow)).fold(0.0, f32::max);
    let glass = theme::window_glass();
    let mut flags = flag::ON | flag::FRAME;
    if longest > 0.0 {
        flags |= flag::MOTION;
    }
    if glass {
        flags |= flag::GLASS;
    }
    if s.window_buttons() {
        flags |= flag::BUTTONS;
    }
    Style {
        version: 0,
        flags,
        border: red(),
        border_inactive: dim(),
        caption: caption(),
        text: text(),
        text_inactive: mix(caption(), text(), 0.5),
        corner: DWMWCP_DONOTROUND.0 as u32,
        backdrop: DWMSBT_TRANSIENTWINDOW.0 as u32,
        timeout_ms: (longest * 2.0).max(1000.0) as u32,
        contour: contour::NAMES.iter().position(|&c| c == s.window_contour()).unwrap_or(0) as u32,
        focus: focus(),
    }
}

/// How the window taking the focus plays it, as the focus slot's choice draws it; the windows' animations off, it only
/// lights their edge.
fn focus() -> contour::Focus {
    let look = theme::of(Element::Frame);
    let Some(p) = slots::of(Slot::Focus) else { return contour::Focus::default() };
    let d = look.skin();
    let keys = |k: winrust_common::theme::Keys| contour::Keys::of(k.iter().map(|&(at, v)| [at, v, 0.0]));
    contour::Focus {
        variant: contour::focus::NAMES.iter().position(|&v| v == p.variant).unwrap_or(0) as u32,
        ms: if p.prim == Prim::Fade { 0.0 } else { p.ms * d.ring_slow },
        accent: look.roles.accent,
        accent2: look.roles.accent2,
        line: d.ring_line,
        arm: d.ring_arm,
        far: d.ring_far,
        gas: [d.ring_gas.0, d.ring_gas.1],
        cells: d.ring_cells as u32,
        drawn: [d.ring_drawn.0, d.ring_drawn.1],
        runs: [d.ring_runs.0, d.ring_runs.1],
        show: keys(d.ring_show),
        pulse: keys(d.ring_pulse),
        strike: contour::Keys::of(d.ring_strike.iter().map(|&(at, light, wide)| [at, light, wide])),
        lit: match p.variant {
            "stepped" => keys(d.data),
            "bar" => keys(d.strike),
            "halo" => keys(d.pulse),
            _ => contour::Keys::default(),
        },
        arrive: ARRIVE,
        settle: SETTLE,
    }
}

/// Where piece `p` stands at `k` of its time and how much it shows, as the compositor plays it.
fn stands(p: &Piece, k: f32) -> (D2D_RECT_F, f32) {
    let i = p.poses.iter().rposition(|q| q.at <= k).unwrap_or(0);
    let (q0, q1) = (p.poses[i], p.poses.get(i + 1).copied().unwrap_or(p.poses[i]));
    let u = if q1.at > q0.at { ((k - q0.at) / (q1.at - q0.at)).clamp(0.0, 1.0) } else { 1.0 };
    let e = p.curve.map_or(0.0, |c| motion::ease(c, u));
    let mix = |a: f32, b: f32| a + (b - a) * e;
    let (sx, sy) = (mix(q0.size.0, q1.size.0), mix(q0.size.1, q1.size.1));
    let b = p.band;
    let x = mix(q0.by.0, q1.by.0) + p.about.0 + (b.left - p.about.0) * sx;
    let y = mix(q0.by.1, q1.by.1) + p.about.1 + (b.top - p.about.1) * sy;
    let (w, h) = (wd(b) * sx, ht(b) * sy);
    (D2D_RECT_F { left: x.min(x + w), top: y.min(y + h), right: x.max(x + w), bottom: y.max(y + h) }, mix(q0.show, q1.show))
}

/// `p` played the other way round in time.
fn backward(p: Piece) -> Piece {
    let n = p.poses.len();
    let turn = |q: Pose, at: f32| Pose { at: 1.0 - at, ..q };
    let poses = match p.curve {
        Some(_) => p.poses.iter().rev().map(|&q| turn(q, q.at)).collect(),
        // held: each pose holds until the next one, so in reverse it starts where that one was
        None => std::iter::once(turn(p.poses[n - 1], 1.0)).chain((0..n - 1).rev().map(|i| turn(p.poses[i], p.poses[i + 1].at))).collect(),
    };
    Piece { curve: p.curve.map(|[x1, y1, x2, y2]| [1.0 - x2, 1.0 - y2, 1.0 - x1, 1.0 - y1]), poses, ..p }
}

const FLAT: (f32, f32) = (1.0, 1.0);
const LINEAR: Bezier = [0.0, 0.0, 1.0, 1.0];

fn wd(r: D2D_RECT_F) -> f32 {
    r.right - r.left
}

fn ht(r: D2D_RECT_F) -> f32 {
    r.bottom - r.top
}

fn grown(r: D2D_RECT_F, by: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: r.left - by, top: r.top - by, right: r.right + by, bottom: r.bottom + by }
}

/// `r` shrunk to a line `thick` across its middle.
fn across(r: D2D_RECT_F, thick: f32) -> D2D_RECT_F {
    rect(r.left, (r.top + r.bottom - thick) / 2.0, wd(r), thick)
}

/// `r` shrunk to a box `w` by `h` at its middle.
fn middle(r: D2D_RECT_F, w: f32, h: f32) -> D2D_RECT_F {
    rect((r.left + r.right - w) / 2.0, (r.top + r.bottom - h) / 2.0, w, h)
}

fn between(a: D2D_RECT_F, b: D2D_RECT_F, k: f32) -> D2D_RECT_F {
    let at = |x: f32, y: f32| x + (y - x) * k;
    D2D_RECT_F { left: at(a.left, b.left), top: at(a.top, b.top), right: at(a.right, b.right), bottom: at(a.bottom, b.bottom) }
}

fn shifted(r: D2D_RECT_F, dx: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: r.left + dx, right: r.right + dx, ..r }
}

/// A frame's sides, and its corners.
const SIDES: usize = 4;

/// The sides of `r` inside it, `t` thick: top, right, bottom, left.
fn sides(r: D2D_RECT_F, t: f32) -> [D2D_RECT_F; SIDES] {
    let t = t.min(wd(r)).min(ht(r)).max(0.0);
    [rect(r.left, r.top, wd(r), t), rect(r.right - t, r.top, t, ht(r)), rect(r.left, r.bottom - t, wd(r), t), rect(r.left, r.top, t, ht(r))]
}

/// The corners of `r` as squares `arm` a side inside it, and how the top left one's picture turns for each.
fn corners(r: D2D_RECT_F, arm: f32) -> [(D2D_RECT_F, (f32, f32)); SIDES] {
    [
        (rect(r.left, r.top, arm, arm), (1.0, 1.0)),
        (rect(r.right - arm, r.top, arm, arm), (-1.0, 1.0)),
        (rect(r.right - arm, r.bottom - arm, arm, arm), (-1.0, -1.0)),
        (rect(r.left, r.bottom - arm, arm, arm), (1.0, -1.0)),
    ]
}

/// `ink` through `keys`, each a share of the time, the band it covers then and its light. Turned (`fx`, `fy` at -1),
/// its picture shows mirrored.
fn track(ink: Ink, keys: &[(f32, D2D_RECT_F, f32)], curve: Option<Bezier>, (fx, fy): (f32, f32)) -> Piece {
    let base = keys.iter().map(|k| k.1).max_by(|a, b| (wd(*a) * ht(*a)).total_cmp(&(wd(*b) * ht(*b)))).unwrap_or_default();
    let (bw, bh) = (wd(base).max(f32::EPSILON), ht(base).max(f32::EPSILON));
    let poses = keys
        .iter()
        .map(|&(at, r, show)| {
            let (x, y) = (if fx < 0.0 { r.right } else { r.left }, if fy < 0.0 { r.bottom } else { r.top });
            Pose::new(at, show).by(x - base.left, y - base.top).size(fx * wd(r) / bw, fy * ht(r) / bh)
        })
        .collect();
    Piece { ink: Some(ink), band: base, about: (base.left, base.top), crop: false, curve, poses }
}

/// What the motions are drawn with: the frame's look on the screen played on.
struct Kit<'a> {
    gpu: &'a Gpu,
    d: WinFxDims,
    skin: SkinDims,
    scale: f32,
    /// The plate in the caption's colour, the accents, what lights whiter, the glitch's second colour; 0xRRGGBB.
    plate: u32,
    accent: u32,
    accent2: u32,
    glare: u32,
    cyan: u32,
    corner: Ink,
    /// How the glitch tears the plate.
    signal: real::Signal,
}

impl<'a> Kit<'a> {
    fn new(gpu: &'a Gpu, look: &theme::Look, d: WinFxDims, scale: f32, seed: usize) -> windows::core::Result<Self> {
        let hex = crate::skin::hex;
        let accent = hex(look.roles.accent);
        let (arm, t, cut) = (d.arm * scale, d.bracket * scale, d.chamfer * scale);
        // a corner bracket, its outer corner cut at 45 degrees
        let inner = cut + t * (std::f32::consts::SQRT_2 - 1.0);
        let shape = gpu.polygon(&[v(0.0, cut), v(cut, 0.0), v(arm, 0.0), v(arm, t), v(inner, t), v(t, inner), v(t, arm), v(0.0, arm)])?;
        let brush = gpu.brush(rgba(accent, 1.0))?;
        let corner = Ink::Drawn(gpu.drawing(arm, arm, |dc| {
            unsafe { dc.FillGeometry(&shape, &brush, None) };
            Ok(())
        })?);
        Ok(Self {
            gpu,
            d,
            skin: look.skin(),
            scale,
            plate: hex(winrust_common::caption::bg()),
            accent,
            accent2: hex(look.roles.accent2),
            glare: theme::global().desk().glare,
            cyan: theme::global().effects().cyan,
            corner,
            signal: signal(&d, seed),
        })
    }

    fn px(&self, dip: f32) -> f32 {
        (dip * self.scale).round().max(1.0)
    }

    fn ink(&self, colour: u32, keys: &[(f32, D2D_RECT_F, f32)], curve: Option<Bezier>) -> Piece {
        track(Ink::Colour(colour), keys, curve, FLAT)
    }

    /// The brackets on the corners of each of `keys`' frames, a little outside them.
    fn brackets(&self, keys: &[(f32, D2D_RECT_F, f32)], curve: Option<Bezier>) -> Vec<Piece> {
        let (arm, out) = (self.px(self.d.arm), self.px(self.d.out));
        (0..SIDES)
            .map(|c| {
                let at: Vec<_> = keys.iter().map(|&(t, r, show)| (t, corners(grown(r, out), arm)[c].0, show)).collect();
                track(self.corner.clone(), &at, curve, corners(D2D_RECT_F::default(), arm)[c].1)
            })
            .collect()
    }

    /// The outline of each of `keys`' frames in `colour`, `t` thick.
    fn outline(&self, colour: u32, t: f32, keys: &[(f32, D2D_RECT_F, f32)], curve: Option<Bezier>) -> Vec<Piece> {
        (0..SIDES).map(|e| self.ink(colour, &keys.iter().map(|&(at, r, show)| (at, sides(r, t)[e], show)).collect::<Vec<_>>(), curve)).collect()
    }

    /// A window's ghost: its plate at `light` of each key's and its accent rim, the plate first.
    fn ghost(&self, rim: u32, light: f32, keys: &[(f32, D2D_RECT_F, f32)], curve: Option<Bezier>) -> Vec<Piece> {
        let plate = keys.iter().map(|&(at, r, show)| (at, r, show * light)).collect::<Vec<_>>();
        std::iter::once(self.ink(self.plate, &plate, curve)).chain(self.outline(rim, self.px(self.d.line), keys, curve)).collect()
    }

    /// The plate's lines, every other pitch, for a hologram over a frame `h` high.
    fn interlace(&self, h: f32) -> windows::core::Result<Ink> {
        let pitch = self.px(self.d.pitch);
        let brush = self.gpu.brush(rgba(self.plate, 1.0))?;
        Ok(Ink::Drawn(self.gpu.drawing(1.0, h, |dc| {
            for i in 0..(h / pitch / 2.0).ceil() as usize {
                unsafe { dc.FillRectangle(&rect(0.0, i as f32 * pitch * 2.0, 1.0, pitch), &brush) };
            }
            Ok(())
        })?))
    }

    /// Hologram lines over `keys`' frames.
    fn lines(&self, keys: &[(f32, D2D_RECT_F, f32)], curve: Option<Bezier>) -> windows::core::Result<Piece> {
        let h = keys.iter().map(|k| ht(k.1)).fold(1.0, f32::max);
        Ok(track(self.interlace(h)?, keys, curve, FLAT))
    }

    /// A light at the tile once the ghost reached it at `fly`, `colour`, and the brackets opening off it.
    fn landing(&self, t: D2D_RECT_F, colour: u32) -> Vec<Piece> {
        let (fly, grow) = (self.d.fly, self.px(self.d.land));
        let mut all = vec![self.ink(colour, &[(0.0, t, 0.0), (fly, t, 0.0), (fly, t, 1.0), (1.0, grown(t, grow), 0.0)], Some(ARRIVE))];
        all.extend(self.brackets(&[(0.0, t, 0.0), (fly, t, 0.0), (fly, t, 1.0), (1.0, grown(t, grow), 0.0)], Some(ARRIVE)));
        all
    }

    /// A beam running down `r` from `from` to `to` of the time, its glow above it, then gone to its right end.
    fn beam(&self, r: D2D_RECT_F, (from, to): (f32, f32)) -> Vec<Piece> {
        let (glow, light) = self.d.glow;
        [(self.accent, self.px(glow), light, false), (self.accent, self.px(self.d.beam), 1.0, true), (self.glare, self.px(self.d.core), 1.0, true)]
            .into_iter()
            .map(|(colour, h, light, centred)| {
                let at = |y: f32| rect(r.left, if centred { y - h / 2.0 } else { y - h }, wd(r), h);
                let end = at(r.bottom);
                self.ink(colour, &[(0.0, at(r.top), light), (from, at(r.top), light), (to, end, light), (1.0, rect(end.right, end.top, 0.0, h), 0.0)], Some(LINEAR))
            })
            .collect()
    }

    /// Lines of data across `r`, each dark once a beam running down it from `from` to `to` passed it.
    fn data(&self, r: D2D_RECT_F, (from, to): (f32, f32)) -> Vec<Piece> {
        let (d, t) = (&self.d, self.px(self.d.line));
        (0..d.data)
            .map(|i| {
                let y = r.top + (ht(r) - t) * uneven(i, 0, 0);
                let long = wd(r) * (d.data_long.0 + (d.data_long.1 - d.data_long.0) * uneven(i, 1, 0));
                let band = rect(r.left + (wd(r) - long) * uneven(i, 2, 0), y, long, t);
                let pass = from + (to - from) * (y - r.top) / ht(r);
                self.ink(self.accent2, &[(0.0, band, d.data_light), (pass, band, d.data_light), (pass, band, 0.0)], None)
            })
            .collect()
    }

    /// A plate over `r` wiped off by a beam running down it, its data lines going dark as it passes; with `rim`, the
    /// window's accent edge goes with it.
    fn scan(&self, r: D2D_RECT_F, rim: bool) -> Vec<Piece> {
        let (from, to) = self.d.scan;
        let keys = [(0.0, r, 1.0), (from, r, 1.0), (to, rect(r.left, r.bottom, wd(r), 0.0), 1.0)];
        let mut all = if rim { self.ghost(self.accent, 1.0, &keys, Some(LINEAR)) } else { vec![self.ink(self.plate, &keys, Some(LINEAR))] };
        all.extend(self.data(r, (from, to)));
        all.extend(self.beam(r, (from, to)));
        let pulse: Vec<_> = std::iter::once((0.0, r, 0.0)).chain(self.skin.pulse.iter().map(|&(at, light)| (to + (1.0 - to) * at, r, light))).chain([(1.0, r, 0.0)]).collect();
        all.extend(self.brackets(&pulse, None));
        all
    }

    /// The hard steps of a glitch: the skin's jolts and cuts, as shares of the time, in order.
    fn steps(&self) -> Vec<f32> {
        let mut times: Vec<f32> = self.skin.jolt.iter().chain(self.skin.glitch).map(|k| k.0).collect();
        times.sort_by(f32::total_cmp);
        times.dedup();
        times
    }

    /// The plate torn by the signal over the frame each step holds: its time, its frame and how far the signal throws
    /// a slice there, in pixels. The plate stands at `light`; an opaque slice off its place shows an accent and a cyan
    /// fringe past it; each slice drops out at its own moment between `gone`'s ends.
    fn torn(&self, steps: &[(f32, D2D_RECT_F, f32)], gone: (f32, f32), light: f32) -> Vec<Piece> {
        let (d, s, split) = (&self.d, &self.signal, self.px(self.d.split));
        let (mut fringes, mut plates) = (Vec::new(), Vec::new());
        for i in 0..s.slices {
            let (top, bottom) = s.slice(i);
            let end = gone.0 + (gone.1 - gone.0) * uneven(i, 1, 1);
            let band = |r: D2D_RECT_F| rect(r.left, r.top + ht(r) * top, wd(r), ht(r) * (bottom - top));
            let at: Vec<(f32, D2D_RECT_F, f32, bool)> = steps.iter().enumerate().filter(|(_, k)| k.0 < end).map(|(n, &(t, r, far))| (t, band(r), s.throw(i, n) * far, s.lost(i, n, t))).collect();
            let keys = |dx: f32, light: f32| -> Vec<(f32, D2D_RECT_F, f32)> {
                let fringe = dx != 0.0;
                let last = at.last().map_or(band(steps[0].1), |a| shifted(a.1, a.2 + dx));
                at.iter().map(|&(t, b, x, lost)| (t, shifted(b, x + dx), if lost || (fringe && x == 0.0) { 0.0 } else { light })).chain([(end, last, 0.0)]).collect()
            };
            // under a plate seen through, a fringe would show whole
            if light >= 1.0 {
                fringes.push(self.ink(self.accent, &keys(split, d.fringe), None));
                fringes.push(self.ink(self.cyan, &keys(-split, d.fringe), None));
            }
            plates.push(self.ink(self.plate, &keys(0.0, light), None));
        }
        fringes.into_iter().chain(plates).collect()
    }

    /// The signal cut over `r`: the plate jolting as a whole and torn into slices thrown up to `stray` of its width,
    /// harder as it goes, until the last slice is gone.
    fn glitch(&self, r: D2D_RECT_F, stray: f32) -> Vec<Piece> {
        let (d, w) = (&self.d, wd(r));
        let steps: Vec<_> = self.steps().into_iter().filter(|&t| t < d.last).map(|t| (t, shifted(r, held(self.skin.jolt, t) * w), stray * w * (d.drop.0 + t))).collect();
        self.torn(&steps, d.drop, 1.0)
    }

    /// The window coming: a plate over it, gone in the variant's way.
    fn open(&self, v: &str, r: D2D_RECT_F) -> windows::core::Result<Vec<Piece>> {
        let d = &self.d;
        Ok(match v {
            "scan" => self.scan(r, false),
            "glitch" => self.glitch(r, d.stray.0),
            "projection" => {
                let (melt, t) = (d.melt, self.px(d.line));
                // each side drawn from the corner before it, clockwise
                let starts = [rect(r.left, r.top, 0.0, t), rect(r.right - t, r.top, t, 0.0), rect(r.right, r.bottom - t, 0.0, t), rect(r.left, r.bottom, t, 0.0)];
                let mut all = vec![self.ink(self.plate, &[(0.0, r, d.holo), (melt.0, r, d.holo), (melt.1, r, 0.0)], Some(SMOOTH))];
                let flicker: Vec<_> = std::iter::once((0.0, r, 1.0)).chain(self.skin.holo.iter().map(|&(at, light)| (melt.0 + (1.0 - melt.0) * at, r, 1.0 - light))).collect();
                all.push(self.lines(&flicker, None)?);
                all.push(self.ink(self.accent2, &[(0.0, r, d.tint), (melt.1, r, 0.0)], Some(SMOOTH)));
                all.extend(starts.iter().zip(sides(r, t)).map(|(&s, e)| self.ink(self.accent2, &[(0.0, s, 1.0), (d.wire, e, 1.0), (melt.1, e, 1.0), (1.0, e, 0.0)], Some(SMOOTH))));
                all
            }
            _ => {
                let (n, t) = (d.bands, self.px(d.line));
                let mut all = Vec::new();
                for i in 0..n {
                    let band = rect(r.left, r.top + ht(r) * i as f32 / n as f32, wd(r), ht(r) / n as f32);
                    let (from, to) = (d.band_from + d.band_lag * i as f32, d.band_from + d.band_lag * i as f32 + d.band_len);
                    all.push(self.ink(self.plate, &[(0.0, band, 1.0), (from, band, 1.0), (to, across(band, 0.0), 1.0)], Some(ARRIVE)));
                    let seam = across(band, t);
                    all.push(self.ink(self.accent, &[(0.0, seam, 0.0), (from, seam, 0.0), (to, seam, 1.0), ((to + d.band_len).min(1.0), middle(seam, 0.0, t), 0.0)], Some(SMOOTH)));
                }
                let out = grown(r, self.px(d.far));
                all.extend(self.brackets(&[(0.0, out, 0.0), (d.lock.0, r, 1.0), (d.lock.1, r, 1.0), (1.0, r, 0.0)], Some(ARRIVE)));
                all
            }
        })
    }

    /// The window gone: its ghost at its last place, gone in the variant's way.
    fn close(&self, v: &str, r: D2D_RECT_F) -> windows::core::Result<Vec<Piece>> {
        let d = &self.d;
        let (t, dot) = (self.px(d.line), self.px(d.dot));
        Ok(match v {
            "scan" => self.scan(r, true),
            "glitch" => self.glitch(r, d.stray.1),
            "projection" => {
                let small = between(r, middle(r, 0.0, 0.0), d.shrink);
                let mut all = vec![self.ink(self.plate, &[(0.0, r, d.holo), (d.melt.0, r, d.holo), (d.melt.1, small, 0.0)], Some(LEAVE))];
                let flicker: Vec<_> = std::iter::once((0.0, r, 1.0)).chain(self.skin.holo.iter().map(|&(at, light)| (d.melt.1 * at, between(r, small, at), 1.0 - light))).collect();
                all.push(self.lines(&flicker, None)?);
                let keys = [(0.0, r, 1.0), (d.melt.1, small, 1.0), (1.0, middle(r, dot, dot), 0.0)];
                all.extend(self.outline(self.accent2, t, &keys, Some(LEAVE)));
                all.push(self.ink(self.accent2, &[(0.0, r, d.tint), (d.melt.1, small, 0.0)], Some(LEAVE)));
                all
            }
            _ => {
                let ((line, dotted), n) = (d.crt, d.bands);
                let flat = across(r, 0.0);
                let mut all = Vec::new();
                for i in 0..n {
                    let band = rect(r.left, r.top + ht(r) * i as f32 / n as f32, wd(r), ht(r) / n as f32);
                    let from = d.band_lag * i.min(n - 1 - i) as f32;
                    all.push(self.ink(self.plate, &[(0.0, band, 1.0), (from, band, 1.0), (line, flat, 1.0)], Some(LEAVE)));
                }
                all.extend(self.outline(self.accent, t, &[(0.0, r, 1.0), (line, flat, 1.0), (line, flat, 0.0)], Some(LEAVE)));
                let (glow, light) = (self.px(d.glow.0), d.glow.1);
                for (colour, h, light) in [(self.accent, glow, light), (self.glare, t, 1.0)] {
                    let lit = across(r, h);
                    all.push(self.ink(colour, &[(0.0, lit, 0.0), (line, lit, light), (dotted, middle(lit, dot, h), light), (1.0, middle(lit, dot, h), 0.0)], Some(ARRIVE)));
                }
                all.extend(self.brackets(&[(0.0, r, 1.0), (line, flat, 1.0), (dotted, middle(r, 0.0, 0.0), 0.0)], Some(SMOOTH)));
                all
            }
        })
    }

    /// The window flying from `r` into its tile `t`: the motion, and the ghost its live picture follows.
    fn fly(&self, v: &str, r: D2D_RECT_F, t: D2D_RECT_F) -> windows::core::Result<(Vec<Piece>, Option<Piece>)> {
        let d = &self.d;
        let (fly, line) = (d.fly, self.px(d.line));
        let (all, ghost) = match v {
            "scan" => {
                let (lt, flat) = (self.px(d.beam), middle(t, wd(t), self.px(d.beam)));
                let keys = [(0.0, r, 1.0), (d.squash, across(r, lt), 1.0), (fly, flat, 1.0), (1.0, middle(t, 0.0, 0.0), 0.0)];
                let mut all = self.ghost(self.accent, 1.0, &keys, Some(SMOOTH));
                let ghost = all[0].clone();
                all.push(self.ink(self.glare, &[(0.0, across(r, lt), 0.0), (d.squash, across(r, lt), 1.0), (fly, flat, 1.0), (1.0, middle(t, 0.0, 0.0), 0.0)], Some(SMOOTH)));
                let size = self.px(d.packet);
                let (from, to) = (middle(r, size, size), middle(t, size, size));
                all.extend((1..=d.packets).map(|k| {
                    let late = d.echo_lag * k as f32;
                    self.ink(self.accent, &[(0.0, from, 0.0), (d.squash, from, 0.0), (d.squash + late, from, 1.0), ((fly + late).min(1.0), to, 0.0)], Some(SMOOTH))
                }));
                all.extend(self.landing(t, self.glare));
                (all, ghost)
            }
            "glitch" => {
                let n = d.steps;
                let steps: Vec<_> = (0..=n)
                    .map(|k| {
                        let q = k as f32 / n as f32;
                        (fly * q, between(r, t, motion::ease(SMOOTH, q)), (std::f32::consts::PI * q).sin() * d.jump * wd(r))
                    })
                    .collect();
                let ghost = track(Ink::Colour(self.plate), &steps.iter().map(|&(at, r, _)| (at, r, 1.0)).chain([(1.0, t, 0.0)]).collect::<Vec<_>>(), None, FLAT);
                (self.torn(&steps, (fly, 1.0), 1.0), ghost)
            }
            "projection" => {
                let keys = [(0.0, r, 1.0), (fly, t, d.landed), (1.0, t, 0.0)];
                let mut all = Vec::new();
                for k in (1..=d.echoes).rev() {
                    let late = d.echo_lag * k as f32;
                    all.extend(self.outline(self.accent2, line, &[(0.0, r, 0.0), (late, r, d.echo_light / k as f32), ((fly + late).min(1.0), t, 0.0)], Some(SMOOTH)));
                }
                let body = self.ghost(self.accent2, d.holo, &keys, Some(SMOOTH));
                let ghost = body[0].clone();
                all.extend(body);
                all.push(self.ink(self.accent2, &keys.map(|(at, r, show)| (at, r, show * d.tint)), Some(SMOOTH)));
                all.push(self.lines(&keys, Some(SMOOTH))?);
                all.extend(self.landing(t, self.accent2));
                (all, ghost)
            }
            _ => {
                let keys = [(0.0, r, 1.0), (fly, t, d.landed), (1.0, t, 0.0)];
                let mut all = Vec::new();
                for k in (1..=d.echoes).rev() {
                    let late = d.echo_lag * k as f32;
                    all.extend(self.outline(self.accent, line, &[(0.0, r, 0.0), (late, r, d.echo_light / k as f32), ((fly + late).min(1.0), t, 0.0)], Some(LEAVE)));
                }
                let body = self.ghost(self.accent, 1.0, &keys, Some(LEAVE));
                let ghost = body[0].clone();
                all.extend(body);
                // bands peel off the window from its bottom and stream into the tile after it
                let n = d.bands;
                for i in 0..n {
                    let band = rect(r.left, r.top + ht(r) * i as f32 / n as f32, wd(r), ht(r) / n as f32);
                    let late = d.band_lag * (n - i) as f32 * 0.5;
                    let streak = [(0.0, band, 0.0), (late, band, d.tint), ((fly + late).min(1.0), t, 0.0)];
                    all.push(self.ink(self.accent, &streak, Some(LEAVE)));
                    all.push(self.ink(self.glare, &streak.map(|(at, b, light)| (at, across(b, line), light)), Some(LEAVE)));
                }
                all.extend(self.landing(t, self.glare));
                (all, ghost)
            }
        };
        Ok((all, Some(ghost)))
    }

    /// The window grown from `a` to `b`, or shrunk back: its frame going there over it.
    fn grow(&self, v: &str, a: D2D_RECT_F, b: D2D_RECT_F) -> windows::core::Result<Vec<Piece>> {
        let d = &self.d;
        let ((lock, morph), t) = (d.morph, self.px(d.line));
        Ok(match v {
            "scan" => {
                let keys: Vec<_> = std::iter::once((0.0, a, 1.0)).chain(self.skin.data.iter().map(|&(at, k)| (morph * at, between(a, b, k), 1.0))).chain([(1.0, b, 0.0)]).collect();
                // the frame travels as scan lines; the beam then reads the new frame bare
                let body: Vec<_> = keys.iter().map(|&(at, r, show)| (at, r, if at < morph { show * d.holo } else { 0.0 })).collect();
                let mut all = vec![self.lines(&body, None)?];
                all.extend(self.outline(self.accent2, t, &[(0.0, a, d.after), (morph, a, 0.0)], Some(SMOOTH)));
                all.extend(self.outline(self.accent, t, &keys, None));
                all.extend(self.data(b, (morph, 1.0)));
                all.extend(self.beam(b, (morph, 1.0)));
                all
            }
            "glitch" => {
                let w = wd(b).max(wd(a));
                let steps: Vec<_> = self.steps().into_iter().map(|k| (morph * k, shifted(between(a, b, motion::ease(ARRIVE, k)), held(self.skin.jolt, k) * d.jump * w), d.jump * w)).chain([(morph, b, 0.0)]).collect();
                // the window already stands in its new frame: it shows through the plate as soon as the frame moves
                self.torn(&steps, (lock, 1.0), d.holo)
            }
            "projection" => {
                let keys = [(0.0, a, 1.0), (morph, b, 1.0), (1.0, b, 0.0)];
                let mut all = vec![self.ink(self.accent2, &[(0.0, a, d.tint), (morph, b, d.tint), (1.0, b, 0.0)], Some(SMOOTH))];
                let flicker: Vec<_> = [(0.0, a, d.tint), (morph, b, d.tint)].into_iter().chain(self.skin.holo.iter().map(|&(at, light)| (morph + (1.0 - morph) * at, b, d.tint * (1.0 - light)))).collect();
                all.push(self.lines(&flicker, None)?);
                all.extend(self.outline(self.accent2, t, &keys, Some(SMOOTH)));
                all
            }
            _ => {
                let out = grown(a, self.px(d.far));
                // the frame travels as bands, the last ones first, each lit along its leading seam
                let n = d.bands;
                let slice = |r: D2D_RECT_F, i: usize| rect(r.left, r.top + ht(r) * i as f32 / n as f32, wd(r), ht(r) / n as f32);
                let mut all = Vec::new();
                for i in 0..n {
                    let (from, to) = (slice(a, i), slice(b, i));
                    let at = morph - d.band_lag * (n - 1 - i) as f32 * 0.5;
                    all.push(self.ink(self.accent, &[(0.0, from, 0.0), (lock, from, d.tint), (at, to, d.tint), (morph, to, d.tint), (1.0, to, 0.0)], Some(ARRIVE)));
                    all.push(self.ink(self.accent, &[(0.0, across(from, t), 0.0), (lock, across(from, t), 1.0), (at, across(to, t), 1.0), (1.0, across(to, t), 0.0)], Some(ARRIVE)));
                }
                all.extend(self.outline(self.accent, t, &[(0.0, a, 0.0), (lock, a, 1.0), (morph, b, 1.0), (1.0, b, 0.0)], Some(ARRIVE)));
                all.extend(self.brackets(&[(0.0, out, 0.0), (lock, a, 1.0), (morph, b, 1.0), (1.0, b, 0.0)], Some(ARRIVE)));
                let (glow, light) = (self.px(d.glow.0), d.glow.1);
                for (colour, h, light) in [(self.accent, glow, light), (self.glare, t, 1.0)] {
                    let at = |y: f32| rect(b.left, y - h, wd(b), h);
                    all.push(self.ink(colour, &[(0.0, at(b.top), 0.0), (d.sweep, at(b.top), light), (1.0, at(b.bottom), 0.0)], Some(SMOOTH)));
                }
                all
            }
        })
    }
}

/// What is known of an app window that may be played over: its frame, whether it is maximized, whether it is in view.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Known {
    pub frame: RECT,
    pub zoomed: bool,
    pub shown: bool,
}

/// Beyond this many windows kept, those gone are let go of.
const MANY: usize = 512;

#[derive(Default)]
pub struct Frames {
    /// Each window seen, and whether it takes the theme.
    seen: HashMap<isize, bool>,
    /// The app windows that may be played over, as last seen, and those that opened cloaked, until they show.
    known: HashMap<isize, Known>,
    waiting: Vec<isize>,
    active: Option<HWND>,
    step: u32,
    /// The focus slot's variant as the edge lights; `None`: it lights at once.
    variant: Option<&'static str>,
    /// The window modules are on: the windows of a program holding one get their frame from it.
    pub module: bool,
}

/// How far the edge in front is lit at `t`, a share of its time, as the focus slot plays `variant`: brackets light it
/// smoothly, the stepped edge in hard steps, the neon bar strikes like a tube, the halo pulses twice.
fn lit(variant: &str, t: f32) -> f32 {
    let d = winrust_common::theme::of(winrust_common::theme::Element::Frame).skin();
    let held = |keys: winrust_common::theme::Keys| keys.iter().rev().find(|k| k.0 <= t).map_or(0.0, |k| k.1);
    match variant {
        "stepped" => held(d.data),
        "bar" => held(d.strike),
        "halo" => held(d.pulse),
        _ => t,
    }
}

fn set(h: HWND, attr: DWMWINDOWATTRIBUTE, v: u32) {
    let _ = unsafe { DwmSetWindowAttribute(h, attr, (&v as *const u32).cast(), 4) };
}

impl Frames {
    /// Gives a window the theme once; true when it takes it. A window whose module acts is left to it, and judged again
    /// once the module is gone.
    pub fn themed(&mut self, h: HWND, ours: u32) -> bool {
        if self.seen.len() > MANY {
            self.seen.retain(|&k, _| unsafe { IsWindow(Some(HWND(k as *mut _))) }.as_bool());
        }
        if !self.seen.contains_key(&(h.0 as isize)) && self.module && apps::held(h) {
            return false;
        }
        *self.seen.entry(h.0 as isize).or_insert_with(|| {
            let style = unsafe { GetWindowLongPtrW(h, GWL_STYLE) } as u32;
            let ok = unsafe { IsWindowVisible(h) }.as_bool()
                && style & WS_CAPTION.0 == WS_CAPTION.0
                && style & WS_CHILD.0 == 0
                && apps::pid_of(h) != ours
                && !winrust_common::caption::draws_own(h.0 as _)
                && !apps::exe_of(h).to_ascii_lowercase().ends_with("\\rust-explorer.exe");
            if ok {
                set(h, DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
                set(h, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0 as u32);
                set(h, DWMWA_CAPTION_COLOR, caption());
                set(h, DWMWA_TEXT_COLOR, text());
                set(h, DWMWA_BORDER_COLOR, dim());
            }
            ok
        })
    }

    /// A module took window `h` after it showed: its frame is the module's from now on.
    pub fn held(&mut self, h: HWND) {
        self.seen.remove(&(h.0 as isize));
        if self.active == Some(h) {
            self.active = None;
        }
    }

    /// The window in front changed, or may have: true when its edge starts fading in, for `tick` every STEP_MS.
    pub fn focus(&mut self, fg: HWND, ours: u32) -> bool {
        if self.active == Some(fg) {
            return false;
        }
        if let Some(old) = self.active.take().filter(|&h| self.seen.get(&(h.0 as isize)) == Some(&true)) {
            set(old, DWMWA_BORDER_COLOR, dim());
        }
        if fg.0.is_null() || !self.themed(fg, ours) {
            return false;
        }
        self.active = Some(fg);
        self.variant = crate::slots::of(winrust_common::theme::Slot::Focus).map(|p| p.variant);
        self.step = if self.variant.is_some() { 0 } else { STEPS - 1 };
        self.tick()
    }

    /// One step of the fade; true while it runs.
    pub fn tick(&mut self) -> bool {
        let Some(h) = self.active.filter(|_| self.step < STEPS) else { return false };
        self.step += 1;
        let t = self.step as f32 / STEPS as f32;
        set(h, DWMWA_BORDER_COLOR, mix(dim(), red(), self.variant.map_or(1.0, |v| lit(v, t))));
        self.step < STEPS
    }
}

impl Frames {
    /// Window `h` as it stands now, kept when it is an app window that may be played over: that, and what was known of it
    /// before.
    pub fn note(&mut self, h: HWND, ours: u32) -> Option<(Known, Option<Known>)> {
        if !apps::windowed(h, ours) {
            return None;
        }
        if self.known.len() > MANY {
            self.known.retain(|&k, _| unsafe { IsWindow(Some(HWND(k as *mut _))) }.as_bool());
        }
        let now = Known { frame: crate::snap::frame(h), zoomed: unsafe { IsZoomed(h) }.as_bool(), shown: true };
        Some((now, self.known.insert(h.0 as isize, now)))
    }

    pub fn known(&self, h: HWND) -> Option<Known> {
        self.known.get(&(h.0 as isize)).copied()
    }

    /// Window `h` went: what was known of it.
    pub fn forget(&mut self, h: HWND) -> Option<Known> {
        self.waiting.retain(|&w| w != h.0 as isize);
        self.known.remove(&(h.0 as isize))
    }

    /// Window `h` went out of view, minimized or cloaked, or came back in.
    pub fn shown(&mut self, h: HWND, on: bool) {
        if let Some(k) = self.known.get_mut(&(h.0 as isize)) {
            k.shown = on;
        }
    }

    /// Window `h` opened cloaked: it is played once it shows.
    pub fn wait(&mut self, h: HWND) {
        if !self.waiting.contains(&(h.0 as isize)) {
            self.waiting.push(h.0 as isize);
        }
    }

    /// Whether window `h` was waiting to show, which it now does.
    pub fn waited(&mut self, h: HWND) -> bool {
        let was = self.waiting.len();
        self.waiting.retain(|&w| w != h.0 as isize);
        self.waiting.len() != was
    }
}

/// A new look: every window that took the theme takes its new colours, the one in front fading its edge in again.
impl crate::live::Restyle for Frames {
    fn restyle(&mut self, _gpu: &arasaka_ui::Gpu, _todo: &crate::live::Todo) -> windows::core::Result<()> {
        for (&h, _) in self.seen.iter().filter(|(_, on)| **on) {
            let h = HWND(h as *mut _);
            set(h, DWMWA_CAPTION_COLOR, caption());
            set(h, DWMWA_TEXT_COLOR, text());
            set(h, DWMWA_BORDER_COLOR, if Some(h) == self.active { red() } else { dim() });
        }
        Ok(())
    }
}

impl Frames {
    /// The focus fade again on `fg`, for the settings window's ▶; false when `fg` does not take the theme.
    pub fn replay(&mut self, fg: HWND, ours: u32) -> bool {
        if self.active == Some(fg) {
            self.active = None;
            set(fg, DWMWA_BORDER_COLOR, dim());
        }
        self.focus(fg, ours)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The overlay's motions, built for every variant on a screen at scale 1: open, close, minimize, restore, maximize.
    fn built(gpu: &Gpu, v: &str) -> Vec<(&'static str, Vec<Piece>, Option<Piece>)> {
        let look = theme::of(Element::Frame);
        let kit = Kit::new(gpu, &look, look.winfx(), 1.0, 0).unwrap();
        let (r, t, big) = (rect(100.0, 80.0, 640.0, 400.0), rect(500.0, 1000.0, 40.0, 40.0), rect(0.0, 0.0, 1200.0, 900.0));
        let (fly, ghost) = kit.fly(v, r, t).unwrap();
        vec![
            ("open", kit.open(v, r).unwrap(), None),
            ("close", kit.close(v, r).unwrap(), None),
            ("minimize", fly.clone(), ghost.clone()),
            ("restore", fly.into_iter().map(backward).collect(), ghost.map(backward)),
            ("maximize", kit.grow(v, r, big).unwrap(), None),
            ("unmaximize", kit.grow(v, big, r).unwrap(), None),
        ]
    }

    #[test]
    fn every_window_motion_plays_in_its_time_and_leaves_nothing() {
        let gpu = Gpu::new(None, crate::bar::pal::red(), crate::bar::shape().cut).unwrap();
        for &v in Slot::WinOpen.variants() {
            for (way, pieces, ghost) in built(&gpu, v) {
                assert!(!pieces.is_empty(), "{v} {way}");
                for p in &pieces {
                    assert!(p.poses.windows(2).all(|q| q[0].at <= q[1].at) && p.poses.iter().all(|q| (0.0..=1.0).contains(&q.at)), "{v} {way}: {:?}", p.poses);
                    let (end, show) = stands(p, 1.0);
                    let gone = show <= 0.0 || wd(end) * ht(end) <= 0.0;
                    // a restored window lands under its ghost and its cover, which go with the overlay
                    assert!(gone || way == "restore", "{v} {way}: {end:?} still shows {show}");
                }
                if let Some(g) = ghost {
                    let (r, t) = (rect(100.0, 80.0, 640.0, 400.0), rect(500.0, 1000.0, 40.0, 40.0));
                    let (from, to) = if way == "restore" { (t, r) } else { (r, t) };
                    let (start, end) = (stands(&g, 0.0).0, stands(&g, if way == "restore" { 1.0 } else { look_fly() }).0);
                    assert!(close_to(start, from, 1.0) || way == "restore", "{v} {way}: starts at {start:?}");
                    assert!(close_to(end, to, wd(to)), "{v} {way}: ends at {end:?}, not {to:?}");
                }
            }
        }
    }

    fn look_fly() -> f32 {
        theme::of(Element::Frame).winfx().fly
    }

    fn close_to(a: D2D_RECT_F, b: D2D_RECT_F, by: f32) -> bool {
        [(a.left, b.left), (a.top, b.top), (a.right, b.right), (a.bottom, b.bottom)].iter().all(|(x, y)| (x - y).abs() <= by)
    }

    #[test]
    fn an_opening_window_is_covered_from_its_first_frame() {
        let gpu = Gpu::new(None, crate::bar::pal::red(), crate::bar::shape().cut).unwrap();
        let plate = winrust_common::caption::bg();
        for &v in Slot::WinOpen.variants() {
            let pieces = &built(&gpu, v)[0].1;
            let covered: f32 = pieces
                .iter()
                .filter(|p| matches!(p.ink, Some(Ink::Colour(c)) if c == crate::skin::hex(plate)))
                .map(|p| stands(p, 0.0))
                .filter(|(_, show)| *show > 0.5)
                .map(|(r, _)| wd(r) * ht(r))
                .sum();
            assert!(covered >= 640.0 * 400.0 * 0.99, "{v}: {covered}");
        }
    }

    #[test]
    fn played_backward_a_motion_shows_the_same_frames() {
        let (a, b) = (rect(0.0, 0.0, 100.0, 50.0), rect(40.0, 30.0, 10.0, 10.0));
        let keys = [(0.0, a, 1.0), (0.3, b, 0.5), (0.7, a, 1.0), (1.0, b, 0.0)];
        for curve in [None, Some(ARRIVE)] {
            let p = track(Ink::Colour(0), &keys, curve, (-1.0, 1.0));
            let back = backward(p.clone());
            // away from the moments a held one jumps
            for k in [0.1, 0.25, 0.45, 0.6, 0.85, 0.95] {
                let ((r1, s1), (r2, s2)) = (stands(&p, k), stands(&back, 1.0 - k));
                assert!(close_to(r1, r2, 0.01) && (s1 - s2).abs() < 1e-3, "{curve:?} at {k}: {r1:?} {s1} / {r2:?} {s2}");
            }
        }
    }

    #[test]
    fn a_track_stands_on_its_keys() {
        let keys = [(0.0, rect(0.0, 0.0, 100.0, 50.0), 1.0), (0.5, rect(40.0, 30.0, 0.0, 10.0), 0.5), (1.0, rect(-20.0, 5.0, 300.0, 0.0), 0.0)];
        for flip in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
            let p = track(Ink::Colour(0), &keys, Some(SMOOTH), flip);
            for &(at, r, show) in &keys {
                let (got, lit) = stands(&p, at);
                assert!(close_to(got, r, 0.01) && lit == show, "{flip:?} at {at}: {got:?}");
            }
        }
    }

    #[test]
    fn only_app_windows_of_others_are_played_over() {
        let mut f = Frames::default();
        let ours = std::process::id();
        assert_eq!(f.note(HWND::default(), ours), None);
        let own = unsafe { windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow() };
        assert_eq!(f.note(own, ours), None, "the desktop is no app window");
        let h = HWND(7 as *mut _);
        f.known.insert(h.0 as isize, Known { frame: RECT::default(), zoomed: false, shown: true });
        f.shown(h, false);
        assert_eq!(f.known(h).map(|k| k.shown), Some(false));
        f.wait(h);
        f.wait(h);
        assert!(f.waited(h) && !f.waited(h), "a cloaked window waits once");
        assert_eq!(f.forget(h).map(|k| k.shown), Some(false));
        assert_eq!(f.known(h), None);
    }

    #[test]
    fn a_burst_plays_a_few_and_a_new_motion_takes_the_place_of_the_last() {
        use windows::Win32::{Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute}, UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, IsWindowVisible, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP}};
        let _w = crate::slots::tests::writing();
        crate::slots::tests::written("anim.windows", Some("off"));
        let gpu = Gpu::new(None, crate::bar::pal::red(), crate::bar::shape().cut).unwrap();
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let win = unsafe { CreateWindowExW(ex, windows::core::w!("STATIC"), None, WS_POPUP, 0, 0, 1, 1, None, None, None, None) }.unwrap();
        // never seen: the test's overlay plays on no screen
        let on = windows::core::BOOL(1);
        unsafe { DwmSetWindowAttribute(win, DWMWA_CLOAK, (&raw const on).cast(), size_of::<windows::core::BOOL>() as u32) }.unwrap();
        let mut fx = WinFx::new(&gpu, win).unwrap();
        let r = RECT { left: 100, top: 100, right: 900, bottom: 700 };
        let d = theme::of(Element::Frame).winfx();
        let played: Vec<bool> = (0..=d.burst.0).map(|i| fx.play(&gpu, if i == 0 { Way::Open(r) } else { Way::Close(r) }, HWND::default(), 1.0).unwrap().is_some()).collect();
        assert_eq!(played.iter().filter(|p| **p).count() as u32, d.burst.0, "{played:?}");
        assert!(unsafe { IsWindowVisible(win) }.as_bool() && !fx.flying(), "the last one plays, with no live picture for no window");
        fx.hide(&gpu).unwrap();
        assert!(!unsafe { IsWindowVisible(win) }.as_bool());
        let tiny = RECT { left: 0, top: 0, right: 10, bottom: 10 };
        fx.burst.1 = 0;
        assert_eq!(fx.play(&gpu, Way::Open(tiny), HWND::default(), 1.0).unwrap(), None, "too small to play over");
        drop(fx);
        unsafe { DestroyWindow(win) }.unwrap();
        crate::slots::tests::written("anim.windows", None);
    }

    #[test]
    fn colours_mix_per_channel() {
        assert_eq!(mix(dim(), red(), 0.0), dim());
        assert_eq!(mix(dim(), red(), 1.0), red());
        assert_eq!(mix(0x000000, 0x0A1428, 0.5), 0x050A14);
    }

    #[test]
    fn every_focus_choice_lights_the_edge_its_own_way() {
        let runs: Vec<Vec<f32>> = winrust_common::theme::Slot::Focus.variants().iter().map(|v| (1..=STEPS).map(|i| lit(v, i as f32 / STEPS as f32)).collect()).collect();
        for (i, a) in runs.iter().enumerate() {
            assert!(runs[i + 1..].iter().all(|b| b != a), "{a:?}");
            assert_eq!(a.last(), Some(&1.0), "it ends lit");
        }
    }
}
