//! The contour a held window draws around itself: a DirectComposition target of its own, topmost, attached from inside
//! its process, so the contour is part of the window and moves, sizes and stacks with it. Its bands are stretched
//! pixels of colour: a resize only moves them, and the focus ring plays on the compositor. One WARP device per process,
//! made off the windows' threads. A window whose caption the system draws, or whose target is taken, plays the focus
//! on the system's edge instead (`frame::edge`). The contours drawn outside the window are its band's (`band`); a window
//! that cannot hold one shows none, the system's edge hidden too.
use crate::{band, frame, style};
use arasaka_winfx::{
    Style,
    contour::{self, Bar, Bezier, Piece, Pose, focus},
    flag,
};
use std::sync::Mutex;
use windows::{
    Win32::{
        Foundation::{HMODULE, HWND as Hwnd, POINT as Point},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_WARP,
            Direct3D11::{D3D11_BOX, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D},
            DirectComposition::*,
            Dxgi::{
                Common::{DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM},
                IDXGIDevice,
            },
        },
    },
    core::{Interface, Result},
};
use windows_numerics::Matrix3x2;
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    System::Threading::GetCurrentThreadId,
    Graphics::{
        Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        Gdi::ClientToScreen,
    },
    UI::{
        HiDpi::{DPI_AWARENESS_PER_MONITOR_AWARE, GetAwarenessFromDpiAwarenessContext, GetDpiForWindow, GetWindowDpiAwarenessContext},
        WindowsAndMessaging::{GetClientRect, GetForegroundWindow, GetWindowThreadProcessId, KillTimer, PostMessageW, SetTimer},
    },
};

pub(crate) const RING_TIMER: usize = 0xA7A5_0F02;
pub(crate) const EDGE_TIMER: usize = 0xA7A5_0F03;
/// The edge lights in these steps.
const EDGE_STEPS: u32 = 7;
const EDGE_STEP_MS: u32 = 25;
/// The colours kept made: a new look brings new ones.
const INKS: usize = 48;

struct Device {
    dcomp: IDCompositionDevice,
    context: ID3D11DeviceContext,
    _d3d: ID3D11Device,
    inks: Vec<(u32, IDCompositionSurface)>,
}

/// A window drawing its contour: its target, the bars at rest out of the focus and in it, the second lighting over the
/// first as the window takes the focus, and the ring above them.
struct Drawn {
    hwnd: usize,
    _target: IDCompositionTarget,
    off: Rest,
    on: Rest,
    lit: IDCompositionEffectGroup,
    ring: IDCompositionVisual,
    /// Where the contour runs in the client area: left, top, width, height.
    at: [f32; 4],
    scale: f32,
    active: bool,
    version: u32,
}

#[derive(Default)]
struct State {
    device: Option<Device>,
    making: bool,
    drawn: Vec<Drawn>,
    /// Windows whose target was refused: they keep the system's edge.
    refused: Vec<usize>,
    /// Windows lighting the system's edge, and their step.
    edges: Vec<(usize, u32)>,
    bars: Vec<Bar>,
}

// The device and its objects are used under the lock only, from whichever window's thread holds it.
unsafe impl Send for State {}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(s.get_or_insert_with(State::default))
}

/// Whether the style asks for anything of the contour on the window's edge.
fn wanted(s: &Style) -> bool {
    s.has(flag::FRAME) && !band::outside(s) && (s.contour != contour::SYSTEM || s.focus.variant != focus::OFF)
}

/// Makes the process's device on a thread of its own, the first time it is wanted: the held windows take their contour
/// once it is there.
pub(crate) fn make() {
    let s = style();
    if !wanted(&s) || with(|s| s.device.is_some() || std::mem::replace(&mut s.making, true)) {
        return;
    }
    // a thread the process cannot make, short of address space, leaves the contour off rather than the process down
    let made = std::thread::Builder::new().stack_size(1 << 20).spawn(|| {
        let made = device().ok();
        let ready = made.is_some();
        with(|s| (s.device, s.making) = (made, false));
        if ready {
            crate::win::restyle_all();
        }
    });
    if made.is_err() {
        with(|s| s.making = false);
    }
}

fn device() -> Result<Device> {
    unsafe {
        let (mut d3d, mut context) = (None, None);
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d3d), None, Some(&mut context))?;
        let (Some(d3d), Some(context)) = (d3d, context) else { return Err(windows::core::Error::empty()) };
        let dxgi: IDXGIDevice = d3d.cast()?;
        Ok(Device { dcomp: DCompositionCreateDevice(&dxgi)?, context, _d3d: d3d, inks: Vec::new() })
    }
}

/// COLORREF and opacity as a premultiplied BGRA pixel.
fn pixel(colour: u32, alpha: f32) -> u32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    let k = |shift: u32| ((colour >> shift & 0xFF) * a + 127) / 255;
    a << 24 | k(0) << 16 | k(8) << 8 | k(16)
}

impl Device {
    /// One pixel of `colour` at `alpha`, made once.
    fn ink(&mut self, colour: u32, alpha: f32) -> Result<IDCompositionSurface> {
        let px = pixel(colour, alpha);
        if let Some(i) = self.inks.iter().find(|i| i.0 == px) {
            return Ok(i.1.clone());
        }
        if self.inks.len() >= INKS {
            self.inks.clear();
        }
        unsafe {
            let s = self.dcomp.CreateSurface(1, 1, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED)?;
            let mut at = Point::default();
            let tex: ID3D11Texture2D = s.BeginDraw(None, &mut at)?;
            let b = D3D11_BOX { left: at.x as u32, top: at.y as u32, front: 0, right: at.x as u32 + 1, bottom: at.y as u32 + 1, back: 1 };
            self.context.UpdateSubresource(&tex, 0, Some(&b), (&raw const px).cast(), 4, 4);
            s.EndDraw()?;
            self.inks.push((px, s.clone()));
            Ok(s)
        }
    }
}

/// Where the window shows within its client area, as the contour runs: its visible bounds, without the system's
/// invisible resize borders. `None` for a window whose coordinates the system scales for it.
fn bounds(h: HWND) -> Option<([f32; 4], f32)> {
    unsafe {
        if GetAwarenessFromDpiAwarenessContext(GetWindowDpiAwarenessContext(h)) != DPI_AWARENESS_PER_MONITOR_AWARE {
            return None;
        }
        let (mut r, mut c, mut o) = (RECT::default(), RECT::default(), POINT { x: 0, y: 0 });
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&raw mut r).cast(), size_of::<RECT>() as u32) != 0 || GetClientRect(h, &mut c) == 0 {
            return None;
        }
        ClientToScreen(h, &mut o);
        let (x0, y0) = ((r.left - o.x).max(0), (r.top - o.y).max(0));
        let (x1, y1) = ((r.right - o.x).min(c.right), (r.bottom - o.y).min(c.bottom));
        (x1 > x0 && y1 > y0).then(|| ([x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32], GetDpiForWindow(h) as f32 / 96.0))
    }
}

/// Where the cubic-bezier `b` is at `x` of its time, and its slope there.
fn bezier(b: Bezier, x: f32) -> (f32, f32) {
    let at = |p1: f32, p2: f32, s: f32| 3.0 * (1.0 - s) * (1.0 - s) * s * p1 + 3.0 * (1.0 - s) * s * s * p2 + s * s * s;
    let slope = |p1: f32, p2: f32, s: f32| 3.0 * (1.0 - s) * (1.0 - s) * p1 + 6.0 * (1.0 - s) * s * (p2 - p1) + 3.0 * s * s * (1.0 - p2);
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if at(b[0], b[2], mid) < x { lo = mid } else { hi = mid }
    }
    let s = (lo + hi) / 2.0;
    let d = s.clamp(1e-3, 1.0 - 1e-3);
    (at(b[1], b[3], s), slope(b[1], b[3], d) / slope(b[0], b[2], d).max(1e-6))
}

/// The cubics a curve is run as.
const CURVE_STEPS: u8 = 8;

/// Adds to `a` a move from `v.0` to `v.1` in `t` s from `at` s along `b`, in cubics of time matching the curve's values
/// and slopes at their ends.
fn along(a: &IDCompositionAnimation, at: f32, t: f32, v: (f32, f32), b: Bezier) -> Result<()> {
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

/// Piece `p` of a ring playing `t` s, from `origin`, as a visual.
fn piece(dev: &mut Device, p: &Piece, t: f32, origin: (f32, f32)) -> Result<Option<IDCompositionVisual>> {
    let Some(first) = p.poses.first() else { return Ok(None) };
    unsafe {
        let v = dev.dcomp.CreateVisual()?;
        v.SetContent(&dev.ink(p.colour, 1.0)?)?;
        let run = |of: &dyn Fn(&Pose) -> f32| -> Result<Option<IDCompositionAnimation>> {
            if p.poses.iter().all(|q| of(q) == of(first)) {
                return Ok(None);
            }
            let a = dev.dcomp.CreateAnimation()?;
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
        let of: [&dyn Fn(&Pose) -> f32; 4] = [&|q| b[2] * q.size.0, &|q| b[3] * q.size.1, &|q| origin.0 + q.by.0 + side(b[0], p.about.0, q.size.0), &|q| origin.1 + q.by.1 + side(b[1], p.about.1, q.size.1)];
        let place = dev.dcomp.CreateMatrixTransform()?;
        let [w, h, x, y] = of.map(|f| f(first));
        place.SetMatrix(&Matrix3x2 { M11: w, M12: 0.0, M21: 0.0, M22: h, M31: x, M32: y })?;
        for (f, (row, column)) in of.iter().zip([(0, 0), (1, 1), (2, 0), (2, 1)]) {
            if let Some(a) = run(f)? {
                place.SetMatrixElement(row, column, &a)?;
            }
        }
        v.SetTransform(&place)?;
        let shown = dev.dcomp.CreateEffectGroup()?;
        match run(&|q| q.show)? {
            Some(a) => shown.SetOpacity(&a)?,
            None => shown.SetOpacity2(first.show)?,
        }
        v.SetEffect(&shown)?;
        Ok(Some(v))
    }
}

fn place(v: &IDCompositionVisual, b: &Bar, origin: [f32; 4]) -> Result<()> {
    unsafe { v.SetTransform2(&Matrix3x2 { M11: b.band[2], M12: 0.0, M21: 0.0, M22: b.band[3], M31: origin[0] + b.band[0], M32: origin[1] + b.band[1] }) }
}

/// The bars at rest of a window in front or not, under one visual.
struct Rest {
    group: IDCompositionVisual,
    bars: Vec<IDCompositionVisual>,
    active: bool,
}

impl Rest {
    fn new(dev: &Device, active: bool) -> Result<Self> {
        Ok(Self { group: unsafe { dev.dcomp.CreateVisual()? }, bars: Vec::new(), active })
    }

    fn laid(&self, s: &Style, at: [f32; 4], scale: f32, bars: &mut Vec<Bar>) {
        contour::rest(bars, s.contour, &s.focus, if self.active { s.border } else { s.border_inactive }, self.active, at[2], at[3], scale);
    }

    /// Made again in the style's colours.
    fn dress(&mut self, dev: &mut Device, s: &Style, at: [f32; 4], scale: f32, bars: &mut Vec<Bar>) -> Result<()> {
        self.laid(s, at, scale, bars);
        unsafe {
            self.group.RemoveAllVisuals()?;
            self.bars.clear();
            for b in bars.iter() {
                let v = dev.dcomp.CreateVisual()?;
                v.SetContent(&dev.ink(b.colour, b.alpha)?)?;
                place(&v, b, at)?;
                self.group.AddVisual(&v, true, None)?;
                self.bars.push(v);
            }
        }
        Ok(())
    }

    /// Moved to `at`, made again if it has another count of bars there.
    fn follow(&mut self, dev: &mut Device, s: &Style, at: [f32; 4], scale: f32, bars: &mut Vec<Bar>) -> Result<()> {
        self.laid(s, at, scale, bars);
        if bars.len() == self.bars.len() { self.bars.iter().zip(bars.iter()).try_for_each(|(v, b)| place(v, b, at)) } else { self.dress(dev, s, at, scale, bars) }
    }
}

/// The bars in front shown or not, at once.
fn hold(lit: &IDCompositionEffectGroup, on: bool) -> Result<()> {
    let of = |on: bool| if on { 1.0 } else { 0.0 };
    // the value it was last given is not taken again, even with an animation set since: the animation stays
    unsafe {
        lit.SetOpacity2(of(!on))?;
        lit.SetOpacity2(of(on))
    }
}

/// The bars at rest of `d`, made again in the style's colours.
fn dress(dev: &mut Device, d: &mut Drawn, s: &Style, bars: &mut Vec<Bar>) -> Result<()> {
    d.off.dress(dev, s, d.at, d.scale, bars)?;
    d.on.dress(dev, s, d.at, d.scale, bars)?;
    hold(&d.lit, d.active)?;
    d.version = s.version;
    Ok(())
}

/// `d`'s bars in front light as the system's edge does, held at each key.
fn light_bars(dev: &Device, d: &Drawn, f: &contour::Focus) -> Result<()> {
    let t = (EDGE_STEPS * EDGE_STEP_MS) as f32 / 1000.0;
    unsafe {
        let a = dev.dcomp.CreateAnimation()?;
        if f.lit.n == 0 {
            a.AddCubic(0.0, 0.0, 1.0 / t, 0.0, 0.0)?;
        } else {
            a.AddCubic(0.0, 0.0, 0.0, 0.0, 0.0)?;
            for k in f.lit.iter() {
                a.AddCubic((k[0] * t) as f64, k[1], 0.0, 0.0, 0.0)?;
            }
        }
        a.End(t as f64, 1.0)?;
        d.lit.SetOpacity(&a)
    }
}

/// Takes or gives back `h`'s contour as the style asks: in its band when drawn outside, or none, by its own
/// target when it draws its own caption, on the system's edge otherwise.
pub(crate) fn own(h: HWND) {
    // a window's frame changes on its own thread, where its timers run
    if unsafe { GetWindowThreadProcessId(h, std::ptr::null_mut()) != GetCurrentThreadId() } {
        unsafe { PostMessageW(h, crate::control_msg(), arasaka_winfx::control::RESTYLE, 0) };
        return;
    }
    let held = band::holds(h);
    if band::own(h, &style()) {
        forget(h);
        frame::paint(h);
        return;
    }
    // the frame set for the band, its backdrop for one, goes back with it
    if held {
        frame::paint(h);
    }
    let s = style();
    if !wanted(&s) || crate::caption::classic(h) {
        forget(h);
        return;
    }
    make();
    let Some((at, scale)) = bounds(h) else { return };
    let active = unsafe { GetForegroundWindow() } == h;
    let attached = with(|st| {
        let State { device, drawn, refused, bars, .. } = st;
        let dev = device.as_mut()?;
        if refused.contains(&(h as usize)) {
            return None;
        }
        if let Some(d) = drawn.iter_mut().find(|d| d.hwnd == h as usize) {
            if d.version != s.version {
                d.active = active;
                (d.at, d.scale) = (at, scale);
                dress(dev, d, &s, bars).ok()?;
                unsafe { dev.dcomp.Commit().ok()? };
            }
            return Some(false);
        }
        match attach(dev, h, at, scale, active, &s, bars) {
            Ok(d) => {
                drawn.push(d);
                Some(true)
            }
            Err(_) => {
                refused.push(h as usize);
                None
            }
        }
    });
    if attached.is_some() {
        frame::paint(h);
    }
    if attached == Some(true) && active {
        play(h);
    }
}

fn attach(dev: &mut Device, h: HWND, at: [f32; 4], scale: f32, active: bool, s: &Style, bars: &mut Vec<Bar>) -> Result<Drawn> {
    unsafe {
        let target = dev.dcomp.CreateTargetForHwnd(Hwnd(h), true)?;
        let root = dev.dcomp.CreateVisual()?;
        root.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR)?;
        let (off, on, ring, lit) = (Rest::new(dev, false)?, Rest::new(dev, true)?, dev.dcomp.CreateVisual()?, dev.dcomp.CreateEffectGroup()?);
        on.group.SetEffect(&lit)?;
        for v in [&off.group, &on.group, &ring] {
            root.AddVisual(v, true, None)?;
        }
        target.SetRoot(&root)?;
        let mut d = Drawn { hwnd: h as usize, _target: target, off, on, lit, ring, at, scale, active, version: 0 };
        dress(dev, &mut d, s, bars)?;
        dev.dcomp.Commit()?;
        Ok(d)
    }
}

/// Whether the system's edge is hidden on `h`: it draws its contour itself, or shows none in place of an outer one.
pub(crate) fn hides_edge(h: HWND) -> bool {
    let s = style();
    band::outside(&s) || (s.contour != contour::SYSTEM && with(|st| st.drawn.iter().any(|d| d.hwnd == h as usize)))
}

/// `h` moved or changed size: its bars follow, and a ring playing at the old size stops.
pub(crate) fn follow(h: HWND) {
    let Some((at, scale)) = with(|s| s.drawn.iter().any(|d| d.hwnd == h as usize)).then(|| bounds(h)).flatten() else { return };
    let s = style();
    let stopped = with(|st| {
        let State { device, drawn, bars, .. } = st;
        let (Some(dev), Some(d)) = (device.as_mut(), drawn.iter_mut().find(|d| d.hwnd == h as usize)) else { return false };
        if d.at == at && d.scale == scale {
            return false;
        }
        let resized = d.scale != scale || d.at[2] != at[2] || d.at[3] != at[3];
        (d.at, d.scale) = (at, scale);
        let _ = d.off.follow(dev, &s, at, scale, bars);
        let _ = d.on.follow(dev, &s, at, scale, bars);
        let playing = resized && unsafe { d.ring.RemoveAllVisuals() }.is_ok();
        let _ = unsafe { dev.dcomp.Commit() };
        playing
    });
    if stopped {
        unsafe { KillTimer(h, RING_TIMER) };
    }
}

/// `h` comes in front or leaves it: its bars change colour, lit as the focus plays on the one in front.
pub(crate) fn activate(h: HWND, active: bool) {
    if band::holds(h) {
        return band::activate(h, active);
    }
    let s = style();
    if !wanted(&s) {
        return;
    }
    let drawn = with(|st| {
        let State { device, drawn, .. } = st;
        let (Some(dev), Some(d)) = (device.as_mut(), drawn.iter_mut().find(|d| d.hwnd == h as usize)) else { return false };
        if d.active != active {
            d.active = active;
            // the ring lights them as it plays
            if !(active && plays(&s)) {
                let _ = hold(&d.lit, active);
                let _ = unsafe { dev.dcomp.Commit() };
            }
        }
        true
    });
    if active {
        if drawn { play(h) } else { light(h) }
    }
}

/// The focus again on `h`: the settings' preview.
pub(crate) fn replay(h: HWND) {
    if band::holds(h) {
        band::play(h)
    } else if with(|s| s.drawn.iter().any(|d| d.hwnd == h as usize)) {
        play(h)
    } else {
        light(h)
    }
}

fn plays(s: &Style) -> bool {
    s.focus.variant != focus::OFF && s.focus.ms > 0.0
}

/// The ring on `h`, over its bars lighting, gone once played.
fn play(h: HWND) {
    let s = style();
    if !plays(&s) {
        return;
    }
    let ms = with(|st| {
        let State { device, drawn, .. } = st;
        let (Some(dev), Some(d)) = (device.as_mut(), drawn.iter_mut().find(|d| d.hwnd == h as usize)) else { return None };
        let ring = contour::ring(&s.focus, d.at[2], d.at[3], d.scale);
        let t = s.focus.ms / 1000.0;
        unsafe { d.ring.RemoveAllVisuals().ok()? };
        if d.active {
            light_bars(dev, d, &s.focus).ok()?;
        }
        for p in &ring {
            if let Ok(Some(v)) = piece(dev, p, t, (d.at[0], d.at[1])) {
                unsafe { d.ring.AddVisual(&v, true, None).ok()? };
            }
        }
        unsafe { dev.dcomp.Commit().ok()? };
        Some(s.focus.ms as u32 + 1)
    });
    if let Some(ms) = ms {
        unsafe { SetTimer(h, RING_TIMER, ms, None) };
    }
}

/// The focus on the system's edge of `h`, lit in steps as the focus slot plays.
fn light(h: HWND) {
    let s = style();
    if s.focus.variant == focus::OFF || !wanted(&s) {
        return;
    }
    with(|st| {
        st.edges.retain(|e| e.0 != h as usize);
        st.edges.push((h as usize, 0));
    });
    frame::edge(h, s.border_inactive);
    unsafe { SetTimer(h, EDGE_TIMER, EDGE_STEP_MS, None) };
}

/// A timer of the contour on `h`: true when it was one.
pub(crate) fn tick(h: HWND, id: usize) -> bool {
    match id {
        RING_TIMER => {
            unsafe { KillTimer(h, RING_TIMER) };
            with(|st| {
                if let (Some(dev), Some(d)) = (st.device.as_ref(), st.drawn.iter().find(|d| d.hwnd == h as usize)) {
                    unsafe {
                        let _ = d.ring.RemoveAllVisuals();
                        let _ = dev.dcomp.Commit();
                    }
                }
            });
            true
        }
        EDGE_TIMER => {
            let step = with(|st| {
                let e = st.edges.iter_mut().find(|e| e.0 == h as usize)?;
                e.1 += 1;
                let step = e.1;
                if step >= EDGE_STEPS {
                    st.edges.retain(|e| e.0 != h as usize);
                }
                Some(step)
            });
            let s = style();
            let step = step.unwrap_or(EDGE_STEPS);
            if step >= EDGE_STEPS {
                unsafe { KillTimer(h, EDGE_TIMER) };
            }
            let lit = contour::lit(&s.focus, step as f32 / EDGE_STEPS as f32);
            frame::edge(h, contour::mix(s.border_inactive, s.border, lit));
            true
        }
        _ => false,
    }
}

/// `h` goes or is let go: its target with it.
pub(crate) fn forget(h: HWND) {
    unsafe {
        KillTimer(h, RING_TIMER);
        KillTimer(h, EDGE_TIMER);
    }
    with(|s| {
        s.edges.retain(|e| e.0 != h as usize);
        s.refused.retain(|&r| r != h as usize);
        let before = s.drawn.len();
        s.drawn.retain(|d| d.hwnd != h as usize);
        if s.drawn.len() != before
            && let Some(dev) = &s.device
        {
            let _ = unsafe { dev.dcomp.Commit() };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_without_its_outer_band_draws_nothing_on_its_edge() {
        let at = |contour: u32| wanted(&Style { flags: flag::ON | flag::FRAME, contour, focus: contour::Focus { variant: focus::BRACKETS, ..Default::default() }, ..Style::default() });
        assert!(at(contour::SYSTEM) && at(contour::BRACKETS));
        assert!(!at(contour::OUTER_BEVELS) && !at(contour::OUTER_BRACKETS));
    }

    #[test]
    fn colours_go_premultiplied_in_bgra() {
        assert_eq!(pixel(0x0000FF, 1.0), 0xFFFF0000);
        assert_eq!(pixel(0xFF0000, 1.0), 0xFF0000FF);
        assert_eq!(pixel(0xFFFFFF, 0.0), 0);
        assert_eq!(pixel(0x00FF00, 0.5), 0x80008000);
    }

    #[test]
    fn a_curve_runs_from_rest_to_its_end() {
        let settle = [0.34, 1.3, 0.5, 1.0];
        assert!(bezier(settle, 0.0).0.abs() < 1e-3 && (bezier(settle, 1.0).0 - 1.0).abs() < 1e-3);
        assert!((1..100).any(|i| bezier(settle, i as f32 / 100.0).0 > 1.0), "it overshoots");
    }
}
