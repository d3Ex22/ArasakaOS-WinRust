//! ArasakaOS drawing: Direct2D into DirectComposition surfaces, so every window gets per-pixel alpha, anti-aliased
//! shapes and GPU effects. One `Gpu` per process: the graphics driver reserves about 50 MB for each D3D device, so all
//! of ArasakaOS's windows share this one.
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{E_FAIL, E_OUTOFMEMORY, E_POINTER, HANDLE, HMODULE, HWND, POINT, RECT, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::{D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_FLAG, D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device},
            DirectComposition::*,
            DirectWrite::*,
            Dxgi::{Common::*, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3, IDXGIDevice3, IDXGISurface},
        },
        System::Threading::WaitForSingleObject,
        UI::{
            Shell::SHCreateMemStream,
            WindowsAndMessaging::{MSG, MsgWaitForMultipleObjects, PM_NOREMOVE, PeekMessageW, QS_SENDMESSAGE},
        },
    },
    core::{Error, HSTRING, Interface, Result},
};
use windows_numerics::{Matrix3x2, Vector2};

pub mod film;
pub mod motion;
use film::{Animation, Canvas, Compositor, Effect, Visual};
use motion::{ARRIVE, Bezier, LEAVE};

pub use film::Instant;

pub use windows::Win32::Graphics::{
    Direct2D::{Common::D2D1_COLOR_F, Common::D2D_RECT_F, ID2D1Bitmap1, ID2D1Brush, ID2D1DeviceContext5 as Dc, ID2D1Image, ID2D1PathGeometry, ID2D1SvgDocument},
    DirectWrite::{DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL},
};

/// Waits for the compositor's next frame, at the screens' refresh rate: false when the wait failed, at once.
pub fn wait_frame() -> bool {
    unsafe { DCompositionWaitForCompositorClock(None, 100) <= WAIT_TIMEOUT.0 }
}

pub fn rgba(hex: u32, a: f32) -> D2D1_COLOR_F {
    let c = |s: u32| ((hex >> s) & 0xFF) as f32 / 255.0;
    D2D1_COLOR_F { r: c(16), g: c(8), b: c(0), a }
}

pub fn v(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

pub fn inside(r: &D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// The smallest box holding both.
pub fn union(a: D2D_RECT_F, b: D2D_RECT_F) -> D2D_RECT_F {
    D2D_RECT_F { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) }
}

pub fn overlaps(a: D2D_RECT_F, b: D2D_RECT_F) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// The box around `r` once `m` has moved it.
pub fn bounds(r: D2D_RECT_F, m: &Matrix3x2) -> D2D_RECT_F {
    let at = |x: f32, y: f32| (x * m.M11 + y * m.M21 + m.M31, x * m.M12 + y * m.M22 + m.M32);
    let corners = [at(r.left, r.top), at(r.right, r.top), at(r.left, r.bottom), at(r.right, r.bottom)];
    let (xs, ys) = (corners.map(|c| c.0), corners.map(|c| c.1));
    D2D_RECT_F { left: xs.into_iter().fold(f32::MAX, f32::min), top: ys.into_iter().fold(f32::MAX, f32::min), right: xs.into_iter().fold(f32::MIN, f32::max), bottom: ys.into_iter().fold(f32::MIN, f32::max) }
}

/// Runs `draw` with `m` applied before the transform in use, which is put back after, whatever `draw` returns.
pub fn turned<T>(dc: &Dc, m: Matrix3x2, draw: impl FnOnce() -> T) -> T {
    let mut at = Matrix3x2::default();
    unsafe {
        dc.GetTransform(&mut at);
        dc.SetTransform(&(m * at));
    }
    let out = draw();
    unsafe { dc.SetTransform(&at) };
    out
}

/// Runs `draw` clipped to `shape`.
pub fn clipped(dc: &Dc, shape: &ID2D1Geometry, draw: impl FnOnce(&Dc) -> Result<()>) -> Result<()> {
    let p = D2D1_LAYER_PARAMETERS1 {
        contentBounds: D2D_RECT_F { left: -f32::MAX, top: -f32::MAX, right: f32::MAX, bottom: f32::MAX },
        geometricMask: std::mem::ManuallyDrop::new(Some(shape.clone())),
        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        maskTransform: Matrix3x2::identity(),
        opacity: 1.0,
        layerOptions: D2D1_LAYER_OPTIONS1_NONE,
        ..Default::default()
    };
    unsafe { dc.PushLayer(&p, None) };
    let drawn = draw(dc);
    unsafe { dc.PopLayer() };
    drop(std::mem::ManuallyDrop::into_inner(p.geometricMask));
    drawn
}

fn bitmap_props(options: D2D1_BITMAP_OPTIONS) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: options,
        ..Default::default()
    }
}

pub struct Gpu {
    pub factory: ID2D1Factory1,
    pub dc: Dc,
    pub write: IDWriteFactory5,
    fonts: Option<IDWriteFontCollection>,
    dcomp: Compositor,
    dxgi: IDXGIDevice3,
    /// The theme's accent, 0xRRGGBB: the line a menu unfolds from.
    accent: Cell<u32>,
    /// Every chamfer's cut is multiplied by this: 0 draws square boxes.
    cut: Cell<f32>,
    /// When the first picture made since `settle` last trimmed was.
    made: Cell<Option<(Instant, bool)>>,
    /// What plays over a surface's content, or in its place.
    sketches: RefCell<Vec<Sketch>>,
}

/// Anything shorter (ms) has no time to play: its keys would fall on one another.
const LEAST_MS: f32 = 10.0;

/// What plays over a surface, gone once it has.
struct Sketch {
    all: Visual,
    on: Visual,
    /// The surface's own content, when the pieces show in its place.
    picture: Option<Rc<Canvas>>,
    until: Instant,
}

impl Sketch {
    fn rub_out(&self) -> Result<()> {
        unsafe {
            self.all.RemoveAllVisuals()?;
            match &self.picture {
                Some(p) => self.on.SetContent(Some(p)),
                None => Ok(()),
            }
        }
    }
}

/// What a piece or a stroke shows, stretched over its place.
#[derive(Clone, Debug)]
pub enum Ink {
    /// 0xRRGGBB.
    Colour(u32),
    Drawn(Drawing),
}

/// A picture made once, by `Gpu::drawing`.
#[derive(Clone)]
pub struct Drawing {
    canvas: Rc<Canvas>,
    w: f32,
    h: f32,
}

impl std::fmt::Debug for Drawing {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Drawing({} x {})", self.w, self.h)
    }
}

/// The pixels of the colours used, made once each.
type Inks = Vec<(u32, Rc<Canvas>)>;

/// A part of a popup, or an ink, moving on its own.
#[derive(Clone, Debug)]
pub struct Piece {
    /// `None`: the popup's own content.
    pub ink: Option<Ink>,
    pub band: D2D_RECT_F,
    /// The point its size changes about; with `crop` its band opens or closes there and the picture stands still.
    pub about: (f32, f32),
    pub crop: bool,
    /// Along this curve from one pose to the next, or held at each.
    pub curve: Option<Bezier>,
    pub poses: Vec<Pose>,
}

/// Where a piece is at this share of the time: its shift in pixels, its size and its opacity.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pose {
    pub at: f32,
    pub by: (f32, f32),
    pub size: (f32, f32),
    pub show: f32,
}

impl Pose {
    pub fn new(at: f32, show: f32) -> Self {
        Self { at, by: (0.0, 0.0), size: (1.0, 1.0), show }
    }

    pub fn by(self, x: f32, y: f32) -> Self {
        Self { by: (x, y), ..self }
    }

    pub fn size(self, w: f32, h: f32) -> Self {
        Self { size: (w, h), ..self }
    }
}

/// Which way a menu opens: away from the edge nearest what opened it. `from`: the point of that edge nearest it, in the
/// menu's coordinates.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Unfold {
    Up { from: f32 },
    Down { from: f32 },
    Right { from: f32 },
    Left { from: f32 },
}

/// The menu `unfold` opens, as its edge sees it: where that edge and the one across are, and its two ends.
struct Frame {
    sideways: bool,
    near: f32,
    far: f32,
    lo: f32,
    hi: f32,
}

impl Frame {
    /// `[along, away, length, depth]` of a line as its x, y, width and height.
    fn turned<'a>(&self, [along, away, length, depth]: [&'a Animation; 4]) -> [&'a Animation; 4] {
        if self.sideways { [away, along, depth, length] } else { [along, away, length, depth] }
    }
}

/// An ink stretched over a popup: `at` takes a unit square where it goes. Its opacity is held at each of `keys`, shares
/// of the time; one that drifts starts that far from its place, at the first key's opacity, and goes out as it reaches
/// it.
pub struct Stroke {
    pub at: Matrix3x2,
    pub ink: Ink,
    pub keys: winrust_common::theme::Keys,
    pub drift: (f32, f32),
}

impl Stroke {
    pub fn fill(r: D2D_RECT_F) -> Matrix3x2 {
        Matrix3x2 { M11: r.right - r.left, M12: 0.0, M21: 0.0, M22: r.bottom - r.top, M31: r.left, M32: r.top }
    }

    /// A line from `a` to `b`, `w` wide.
    pub fn line(a: (f32, f32), b: (f32, f32), w: f32) -> Matrix3x2 {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let k = w / (dx * dx + dy * dy).sqrt().max(1.0);
        Matrix3x2 { M11: dx, M12: dy, M21: -dy * k, M22: dx * k, M31: a.0 + dy * k / 2.0, M32: a.1 - dx * k / 2.0 }
    }
}

fn dims() -> winrust_common::theme::OpeningDims {
    winrust_common::theme::global().opening()
}

/// The accent layers an opening may need at once.
const LINES: usize = 5;

/// A surface that left is put back at its place this long after, once its window is hidden.
const PUT_BACK_MS: f32 = 200.0;
/// A clip's side this far away cuts nothing.
pub(crate) const OPEN: f32 = 1e6;

/// How a menu's rows come in: each from (`dx`, `dy`) pixels away, its opacity along `keys` (shares of its time,
/// stepped like a tube striking) or fading in when `None`, `stagger` times the usual gap after the one before;
/// `typed`: each shown from its left end to its right one; `up`: the last one first; `rider`: what each
/// comes in with, in the accent.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RowsIn {
    pub dx: f32,
    pub dy: f32,
    pub keys: Option<&'static [(f32, f32)]>,
    pub stagger: f32,
    pub typed: bool,
    pub up: bool,
    pub rider: Option<Rider>,
}

/// A light with a row as it comes in, pixels: a block this wide crossing it, or a line this thick lit under it before it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Rider {
    Crosses(f32),
    Under(f32),
}

/// How menus open, as the theme chooses: a line along the edge then the menu out of it, a straight wipe from the edge
/// with the menu cooling from red, a fade with a short slide, a line in the middle splitting into the menu's two sides, or
/// a line going round the empty menu.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Opening {
    Edge,
    Wipe,
    Fade,
    Split,
    Outline,
}

/// Windows' "Animation effects": off, every motion jumps to its end.
static ANIMATE: AtomicBool = AtomicBool::new(true);

/// A picture was made since `Gpu::settle` last looked.
static MADE: AtomicBool = AtomicBool::new(false);
/// The pictures drawn since the start.
static PAINTS: AtomicUsize = AtomicUsize::new(0);

/// How many pictures were drawn since the start: none means the screen stood still.
pub fn paints() -> usize {
    PAINTS.load(Relaxed)
}

const SETTLE: Duration = Duration::from_secs(10);

pub fn set_animate(on: bool) {
    ANIMATE.store(on, Relaxed);
}

/// `ms` as it plays: none while Windows' animations are off.
fn played(ms: f32) -> f32 {
    if ANIMATE.load(Relaxed) { ms } else { 0.0 }
}

/// The C# theme's menu opening: its line running along the edge, then its frame coming out of the line.
const LINE_RUNS: Bezier = [0.5, 0.0, 0.2, 1.0];
const FRAME_OPENS: Bezier = [0.3, 0.7, 0.2, 1.0];
/// Two halves pulled apart: they resist, then give.
const PULLS: Bezier = [0.7, 0.0, 0.2, 1.0];
/// Starts and ends at rest: 3x^2 - 2x^3.
pub const SMOOTH: Bezier = [1.0 / 3.0, 0.0, 2.0 / 3.0, 1.0];

/// Where the curve `b` is at `x` of its time, and its slope there.
fn bezier(b: Bezier, x: f32) -> (f32, f32) {
    let at = |p1: f32, p2: f32, s: f32| 3.0 * (1.0 - s) * (1.0 - s) * s * p1 + 3.0 * (1.0 - s) * s * s * p2 + s * s * s;
    let slope = |p1: f32, p2: f32, s: f32| 3.0 * (1.0 - s) * (1.0 - s) * p1 + 6.0 * (1.0 - s) * s * (p2 - p1) + 3.0 * s * s * (1.0 - p2);
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if at(b[0], b[2], mid) < x { lo = mid } else { hi = mid }
    }
    let s = (lo + hi) / 2.0;
    // a curve can leave or reach its end flat in both x and y: its slope there is their ratio just inside
    let d = s.clamp(1e-3, 1.0 - 1e-3);
    (at(b[1], b[3], s), slope(b[1], b[3], d) / slope(b[0], b[2], d).max(1e-6))
}

/// The cubics a curve is run as.
const CURVE_STEPS: u8 = 8;

/// Adds to `a` a move from `v.0` to `v.1` in `t` s from `at` s along the curve `b`. The compositor runs cubics of
/// time and CSS curves are parametric, so it goes in pieces matching the curve's values and slopes at their ends.
fn along(a: &Animation, at: f32, t: f32, v: (f32, f32), b: Bezier) -> Result<()> {
    let (d, h) = (v.1 - v.0, t / f32::from(CURVE_STEPS));
    if d == 0.0 {
        return unsafe { a.AddCubic(at as f64, v.0, 0.0, 0.0, 0.0) };
    }
    for i in 0..CURVE_STEPS {
        let ((y0, s0), (y1, s1)) = (bezier(b, f32::from(i) / f32::from(CURVE_STEPS)), bezier(b, f32::from(i + 1) / f32::from(CURVE_STEPS)));
        let (k, m0, m1) = (d * (y1 - y0) / h, d * s0 / t, d * s1 / t);
        unsafe { a.AddCubic((at + f32::from(i) * h) as f64, v.0 + d * y0, m0, (3.0 * k - m0 * 2.0 - m1) / h, (m0 + m1 - k * 2.0) / (h * h))? };
    }
    Ok(())
}

/// What is left of `all` around `holes`, as rectangles.
fn around(all: D2D_RECT_F, holes: &[(usize, D2D_RECT_F)]) -> Vec<D2D_RECT_F> {
    let mut ys: Vec<f32> = holes.iter().flat_map(|h| [h.1.top, h.1.bottom]).chain([all.top, all.bottom]).map(|y| y.clamp(all.top, all.bottom)).collect();
    ys.sort_by(f32::total_cmp);
    ys.dedup();
    let mut out = Vec::new();
    for y in ys.windows(2) {
        let mut across: Vec<D2D_RECT_F> = holes.iter().map(|h| h.1).filter(|h| h.top <= y[0] && h.bottom >= y[1]).collect();
        across.sort_by(|a, b| a.left.total_cmp(&b.left));
        let mut left = all.left;
        for (from, to) in across.iter().map(|h| (h.left, h.right)).chain([(all.right, all.right)]) {
            if from > left {
                out.push(D2D_RECT_F { left, top: y[0], right: from, bottom: y[1] });
            }
            left = left.max(to);
        }
    }
    out
}

/// The opacity of copy `i` of a picture laid `n` + 1 times, the last on top, for all to count the same when `blurred` is 1
/// and the first alone at 0, the whole staying as opaque as the picture: `solid`.
fn part_of(i: usize, n: usize, blurred: f32, solid: f32) -> f32 {
    let (each, over) = (blurred / (n + 1) as f32, (n - i) as f32);
    let own = if i == 0 { 1.0 - each * n as f32 } else { each };
    own / (1.0 - solid * each * over).max(f32::EPSILON)
}

/// One window's content: a DirectComposition surface the size of the window, or a layer over another surface.
pub struct Surface {
    surface: Rc<Canvas>,
    visual: Visual,
    _target: Option<IDCompositionTarget>,
    /// Set on the visual the first time it fades: an effect costs a composition pass, so plain surfaces have none.
    effect: std::cell::OnceCell<Effect>,
    /// The red lines a menu opens with, over the content, each made the first time an opening needs it.
    lines: [std::cell::OnceCell<(Box<Surface>, Effect)>; LINES],
    /// The visual a menu's rows come in on, made the first time.
    rows: std::cell::OnceCell<Visual>,
    /// What `sketch`, `defocus` and `pieces` put over it all.
    sketch: std::cell::OnceCell<Visual>,
    /// Its texts are noted for the glitch to find.
    pub noted: Cell<bool>,
    /// Where its popup stands in it, which way it opened and its scale.
    pub opened: Cell<Option<(D2D_RECT_F, Unfold, f32)>>,
    pub w: u32,
    pub h: u32,
}

impl Drop for Surface {
    /// The texts drawn on it go with it: their layouts, 16 KB each at least, would stay for good.
    fn drop(&mut self) {
        self.forget_texts();
    }
}

impl Surface {
    fn forget_texts(&self) {
        let id = self.visual.raw.as_raw() as usize;
        let _ = SEEN.try_with(|s| s.borrow_mut().retain(|_, t| t.layer != id));
    }

    /// The popup showing on it now stands at `r`.
    pub fn stands(&self, r: D2D_RECT_F) {
        self.opened.set(self.opened.get().map(|(_, way, scale)| (r, way, scale)));
    }
}

/// A motion going round forever: cubic pieces `(from s, [value, per s, per s², per s³])` along one lap of `period` s,
/// the first from 0.
pub struct Lap {
    pub pieces: Vec<(f32, [f32; 4])>,
    pub period: f32,
}

impl Lap {
    /// Its value `t` s after a lap started.
    pub fn at(&self, t: f32) -> f32 {
        let p = t.rem_euclid(self.period);
        let (from, [a, b, c, d]) = self.pieces.iter().rev().find(|(from, _)| *from <= p).copied().unwrap_or((0.0, [0.0; 4]));
        let u = p - from;
        a + u * (b + u * (c + u * d))
    }

    /// The pieces from `phase` s into a lap: the rest of that lap, then a whole one, which the compositor repeats from
    /// the time returned with them.
    fn from_phase(&self, phase: f32) -> (Vec<(f32, [f32; 4])>, f32) {
        let (period, phase) = (self.period, phase.rem_euclid(self.period));
        let ends = self.pieces.iter().skip(1).map(|p| p.0).chain([period]);
        let mut out = Vec::with_capacity(2 * self.pieces.len());
        for (&(from, [a, b, c, d]), _) in self.pieces.iter().zip(ends).filter(|(_, end)| *end > phase) {
            if from >= phase {
                out.push((from - phase, [a, b, c, d]));
            } else {
                // the same cubic, from `u` into it
                let u = phase - from;
                out.push((0.0, [a + u * (b + u * (c + u * d)), b + u * (2.0 * c + 3.0 * d * u), c + 3.0 * d * u, d]));
            }
        }
        out.extend(self.pieces.iter().map(|&(from, k)| (period - phase + from, k)));
        (out, 2.0 * period - phase)
    }
}

/// A picture going round sideways forever in a box over a layer, run by the compositor: its process never wakes for
/// it.
pub struct Slide<'a> {
    pub picture: &'a ID2D1Bitmap1,
    pub alpha: f32,
    /// The layer's pixels it shows in.
    pub clip: D2D_RECT_F,
    /// From its own space to the layer's.
    pub at: Matrix3x2,
    /// The top left of each copy of it with the motion at 0, in its own space.
    pub copies: Vec<(f32, f32)>,
    /// Its move sideways, starting `phase` s into a lap.
    pub lap: Lap,
    pub phase: f32,
}

/// A part of a surface shown again over it, out of its place.
pub struct Strip {
    pub at: D2D_RECT_F,
    /// How far across and down, from each moment on, in ms and pixels.
    pub keys: Vec<(f32, f32, f32)>,
    pub alpha: f32,
}

/// A bar on its way from one length to another: two pictures of the same place, the bar empty and lit, each shown on
/// its side of where the bar ends and mixed in the pixel it ends in.
pub struct Fill<'a> {
    pub empty: &'a Surface,
    pub lit: &'a Surface,
    /// Where the bar's end goes, on whole pixels, and its way: up from the bottom, or across from the left.
    pub at: D2D_RECT_F,
    pub up: bool,
    /// Where the bar starts and ends when full: its first and last pixels may be its own only in part.
    pub whole: (f32, f32),
    /// Where it ends at each moment, in seconds and pixels, steady between two.
    pub keys: Vec<(f32, f32)>,
}

/// The way of `keys` pixel by pixel: from each moment on, the whole pixel the end is in, how far into the part of it the
/// bar takes, `whole` long, and how fast it goes on, in shares and shares per second.
fn pixels(keys: &[(f32, f32)], whole: (f32, f32)) -> Vec<(f32, f32, f32, f32)> {
    let mut out: Vec<(f32, f32, f32, f32)> = Vec::new();
    let mut put = |(t, pixel, x, speed): (f32, f32, f32, f32)| {
        let (from, to) = (pixel.max(whole.0), (pixel + 1.0).min(whole.1));
        let p = if to - from > 1e-3 { (t, pixel, (x - from) / (to - from), speed / (to - from)) } else { (t, pixel, 0.0, 0.0) };
        // the compositor takes one piece per moment
        if out.last().is_some_and(|l| p.0 - l.0 < 1e-5) {
            out.pop();
        }
        out.push(p);
    };
    for k in keys.windows(2) {
        let ((t0, x0), (t1, x1)) = (k[0], k[1]);
        let speed = (x1 - x0) / (t1 - t0).max(1e-5);
        let (mut t, mut x) = (t0, x0);
        loop {
            let pixel = if speed < 0.0 { x.ceil() - 1.0 } else { x.floor() };
            put((t, pixel, x, speed));
            let next = if speed < 0.0 { pixel } else { pixel + 1.0 };
            if speed == 0.0 || (next - x1) * speed.signum() >= 0.0 {
                break;
            }
            (t, x) = (t0 + (next - x0) / speed, next);
        }
    }
    if let Some(&(t, x)) = keys.last() {
        put((t, x.floor(), x, 0.0));
    }
    out
}

/// How long the interface thread may go without answering while the graphics device is made; Windows allows 5 s.
const ANSWER_MS: u32 = 1000;

/// Slides over a layer, taken off together.
pub struct Slides(Visual);

impl Gpu {
    /// `fonts`: a folder whose .ttf/.otf files are used before the system's fonts.
    pub fn new(fonts: Option<&Path>, accent: u32, cut: f32) -> Result<Self> {
        unsafe {
            let dxgi: IDXGIDevice3 = device()?.cast()?;
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dc: Dc = factory.CreateDevice(&dxgi)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?.cast()?;
            let dcomp = Compositor::new(&dxgi, &dc)?;
            let Fonts { write, fonts } = read_fonts(fonts)?;
            Ok(Self { factory, dc, write, fonts, dcomp, dxgi, accent: Cell::new(accent), cut: Cell::new(cut), made: Cell::new(None), sketches: Default::default() })
        }
    }

    /// A new look: the accent menus unfold from and the chamfers' depth, for what is drawn from now on.
    pub fn set_look(&self, accent: u32, cut: f32) {
        self.accent.set(accent);
        self.cut.set(cut);
    }

    /// A surface on a visual of its own, which shows nothing until given it as content.
    fn bare(&self, w: u32, h: u32, sparse: bool) -> Result<Surface> {
        let visual = unsafe { self.dcomp.CreateVisual()? };
        let surface = self.dcomp.canvas(w, h, sparse)?;
        Ok(Surface { surface, visual, _target: None, effect: Default::default(), lines: Default::default(), rows: Default::default(), sketch: Default::default(), noted: Default::default(), opened: Default::default(), w, h })
    }

    pub fn surface(&self, hwnd: HWND, w: u32, h: u32) -> Result<Surface> {
        let mut s = self.bare(w, h, false)?;
        unsafe {
            s.visual.SetContent(Some(&s.surface))?;
            s._target = Some(self.dcomp.root(hwnd, &s.visual)?);
        }
        Ok(s)
    }

    /// A layer over `parent`'s content, right under `under`; `None` is for a parent's first layer, as the place it
    /// takes among others then is DirectComposition's. `sparse`: only the parts drawn take memory (a virtual
    /// surface); draw it with `frame_in` only.
    pub fn layer(&self, parent: &Surface, w: u32, h: u32, sparse: bool, under: Option<&Surface>) -> Result<Surface> {
        let s = self.bare(w, h, sparse)?;
        unsafe {
            s.visual.SetContent(Some(&s.surface))?;
            match under {
                Some(u) => parent.visual.AddVisual(&s.visual, false, Some(&u.visual))?,
                None => parent.visual.AddVisual(&s.visual, true, None)?,
            }
        }
        Ok(s)
    }

    /// Takes a layer off its parent; its memory goes with it, what the driver keeps of it at the next `settle`.
    pub fn drop_layer(&self, parent: &Surface, layer: Surface) -> Result<()> {
        MADE.store(true, Relaxed);
        unsafe {
            parent.visual.RemoveVisual(&layer.visual)?;
            self.dcomp.Commit()
        }
    }

    /// A value held at `from` for `delay` ms, then going to `to` in `ms` along `curve`, run by the compositor; `then`:
    /// a value it jumps to that many ms later.
    fn ease(&self, from: f32, to: f32, ms: f32, delay: f32, then: Option<(f32, f32)>, curve: Bezier) -> Result<Animation> {
        let (t, wait) = ((played(ms) / 1000.0).max(0.001), played(delay).max(0.0) / 1000.0);
        unsafe {
            let a = self.dcomp.CreateAnimation()?;
            if wait > 0.0 {
                a.AddCubic(0.0, from, 0.0, 0.0, 0.0)?;
            }
            along(&a, wait, t, (from, to), curve)?;
            match then {
                Some((after, value)) => {
                    a.AddCubic((wait + t) as f64, to, 0.0, 0.0, 0.0)?;
                    a.End((wait + t + (after / 1000.0).max(0.001)) as f64, value)?;
                }
                None => a.End((wait + t) as f64, to)?,
            }
            Ok(a)
        }
    }

    /// The surface's opacity effect, made the first time: an effect costs a composition pass.
    fn effect<'a>(&self, s: &'a Surface) -> Result<&'a Effect> {
        if let Some(e) = s.effect.get() {
            return Ok(e);
        }
        let e = unsafe { self.dcomp.CreateEffectGroup()? };
        unsafe { s.visual.SetEffect(&e)? };
        Ok(s.effect.get_or_init(|| e))
    }

    /// Fades the surface from `from` to `to` opacity, after `delay` ms: out of sight it leaves, otherwise it arrives.
    /// With Windows' animations off a fade to nothing still runs, in a fade-out step at most: a surface gone in one
    /// frame reads as a glitch.
    pub fn fade(&self, s: &Surface, from: f32, to: f32, ms: f32, delay: f32) -> Result<()> {
        let a = if to == 0.0 && ms > 0.0 && !ANIMATE.load(Relaxed) {
            let (a, t) = (unsafe { self.dcomp.CreateAnimation()? }, ms.min(winrust_common::theme::global().get(winrust_common::theme::Tok::Gone)) / 1000.0);
            along(&a, 0.0, t, (from, to), LEAVE)?;
            unsafe { a.End(t as f64, to)? };
            a
        } else {
            self.ease(from, to, ms, delay, None, if to == 0.0 { LEAVE } else { ARRIVE })?
        };
        unsafe {
            self.effect(s)?.SetOpacity(&a)?;
            self.dcomp.Commit()
        }
    }

    /// The surface's opacity held at each `(ms, value)` key in turn from `delay` ms on, at the first key's before: a
    /// neon tube striking, run by the compositor. Keys start at 0 ms and go up.
    pub fn flicker(&self, s: &Surface, keys: &[(f32, f32)], delay: f32) -> Result<()> {
        let Some(&(_, first)) = keys.first() else { return Ok(()) };
        if !ANIMATE.load(Relaxed) {
            let last = keys[keys.len() - 1].1;
            return self.fade(s, last, last, 0.0, 0.0);
        }
        let at = |ms: f32| ((delay + ms) / 1000.0) as f64;
        unsafe {
            let a = self.dcomp.CreateAnimation()?;
            a.AddCubic(0.0, first, 0.0, 0.0, 0.0)?;
            for &(ms, value) in keys.iter().skip(usize::from(delay <= 0.0)) {
                a.AddCubic(at(ms), value, 0.0, 0.0, 0.0)?;
            }
            let (ms, value) = keys[keys.len() - 1];
            a.End(at(ms) + 0.001, value)?;
            self.effect(s)?.SetOpacity(&a)?;
            self.dcomp.Commit()
        }
    }

    /// The surface's opacity going through each `(ms, value)` key in turn, arriving into each like keyframes, run by
    /// the compositor. Keys start at 0 ms and go up.
    pub fn glide(&self, s: &Surface, keys: &[(f32, f32)]) -> Result<()> {
        let Some(&(end, last)) = keys.last() else { return Ok(()) };
        if !ANIMATE.load(Relaxed) {
            return self.fade(s, last, last, 0.0, 0.0);
        }
        unsafe {
            let a = self.dcomp.CreateAnimation()?;
            for k in keys.windows(2) {
                let ((t0, v0), (t1, v1)) = (k[0], k[1]);
                along(&a, t0 / 1000.0, ((t1 - t0) / 1000.0).max(0.001), (v0, v1), ARRIVE)?;
            }
            a.End((end / 1000.0) as f64, last)?;
            self.effect(s)?.SetOpacity(&a)?;
            self.dcomp.Commit()
        }
    }

    /// Moves the surface in from `dx`, `dy` pixels away to its place, after `delay` ms.
    pub fn slide(&self, s: &Surface, dx: f32, dy: f32, ms: f32, delay: f32) -> Result<()> {
        unsafe {
            if dx != 0.0 {
                s.visual.SetOffsetX(&self.ease(dx, 0.0, ms, delay, None, ARRIVE)?)?;
            }
            if dy != 0.0 {
                s.visual.SetOffsetY(&self.ease(dy, 0.0, ms, delay, None, ARRIVE)?)?;
            }
            self.dcomp.Commit()
        }
    }

    /// Moves the surface's content from `from` to `to`, offsets in pixels: arriving, or leaving and put back at its
    /// place once out of sight.
    pub fn shift(&self, s: &Surface, from: (f32, f32), to: (f32, f32), ms: f32, leave: bool) -> Result<()> {
        let (then, curve) = if leave { (Some((PUT_BACK_MS, 0.0)), LEAVE) } else { (None, ARRIVE) };
        unsafe {
            s.visual.SetOffsetX(&self.ease(from.0, to.0, ms, 0.0, then, curve)?)?;
            s.visual.SetOffsetY(&self.ease(from.1, to.1, ms, 0.0, then, curve)?)?;
            self.dcomp.Commit()
        }
    }

    /// The surface's content back at its place at once.
    pub fn rest(&self, s: &Surface) -> Result<()> {
        unsafe {
            s.visual.SetOffsetX2(0.0)?;
            s.visual.SetOffsetY2(0.0)?;
            self.dcomp.Commit()
        }
    }

    /// A popup coming up: it fades in while it rises the last `dy` pixels.
    pub fn rise(&self, s: &Surface, dy: f32, ms: f32) -> Result<()> {
        self.slide(s, 0.0, dy, ms, 0.0)?;
        self.fade(s, 0.0, 1.0, ms, 0.0)
    }

    /// Opens a menu as `opening` says, out of the edge `way` names: a line runs along that edge from the point
    /// nearest what opened it and the menu unfolds to the other edge behind a lit front; or the line stands up in its
    /// middle and its halves pull it open to both sides; or the line goes round the menu, still empty.
    pub fn unfold(&self, s: &Surface, r: D2D_RECT_F, ms: f32, way: Unfold, opening: Opening) -> Result<()> {
        let d = dims();
        let (sideways, from, near, far) = match way {
            Unfold::Up { from } => (false, from, r.bottom, r.top),
            Unfold::Down { from } => (false, from, r.top, r.bottom),
            Unfold::Right { from } => (true, from, r.left, r.right),
            Unfold::Left { from } => (true, from, r.right, r.left),
        };
        let toward = (near - far).signum();
        if opening == Opening::Fade || !ANIMATE.load(Relaxed) {
            unsafe { s.visual.SetClip2(&D2D_RECT_F { left: -OPEN, top: -OPEN, right: OPEN, bottom: OPEN })? };
            let off = toward * d.fade;
            self.slide(s, if sideways { off } else { 0.0 }, if sideways { 0.0 } else { off }, ms, 0.0)?;
            self.fade(s, 0.0, 1.0, ms * d.surfaces, 0.0)?;
            if !ANIMATE.load(Relaxed) {
                return Ok(());
            }
        }
        let t = ms / 1000.0;
        // the ends of the edge, and where the line starts on it
        let (lo, hi) = if sideways { (r.top, r.bottom) } else { (r.left, r.right) };
        let from = from.clamp(lo, hi);
        let edge = Frame { sideways, near, far, lo, hi };
        if opening == Opening::Fade {
            // a light crosses the panel as it surfaces, with its glow on both sides
            let (start, long) = (self.legs(lo, &[(t, lo, SMOOTH)], lo)?, self.legs(hi - lo, &[(t, hi - lo, SMOOTH)], hi - lo)?);
            for (i, &(deep, light)) in d.reads.iter().enumerate().take(s.lines.len()) {
                let at = |v: f32| v - deep / 2.0;
                let front = self.legs(at(near), &[(t, at(far), SMOOTH)], at(far))?;
                let shown = self.legs(light, &[(t * d.surfaces, light, SMOOTH), (t * (1.0 - d.surfaces), 0.0, SMOOTH)], 0.0)?;
                self.place_line(s, i, edge.turned([&start, &front, &long, &self.legs(deep, &[(t, deep, SMOOTH)], deep)?]), &shown)?;
            }
            return unsafe { self.dcomp.Commit() };
        }
        if opening == Opening::Wipe {
            // a blind let down from across, onto what opened it
            let front = self.legs(far, &[(t, near, ARRIVE)], near + toward * OPEN)?;
            let blind = Frame { sideways, near: far, far: near, lo, hi };
            self.clip_to(s, &blind, &self.legs(lo, &[(t, lo, SMOOTH)], -OPEN)?, &self.legs(hi, &[(t, hi, SMOOTH)], OPEN)?, &front)?;
            unsafe { self.accent_line(s, 0)?.1.SetOpacity(&self.ease(d.wipe, 0.0, ms, 0.0, None, ARRIVE)?)? };
            return unsafe { self.dcomp.Commit() };
        }
        if opening == Opening::Split {
            return self.split(s, r, t);
        }
        if opening == Opening::Outline {
            return self.trace(s, &edge, from, t);
        }
        let (t1, t2) = (t * d.runs, t * (1.0 - d.runs));
        let along = |to: f32, after: f32| self.legs(from, &[(t1, to, LINE_RUNS), (t2, to, SMOOTH)], after);
        let first = near - toward * d.line;
        let front = |after: f32| self.legs(first, &[(t1, first, SMOOTH), (t2, far, FRAME_OPENS)], after);
        self.clip_to(s, &edge, &along(lo, -OPEN)?, &along(hi, OPEN)?, &front(far - toward * OPEN)?)?;
        let still = |v: f32| self.legs(v, &[(t, v, SMOOTH)], v);
        let (start, long) = (along(lo, lo)?, self.legs(0.0, &[(t1, hi - lo, LINE_RUNS), (t2, hi - lo, SMOOTH)], hi - lo)?);
        let cool = self.legs(1.0, &[(t1, 1.0, SMOOTH), (t2, 0.0, ARRIVE)], 0.0)?;
        let lead = self.legs(1.0, &[(t1 + t2 * d.front, 1.0, SMOOTH), (t2 * (1.0 - d.front), 0.0, SMOOTH)], 0.0)?;
        let (thin, deep) = (still(d.outline)?, self.legs(d.line, &[(t1, d.line, SMOOTH), (t2, (far - near).abs(), FRAME_OPENS)], (far - near).abs())?);
        // what the front carries starts at it, or ends at it when it goes up or left
        let at = |size: f32| if toward < 0.0 { self.legs(first - size, &[(t1, first - size, SMOOTH), (t2, far - size, FRAME_OPENS)], far - size) } else { front(far) };
        let sides = if toward < 0.0 { still(near)? } else { front(far)? };
        self.place_line(s, 0, edge.turned([&start, &still(near.min(near - toward * d.outline))?, &long, &thin]), &cool)?;
        self.place_line(s, 1, edge.turned([&start, &at(d.line)?, &long, &still(d.line)?]), &lead)?;
        self.place_line(s, 2, edge.turned([&start, &sides, &thin, &deep]), &cool)?;
        self.place_line(s, 3, edge.turned([&self.legs(from, &[(t1, hi - d.outline, LINE_RUNS)], hi - d.outline)?, &sides, &thin, &deep]), &cool)?;
        unsafe { self.dcomp.Commit() }
    }

    /// The menu `r` pulled open from its middle in `t` s by the two halves of a line standing there.
    fn split(&self, s: &Surface, r: D2D_RECT_F, t: f32) -> Result<()> {
        let d = dims();
        let (t1, t2) = (t * d.stands, t * (1.0 - d.stands));
        let (mid, cy, w, h) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0, r.right - r.left, r.bottom - r.top);
        let half = d.halves / 2.0;
        let stands = |to: f32, after: f32| self.legs(cy, &[(t1, to, ARRIVE), (t2, to, SMOOTH)], after);
        let pulls = |from: f32, to: f32, after: f32| self.legs(from, &[(t1, from, SMOOTH), (t2, to, PULLS)], after);
        let edge = Frame { sideways: true, near: r.left, far: r.right, lo: r.top, hi: r.bottom };
        unsafe {
            let clip = self.dcomp.CreateRectangleClip()?;
            clip.SetLeft(&pulls(mid - half, r.left, -OPEN)?)?;
            clip.SetRight(&pulls(mid + half, r.right, OPEN)?)?;
            clip.SetTop(&stands(edge.lo, -OPEN)?)?;
            clip.SetBottom(&stands(edge.hi, OPEN)?)?;
            s.visual.SetClip(&clip)?;
        }
        let still = |v: f32| self.legs(v, &[(t, v, SMOOTH)], v);
        let (top, tall, thick, thin) = (stands(r.top, r.top)?, self.legs(0.0, &[(t1, h, ARRIVE)], h)?, still(d.halves)?, still(d.outline)?);
        // the halves hold their light to the very end, then let it go
        let melt = self.legs(1.0, &[(t, 1.0, SMOOTH), (t * d.melts, 0.0, ARRIVE)], 0.0)?;
        let cool = self.legs(0.0, &[(t1, 0.0, SMOOTH), (t2 * 0.5, 1.0, SMOOTH), (t2, 0.0, SMOOTH)], 0.0)?;
        let (left, across) = (pulls(mid - half, r.left, r.left)?, pulls(d.halves, w, w)?);
        self.place_line(s, 0, [&left, &top, &thick, &tall], &melt)?;
        self.place_line(s, 1, [&pulls(mid - half, r.right - d.halves, r.right - d.halves)?, &top, &thick, &tall], &melt)?;
        self.place_line(s, 2, [&left, &still(r.top)?, &across, &thin], &cool)?;
        self.place_line(s, 3, [&left, &still(r.bottom - d.outline)?, &across, &thin], &cool)?;
        unsafe { self.dcomp.Commit() }
    }

    /// A line going round the menu from `from` on its edge, in shares of `t` s: the menu fills up with it, then the line
    /// closes and cools.
    fn trace(&self, s: &Surface, e: &Frame, from: f32, t: f32) -> Result<()> {
        let d = dims();
        let (a, b, c) = (t * d.traced.0, t * d.traced.1, t * d.traced.2);
        let toward = (e.near - e.far).signum();
        let still = |v: f32| self.legs(v, &[(t, v, SMOOTH)], v);
        let along = |to: f32, after: f32| self.legs(from, &[(a, to, LINE_RUNS), (b, to, SMOOTH)], after);
        let first = e.near - toward * d.line;
        let front = self.legs(first, &[(a, first, SMOOTH), (b, e.far, SMOOTH)], e.far - toward * OPEN)?;
        self.clip_to(s, e, &along(e.lo, -OPEN)?, &along(e.hi, OPEN)?, &front)?;
        let cool = self.legs(1.0, &[(a + b + c, 1.0, SMOOTH), (t - a - b - c, 0.0, SMOOTH)], 0.0)?;
        let (long, deep, mid) = (e.hi - e.lo, (e.far - e.near).abs(), (e.lo + e.hi) / 2.0);
        let thick = self.legs(d.line, &[(a, d.line, SMOOTH), (b, d.outline * 2.0, SMOOTH)], d.outline * 2.0)?;
        let pen = d.outline * 2.0;
        let sides = if toward < 0.0 { still(e.near)? } else { self.legs(e.near, &[(a, e.near, SMOOTH), (b, e.far, SMOOTH)], e.far)? };
        let grown = self.legs(0.0, &[(a, 0.0, SMOOTH), (b, deep, SMOOTH)], deep)?;
        let closes = self.legs(0.0, &[(a + b, 0.0, SMOOTH), (c, long / 2.0, ARRIVE)], long / 2.0)?;
        let top = still(if toward < 0.0 { e.far - pen } else { e.far })?;
        self.place_line(s, 0, e.turned([&along(e.lo, e.lo)?, &still(if toward < 0.0 { e.near } else { e.near - pen })?, &self.legs(0.0, &[(a, long, LINE_RUNS)], long)?, &thick]), &cool)?;
        self.place_line(s, 1, e.turned([&still(e.lo)?, &sides, &still(pen)?, &grown]), &cool)?;
        self.place_line(s, 2, e.turned([&still(e.hi - pen)?, &sides, &still(pen)?, &grown]), &cool)?;
        self.place_line(s, 3, e.turned([&still(e.lo)?, &top, &closes, &still(pen)?]), &cool)?;
        self.place_line(s, 4, e.turned([&self.legs(e.hi, &[(a + b, e.hi, SMOOTH), (c, mid, ARRIVE)], mid)?, &top, &closes, &still(pen)?]), &cool)?;
        unsafe { self.dcomp.Commit() }
    }

    /// Shows of `s` what lies between `lo` and `hi` along the edge `e`, and between that edge and `front`.
    fn clip_to(&self, s: &Surface, e: &Frame, lo: &Animation, hi: &Animation, front: &Animation) -> Result<()> {
        let back = self.legs(e.near, &[(0.0, e.near, SMOOTH)], e.near)?;
        let (low, high) = if e.far > e.near { (&back, front) } else { (front, &back) };
        unsafe {
            let clip = self.dcomp.CreateRectangleClip()?;
            let (left, top, right, bottom) = if e.sideways { (low, lo, high, hi) } else { (lo, low, hi, high) };
            clip.SetLeft(left)?;
            clip.SetTop(top)?;
            clip.SetRight(right)?;
            clip.SetBottom(bottom)?;
            s.visual.SetClip(&clip)
        }
    }

    /// Puts accent layer `i` at `[x, y, width, height]` as they run, its opacity `shown`.
    fn place_line(&self, s: &Surface, i: usize, [x, y, w, h]: [&Animation; 4], shown: &Animation) -> Result<()> {
        let (line, effect) = self.accent_line(s, i)?;
        unsafe {
            let place = self.dcomp.CreateMatrixTransform()?;
            place.SetMatrixElement(0, 0, w)?;
            place.SetMatrixElement(1, 1, h)?;
            place.SetMatrixElement(2, 0, x)?;
            place.SetMatrixElement(2, 1, y)?;
            line.visual.SetTransform(&place)?;
            effect.SetOpacity(shown)
        }
    }

    /// Draws `strokes` over `s`'s content in `ms`, each a pixel of its colour set where it goes: nothing is left of the
    /// ones before.
    pub fn sketch(&self, s: &Surface, strokes: &[Stroke], ms: f32) -> Result<()> {
        let all = self.sketched(s, ms)?;
        unsafe {
            all.RemoveAllVisuals()?;
            if ms >= LEAST_MS && ANIMATE.load(Relaxed) {
                let mut inks = Inks::new();
                for k in strokes {
                    let dot = self.dcomp.CreateVisual()?;
                    let (w, h) = self.inked(&dot, &k.ink, &mut inks)?;
                    dot.SetTransform2(&(Matrix3x2::scale(1.0 / w, 1.0 / h) * k.at))?;
                    let shown = self.dcomp.CreateEffectGroup()?;
                    if k.drift == (0.0, 0.0) {
                        let a = self.dcomp.CreateAnimation()?;
                        for &(p, v) in k.keys {
                            a.AddCubic((p * ms / 1000.0) as f64, v, 0.0, 0.0, 0.0)?;
                        }
                        a.End((ms / 1000.0) as f64, k.keys.last().map_or(0.0, |k| k.1))?;
                        shown.SetOpacity(&a)?;
                    } else {
                        let t = ms / 1000.0;
                        dot.SetOffsetX(&self.legs(k.drift.0, &[(t, 0.0, ARRIVE)], 0.0)?)?;
                        dot.SetOffsetY(&self.legs(k.drift.1, &[(t, 0.0, ARRIVE)], 0.0)?)?;
                        shown.SetOpacity(&self.legs(k.keys.first().map_or(0.0, |k| k.1), &[(t, 0.0, SMOOTH)], 0.0)?)?;
                    }
                    dot.SetEffect(&shown)?;
                    all.AddVisual(&dot, false, None)?;
                }
            }
            self.dcomp.Commit()
        }
    }

    /// `s`'s own content out of focus, coming into it in `ms`: copies of it spread on a disc and larger and larger about
    /// the middle of `r`, which is the first to be sharp, closing on it. They show in place of the content, together as
    /// opaque as it is: `solid`. Call it after `sketch`, which clears them.
    pub fn defocus(&self, s: &Surface, r: D2D_RECT_F, solid: f32, scale: f32, ms: f32) -> Result<()> {
        if !ANIMATE.load(Relaxed) {
            return Ok(());
        }
        let (d, all, t) = (dims(), self.sketched(s, ms)?, ms / 1000.0);
        let (n, spread, turn, larger) = d.blur;
        let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        unsafe {
            if let Some(k) = self.sketches.borrow_mut().iter_mut().find(|k| k.all.raw == all.raw) {
                k.picture = Some(s.surface.clone());
            }
            s.visual.SetContent(None)?;
            for i in (0..=n).rev() {
                let copy = self.dcomp.CreateVisual()?;
                copy.SetContent(Some(&s.surface))?;
                copy.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
                let place = self.dcomp.CreateMatrixTransform()?;
                let run = |from: f32, to: f32| self.legs(from, &[(t, to, ARRIVE)], to);
                // as many copies to each part of the disc
                let out = (i as f32 / n as f32).sqrt();
                let (far, k, (sin, cos)) = (out * spread * scale, 1.0 + larger * (i as f32 / n as f32 - 0.5), (i as f32 * turn).sin_cos());
                let size = run(k, 1.0)?;
                place.SetMatrixElement(0, 0, &size)?;
                place.SetMatrixElement(1, 1, &size)?;
                place.SetMatrixElement(2, 0, &run(cx * (1.0 - k) + far * cos, 0.0)?)?;
                place.SetMatrixElement(2, 1, &run(cy * (1.0 - k) + far * sin, 0.0)?)?;
                copy.SetTransform(&place)?;
                let shown = self.dcomp.CreateEffectGroup()?;
                let part = |blurred: f32| part_of(i, n, blurred, solid);
                let mut keys = vec![(0.0, part(d.blurred[0].1))];
                for k in d.blurred.windows(2).filter(|k| k[0].1 != k[1].1) {
                    keys.extend((0..=CURVE_STEPS).map(|j| f32::from(j) / f32::from(CURVE_STEPS)).map(|q| (k[0].0 + (k[1].0 - k[0].0) * q, part(k[0].1 + (k[1].1 - k[0].1) * motion::ease(SMOOTH, q)))));
                }
                shown.SetOpacity(&self.ramp(&keys, t)?)?;
                copy.SetEffect(&shown)?;
                // under those before it
                all.AddVisual(&copy, true, None)?;
            }
            self.dcomp.Commit()
        }
    }

    /// `s` as `pieces` for `ms`, the first under the others, in place of its content, which shows whole again `then` ms
    /// after the end.
    pub fn pieces(&self, s: &Surface, pieces: &[Piece], ms: f32, then: f32) -> Result<()> {
        if ms < LEAST_MS {
            return self.let_go(s);
        }
        self.let_go(s)?;
        let all = self.sketched(s, ms + then)?;
        // it comes back even if what follows fails
        if let Some(k) = self.sketches.borrow_mut().iter_mut().find(|k| k.all.raw == all.raw) {
            k.picture = Some(s.surface.clone());
        }
        let t = ms / 1000.0;
        unsafe {
            all.RemoveAllVisuals()?;
            s.visual.SetContent(None)?;
            let mut inks = Inks::new();
            for p in pieces {
                let Some(first) = p.poses.first() else { continue };
                let v = self.dcomp.CreateVisual()?;
                // its value at each pose: still when they are all the same
                let run = |of: &dyn Fn(&Pose) -> f32| -> Result<Option<Animation>> {
                    if p.poses.iter().all(|q| of(q) == of(first)) {
                        return Ok(None);
                    }
                    let a = self.dcomp.CreateAnimation()?;
                    if first.at > 0.0 {
                        a.AddCubic(0.0, of(first), 0.0, 0.0, 0.0)?;
                    }
                    // two poses at one moment, or nearly: it jumps
                    for k in p.poses.windows(2).filter(|k| (k[1].at - k[0].at) * t >= 0.001) {
                        match p.curve {
                            Some(curve) => along(&a, k[0].at * t, (k[1].at - k[0].at) * t, (of(&k[0]), of(&k[1])), curve)?,
                            None => a.AddCubic((k[0].at * t) as f64, of(&k[0]), 0.0, 0.0, 0.0)?,
                        }
                    }
                    let last = p.poses.last().unwrap_or(first);
                    a.End((last.at * t) as f64 + 0.001, of(last))?;
                    Ok(Some(a))
                };
                let b = p.band;
                let side = |edge: f32, about: f32, k: f32| about + (edge - about) * k;
                // the scale and the place of the picture, or of an ink stretched over the band
                let ((fw, fh), (ox, oy)) = match &p.ink {
                    Some(ink) => {
                        let (w, h) = self.inked(&v, ink, &mut inks)?;
                        (((b.right - b.left) / w, (b.bottom - b.top) / h), (b.left, b.top))
                    }
                    None => ((1.0, 1.0), (0.0, 0.0)),
                };
                let scaled = |q: &Pose| if p.crop { (1.0, 1.0) } else { q.size };
                let of: [&dyn Fn(&Pose) -> f32; 4] = [
                    &|q| fw * scaled(q).0,
                    &|q| fh * scaled(q).1,
                    &|q| q.by.0 + side(ox, p.about.0, scaled(q).0),
                    &|q| q.by.1 + side(oy, p.about.1, scaled(q).1),
                ];
                let place = self.dcomp.CreateMatrixTransform()?;
                let [w, h, x, y] = of.map(|f| f(first));
                place.SetMatrix(&Matrix3x2 { M11: w, M12: 0.0, M21: 0.0, M22: h, M31: x, M32: y })?;
                for (f, (row, column)) in of.iter().zip([(0, 0), (1, 1), (2, 0), (2, 1)]) {
                    if let Some(a) = run(f)? {
                        place.SetMatrixElement(row, column, &a)?;
                    }
                }
                v.SetTransform(&place)?;
                if p.ink.is_none() {
                    v.SetContent(Some(&s.surface))?;
                    let clip = self.dcomp.CreateRectangleClip()?;
                    let sides = |q: &Pose| {
                        let (w, h) = if p.crop { q.size } else { (1.0, 1.0) };
                        (side(b.left, p.about.0, w), side(b.top, p.about.1, h), side(b.right, p.about.0, w), side(b.bottom, p.about.1, h))
                    };
                    let (left, top, right, bottom) = sides(first);
                    match run(&|q| sides(q).0)? {
                        Some(a) => clip.SetLeft(&a)?,
                        None => clip.SetLeft2(left)?,
                    }
                    match run(&|q| sides(q).1)? {
                        Some(a) => clip.SetTop(&a)?,
                        None => clip.SetTop2(top)?,
                    }
                    match run(&|q| sides(q).2)? {
                        Some(a) => clip.SetRight(&a)?,
                        None => clip.SetRight2(right)?,
                    }
                    match run(&|q| sides(q).3)? {
                        Some(a) => clip.SetBottom(&a)?,
                        None => clip.SetBottom2(bottom)?,
                    }
                    v.SetClip(&clip)?;
                }
                let shown = self.dcomp.CreateEffectGroup()?;
                match run(&|q| q.show)? {
                    Some(a) => shown.SetOpacity(&a)?,
                    None => shown.SetOpacity2(first.show)?,
                }
                v.SetEffect(&shown)?;
                all.AddVisual(&v, false, None)?;
            }
            self.dcomp.Commit()
        }
    }

    /// A picture `w` by `h` pixels for pieces and strokes to show.
    pub fn drawing(&self, w: f32, h: f32, draw: impl FnOnce(&Dc) -> Result<()>) -> Result<Drawing> {
        let (w, h) = (w.ceil().max(1.0), h.ceil().max(1.0));
        let canvas = self.dcomp.canvas(w as u32, h as u32, false)?;
        self.draw_on(&canvas, RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 }, |_| draw(&self.dc))?;
        Ok(Drawing { canvas, w, h })
    }

    /// `v` shows `ink`: its size in pixels.
    fn inked(&self, v: &Visual, ink: &Ink, inks: &mut Inks) -> Result<(f32, f32)> {
        let (canvas, size) = match ink {
            Ink::Drawn(d) => (d.canvas.clone(), (d.w, d.h)),
            Ink::Colour(c) => {
                let made = inks.iter().find(|i| i.0 == *c).map(|i| i.1.clone());
                let canvas = made.map_or_else(|| self.ink(*c).inspect(|i| inks.push((*c, i.clone()))), Ok)?;
                (canvas, (1.0, 1.0))
            }
        };
        unsafe {
            v.SetContent(Some(&canvas))?;
            if matches!(ink, Ink::Drawn(_)) {
                v.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
            }
        }
        Ok(size)
    }

    /// One pixel of `colour`, 0xRRGGBB.
    fn ink(&self, colour: u32) -> Result<Rc<Canvas>> {
        let ink = self.dcomp.canvas(1, 1, false)?;
        self.draw_on(&ink, RECT { left: 0, top: 0, right: 1, bottom: 1 }, |_| unsafe { Ok(self.dc.Clear(Some(&rgba(colour, 1.0)))) })?;
        Ok(ink)
    }

    /// The visual `sketch`, `defocus` and `pieces` draw on for `ms`, over everything in `s`, made the first time.
    fn sketched<'a>(&self, s: &'a Surface, ms: f32) -> Result<&'a Visual> {
        let all = match s.sketch.get() {
            Some(v) => {
                unsafe { s.visual.RemoveVisual(v)? };
                v
            }
            None => {
                let v = unsafe { self.dcomp.CreateVisual()? };
                s.sketch.get_or_init(|| v)
            }
        };
        unsafe { s.visual.AddVisual(all, false, None)? };
        let mut sketches = self.sketches.borrow_mut();
        let picture = sketches.iter().position(|k| k.all.raw == all.raw).and_then(|i| sketches.swap_remove(i).picture);
        sketches.push(Sketch { all: all.clone(), on: s.visual.clone(), picture, until: Instant::now() + Duration::from_secs_f32(ms / 1000.0) });
        Ok(all)
    }

    /// The sketches that have played go: the compositor has nothing left of them. How long until the next one has, ms.
    pub fn rub_out(&self) -> Result<Option<u32>> {
        let now = Instant::now();
        let (done, left): (Vec<_>, Vec<_>) = self.sketches.take().into_iter().partition(|k| k.until <= now);
        let next = left.iter().map(|k| k.until.saturating_duration_since(now).as_millis() as u32).min();
        self.sketches.replace(left);
        done.iter().map(Sketch::rub_out).fold(Ok(()), Result::and)?;
        unsafe { self.dcomp.Commit()? };
        Ok(next)
    }

    /// `s` whole, still and at its place, whatever was playing on it.
    pub fn whole(&self, s: &Surface) -> Result<()> {
        self.let_go(s)?;
        unsafe {
            s.visual.SetClip2(&D2D_RECT_F { left: -OPEN, top: -OPEN, right: OPEN, bottom: OPEN })?;
            s.visual.SetTransform2(&Matrix3x2::identity())?;
        }
        self.rest(s)
    }

    /// What plays on `s` goes, whether it has played or not.
    pub fn let_go(&self, s: &Surface) -> Result<()> {
        let (gone, left): (Vec<_>, Vec<_>) = self.sketches.take().into_iter().partition(|k| k.on.raw == s.visual.raw);
        self.sketches.replace(left);
        gone.iter().map(Sketch::rub_out).fold(Ok(()), Result::and)?;
        for line in s.lines.iter().filter_map(|l| l.get()) {
            unsafe { line.1.SetOpacity2(0.0)? };
        }
        Ok(())
    }

    /// A menu's rows coming in as `how` says, once the opening has drawn its frame, each a little after the place before:
    /// how long until all are in, ms. Meanwhile they show in place of the menu's content, and where one is still to come
    /// so does `cover`, which draws the menu's own plate with nothing on it and says how opaque it is. `rows`: each
    /// row's place in that order and its band, none over another. Call it right after `unfold` with its `opening`, then
    /// `rub_out` once all are in.
    pub fn rows_in(&self, s: &Surface, cover: impl FnOnce(&Dc) -> Result<f32>, rows: &[(usize, D2D_RECT_F)], ms: f32, how: RowsIn, opening: Opening) -> Result<f32> {
        if rows.is_empty() || ms < LEAST_MS || !ANIMATE.load(Relaxed) {
            return Ok(0.0);
        }
        let d = dims();
        let k = ms / d.rows_of / 1000.0;
        // a wipe or a fade shows the frame at once: the rows follow it sooner
        let delay = match opening {
            Opening::Edge | Opening::Split => d.rows_two,
            Opening::Outline => d.rows_traced,
            _ => d.rows_after,
        };
        // an outline leaves the rows less time
        let stagger = if opening == Opening::Outline { how.stagger.min(d.rows_hurry) } else { how.stagger };
        let (delay, step, t) = (delay * k, d.rows_step * k * stagger, d.rows_ms * k);
        // a long menu is whole as soon as a short one
        let last = rows.iter().map(|r| r.0).max().unwrap_or(0).max(1) as f32;
        let step = step.min(t * stagger / last);
        let done = (delay + step * last + t) * 1000.0;
        // the pieces meet on whole pixels: a seam would show
        let rows: Vec<(usize, D2D_RECT_F)> = rows.iter().map(|&(i, r)| (i, D2D_RECT_F { left: r.left.round(), top: r.top.round(), right: r.right.round(), bottom: r.bottom.round() })).collect();
        unsafe {
            let plate = self.sheet(s.w, s.h)?;
            let mut solid = 0.0;
            self.frame(&plate, |dc| Ok(solid = cover(dc)?))?;
            let group = self.rows_group(s)?;
            group.RemoveAllVisuals()?;
            self.sketches.borrow_mut().push(Sketch { all: group.clone(), on: s.visual.clone(), picture: Some(s.surface.clone()), until: Instant::now() + Duration::from_secs_f32(done / 1000.0) });
            s.visual.SetContent(None)?;
            let part = |of: &Surface| -> Result<Visual> {
                let v = self.dcomp.CreateVisual()?;
                v.SetContent(Some(&of.surface))?;
                group.AddVisual(&v, false, None)?;
                Ok(v)
            };
            for r in around(rect(0.0, 0.0, s.w as f32, s.h as f32), &rows) {
                part(s)?.SetClip2(&r)?;
            }
            let ridden = how.rider.map(|r| self.ink(self.accent.get()).map(|ink| (r, ink))).transpose()?;
            for &(i, band) in &rows {
                let at = delay + step * if how.up { last - i as f32 } else { i as f32 };
                let (bare, row) = (part(&plate)?, part(s)?);
                if how.typed {
                    let edge = self.legs(band.left, &[(at, band.left, SMOOTH), (t, band.right, SMOOTH)], band.right)?;
                    let clip = |v: &Visual, left: Option<&Animation>, right: Option<&Animation>| {
                        let clip = self.dcomp.CreateRectangleClip()?;
                        clip.SetTop2(band.top)?;
                        clip.SetBottom2(band.bottom)?;
                        left.map_or_else(|| clip.SetLeft2(band.left), |a| clip.SetLeft(a))?;
                        right.map_or_else(|| clip.SetRight2(band.right), |a| clip.SetRight(a))?;
                        v.SetClip(&clip)
                    };
                    clip(&bare, Some(&edge), None)?;
                    clip(&row, None, Some(&edge))?;
                } else {
                    bare.SetClip2(&band)?;
                    row.SetClip2(&band)?;
                    if how.dx != 0.0 {
                        row.SetOffsetX(&self.legs(how.dx, &[(at, how.dx, SMOOTH), (t, 0.0, ARRIVE)], 0.0)?)?;
                    }
                    if how.dy != 0.0 {
                        row.SetOffsetY(&self.legs(how.dy, &[(at, how.dy, SMOOTH), (t, 0.0, ARRIVE)], 0.0)?)?;
                    }
                    // the plate goes as the row, which has its own, comes: the two together stay as opaque as one
                    let left = |a: f32| if a >= 1.0 { 0.0 } else { (1.0 - a) / (1.0 - a * solid) };
                    let (shown, leaves) = (self.dcomp.CreateEffectGroup()?, self.dcomp.CreateEffectGroup()?);
                    match how.keys {
                        Some(keys) => {
                            shown.SetOpacity(&self.held(keys, at, t)?)?;
                            let keys: Vec<(f32, f32)> = keys.iter().map(|&(p, v)| (at + p * t, left(v))).chain([(at + t, 0.0)]).collect();
                            leaves.SetOpacity(&self.keyed(&[&[(0.0, keys[0].1)], &keys[..]].concat())?)?;
                        }
                        None => {
                            shown.SetOpacity(&self.legs(0.0, &[(at, 0.0, SMOOTH), (t, 1.0, ARRIVE)], 1.0)?)?;
                            let keys = (0..=CURVE_STEPS).map(|n| f32::from(n) / f32::from(CURVE_STEPS)).map(|q| (at + q * t, left(motion::ease(ARRIVE, q))));
                            leaves.SetOpacity(&self.ramp(&[(0.0, 1.0)].into_iter().chain(keys).collect::<Vec<_>>(), 1.0)?)?;
                        }
                    }
                    row.SetEffect(&shown)?;
                    bare.SetEffect(&leaves)?;
                }
                if let Some((rider, ink)) = &ridden {
                    let v = self.dcomp.CreateVisual()?;
                    v.SetContent(Some(ink))?;
                    let (w, r) = match *rider {
                        Rider::Crosses(w) => (w, rect(band.left, band.top, w, band.bottom - band.top)),
                        Rider::Under(h) => (0.0, rect(band.left, band.bottom - h, band.right - band.left, h)),
                    };
                    v.SetTransform2(&Stroke::fill(r))?;
                    let lit = self.dcomp.CreateEffectGroup()?;
                    if w > 0.0 {
                        let end = band.right - band.left - w;
                        v.SetOffsetX(&self.legs(0.0, &[(at, 0.0, SMOOTH), (t, end, if how.typed { SMOOTH } else { ARRIVE })], end)?)?;
                        lit.SetOpacity(&self.keyed(&[(0.0, 0.0), (at, 1.0), (at + t, 0.0)])?)?;
                    } else {
                        // the tube takes before the row it lights, and goes with the last of its misses
                        let before = at - step;
                        lit.SetOpacity(&self.keyed(&[(0.0, 0.0), (before.max(0.001), 1.0), (at + t / 2.0, 0.5), (at + t, 0.0)])?)?;
                    }
                    v.SetEffect(&lit)?;
                    group.AddVisual(&v, false, None)?;
                }
            }
            for line in s.lines.iter().filter_map(|l| l.get()) {
                s.visual.RemoveVisual(&line.0.visual)?;
                s.visual.AddVisual(&line.0.visual, true, Some(group))?;
            }
            self.dcomp.Commit()?;
        }
        Ok(done)
    }

    /// The visual a menu's rows come in on, in place of its content, made the first time.
    fn rows_group<'a>(&self, s: &'a Surface) -> Result<&'a Visual> {
        if let Some(g) = s.rows.get() {
            return Ok(g);
        }
        unsafe {
            let group = self.dcomp.CreateVisual()?;
            s.visual.AddVisual(&group, true, None)?;
            Ok(s.rows.get_or_init(|| group))
        }
    }

    /// One of the accent layers over a menu, the whole surface and clear until an opening shows it.
    fn accent_line<'a>(&self, s: &'a Surface, i: usize) -> Result<&'a (Box<Surface>, Effect)> {
        let line = match s.lines[i].get() {
            Some(l) => l,
            None => {
                let l = self.layer(s, 1, 1, false, None)?;
                let e = unsafe { self.dcomp.CreateEffectGroup()? };
                unsafe { l.visual.SetEffect(&e)? };
                s.lines[i].get_or_init(|| (Box::new(l), e))
            }
        };
        // one pixel, filled on every opening: the accent may have changed since the last one
        self.frame(&line.0, |dc| unsafe { Ok(dc.Clear(Some(&rgba(self.accent.get(), 1.0)))) })?;
        unsafe { line.0.visual.SetTransform2(&Matrix3x2::scale(s.w as f32, s.h as f32))? };
        Ok(line)
    }

    /// A value going straight from one of `keys`, shares of `t` s, to the next.
    fn ramp(&self, keys: &[(f32, f32)], t: f32) -> Result<Animation> {
        unsafe {
            let a = self.dcomp.CreateAnimation()?;
            for k in keys.windows(2).filter(|k| k[1].0 > k[0].0) {
                a.AddCubic((k[0].0 * t) as f64, k[0].1, (k[1].1 - k[0].1) / ((k[1].0 - k[0].0) * t), 0.0, 0.0)?;
            }
            let end = keys[keys.len() - 1];
            a.End((end.0 * t) as f64, end.1)?;
            Ok(a)
        }
    }

    /// A value going from `from` through `legs`, each `(s, value reached, curve)`, then at `after`.
    fn legs(&self, from: f32, legs: &[(f32, f32, Bezier)], after: f32) -> Result<Animation> {
        unsafe {
            let a = self.dcomp.CreateAnimation()?;
            let (mut t, mut v) = (0.0, from);
            for &(long, to, curve) in legs {
                along(&a, t, long.max(0.001), (v, to), curve)?;
                (t, v) = (t + long.max(0.001), to);
            }
            a.AddCubic(t as f64, v, 0.0, 0.0, 0.0)?;
            a.End(t as f64 + 0.001, after)?;
            Ok(a)
        }
    }

    /// Opacity held at each key in turn, keys being shares of `t` s from `at` s on, the first key's before, 1 after.
    fn held(&self, keys: &[(f32, f32)], at: f32, t: f32) -> Result<Animation> {
        unsafe {
            let a = self.dcomp.CreateAnimation()?;
            a.AddCubic(0.0, keys.first().map_or(0.0, |k| k.1), 0.0, 0.0, 0.0)?;
            for &(share, value) in keys {
                a.AddCubic((at + share * t) as f64, value, 0.0, 0.0, 0.0)?;
            }
            a.End((at + t) as f64 + 0.001, 1.0)?;
            Ok(a)
        }
    }

    /// A value held at each `(s, value)` in turn, the last one for good.
    fn keyed(&self, keys: &[(f32, f32)]) -> Result<Animation> {
        unsafe {
            let a = self.dcomp.CreateAnimation()?;
            for &(at, v) in keys {
                a.AddCubic(at as f64, v, 0.0, 0.0, 0.0)?;
            }
            let (at, v) = keys.last().copied().unwrap_or_default();
            a.End(at as f64 + 0.001, v)?;
            Ok(a)
        }
    }

    /// Shows the surface from its left edge to its right one, steadily, in `ms`.
    pub fn wipe(&self, s: &Surface, ms: f32) -> Result<()> {
        let (w, t) = (s.w as f32, (played(ms) / 1000.0).max(0.001));
        unsafe {
            let right = self.dcomp.CreateAnimation()?;
            right.AddCubic(0.0, 0.0, w / t, 0.0, 0.0)?;
            right.End(t as f64, OPEN)?;
            let clip = self.dcomp.CreateRectangleClip()?;
            clip.SetLeft2(0.0)?;
            clip.SetTop2(0.0)?;
            clip.SetBottom2(OPEN)?;
            clip.SetRight(&right)?;
            s.visual.SetClip(&clip)?;
            self.dcomp.Commit()
        }
    }

    /// The surface's content growing to its size about its middle, from `from` times it.
    pub fn zoom(&self, s: &Surface, from: f32, ms: f32) -> Result<()> {
        let size = self.ease(from, 1.0, ms, 0.0, None, ARRIVE)?;
        let place = |side: u32| self.ease(side as f32 * (1.0 - from) / 2.0, 0.0, ms, 0.0, None, ARRIVE);
        unsafe {
            let m = self.dcomp.CreateMatrixTransform()?;
            m.SetMatrixElement(0, 0, &size)?;
            m.SetMatrixElement(1, 1, &size)?;
            m.SetMatrixElement(2, 0, &place(s.w)?)?;
            m.SetMatrixElement(2, 1, &place(s.h)?)?;
            s.visual.SetTransform(&m)?;
            self.dcomp.Commit()
        }
    }

    /// Moves the surface's content from `from` through `legs`, each `(s, offset reached, curve)`.
    pub fn travel(&self, s: &Surface, from: (f32, f32), legs: &[(f32, (f32, f32), Bezier)]) -> Result<()> {
        let run = |of: fn((f32, f32)) -> f32| {
            let legs: Vec<_> = legs.iter().map(|&(t, v, c)| (played(t), of(v), c)).collect();
            self.legs(of(from), &legs, legs.last().map_or(of(from), |l| l.1))
        };
        unsafe {
            s.visual.SetOffsetX(&run(|v| v.0)?)?;
            s.visual.SetOffsetY(&run(|v| v.1)?)?;
            self.dcomp.Commit()
        }
    }

    /// A bar of colour `c` over `parent`'s content in `r`, filling from its left edge to its right one in `ms`, run by
    /// the compositor. Take it off with `drop_layer`.
    pub fn gauge(&self, parent: &Surface, r: D2D_RECT_F, c: D2D1_COLOR_F, ms: f32) -> Result<Surface> {
        let g = self.layer(parent, 1, 1, false, None)?;
        self.frame(&g, |dc| unsafe { Ok(dc.Clear(Some(&c))) })?;
        let (w, t) = (r.right - r.left, (ms / 1000.0).max(0.001));
        unsafe {
            let grow = self.dcomp.CreateAnimation()?;
            grow.AddCubic(0.0, 0.0, w / t, 0.0, 0.0)?;
            grow.End(t as f64, w)?;
            let place = self.dcomp.CreateMatrixTransform()?;
            place.SetMatrix(&Matrix3x2 { M11: 0.0, M12: 0.0, M21: 0.0, M22: r.bottom - r.top, M31: r.left, M32: r.top })?;
            place.SetMatrixElement(0, 0, &grow)?;
            g.visual.SetTransform(&place)?;
            self.dcomp.Commit()?;
        }
        Ok(g)
    }

    /// A black layer over `parent`'s content, right under `under`, clear until `flicker` shows it: dims a picture
    /// without drawing it again. One pixel, stretched.
    pub fn veil(&self, parent: &Surface, under: Option<&Surface>) -> Result<Surface> {
        let s = self.layer(parent, 1, 1, false, under)?;
        self.frame(&s, |dc| unsafe { Ok(dc.Clear(Some(&rgba(0, 1.0)))) })?;
        unsafe {
            s.visual.SetTransform2(&Matrix3x2::scale(parent.w as f32, parent.h as f32))?;
            self.effect(&s)?.SetOpacity2(0.0)?;
            self.dcomp.Commit()?;
        }
        Ok(s)
    }

    /// Shows the surface `k` times its size from (`at`, `at`): a low-resolution layer stretched over its window.
    pub fn stretch(&self, s: &Surface, k: f32, at: f32) -> Result<()> {
        unsafe {
            s.visual.SetTransform2(&(Matrix3x2::scale(k, k) * Matrix3x2::translation(at, at)))?;
            s.visual.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
            self.dcomp.Commit()
        }
    }

    /// Puts `slides` over `parent`'s content, each picture drawn once: the compositor moves them from then on.
    pub fn slides(&self, parent: &Surface, slides: &[Slide]) -> Result<Slides> {
        MADE.store(true, Relaxed);
        unsafe {
            let all = self.dcomp.CreateVisual()?;
            for s in slides {
                let size = s.picture.GetPixelSize();
                let surface = self.dcomp.canvas(size.width, size.height, false)?;
                let whole = RECT { left: 0, top: 0, right: size.width as i32, bottom: size.height as i32 };
                self.draw_on(&surface, whole, |_| Ok(self.dc.DrawBitmap(s.picture, None, s.alpha, D2D1_INTERPOLATION_MODE_LINEAR, None, None)))?;
                let (boxed, scaled, moving) = (self.dcomp.CreateVisual()?, self.dcomp.CreateVisual()?, self.dcomp.CreateVisual()?);
                boxed.SetClip2(&s.clip)?;
                scaled.SetTransform2(&s.at)?;
                // the picture stands between pixels as it moves: sampled, not snapped
                scaled.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
                let (pieces, again) = s.lap.from_phase(s.phase);
                let a = self.dcomp.CreateAnimation()?;
                for (from, [v, b, c, d]) in pieces {
                    a.AddCubic(from as f64, v, b, c, d)?;
                }
                a.AddRepeat(again as f64, s.lap.period as f64)?;
                moving.SetOffsetX(&a)?;
                for &(x, y) in &s.copies {
                    let copy = self.dcomp.CreateVisual()?;
                    copy.SetOffsetX2(x)?;
                    copy.SetOffsetY2(y)?;
                    copy.SetContent(Some(&surface))?;
                    moving.AddVisual(&copy, true, None)?;
                }
                scaled.AddVisual(&moving, true, None)?;
                boxed.AddVisual(&scaled, true, None)?;
                all.AddVisual(&boxed, true, None)?;
            }
            parent.visual.AddVisual(&all, true, None)?;
            self.dcomp.Commit()?;
            Ok(Slides(all))
        }
    }

    /// A part of `of` shown out of its place.
    fn strip(&self, of: &Surface, strip: &Strip) -> Result<Visual> {
        unsafe {
            let jerks = |of: &dyn Fn(&(f32, f32, f32)) -> f32| -> Result<Animation> {
                let a = self.dcomp.CreateAnimation()?;
                for k in &strip.keys {
                    a.AddCubic((k.0 / 1000.0) as f64, of(k), 0.0, 0.0, 0.0)?;
                }
                let end = strip.keys.last().map_or((0.0, 0.0), |k| (k.0, of(k)));
                a.End((end.0 / 1000.0) as f64 + 0.001, end.1)?;
                Ok(a)
            };
            // the box stands still while the content moves in it
            let (boxed, moving) = (self.dcomp.CreateVisual()?, self.dcomp.CreateVisual()?);
            boxed.SetClip2(&strip.at)?;
            moving.SetOffsetX(&jerks(&|k| k.1)?)?;
            moving.SetOffsetY(&jerks(&|k| k.2)?)?;
            moving.SetContent(Some(&of.surface))?;
            if strip.alpha < 1.0 {
                let shown = self.dcomp.CreateEffectGroup()?;
                shown.SetOpacity2(strip.alpha)?;
                boxed.SetEffect(&shown)?;
            }
            boxed.AddVisual(&moving, true, None)?;
            Ok(boxed)
        }
    }

    /// A picture on no window, for `fills` to show. Draw it with `frame_sheet`.
    pub fn sheet(&self, w: u32, h: u32) -> Result<Surface> {
        self.bare(w, h, false)
    }

    /// Runs `fills` over `parent`'s content, and `strips` of `of`, all moved by the compositor; the fills' pictures and
    /// places start at `at` on the parent.
    pub fn fills(&self, parent: &Surface, at: (f32, f32), fills: &[Fill], of: &Surface, strips: &[Strip]) -> Result<Slides> {
        unsafe {
            let (all, bars) = (self.dcomp.CreateVisual()?, self.dcomp.CreateVisual()?);
            bars.SetOffsetX2(at.0)?;
            bars.SetOffsetY2(at.1)?;
            all.AddVisual(&bars, true, None)?;
            for f in fills {
                let way = pixels(&f.keys, f.whole);
                let run = |of: &dyn Fn(&(f32, f32, f32, f32)) -> (f32, f32)| -> Result<Animation> {
                    let a = self.dcomp.CreateAnimation()?;
                    for p in &way {
                        let (v, speed) = of(p);
                        a.AddCubic(p.0 as f64, v, speed, 0.0, 0.0)?;
                    }
                    let end = way.last().map_or((0.0, 0.0), |p| (p.0, of(p).0));
                    a.End(end.0 as f64 + 0.001, end.1)?;
                    Ok(a)
                };
                // each picture twice, the lit one over: whole on its side of the end, before it (0) or past it (2), and
                // in the pixel the bar ends in as much as it takes of it (1, 3)
                let (empty, lit) = if f.up { (0, 2) } else { (2, 0) };
                for (of, part) in [(f.empty, empty), (f.empty, empty + 1), (f.lit, lit), (f.lit, lit + 1)] {
                    let (v, clip) = (self.dcomp.CreateVisual()?, self.dcomp.CreateRectangleClip()?);
                    let (first, last) = (run(&|p| (p.1, 0.0))?, run(&|p| (p.1 + 1.0, 0.0))?);
                    clip.SetLeft2(f.at.left)?;
                    clip.SetTop2(f.at.top)?;
                    clip.SetRight2(f.at.right)?;
                    clip.SetBottom2(f.at.bottom)?;
                    if part != 0 {
                        let from = if part == 2 { &last } else { &first };
                        if f.up { clip.SetTop(from)? } else { clip.SetLeft(from)? };
                    }
                    if part != 2 {
                        let to = if part == 0 { &first } else { &last };
                        if f.up { clip.SetBottom(to)? } else { clip.SetRight(to)? };
                    }
                    if part == 1 || part == 3 {
                        let shown = self.dcomp.CreateEffectGroup()?;
                        shown.SetOpacity(&run(&|p| if part == 1 { (p.2, p.3) } else { (1.0 - p.2, -p.3) })?)?;
                        v.SetEffect(&shown)?;
                    }
                    v.SetClip(&clip)?;
                    v.SetContent(Some(&of.surface))?;
                    bars.AddVisual(&v, true, None)?;
                }
            }
            for s in strips {
                all.AddVisual(&self.strip(of, s)?, true, None)?;
            }
            parent.visual.AddVisual(&all, true, None)?;
            self.dcomp.Commit()?;
            Ok(Slides(all))
        }
    }

    /// What `f` draws and moves shows in one frame.
    pub fn together<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        self.dcomp.together(f)
    }

    /// Puts `strips` of `s`'s own content over it, under `under`: the same surface shown again, nothing copied.
    pub fn strips(&self, s: &Surface, under: &Surface, strips: &[Strip]) -> Result<Slides> {
        unsafe {
            let all = self.dcomp.CreateVisual()?;
            for strip in strips {
                all.AddVisual(&self.strip(s, strip)?, true, None)?;
            }
            s.visual.AddVisual(&all, false, Some(&under.visual))?;
            self.dcomp.Commit()?;
            Ok(Slides(all))
        }
    }

    pub fn drop_slides(&self, parent: &Surface, slides: Slides) -> Result<()> {
        unsafe {
            parent.visual.RemoveVisual(&slides.0)?;
            self.dcomp.Commit()
        }
    }

    /// Gives the window a surface of a new size; draw it again afterwards.
    pub fn resize(&self, s: &mut Surface, w: u32, h: u32) -> Result<()> {
        MADE.store(true, Relaxed);
        self.let_go(s)?;
        unsafe {
            let surface = self.dcomp.canvas(w, h, false)?;
            s.visual.SetContent(Some(&surface))?;
            (s.surface, s.w, s.h) = (surface, w, h);
            Ok(())
        }
    }

    /// Lets a hidden window's surface go: a 1x1 one stands in until the next `resize`.
    pub fn release(&self, s: &mut Surface) -> Result<()> {
        if (s.w, s.h) == (1, 1) {
            return Ok(());
        }
        self.resize(s, 1, 1)?;
        unsafe { self.dcomp.Commit() }
    }

    /// A new, empty surface for a sparse layer, whose texts go with the old one: one drawn whole once, or in many
    /// overlapping parts, keeps the memory of all of them, and trimming it gives back little.
    pub fn renew(&self, s: &mut Surface) -> Result<()> {
        MADE.store(true, Relaxed);
        s.forget_texts();
        unsafe {
            s.surface = self.dcomp.canvas(s.w, s.h, true)?;
            s.visual.SetContent(Some(&s.surface))
        }
    }

    /// Runs `draw` on the cleared surface and shows the result.
    pub fn frame(&self, s: &Surface, draw: impl FnOnce(&Dc) -> Result<()>) -> Result<()> {
        self.frame_in(s, rect(0.0, 0.0, s.w as f32, s.h as f32), draw)
    }

    /// Draws again only `part` of the surface (in its pixels); the rest keeps what it shows. `draw` paints in the
    /// surface's coordinates and is clipped to `part`.
    pub fn frame_in(&self, s: &Surface, part: D2D_RECT_F, draw: impl FnOnce(&Dc) -> Result<()>) -> Result<()> {
        let r = RECT { left: part.left.floor().max(0.0) as i32, top: part.top.floor().max(0.0) as i32, right: (part.right.ceil() as i32).min(s.w as i32), bottom: (part.bottom.ceil() as i32).min(s.h as i32) };
        if r.right <= r.left || r.bottom <= r.top {
            return Ok(());
        }
        self.draw_on(&s.surface, r, |(x, y)| seeing(s, D2D_RECT_F { left: r.left as f32, top: r.top as f32, right: r.right as f32, bottom: r.bottom as f32 }, x, y, || draw(&self.dc)))?;
        unsafe { self.dcomp.Commit() }
    }

    /// `frame` for a sheet: no glitch picks the texts there, so none is noted.
    pub fn frame_sheet(&self, s: &Surface, draw: impl FnOnce(&Dc) -> Result<()>) -> Result<()> {
        self.draw_on(&s.surface, RECT { left: 0, top: 0, right: s.w as i32, bottom: s.h as i32 }, |_| draw(&self.dc))?;
        unsafe { self.dcomp.Commit() }
    }

    /// Draws part `r` of a canvas again from clear, in the canvas's coordinates; `draw` is given where they are in what
    /// it draws on.
    fn draw_on(&self, canvas: &Canvas, r: RECT, draw: impl FnOnce((f32, f32)) -> Result<()>) -> Result<()> {
        PAINTS.fetch_add(1, Relaxed);
        unsafe {
            let mut off = POINT { x: r.left, y: r.top };
            let bmp = match &canvas.film {
                Some(film) => film.clone(),
                None => {
                    let dxgi: IDXGISurface = canvas.raw.BeginDraw(Some(&r), &mut off)?;
                    // a surface left in its draw refuses the next one
                    self.dc.CreateBitmapFromDxgiSurface(&dxgi, Some(&bitmap_props(D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW))).inspect_err(|_| {
                        let _ = canvas.raw.EndDraw();
                    })?
                }
            };
            // the update area sits at `off` in a surface DirectComposition may share with others: clip before clearing
            let clip = D2D_RECT_F { left: r.left as f32, top: r.top as f32, right: r.right as f32, bottom: r.bottom as f32 };
            let at = ((off.x - r.left) as f32, (off.y - r.top) as f32);
            self.dc.SetTarget(&bmp);
            self.dc.BeginDraw();
            self.dc.SetTransform(&Matrix3x2::translation(at.0, at.1));
            self.dc.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
            self.dc.Clear(Some(&rgba(0, 0.0)));
            let drawn = draw(at);
            self.dc.PopAxisAlignedClip();
            let ended = self.dc.EndDraw(None, None);
            self.dc.SetTarget(None);
            if canvas.film.is_none() {
                canvas.raw.EndDraw()?;
            }
            drawn.and(ended)
        }
    }

    fn paint(&self, target: &ID2D1Image, at: Matrix3x2, draw: impl FnOnce(&Dc) -> Result<()>) -> Result<()> {
        unsafe {
            self.dc.SetTarget(target);
            self.dc.BeginDraw();
            self.dc.SetTransform(&at);
            self.dc.Clear(Some(&rgba(0, 0.0)));
            let drawn = draw(&self.dc);
            let ended = self.dc.EndDraw(None, None);
            self.dc.SetTarget(None);
            drawn.and(ended)
        }
    }

    /// Draws offscreen into a bitmap that stays on the GPU, to be drawn again.
    pub fn offscreen(&self, w: u32, h: u32, draw: impl FnOnce(&Dc) -> Result<()>) -> Result<ID2D1Bitmap1> {
        // a picture drawn inside a snapshot has its own pixels: its texts are not the snapshot's
        let recording = DRAWN.take();
        let made = self.target(w, h, draw);
        DRAWN.set(recording);
        made
    }

    fn target(&self, w: u32, h: u32, draw: impl FnOnce(&Dc) -> Result<()>) -> Result<ID2D1Bitmap1> {
        MADE.store(true, Relaxed);
        unsafe {
            let target = self.dc.CreateBitmap(D2D_SIZE_U { width: w.max(1), height: h.max(1) }, None, 0, &bitmap_props(D2D1_BITMAP_OPTIONS_TARGET))?;
            self.paint(&target.cast()?, Matrix3x2::identity(), draw)?;
            Ok(target)
        }
    }

    /// Draws offscreen and returns the premultiplied BGRA pixels, top-down: lets a look be checked without capturing
    /// the screen.
    pub fn snapshot(&self, w: u32, h: u32, draw: impl FnOnce(&Dc) -> Result<()>) -> Result<Vec<u8>> {
        unsafe {
            let (w, h) = (w.max(1), h.max(1));
            let size = D2D_SIZE_U { width: w, height: h };
            DRAWN.set(Some(Vec::new()));
            let target = self.target(w, h, draw);
            DRAWN_LAST.set(DRAWN.take().unwrap_or_default());
            let target = target?;
            let cpu = self.dc.CreateBitmap(size, None, 0, &bitmap_props(D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW))?;
            cpu.CopyFromBitmap(None, &target, None)?;
            let map = cpu.Map(D2D1_MAP_OPTIONS_READ)?;
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            for row in 0..h as usize {
                out.extend_from_slice(std::slice::from_raw_parts(map.bits.add(row * map.pitch as usize), w as usize * 4));
            }
            cpu.Unmap()?;
            Ok(out)
        }
    }

    /// The video memory this process holds on the graphics card, bytes.
    pub fn video_memory(&self) -> u64 {
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        unsafe { self.dxgi.GetAdapter().and_then(|a| a.cast::<IDXGIAdapter3>()).and_then(|a| a.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)).map_or(0, |_| info.CurrentUsage) }
    }

    /// Hands the driver back the staging memory a large upload leaves behind: Direct2D's caches, then D3D's.
    pub fn trim(&self) {
        unsafe {
            if let Ok(d) = self.dc.GetDevice() {
                d.ClearResources(0);
            }
            self.dxgi.Trim();
        }
    }

    /// Trims `SETTLE` after the first picture made or layer dropped since the last time, then once more, to be called
    /// now and then. The driver keeps the memory of every picture let go, at least 64 KB even for a word, until a trim,
    /// and a trim lets go only of those the GPU finished with a while ago. The compositor keeps the surfaces let go until
    /// later commits, which a still desktop does not make: the second trim finds what the first commit freed.
    pub fn settle(&self) {
        // one made while a trim waits is too fresh for it: the next one takes it
        if self.made.get().is_none() && MADE.swap(false, Relaxed) {
            self.made.set(Some((Instant::now(), true)));
        }
        if let Some((_, again)) = self.made.get().filter(|(t, _)| t.elapsed() >= SETTLE) {
            self.made.set(again.then(|| (Instant::now(), false)));
            let _ = unsafe { self.dcomp.Commit() };
            self.trim();
        }
    }

    /// A bitmap from premultiplied BGRA pixels, top-down.
    pub fn bitmap(&self, w: u32, h: u32, pixels: &[u8]) -> Result<ID2D1Bitmap1> {
        MADE.store(true, Relaxed);
        unsafe { self.dc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(pixels.as_ptr().cast()), w * 4, &bitmap_props(D2D1_BITMAP_OPTIONS_NONE)) }
    }

    pub fn polygon(&self, pts: &[Vector2]) -> Result<ID2D1PathGeometry> {
        unsafe {
            let g = self.factory.CreatePathGeometry()?;
            let sink = g.Open()?;
            sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLines(&pts[1..]);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            g.cast()
        }
    }

    /// The Arasaka cut: top-left and bottom-right corners cut at 45 degrees.
    pub fn chamfer(&self, r: D2D_RECT_F, cut: f32) -> Result<ID2D1PathGeometry> {
        let D2D_RECT_F { left: l, top: t, right: rt, bottom: b } = r;
        let cut = (cut * self.cut.get()).max(0.0);
        self.polygon(&[v(l + cut, t), v(rt, t), v(rt, b - cut), v(rt - cut, b), v(l, b), v(l, t + cut)])
    }

    /// An SVG icon drawn in a `px`-pixel square (its viewBox is scaled to fit).
    pub fn svg(&self, markup: &str, px: f32) -> Result<ID2D1SvgDocument> {
        unsafe {
            let stream = SHCreateMemStream(Some(markup.as_bytes())).ok_or_else(|| Error::from(E_OUTOFMEMORY))?;
            self.dc.CreateSvgDocument(&stream, D2D_SIZE_F { width: px.max(1.0), height: px.max(1.0) })
        }
    }

    pub fn brush(&self, c: D2D1_COLOR_F) -> Result<ID2D1Brush> {
        unsafe { self.dc.CreateSolidColorBrush(&c, None)?.cast() }
    }

    fn stops(&self, stops: &[(f32, D2D1_COLOR_F)], mode: D2D1_COLOR_INTERPOLATION_MODE) -> Result<ID2D1GradientStopCollection1> {
        let stops: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|&(position, color)| D2D1_GRADIENT_STOP { position, color }).collect();
        unsafe { self.dc.CreateGradientStopCollection(&stops, D2D1_COLOR_SPACE_SRGB, D2D1_COLOR_SPACE_SRGB, D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_EXTEND_MODE_CLAMP, mode) }
    }

    /// A linear gradient from (x0, y0) to (x1, y1) through `stops` (position, colour).
    pub fn gradient(&self, x0: f32, y0: f32, x1: f32, y1: f32, stops: &[(f32, D2D1_COLOR_F)]) -> Result<ID2D1Brush> {
        let coll = self.stops(stops, D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT)?;
        unsafe { self.dc.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: v(x0, y0), endPoint: v(x1, y1) }, None, &coll)?.cast() }
    }

    /// An elliptic gradient around (`cx`, `cy`), `stops` running from the centre to the rim.
    pub fn radial(&self, cx: f32, cy: f32, rx: f32, ry: f32, stops: &[(f32, D2D1_COLOR_F)]) -> Result<ID2D1Brush> {
        let coll = self.stops(stops, D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED)?;
        let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: v(cx, cy), gradientOriginOffset: v(0.0, 0.0), radiusX: rx, radiusY: ry };
        unsafe { self.dc.CreateRadialGradientBrush(&props, None, &coll)?.cast() }
    }

    /// Records `draw` for drawing later, outside a frame: Direct2D draws one thing at a time.
    pub fn record(&self, draw: impl FnOnce(&Dc) -> Result<()>) -> Result<ID2D1Image> {
        unsafe {
            let list = self.dc.CreateCommandList()?;
            self.dc.SetTarget(&list);
            self.dc.BeginDraw();
            // whatever the last paint left: a turned dock would carry its turn into the recording
            self.dc.SetTransform(&Matrix3x2::identity());
            let drawn = draw(&self.dc);
            let ended = self.dc.EndDraw(None, None);
            self.dc.SetTarget(None);
            drawn.and(ended)?;
            list.Close()?;
            list.cast()
        }
    }

    /// `img` in one flat colour, its alpha times `c.a`.
    pub fn tint(&self, img: &ID2D1Image, c: D2D1_COLOR_F) -> Result<ID2D1Image> {
        let m: [f32; 20] = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, c.a, c.r, c.g, c.b, 0.0];
        unsafe {
            let fx = self.dc.CreateEffect(&CLSID_D2D1ColorMatrix)?;
            fx.SetInput(0, img, true);
            let bytes: Vec<u8> = m.iter().flat_map(|f| f.to_le_bytes()).collect();
            fx.SetValue(D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32, D2D1_PROPERTY_TYPE_MATRIX_5X4, &bytes)?;
            fx.GetOutput()
        }
    }

    /// A blurred copy of what `draw` paints, recorded once, to draw under the sharp shape.
    pub fn glow(&self, sigma: f32, draw: impl FnOnce(&Dc) -> Result<()>) -> Result<ID2D1Image> {
        unsafe {
            let list = self.record(draw)?;
            let blur = self.dc.CreateEffect(&CLSID_D2D1GaussianBlur)?;
            blur.SetInput(0, &list, true);
            blur.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sigma.to_le_bytes())?;
            blur.GetOutput()
        }
    }

    /// A line of text in `family` (our fonts folder first), `spacing` extra pixels after each character.
    pub fn text(&self, s: &str, family: &str, size: f32, weight: DWRITE_FONT_WEIGHT, spacing: f32) -> Result<Text> {
        let s: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let fmt = self.write.CreateTextFormat(&HSTRING::from(family), self.fonts.as_ref(), weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, windows::core::w!("fr-fr"))?;
            fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let layout: IDWriteTextLayout1 = self.write.CreateTextLayout(&s, &fmt, 4096.0, 4096.0)?.cast()?;
            if spacing != 0.0 {
                layout.SetCharacterSpacing(0.0, spacing, 0.0, DWRITE_TEXT_RANGE { startPosition: 0, length: s.len() as u32 })?;
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            // the spacing after the last letter is not part of the word
            Ok(Text { w: m.widthIncludingTrailingWhitespace - spacing, h: m.height, layout, id: NEXT_TEXT.fetch_add(1, Relaxed), src: s.into() })
        }
    }
}

#[derive(Clone)]
pub struct Text {
    pub w: f32,
    pub h: f32,
    layout: IDWriteTextLayout1,
    id: u64,
    src: Arc<[u16]>,
}

static NEXT_TEXT: AtomicU64 = AtomicU64::new(1);

/// A text a snapshot drew: its box in the snapshot's pixels, its colour when drawn with a solid brush.
pub struct Drawn {
    pub at: D2D_RECT_F,
    pub color: Option<D2D1_COLOR_F>,
    pub text: String,
}

thread_local! {
    /// The texts of the snapshot drawing, `None` the rest of the time.
    static DRAWN: RefCell<Option<Vec<Drawn>>> = const { RefCell::new(None) };
    static DRAWN_LAST: RefCell<Vec<Drawn>> = const { RefCell::new(Vec::new()) };
    /// The colour of the text being drawn, for `note`.
    static INK: Cell<Option<D2D1_COLOR_F>> = const { Cell::new(None) };
}

fn recording() -> bool {
    DRAWN.with_borrow(Option::is_some)
}

/// The texts the last `snapshot` drew, for the render bench's contrast and clipping checks.
pub fn snapshot_texts() -> Vec<Drawn> {
    DRAWN_LAST.take()
}

/// A text drawn on a layer, which the text glitch may pick: its box in the layer's pixels.
#[derive(Clone)]
pub struct Seen {
    pub id: u64,
    pub at: D2D_RECT_F,
    pub src: Arc<[u16]>,
    layout: IDWriteTextLayout1,
    layer: usize,
}

thread_local! {
    /// The layer `frame` or `frame_in` draws on and where its pixels sit in the device context, while it draws.
    static FRAME: Cell<Option<(usize, f32, f32)>> = const { Cell::new(None) };
    static SEEN: RefCell<HashMap<u64, Seen>> = RefCell::new(HashMap::new());
    /// The texts glitching: what they show instead, a few of their characters turned into signs.
    static GARBLED: RefCell<HashMap<u64, IDWriteTextLayout1>> = RefCell::new(HashMap::new());
}

/// The texts drawn are forgotten: their layers went with the graphics device.
pub fn forget() {
    SEEN.take();
    GARBLED.take();
}

impl Text {
    pub fn draw(&self, dc: &Dc, x: f32, y: f32, brush: &ID2D1Brush) {
        let shown = GARBLED.with(|g| g.borrow().get(&self.id).cloned());
        unsafe { dc.DrawTextLayout(v(x, y), shown.as_ref().unwrap_or(&self.layout), brush, None, 0, D2D1_DRAW_TEXT_OPTIONS_NONE) }
        if recording() {
            INK.set(brush.cast::<ID2D1SolidColorBrush>().ok().map(|b| unsafe {
                let mut c = b.GetColor();
                c.a *= b.GetOpacity();
                c
            }));
        }
        self.note(dc, x, y);
    }

    /// Drawn as decoration: no glitch picks it, no legibility check reads it.
    pub fn decorate(&self, dc: &Dc, x: f32, y: f32, brush: &ID2D1Brush) {
        unsafe { dc.DrawTextLayout(v(x, y), &self.layout, brush, None, 0, D2D1_DRAW_TEXT_OPTIONS_NONE) }
    }

    /// From the top of its box to its first line's baseline: where capitals and figures end.
    pub fn baseline(&self) -> f32 {
        let (mut m, mut n) = ([DWRITE_LINE_METRICS::default()], 0);
        unsafe { self.layout.GetLineMetrics(Some(&mut m), &mut n) }.map_or(self.h, |_| m[0].baseline)
    }

    /// Keeps the text within `w` pixels and `lines` lines, the end cut with an ellipsis. The layout changes in place:
    /// not for a text a `Texts` shares.
    pub fn fit(&mut self, gpu: &Gpu, w: f32, lines: u32) -> Result<()> {
        if self.w <= w && lines <= 1 {
            return Ok(());
        }
        let (line_h, lines) = (self.h, lines.max(1) as f32);
        unsafe {
            if lines > 1.0 {
                self.layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            }
            self.layout.SetMaxWidth(w.max(1.0))?;
            self.layout.SetMaxHeight(line_h * lines)?;
            let sign = gpu.write.CreateEllipsisTrimmingSign(&self.layout.cast::<IDWriteTextFormat>()?)?;
            self.layout.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &sign)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            self.layout.GetMetrics(&mut m)?;
            (self.w, self.h) = (m.widthIncludingTrailingWhitespace.min(w), m.height.min(line_h * lines));
        }
        Ok(())
    }

    /// Glitching: a picture of the text would not show its signs.
    pub fn garbled(&self) -> bool {
        GARBLED.with(|g| g.borrow().contains_key(&self.id))
    }

    /// The text in a picture of its own, `w` by `h` pixels, at (`x`, `y`) in it, once per pass (an offset and a
    /// brush, the ink last): drawn once, it is laid again where the text shows unchanged, at the same fraction of a
    /// pixel. `dc` may be drawing: the picture has its own target.
    pub fn picture(&self, dc: &Dc, w: u32, h: u32, x: f32, y: f32, passes: &[(f32, f32, &ID2D1Brush)]) -> Result<ID2D1Bitmap> {
        MADE.store(true, Relaxed);
        unsafe {
            let format = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };
            let rt = dc.CreateCompatibleRenderTarget(None, Some(&D2D_SIZE_U { width: w.max(1), height: h.max(1) }), Some(&format), D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE)?;
            rt.SetTextAntialiasMode(dc.GetTextAntialiasMode());
            rt.BeginDraw();
            rt.Clear(Some(&rgba(0, 0.0)));
            for &(dx, dy, brush) in passes {
                rt.DrawTextLayout(v(x + dx, y + dy), &self.layout, brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
            rt.EndDraw(None, None)?;
            rt.GetBitmap()
        }
    }

    /// Notes the text as drawn at (`x`, `y`), for the glitch to find, when a picture of it was laid there instead.
    pub fn note(&self, dc: &Dc, x: f32, y: f32) {
        let frame = FRAME.get();
        if !recording() && frame.is_none() {
            return;
        }
        let mut m = Matrix3x2::default();
        unsafe { dc.GetTransform(&mut m) };
        let at = bounds(rect(x, y, self.w, self.h), &m);
        if recording() {
            let drawn = Drawn { at, color: INK.take(), text: String::from_utf16_lossy(&self.src) };
            DRAWN.with_borrow_mut(|d| d.as_mut().map(|d| d.push(drawn)));
        }
        let Some((layer, ox, oy)) = frame else { return };
        let at = D2D_RECT_F { left: at.left - ox, top: at.top - oy, right: at.right - ox, bottom: at.bottom - oy };
        SEEN.with(|s| s.borrow_mut().insert(self.id, Seen { id: self.id, at, src: self.src.clone(), layout: self.layout.clone(), layer }));
    }
}

/// Texts kept from one paint to the next: a paint that writes the same words gets the same layouts back, and its
/// texts keep their identity, which the glitch needs to find them again. `turn` starts a paint; what it did not ask
/// for is dropped at the next one.
#[derive(Default)]
pub struct Texts {
    now: RefCell<HashMap<TextKey, Text>>,
    last: RefCell<HashMap<TextKey, Text>>,
}

type TextKey = (String, &'static str, u32, i32, u32);

impl Texts {
    pub fn turn(&self) {
        let now = self.now.take();
        self.last.replace(now);
    }

    pub fn get(&self, gpu: &Gpu, s: &str, family: &'static str, size: f32, weight: DWRITE_FONT_WEIGHT, spacing: f32) -> Result<Text> {
        let key = (s.to_string(), family, size.to_bits(), weight.0, spacing.to_bits());
        if let Some(t) = self.now.borrow().get(&key) {
            return Ok(t.clone());
        }
        let t = match self.last.borrow_mut().remove(&key) {
            Some(t) => t,
            None => gpu.text(s, family, size, weight, spacing)?,
        };
        self.now.borrow_mut().insert(key, t.clone());
        Ok(t)
    }
}

/// Notes the texts drawn on a `noted` surface `s` while `draw` runs, `off` being where the layer's pixels start in the
/// device context. The texts that were in `part` are forgotten first: what is drawn there again comes back, the rest is
/// gone.
fn seeing<T>(s: &Surface, part: D2D_RECT_F, ox: f32, oy: f32, draw: impl FnOnce() -> T) -> T {
    if !s.noted.get() {
        return draw();
    }
    let layer = s.visual.raw.as_raw() as usize;
    SEEN.with(|t| t.borrow_mut().retain(|_, t| t.layer != layer || !overlaps(t.at, part)));
    FRAME.set(Some((layer, ox, oy)));
    let out = draw();
    FRAME.set(None);
    out
}

impl Gpu {
    /// The texts on `layer` now.
    pub fn seen(&self, layer: &Surface) -> Vec<Seen> {
        let id = layer.visual.raw.as_raw() as usize;
        SEEN.with(|s| s.borrow().values().filter(|t| t.layer == id).cloned().collect())
    }

    /// Shows `text` with the characters at the given positions (UTF-16) turned into the given signs, until `ungarble`.
    pub fn garble(&self, text: &Seen, swaps: &[(usize, char)]) -> Result<()> {
        let mut s = text.src.to_vec();
        for &(i, c) in swaps {
            let mut b = [0u16; 2];
            if let (Some(slot), [one]) = (s.get_mut(i), c.encode_utf16(&mut b)) {
                *slot = *one;
            }
        }
        unsafe {
            let fmt: IDWriteTextFormat = text.layout.cast()?;
            let layout: IDWriteTextLayout1 = self.write.CreateTextLayout(&s, &fmt, 4096.0, 4096.0)?.cast()?;
            let (mut lead, mut trail, mut min) = (0.0, 0.0, 0.0);
            text.layout.GetCharacterSpacing(0, &mut lead, &mut trail, &mut min, None)?;
            if lead != 0.0 || trail != 0.0 {
                layout.SetCharacterSpacing(lead, trail, min, DWRITE_TEXT_RANGE { startPosition: 0, length: s.len() as u32 })?;
            }
            GARBLED.with(|g| g.borrow_mut().insert(text.id, layout));
        }
        Ok(())
    }

    pub fn ungarble(&self, id: u64) {
        GARBLED.with(|g| g.borrow_mut().remove(&id));
    }
}

/// The graphics device, made on a thread of its own: the driver loads its DLLs and asks the disk for its free space to
/// make one, which a busy disk has held for 16 s. Past a moment this thread takes the messages sent to it again, for
/// Windows not to count it as hung.
fn device() -> Result<ID3D11Device> {
    let maker = std::thread::spawn(|| {
        let warp = SOFT.load(Relaxed) || std::env::var_os("ARASAKA_WARP").is_some();
        let (d3d, soft) = first_device(if warp { D3D_DRIVER_TYPE_WARP } else { D3D_DRIVER_TYPE_HARDWARE }, PATIENCE.get().copied(), make_device)?;
        SOFT.fetch_or(soft, Relaxed);
        // the device is free-threaded: it goes from a thread to another as it is
        Ok(d3d.into_raw() as usize)
    });
    let made = HANDLE(maker.as_raw_handle());
    unsafe {
        if WaitForSingleObject(made, ANSWER_MS) == WAIT_TIMEOUT {
            let mut m = MSG::default();
            while MsgWaitForMultipleObjects(Some(&[made]), false, ANSWER_MS, QS_SENDMESSAGE) != WAIT_OBJECT_0 {
                let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
            }
        }
        maker.join().map_err(|_| Error::from(E_FAIL))?.map(|d| ID3D11Device::from_raw(d as *mut _))
    }
}

/// How long a driver being updated or reset has to give its device back before Windows' own renderer draws instead.
/// Left unset, a card that gives none is an error.
pub static PATIENCE: OnceLock<Duration> = OnceLock::new();
/// The wait between two tries.
const AGAIN: Duration = Duration::from_millis(ANSWER_MS as u64);

/// Windows' own renderer, on the processor, draws in place of a card whose driver gave no device.
static SOFT: AtomicBool = AtomicBool::new(false);

/// The processor draws from the start, for want of a card that holds.
pub fn draw_soft() {
    SOFT.store(true, Relaxed);
}

pub fn draws_soft() -> bool {
    SOFT.load(Relaxed)
}

/// Whether the card gives a device now, which can take seconds to tell.
pub fn card_answers() -> bool {
    make_device(D3D_DRIVER_TYPE_HARDWARE).is_ok()
}

/// The device of `kind`, with `patience` asked again for that long, then the software one: and whether it came to that.
fn first_device<D>(kind: D3D_DRIVER_TYPE, patience: Option<Duration>, make: impl Fn(D3D_DRIVER_TYPE) -> Result<D>) -> Result<(D, bool)> {
    let since = std::time::Instant::now();
    loop {
        match (make(kind), patience) {
            (Ok(d), _) => return Ok((d, false)),
            (Err(_), Some(p)) if since.elapsed() < p => std::thread::sleep(AGAIN),
            (Err(_), Some(_)) if kind != D3D_DRIVER_TYPE_WARP => return Ok((make(D3D_DRIVER_TYPE_WARP)?, true)),
            (Err(e), _) => return Err(e),
        }
    }
}

fn make_device(kind: D3D_DRIVER_TYPE) -> Result<ID3D11Device> {
    // the driver's own threads, a dozen, would cost 5 MB and a quarter of the wake-ups for what is light drawing
    const FLAGS: D3D11_CREATE_DEVICE_FLAG = D3D11_CREATE_DEVICE_FLAG(D3D11_CREATE_DEVICE_BGRA_SUPPORT.0 | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS.0);
    let mut d3d: Option<ID3D11Device> = None;
    unsafe { D3D11CreateDevice(None, kind, HMODULE::default(), FLAGS, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None) }?;
    d3d.ok_or_else(|| Error::from(E_POINTER))
}

/// DirectWrite and the fonts it draws with. Neither holds the graphics device, and reading the fonts is a third of what
/// making it costs: they are read once.
#[derive(Clone)]
struct Fonts {
    write: IDWriteFactory5,
    fonts: Option<IDWriteFontCollection>,
}

// SAFETY: DirectWrite's objects are free-threaded.
unsafe impl Send for Fonts {}
unsafe impl Sync for Fonts {}

fn read_fonts(dir: Option<&Path>) -> Result<Fonts> {
    static READ: OnceLock<Result<Fonts>> = OnceLock::new();
    READ.get_or_init(|| {
        let write: IDWriteFactory5 = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let fonts = dir.and_then(|dir| font_collection(&write, dir).and_then(|c| c.cast()).ok());
        Ok(Fonts { write, fonts })
    })
    .clone()
}

/// Reads the fonts of `dir` on a thread of its own, so that `Gpu::new` finds them there.
pub fn read_fonts_soon(dir: Option<PathBuf>) {
    std::thread::spawn(move || read_fonts(dir.as_deref()).map(drop));
}

fn font_collection(write: &IDWriteFactory5, dir: &Path) -> Result<IDWriteFontCollection1> {
    unsafe {
        let builder = write.CreateFontSetBuilder()?;
        // the system's fonts too: a family's face that is not ours (Cascadia Mono, Segoe UI Variable) must not fall back
        builder.AddFontSet(&write.GetSystemFontSet()?)?;
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = entry.path();
            if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf")) {
                builder.AddFontFile(&write.CreateFontFileReference(&HSTRING::from(p.as_os_str()), None)?)?;
            }
        }
        write.CreateFontCollectionFromFontSet(&builder.CreateFontSet()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_driver_that_comes_back_is_waited_for_else_the_processor_draws() {
        let tries = Cell::new(0);
        let updated = |kind| {
            tries.set(tries.get() + 1);
            if kind == D3D_DRIVER_TYPE_WARP || tries.get() > 1 { Ok(kind) } else { Err(Error::from(E_FAIL)) }
        };
        assert_eq!(first_device(D3D_DRIVER_TYPE_HARDWARE, Some(Duration::from_secs(30)), updated), Ok((D3D_DRIVER_TYPE_HARDWARE, false)));
        assert_eq!(tries.get(), 2);
        let gone = |kind| if kind == D3D_DRIVER_TYPE_WARP { Ok(kind) } else { Err(Error::from(E_FAIL)) };
        assert_eq!(first_device(D3D_DRIVER_TYPE_HARDWARE, Some(Duration::ZERO), gone), Ok((D3D_DRIVER_TYPE_WARP, true)));
        assert!(first_device(D3D_DRIVER_TYPE_HARDWARE, None, gone).is_err(), "a bench never measures the processor unasked");
    }

    /// How many pixels of window `h` are red, as the compositor shows them.
    fn reds(h: HWND, w: i32) -> usize {
        use windows::Win32::{Graphics::Gdi::*, Storage::Xps::*};
        unsafe {
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -w, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let old = SelectObject(dc, bmp.into());
            // 2: what the compositor shows, PW_RENDERFULLCONTENT
            assert!(PrintWindow(h, dc, PRINT_WINDOW_FLAGS(2)).as_bool());
            let n = std::slice::from_raw_parts(bits as *const u32, (w * w) as usize).iter().filter(|p| **p >> 16 & 255 > (**p >> 8 & 255) + 40).count();
            SelectObject(dc, old);
            let _ = (DeleteObject(bmp.into()), DeleteDC(dc), ReleaseDC(None, screen));
            n
        }
    }

    #[test]
    fn a_menu_cut_short_leaves_none_of_its_lines() {
        use windows::{Win32::{Graphics::Dwm::*, UI::WindowsAndMessaging::*}, core::w};
        const W: i32 = 300;
        let gpu = Gpu::new(None, 0xE00000, 0.0).unwrap();
        unsafe {
            let h = CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), None, WS_POPUP, 0, 0, W, W, None, None, None, None).unwrap();
            // composed, never shown
            DwmSetWindowAttribute(h, DWMWA_CLOAK, &1i32 as *const i32 as _, size_of::<i32>() as u32).unwrap();
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            let root = gpu.surface(h, W as u32, W as u32).unwrap();
            let menu = gpu.layer(&root, W as u32, W as u32, true, None).unwrap();
            let seen = [(); 3].map(|_| {
                gpu.unfold(&menu, rect(20.0, 20.0, 280.0, 280.0), 300.0, Unfold::Right { from: 100.0 }, Opening::Split).unwrap();
                std::thread::sleep(Duration::from_millis(100));
                let opening = reds(h, W);
                gpu.whole(&menu).unwrap();
                std::thread::sleep(Duration::from_millis(400));
                (opening > 0, reds(h, W))
            });
            let _ = DestroyWindow(h);
            assert_eq!(seen, [(true, 0); 3], "(lines seen opening, their pixels left once cut) each time");
        }
    }

    #[test]
    fn around_leaves_the_holes_out_and_nothing_else() {
        let all = rect(0.0, 0.0, 100.0, 60.0);
        let holes = [(0, rect(10.0, 10.0, 80.0, 10.0)), (1, rect(10.0, 30.0, 30.0, 20.0)), (2, rect(60.0, 30.0, 30.0, 20.0))];
        let area = |r: &D2D_RECT_F| (r.right - r.left) * (r.bottom - r.top);
        let parts = around(all, &holes);
        assert_eq!(parts.iter().map(area).sum::<f32>(), 6000.0 - 800.0 - 1200.0);
        assert!(parts.iter().all(|p| holes.iter().all(|h| p.left >= h.1.right || p.right <= h.1.left || p.top >= h.1.bottom || p.bottom <= h.1.top)));
        assert_eq!(around(all, &[]).len(), 1);
    }

    #[test]
    fn a_blurred_panel_is_as_opaque_as_a_sharp_one() {
        for solid in [0.4, 0.9, 1.0] {
            for blurred in [0.0, 0.3, 1.0] {
                let seen = (0..=18).fold(0.0, |under: f32, i| { let a = part_of(i, 18, blurred, solid) * solid; a + under * (1.0 - a) });
                assert!((seen - solid).abs() < 1e-3, "{solid} {blurred}: {seen}");
            }
        }
    }

    #[test]
    fn bezier_follows_css_curves() {
        for i in 0..=10 {
            let x = i as f32 / 10.0;
            let (y, slope) = bezier(SMOOTH, x);
            assert!((y - (3.0 * x * x - x * 2.0 * x * x)).abs() < 1e-4);
            assert!((slope - 6.0 * x * (1.0 - x)).abs() < 1e-2);
        }
        assert!(bezier(FRAME_OPENS, 0.0).0.abs() < 1e-4 && (bezier(FRAME_OPENS, 1.0).0 - 1.0).abs() < 1e-4);
        assert!((bezier(FRAME_OPENS, 0.0).1 - 0.7 / 0.3).abs() < 1e-2);
        assert!((bezier(ARRIVE, 0.0).1 - 0.8 / 0.2).abs() < 1e-2 && bezier(ARRIVE, 1.0).1.abs() < 1e-2);
    }

    #[test]
    fn a_surface_takes_its_texts_with_it() {
        let gpu = Gpu::new(None, 0, 0.0).unwrap();
        let ink = gpu.brush(rgba(0xFFFFFF, 1.0)).unwrap();
        let write = |dc: &Dc, i: u32| {
            gpu.text(&format!("{i} %"), "Segoe UI", 12.0, DWRITE_FONT_WEIGHT_NORMAL, 0.0)?.draw(dc, 0.0, 0.0, &ink);
            Ok(())
        };
        let kept = || SEEN.with_borrow(HashMap::len);
        for i in 0..8 {
            let s = gpu.sheet(64, 32).unwrap();
            s.noted.set(true);
            gpu.frame(&s, |dc| write(dc, i)).unwrap();
            assert_eq!((kept(), gpu.seen(&s).len()), (1, 1), "the glitch finds it while it shows");
        }
        assert_eq!(kept(), 0, "nothing stays of surfaces that went");
        let s = gpu.sheet(64, 32).unwrap();
        gpu.frame(&s, |dc| write(dc, 0)).unwrap();
        assert_eq!(kept(), 0, "a surface the glitch does not look at notes none");
        s.noted.set(true);
        gpu.frame_sheet(&s, |dc| write(dc, 0)).unwrap();
        assert_eq!(kept(), 0, "a sheet notes none");
        let mut l = gpu.layer(&s, 64, 32, true, None).unwrap();
        l.noted.set(true);
        gpu.frame(&l, |dc| write(dc, 0)).unwrap();
        assert_eq!(gpu.seen(&l).len(), 1);
        gpu.renew(&mut l).unwrap();
        assert_eq!(gpu.seen(&l).len(), 0, "a renewed layer shows none of its old texts");
    }

    /// The alpha down the middle of `s` drawn in `face` at `size`, row by row.
    fn profile(gpu: &Gpu, s: &str, face: winrust_common::theme::Face, size: f32) -> Vec<u8> {
        let t = gpu.text(s, face.family, size, DWRITE_FONT_WEIGHT(face.weight as i32), 0.0).unwrap();
        let (w, h) = (t.w.ceil() as u32 + 4, t.h.ceil() as u32 + 4);
        let ink: ID2D1Brush = unsafe { gpu.dc.CreateSolidColorBrush(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, None).unwrap().cast().unwrap() };
        let px = gpu.snapshot(w, h, |dc| {
            t.draw(dc, 2.0, 2.0, &ink);
            Ok(())
        })
        .unwrap();
        (0..h).map(|y| (0..w).map(|x| px[((y * w + x) * 4 + 3) as usize]).max().unwrap()).collect()
    }

    #[test]
    fn every_family_dots_its_i() {
        use winrust_common::theme::{Family, Setup};
        let gpu = Gpu::new(Some(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fonts")), 0, 0.0).unwrap();
        let mut faces: Vec<_> = Family::ALL.iter().flat_map(|f| {
            let t = Setup::parse(&format!("family={}", f.name())).look(None).tokens;
            [t.head, t.body, t.figures, t.hero]
        }).collect();
        faces.dedup();
        let mut fused = Vec::new();
        for face in faces {
            // the families' default text sizes, from their labels up
            for size in (24..=48).map(|i| i as f32 * 0.5) {
                let (i, stem) = (profile(&gpu, "i", face, size), profile(&gpu, "\u{131}", face, size));
                // between the dot's peak and the stem's first solid row, a row clearly lighter than both: else the i reads as an l
                let solid = u16::from(*stem.iter().max().unwrap()) * 3 / 4;
                let top = stem.iter().position(|&a| u16::from(a) >= solid).unwrap();
                let peak = (0..top).max_by_key(|&y| i[y]).unwrap();
                if !(peak + 1..top).any(|y| u16::from(i[y]) * 4 < u16::from(i[peak].min(i[top])) * 3) {
                    fused.push(format!("{} {}: {size}", face.family, face.weight));
                }
            }
        }
        assert!(fused.is_empty(), "the dot of the i runs into its stem: {fused:?}");
    }

    #[test]
    fn a_bar_goes_pixel_by_pixel() {
        for keys in [vec![(0.0, 3.25), (0.5, 9.5)], vec![(0.0, 9.5), (0.5, 3.0)], vec![(0.0, 4.0), (0.5, 4.3)], vec![(0.0, 2.0), (0.1, 8.0), (0.3, 5.5), (0.5, 5.5)]] {
            let way = pixels(&keys, (0.0, 20.0));
            assert!(way.windows(2).all(|w| w[0].0 < w[1].0) && way[0].0 == 0.0, "{way:?}");
            for i in 0..=1000 {
                let t = i as f32 * 0.5 / 1000.0;
                let k = keys.windows(2).rev().find(|k| k[0].0 <= t).unwrap();
                let x = k[0].1 + (k[1].1 - k[0].1) * (t - k[0].0) / (k[1].0 - k[0].0);
                let p = way.iter().rev().find(|p| p.0 <= t).unwrap();
                let into = p.2 + p.3 * (t - p.0);
                assert!((p.1 + into - x).abs() < 2e-3 && (-2e-3..1.002).contains(&into), "at {t}: {x}, {p:?}");
            }
        }
        // half of the first pixel is the bar's: half of that half is half lit
        assert_eq!(pixels(&[(0.0, 3.75), (1.0, 3.75)], (3.5, 9.0))[0], (0.0, 3.0, 0.5, 0.0));
    }

    #[test]
    fn a_lap_started_midway_runs_as_the_whole_one() {
        let lap = Lap { pieces: vec![(0.0, [0.0; 4]), (1.6, [0.0, 0.0, -30.0, 10.0]), (3.6, [-40.0, 0.0, 0.0, 0.0])], period: 5.2 };
        for phase in [0.0, 0.7, 1.6, 2.5, 3.6, 4.9, 12.3] {
            let (pieces, again) = lap.from_phase(phase);
            assert!(pieces.windows(2).all(|w| w[0].0 < w[1].0) && pieces[0].0 == 0.0);
            let run = Lap { pieces, period: f32::MAX };
            for i in 0..400 {
                let t = i as f32 * 0.05;
                // what the compositor shows: the pieces, then the lap before `again` over and over
                let shown = if t < again { t } else { again - lap.period + (t - again) % lap.period };
                assert!((run.at(shown) - lap.at(phase + t)).abs() < 1e-3, "phase {phase} t {t}");
            }
        }
    }
}
