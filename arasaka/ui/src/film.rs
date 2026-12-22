//! What the render bench films (tools/render-bench): DirectComposition's objects, each also keeping what it was told,
//! and a clock the bench turns, so a window's whole tree can be drawn offscreen as the compositor would show it at any
//! moment. The methods have DirectComposition's names and only forward to it outside the bench.
#![allow(non_snake_case)]
use crate::{Dc, rgba};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::{self, Duration},
};
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::{
            Direct2D::{Common::*, *},
            DirectComposition::*,
            Dxgi::{Common::*, IDXGIDevice3},
        },
    },
    core::{Interface, Result},
};
use windows_numerics::Matrix3x2;

static FILMING: AtomicBool = AtomicBool::new(false);
static START: OnceLock<time::Instant> = OnceLock::new();
/// The bench's clock, ns since `START`.
static CLOCK: AtomicU64 = AtomicU64::new(0);

/// From now on the motions follow the bench's clock, and what they show is kept to be drawn.
pub fn start() {
    START.get_or_init(time::Instant::now);
    FILMING.store(true, Relaxed);
}

pub fn on() -> bool {
    FILMING.load(Relaxed)
}

/// Moves the bench's clock on.
pub fn turn(by: Duration) {
    CLOCK.fetch_add(by.as_nanos() as u64, Relaxed);
}

/// `std::time::Instant`, on the bench's clock while it films.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Instant(time::Instant);

impl Instant {
    pub fn now() -> Self {
        match START.get().filter(|_| on()) {
            Some(&s) => Self(s + Duration::from_nanos(CLOCK.load(Relaxed))),
            None => Self(time::Instant::now()),
        }
    }

    pub fn elapsed(&self) -> Duration {
        Self::now() - *self
    }

    pub fn saturating_duration_since(&self, o: Self) -> Duration {
        self.0.saturating_duration_since(o.0)
    }

    pub fn checked_duration_since(&self, o: Self) -> Option<Duration> {
        self.0.checked_duration_since(o.0)
    }
}

impl std::ops::Sub for Instant {
    type Output = Duration;
    fn sub(self, o: Self) -> Duration {
        self.0 - o.0
    }
}

impl std::ops::Sub<Duration> for Instant {
    type Output = Self;
    fn sub(self, d: Duration) -> Self {
        Self(self.0 - d)
    }
}

impl std::ops::Add<Duration> for Instant {
    type Output = Self;
    fn add(self, d: Duration) -> Self {
        Self(self.0 + d)
    }
}

/// A property: still, or going through an animation's cubics since it was set.
#[derive(Clone)]
enum Value {
    Still(f32),
    Moves(Instant, Vec<(f64, [f32; 4])>, Option<(f64, f64)>),
}

impl Value {
    fn now(&self) -> f32 {
        match self {
            Value::Still(v) => *v,
            Value::Moves(since, pieces, repeat) => {
                let mut t = since.elapsed().as_secs_f64();
                if let Some((from, lap)) = repeat.filter(|r| t >= r.0) {
                    t = from - lap + (t - from) % lap;
                }
                let Some((from, [a, b, c, d])) = pieces.iter().rev().find(|p| p.0 <= t).or(pieces.first()).copied() else { return 0.0 };
                let u = (t - from).max(0.0) as f32;
                a + u * (b + u * (c + u * d))
            }
        }
    }
}

type Kept<T> = Option<Rc<RefCell<T>>>;

fn kept<T>(v: T) -> Kept<T> {
    on().then(|| Rc::new(RefCell::new(v)))
}

fn tell<T>(k: &Kept<T>, f: impl FnOnce(&mut T)) {
    if let Some(k) = k {
        f(&mut k.borrow_mut());
    }
}

pub struct Animation {
    raw: IDCompositionAnimation,
    pieces: RefCell<Vec<(f64, [f32; 4])>>,
    repeat: Cell<Option<(f64, f64)>>,
}

impl Animation {
    pub unsafe fn AddCubic(&self, at: f64, a: f32, b: f32, c: f32, d: f32) -> Result<()> {
        if on() {
            self.pieces.borrow_mut().push((at, [a, b, c, d]));
        }
        unsafe { self.raw.AddCubic(at, a, b, c, d) }
    }

    pub unsafe fn AddRepeat(&self, at: f64, lap: f64) -> Result<()> {
        self.repeat.set(Some((at, lap)));
        unsafe { self.raw.AddRepeat(at, lap) }
    }

    pub unsafe fn End(&self, at: f64, v: f32) -> Result<()> {
        if on() {
            self.pieces.borrow_mut().push((at, [v, 0.0, 0.0, 0.0]));
        }
        unsafe { self.raw.End(at, v) }
    }

    fn value(&self) -> Value {
        Value::Moves(Instant::now(), self.pieces.borrow().clone(), self.repeat.get())
    }
}

pub struct Effect {
    raw: IDCompositionEffectGroup,
    opacity: Kept<Value>,
}

impl Effect {
    pub unsafe fn SetOpacity(&self, a: &Animation) -> Result<()> {
        tell(&self.opacity, |o| *o = a.value());
        unsafe { self.raw.SetOpacity(&a.raw) }
    }

    pub unsafe fn SetOpacity2(&self, v: f32) -> Result<()> {
        tell(&self.opacity, |o| *o = Value::Still(v));
        unsafe {
            // the value it was last given is not taken again, even with an animation set since: the animation stays
            self.raw.SetOpacity2(if v == 0.0 { 1.0 } else { 0.0 })?;
            self.raw.SetOpacity2(v)
        }
    }
}

/// A clip's sides: left, top, right, bottom.
pub struct Clip {
    raw: IDCompositionRectangleClip,
    sides: Kept<[Value; 4]>,
}

impl Clip {
    pub unsafe fn SetLeft(&self, a: &Animation) -> Result<()> {
        tell(&self.sides, |s| s[0] = a.value());
        unsafe { self.raw.SetLeft(&a.raw) }
    }

    pub unsafe fn SetTop(&self, a: &Animation) -> Result<()> {
        tell(&self.sides, |s| s[1] = a.value());
        unsafe { self.raw.SetTop(&a.raw) }
    }

    pub unsafe fn SetRight(&self, a: &Animation) -> Result<()> {
        tell(&self.sides, |[.., r, _]| *r = a.value());
        unsafe { self.raw.SetRight(&a.raw) }
    }

    pub unsafe fn SetLeft2(&self, v: f32) -> Result<()> {
        tell(&self.sides, |s| s[0] = Value::Still(v));
        unsafe { self.raw.SetLeft2(v) }
    }

    pub unsafe fn SetRight2(&self, v: f32) -> Result<()> {
        tell(&self.sides, |[.., r, _]| *r = Value::Still(v));
        unsafe { self.raw.SetRight2(v) }
    }

    pub unsafe fn SetTop2(&self, v: f32) -> Result<()> {
        tell(&self.sides, |s| s[1] = Value::Still(v));
        unsafe { self.raw.SetTop2(v) }
    }

    pub unsafe fn SetBottom2(&self, v: f32) -> Result<()> {
        tell(&self.sides, |[.., b]| *b = Value::Still(v));
        unsafe { self.raw.SetBottom2(v) }
    }

    pub unsafe fn SetBottom(&self, a: &Animation) -> Result<()> {
        tell(&self.sides, |[.., b]| *b = a.value());
        unsafe { self.raw.SetBottom(&a.raw) }
    }
}

/// A scale and a place, the two a layer's transform moves: across, down, x, y.
pub struct Place {
    raw: IDCompositionMatrixTransform,
    to: Kept<[Value; 4]>,
}

fn still(m: &Matrix3x2) -> [Value; 4] {
    [m.M11, m.M22, m.M31, m.M32].map(Value::Still)
}

impl Place {
    pub unsafe fn SetMatrix(&self, m: &Matrix3x2) -> Result<()> {
        tell(&self.to, |t| *t = still(m));
        unsafe { self.raw.SetMatrix(m) }
    }

    /// `row`, `column` as DirectComposition counts them: (0, 0) the scale across, (2, 0) the place across.
    pub unsafe fn SetMatrixElement(&self, row: i32, column: i32, a: &Animation) -> Result<()> {
        tell(&self.to, |t| t[if row == 2 { row + column } else { row } as usize] = a.value());
        unsafe { self.raw.SetMatrixElement(row, column, &a.raw) }
    }
}

/// What a visual shows.
pub struct Canvas {
    pub raw: IDCompositionSurface,
    /// The same picture, drawn here instead while filming.
    pub film: Option<ID2D1Bitmap1>,
}

struct Node {
    picture: Option<Rc<Canvas>>,
    x: Value,
    y: Value,
    to: Kept<[Value; 4]>,
    /// What a transform that stays turns, its M12 and M21.
    lean: (f32, f32),
    clip: Kept<[Value; 4]>,
    opacity: Kept<Value>,
    over: Vec<Rc<RefCell<Node>>>,
}

#[derive(Clone)]
pub struct Visual {
    pub raw: IDCompositionVisual,
    node: Kept<Node>,
}

impl Visual {
    pub unsafe fn SetContent(&self, c: Option<&Rc<Canvas>>) -> Result<()> {
        tell(&self.node, |n| n.picture = c.cloned());
        unsafe {
            match c {
                Some(c) => self.raw.SetContent(&c.raw),
                None => self.raw.SetContent(None),
            }
        }
    }

    pub unsafe fn SetOffsetX(&self, a: &Animation) -> Result<()> {
        tell(&self.node, |n| n.x = a.value());
        unsafe { self.raw.SetOffsetX(&a.raw) }
    }

    pub unsafe fn SetOffsetX2(&self, v: f32) -> Result<()> {
        tell(&self.node, |n| n.x = Value::Still(v));
        unsafe { self.raw.SetOffsetX2(v) }
    }

    pub unsafe fn SetOffsetY(&self, a: &Animation) -> Result<()> {
        tell(&self.node, |n| n.y = a.value());
        unsafe { self.raw.SetOffsetY(&a.raw) }
    }

    pub unsafe fn SetOffsetY2(&self, v: f32) -> Result<()> {
        tell(&self.node, |n| n.y = Value::Still(v));
        unsafe { self.raw.SetOffsetY2(v) }
    }

    pub unsafe fn SetClip(&self, c: &Clip) -> Result<()> {
        tell(&self.node, |n| n.clip = c.sides.clone());
        unsafe { self.raw.SetClip(&c.raw) }
    }

    pub unsafe fn SetClip2(&self, r: &D2D_RECT_F) -> Result<()> {
        tell(&self.node, |n| n.clip = kept([r.left, r.top, r.right, r.bottom].map(Value::Still)));
        unsafe { self.raw.SetClip2(r) }
    }

    pub unsafe fn SetTransform(&self, p: &Place) -> Result<()> {
        tell(&self.node, |n| n.to = p.to.clone());
        unsafe { self.raw.SetTransform(&p.raw) }
    }

    pub unsafe fn SetTransform2(&self, m: &Matrix3x2) -> Result<()> {
        tell(&self.node, |n| (n.to, n.lean) = (kept(still(m)), (m.M12, m.M21)));
        unsafe { self.raw.SetTransform2(m) }
    }

    pub unsafe fn SetEffect(&self, e: &Effect) -> Result<()> {
        tell(&self.node, |n| n.opacity = e.opacity.clone());
        unsafe { self.raw.SetEffect(&e.raw) }
    }

    pub unsafe fn SetBitmapInterpolationMode(&self, m: DCOMPOSITION_BITMAP_INTERPOLATION_MODE) -> Result<()> {
        unsafe { self.raw.SetBitmapInterpolationMode(m) }
    }

    pub unsafe fn AddVisual(&self, v: &Visual, above: bool, by: Option<&Visual>) -> Result<()> {
        tell(&self.node, |n| {
            let Some(new) = &v.node else { return };
            let at = by.and_then(|b| b.node.as_ref()).and_then(|b| n.over.iter().position(|o| Rc::ptr_eq(o, b)));
            // by none: above no sibling is under them all
            n.over.insert(at.map_or(if above { 0 } else { n.over.len() }, |i| i + usize::from(above)), new.clone());
        });
        unsafe { self.raw.AddVisual(&v.raw, above, by.map(|b| &b.raw)) }
    }

    pub unsafe fn RemoveVisual(&self, v: &Visual) -> Result<()> {
        tell(&self.node, |n| n.over.retain(|o| v.node.as_ref().is_none_or(|v| !Rc::ptr_eq(o, v))));
        unsafe { self.raw.RemoveVisual(&v.raw) }
    }

    pub unsafe fn RemoveAllVisuals(&self) -> Result<()> {
        tell(&self.node, |n| n.over.clear());
        unsafe { self.raw.RemoveAllVisuals() }
    }
}

thread_local! {
    /// The windows filmed and what each shows, in the order they were made.
    static WINDOWS: RefCell<Vec<(HWND, Rc<RefCell<Node>>)>> = const { RefCell::new(Vec::new()) };
}

pub struct Compositor {
    raw: IDCompositionDevice,
    dc: Dc,
    /// Commits wait for the end of a `together`.
    held: Cell<bool>,
}

impl Compositor {
    pub fn new(dxgi: &IDXGIDevice3, dc: &Dc) -> Result<Self> {
        Ok(Self { raw: unsafe { DCompositionCreateDevice(dxgi)? }, dc: dc.clone(), held: Cell::new(false) })
    }

    /// `v` as window `hwnd`'s content; the target lives as long as the window shows it.
    pub fn root(&self, hwnd: HWND, v: &Visual) -> Result<IDCompositionTarget> {
        if let Some(n) = &v.node {
            WINDOWS.with_borrow_mut(|w| w.push((hwnd, n.clone())));
        }
        unsafe {
            let target = self.raw.CreateTargetForHwnd(hwnd, true)?;
            target.SetRoot(&v.raw)?;
            Ok(target)
        }
    }

    pub unsafe fn Commit(&self) -> Result<()> {
        if self.held.get() { Ok(()) } else { unsafe { self.raw.Commit() } }
    }

    /// What `f` changes shows in one frame, drawn or moved.
    pub fn together<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        let outer = self.held.replace(true);
        let done = f();
        self.held.set(outer);
        unsafe { self.Commit()? };
        done
    }

    pub unsafe fn CreateVisual(&self) -> Result<Visual> {
        let node = Node { picture: None, x: Value::Still(0.0), y: Value::Still(0.0), to: None, lean: (0.0, 0.0), clip: None, opacity: None, over: Vec::new() };
        Ok(Visual { raw: unsafe { self.raw.CreateVisual()? }, node: kept(node) })
    }

    pub unsafe fn CreateAnimation(&self) -> Result<Animation> {
        Ok(Animation { raw: unsafe { self.raw.CreateAnimation()? }, pieces: Default::default(), repeat: Default::default() })
    }

    pub unsafe fn CreateEffectGroup(&self) -> Result<Effect> {
        Ok(Effect { raw: unsafe { self.raw.CreateEffectGroup()? }, opacity: kept(Value::Still(1.0)) })
    }

    pub unsafe fn CreateRectangleClip(&self) -> Result<Clip> {
        Ok(Clip { raw: unsafe { self.raw.CreateRectangleClip()? }, sides: kept([-crate::OPEN, -crate::OPEN, crate::OPEN, crate::OPEN].map(Value::Still)) })
    }

    pub unsafe fn CreateMatrixTransform(&self) -> Result<Place> {
        Ok(Place { raw: unsafe { self.raw.CreateMatrixTransform()? }, to: kept(still(&Matrix3x2::identity())) })
    }

    /// `sparse`: only the parts drawn take memory.
    pub fn canvas(&self, w: u32, h: u32, sparse: bool) -> Result<Rc<Canvas>> {
        let (w, h, format, alpha) = (w.max(1), h.max(1), DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED);
        let raw = unsafe { if sparse { self.raw.CreateVirtualSurface(w, h, format, alpha)?.cast()? } else { self.raw.CreateSurface(w, h, format, alpha)? } };
        let film = on().then(|| blank(&self.dc, w, h)).transpose()?;
        Ok(Rc::new(Canvas { raw, film }))
    }
}

/// A clear picture to draw on and from.
pub fn blank(dc: &Dc, w: u32, h: u32) -> Result<ID2D1Bitmap1> {
    unsafe {
        let b = dc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, None, 0, &crate::bitmap_props(D2D1_BITMAP_OPTIONS_TARGET))?;
        dc.SetTarget(&b);
        dc.BeginDraw();
        dc.Clear(Some(&rgba(0, 0.0)));
        let ended = dc.EndDraw(None, None);
        dc.SetTarget(None);
        ended.map(|_| b)
    }
}

/// The windows filmed, in the order they were made.
pub fn windows() -> Vec<HWND> {
    WINDOWS.with_borrow(|w| w.iter().map(|w| w.0).collect())
}

/// Draws what window `hwnd` shows now at `r`, where it stands: nothing of it shows past its edges.
pub fn draw(dc: &Dc, hwnd: HWND, r: RECT) {
    let Some(node) = WINDOWS.with_borrow(|w| w.iter().find(|w| w.0 == hwnd).map(|w| w.1.clone())) else { return };
    unsafe {
        dc.PushAxisAlignedClip(&D2D_RECT_F { left: r.left as f32, top: r.top as f32, right: r.right as f32, bottom: r.bottom as f32 }, D2D1_ANTIALIAS_MODE_ALIASED);
        draw_node(dc, &node.borrow(), Matrix3x2::translation(r.left as f32, r.top as f32));
        dc.PopAxisAlignedClip();
    }
}

fn draw_node(dc: &Dc, n: &Node, at: Matrix3x2) {
    let o = n.opacity.as_ref().map_or(1.0, |o| o.borrow().now());
    if o <= 0.0 {
        return;
    }
    let mut base = Matrix3x2::default();
    unsafe { dc.GetTransform(&mut base) };
    let to = n.to.as_ref().map_or(Matrix3x2::identity(), |t| {
        let [a, d, x, y] = t.borrow().each_ref().map(Value::now);
        Matrix3x2 { M11: a, M12: n.lean.0, M21: n.lean.1, M22: d, M31: x, M32: y }
    });
    let own = to * Matrix3x2::translation(n.x.now(), n.y.now());
    let clip = n.clip.as_ref().map(|c| c.borrow().each_ref().map(Value::now));
    unsafe {
        dc.SetTransform(&(own * at * base));
        if let Some([left, top, right, bottom]) = clip {
            dc.PushAxisAlignedClip(&D2D_RECT_F { left, top, right: right.max(left), bottom: bottom.max(top) }, D2D1_ANTIALIAS_MODE_ALIASED);
        }
        if o < 1.0 {
            let params = D2D1_LAYER_PARAMETERS1 {
                contentBounds: D2D_RECT_F { left: -f32::MAX, top: -f32::MAX, right: f32::MAX, bottom: f32::MAX },
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_ALIASED,
                maskTransform: Matrix3x2::identity(),
                opacity: o.min(1.0),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                ..Default::default()
            };
            dc.PushLayer(&params, None);
        }
        if let Some(b) = n.picture.as_ref().and_then(|p| p.film.as_ref()) {
            // one pixel stretched is a plain fill
            let mode = if b.GetPixelSize().width == 1 { D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR } else { D2D1_INTERPOLATION_MODE_LINEAR };
            dc.DrawBitmap(b, None, 1.0, mode, None, None);
        }
        for over in &n.over {
            draw_node(dc, &over.borrow(), Matrix3x2::identity());
        }
        if o < 1.0 {
            dc.PopLayer();
        }
        if clip.is_some() {
            dc.PopAxisAlignedClip();
        }
        dc.SetTransform(&base);
    }
}
