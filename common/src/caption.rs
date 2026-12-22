//! Our window caption, drawn in the client area: a slim bar with the title and the minimize, maximize / restore and close
//! buttons, and the window's border. The window proc asks `message` first, the paint calls `paint` after its own content,
//! which it lays out in `content` (mouse messages: `content_lp`). The look of the buttons, their symbols and the border
//! are picked in the bar's settings (`set_buttons`, `set_glyph_set`, `set_border`); the frame element's family
//! (theme.rs) draws them in its own shapes: Corpo cuts two corners, Netrunner frames four reticles, Neon Street and Holo
//! round the window and light its edge.
//!
//! Unless it keeps the system's hairline, the window owns its whole rectangle and draws its own edge. Corpo cuts it with
//! a window region, and the brackets of Corpo and Netrunner sit in a transparent margin outside the edge; a region costs
//! the window its DWM shadow. A window touching its screen's edge (snapped, or pushed against it) is never cut and keeps
//! no margin: one line along its inner edges.
#![allow(unsafe_op_in_unsafe_fn)]
use crate::{look::{self, argb}, style::{self, mix}, theme::{self, Element, Family, FrameDims, FrameMarks, Roles}};
use std::{cell::{Cell, RefCell}, ptr, sync::{Once, OnceLock, atomic::{AtomicU8, Ordering::Relaxed}}};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*, GdiPlus::*},
    UI::{Controls::{MARGINS, WM_MOUSEHOVER}, Input::KeyboardAndMouse::{TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent}, WindowsAndMessaging::*},
};

const TIMER: usize = 0xCA97;
pub(crate) const MIN_BTN: usize = 0;
pub(crate) const MAX_BTN: usize = 1;
pub(crate) const CLOSE_BTN: usize = 2;
pub const MIN_BUTTON: usize = MIN_BTN;
pub const MAX_BUTTON: usize = MAX_BTN;
pub const CLOSE_BUTTON: usize = CLOSE_BTN;
/// Marks a window that draws this caption: arasaka-shell leaves its frame alone.
pub const PROP: &str = "ArasakaCaption";

/// The buttons' looks: a plate under the pointer, plates always shown, the symbol alone underlined under the pointer.
pub const BLADES: u8 = 0;
pub const BLOCKS: u8 = 1;
pub const LINES: u8 = 2;
/// The border's looks: the family's frame with its corner marks, the same frame heavier and without them, the system's
/// hairline alone.
pub const BRACKETS: u8 = 0;
pub const BEVEL: u8 = 1;
pub const HAIRLINE: u8 = 2;
/// The symbols of minimize and close: a dash and a cross, a gun sight (four strokes around a dot, a dot between two
/// strokes), the same sight without its dot (the dash split in two). Maximize keeps its cut square in every set.
pub const CLASSIC: u8 = 0;
pub const SIGHT: u8 = 1;
pub const SIGHT_BARE: u8 = 2;

// buttons | border << 2 | glyphs << 4; MAX = not read yet
static PICKS: AtomicU8 = AtomicU8::new(u8::MAX);

/// Read once, then again after `forget()`: on the settings broadcast and when a window is activated.
fn picks() -> u8 {
    if PICKS.load(Relaxed) == u8::MAX {
        let v = style::choice("caption-buttons", LINES) | style::choice("caption-border", HAIRLINE) << 2 | style::choice("caption-glyphs", SIGHT_BARE) << 4;
        PICKS.store(v, Relaxed);
    }
    PICKS.load(Relaxed)
}

/// The buttons' look, %ProgramData%\WinRust\caption-buttons.txt.
pub fn buttons() -> u8 {
    picks() & 3
}

/// The border's look, %ProgramData%\WinRust\caption-border.txt.
pub fn border() -> u8 {
    picks() >> 2 & 3
}

/// The symbols' set, %ProgramData%\WinRust\caption-glyphs.txt.
pub fn glyph_set() -> u8 {
    picks() >> 4 & 3
}

pub(crate) fn forget() {
    PICKS.store(u8::MAX, Relaxed);
}

fn pick(name: &str, v: u8) -> std::io::Result<()> {
    let r = style::set_choice(name, v);
    forget();
    r
}

/// Picks the buttons' look for every open window.
pub fn set_buttons(v: u8) -> std::io::Result<()> {
    pick("caption-buttons", v.min(LINES))
}

/// Picks the border's look for every open window.
pub fn set_border(v: u8) -> std::io::Result<()> {
    pick("caption-border", v.min(HAIRLINE))
}

/// Picks the symbols' set for every open window.
pub fn set_glyph_set(v: u8) -> std::io::Result<()> {
    pick("caption-glyphs", v.min(SIGHT_BARE))
}

/// The screen's scale, read once; the bench's fake screen under the bench.
pub fn scale() -> f32 {
    static SCALE: OnceLock<f32> = OnceLock::new();
    *SCALE.get_or_init(|| {
        crate::bench::scale().unwrap_or_else(|| unsafe {
            let dc = GetDC(ptr::null_mut());
            let dpi = GetDeviceCaps(dc, LOGPIXELSX as i32);
            ReleaseDC(ptr::null_mut(), dc);
            dpi as f32 / USER_DEFAULT_SCREEN_DPI as f32
        })
    })
}

thread_local! {
    /// The scale drawn at for another program's window, in place of the screen's.
    static AT: Cell<Option<f32>> = const { Cell::new(None) };
}

/// `dip` in whole device pixels.
pub(crate) fn sc(dip: f32) -> i32 {
    theme::px(dip, AT.get().unwrap_or_else(scale)).round() as i32
}

/// A caption button of another program's window, as its window module shows it: button `kind` (minimize, maximize,
/// close) of family `f` in `r` at scale `at`, in the ink of a caption of colour `bg`, the restore symbol for a maximized
/// window, lit `lit` by the pointer, pressed, in an active window or not. What lets the caption through is drawn
/// over colour `under`, so that two drawings over different colours tell how much of it does.
pub unsafe fn other_button(dc: HDC, f: Family, bg: u32, under: u32, r: RECT, kind: usize, restore: bool, lit: f32, pressed: bool, active: bool, at: f32) {
    gdiplus();
    AT.set(Some(at));
    let (mut btn, mut fade) = ([None, None, None], [0.0, 0.0, 0.0]);
    btn[kind] = Some(r);
    fade[kind] = lit;
    rect(dc, r.left, r.top, r.right, r.bottom, under);
    draw_buttons(dc, f, &Ink { bg: under, ..ink(f, bg) }, &btn, &fade, pressed.then_some(kind), if active { 1.0 } else { 0.0 }, restore);
    AT.set(None);
}

/// The caption colour another program's buttons are drawn for on a bar of its own, light or dark: the frame's when it is
/// of that tone, else black or white.
pub fn other_tone(light_bar: bool) -> u32 {
    let c = bg();
    if light(c) == light_bar { c } else { on(c) }
}

/// How long the pointer's light takes to come or go on a button, and its window's rule to fade as it goes inactive.
pub fn other_fade(f: Family) -> (f32, f32) {
    let d = dims_of(f);
    (d.fade_ms, d.sweep_ms)
}

/// Another program's caption at scale `at`, in pixels: a button's width, where its title starts.
pub fn other_bar(f: Family, at: f32) -> (i32, i32) {
    AT.set(Some(at));
    let d = dims_of(f);
    let bar = (sc(d.button), sc(d.mark_x + d.mark.0 + d.mark_gap));
    AT.set(None);
    bar
}

pub(crate) fn family() -> Family {
    theme::of(Element::Frame).family
}

fn roles() -> Roles {
    theme::of(Element::Frame).roles
}

/// The caption's colour, the same for every window: ours, and through DWM the other programs'.
pub fn bg() -> u32 {
    roles().bg
}

/// The frame's values in its element's look.
pub(crate) fn dims() -> FrameDims {
    theme::of(Element::Frame).frame()
}

/// The frame's values drawn in family `f`, for what shows another family's marks.
pub(crate) fn dims_of(f: Family) -> FrameDims {
    let l = theme::of(Element::Frame);
    if l.family == f { l.frame() } else { theme::Look { family: f, tokens: theme::tokens(f), ..l }.frame() }
}

/// The DWM corner of a rounded window and its radius: the bar's corner as near as DWM rounds, small or round (the
/// most it offers).
fn dwm_corner(f: Family) -> (DWM_WINDOW_CORNER_PREFERENCE, f32) {
    let d = dims_of(f);
    if theme::of(Element::Frame).tokens.bar <= d.dwm_small { (DWMWCP_ROUNDSMALL, d.dwm_small) } else { (DWMWCP_ROUND, d.dwm_round) }
}

pub(crate) fn height() -> i32 {
    sc(dims().bar)
}

/// `h` has our caption: it sets its frame's DWM side itself.
pub fn draws_own(h: HWND) -> bool {
    unsafe { !GetPropW(h, wide(PROP).as_ptr()).is_null() }
}

/// The window draws its own frame and owns its whole rectangle: not with the hairline, not while maximized.
fn owned(h: HWND) -> bool {
    border() != HAIRLINE && unsafe { IsZoomed(h) } == 0
}

/// The sides touching the screen of an owned window (bits: left, top, right, bottom); 0 while it floats.
fn docked(h: HWND) -> u8 {
    if owned(h) { anim(h).touch } else { 0 }
}

/// The sides of window rectangle `w` that reach the edge of work area `a`.
fn touching(w: RECT, a: RECT) -> u8 {
    (w.left <= a.left) as u8 | ((w.top <= a.top) as u8) << 1 | ((w.right >= a.right) as u8) << 2 | ((w.bottom >= a.bottom) as u8) << 3
}

unsafe fn touch_of(h: HWND) -> u8 {
    let mut w: RECT = std::mem::zeroed();
    GetWindowRect(h, &mut w);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
    touching(w, mi.rcWork)
}

/// The marks of a floating owned window with the brackets.
fn marks(h: HWND) -> Option<FrameMarks> {
    if owned(h) && docked(h) == 0 && border() == BRACKETS { dims().marks } else { None }
}

/// The transparent margin around a window that holds the marks.
fn margin(h: HWND) -> i32 {
    marks(h).map_or(0, |m| sc(m.gap + m.w))
}

/// The width of the edge a floating owned window draws in a family and border look.
fn edge_w(f: Family, b: u8) -> i32 {
    let d = dims_of(f);
    let w = match (f, b) {
        (Family::NeonStreet, BRACKETS) => d.edge_tube, // the tube and its glow
        (_, BEVEL) | (Family::NeonStreet, _) => d.edge_heavy,
        _ => d.edge,
    };
    sc(w).max(1)
}

/// The edge drawn along each side (left, top, right, bottom): the family's edge, a line on the inner sides of a window
/// touching the screen, nothing on a maximized or hairline one.
fn insets(h: HWND) -> [i32; 4] {
    if !owned(h) {
        return [0; 4];
    }
    match docked(h) {
        0 => [edge_w(family(), border()); 4],
        t => [0, 1, 2, 3].map(|i| if t >> i & 1 == 1 { 0 } else { sc(1.0).max(1) }),
    }
}

fn client(h: HWND) -> RECT {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetClientRect(h, &mut r) };
    r
}

/// The window as it shows: the client area less the margin.
fn visible(h: HWND, cr: RECT) -> RECT {
    let m = margin(h);
    RECT { left: m, top: m, right: (cr.right - m).max(m), bottom: (cr.bottom - m).max(m) }
}

fn bar_rect(h: HWND, cr: RECT) -> RECT {
    let v = visible(h, cr);
    RECT { bottom: v.top + height(), ..v }
}

/// The client area left to the window's own content: under the bar, inside the border.
pub fn content(h: HWND) -> RECT {
    let (v, e, top) = (visible(h, client(h)), insets(h), height());
    RECT { left: v.left + e[0], top: v.top + top, right: (v.right - e[2]).max(v.left + e[0]), bottom: (v.bottom - e[3]).max(v.top + top) }
}

/// A mouse message's client coordinates moved to the content's origin; any other message's `lp` as it is.
pub fn content_lp(h: HWND, m: u32, lp: LPARAM) -> LPARAM {
    if !matches!(m, WM_MOUSEMOVE..=WM_MBUTTONDBLCLK | WM_XBUTTONDOWN..=WM_XBUTTONDBLCLK | WM_MOUSEHOVER) {
        return lp;
    }
    let c = content(h);
    shift(lp, c.left, c.top)
}

fn shift(lp: LPARAM, dx: i32, dy: i32) -> LPARAM {
    let (x, y) = ((lp & 0xFFFF) as i16 as i32 - dx, ((lp >> 16) & 0xFFFF) as i16 as i32 - dy);
    (((y as u16 as u32) << 16) | x as u16 as u32) as LPARAM
}

/// A point on the screen in the content's coordinates.
pub unsafe fn screen_to_content(h: HWND, p: &mut POINT) {
    ScreenToClient(h, p);
    let c = content(h);
    p.x -= c.left;
    p.y -= c.top;
}

/// The region of a window cut top-left and bottom-right, `k` px each.
unsafe fn cut_region(v: RECT, k: i32) -> HRGN {
    let p = cut_points(v, k);
    CreatePolygonRgn(p.as_ptr(), p.len() as i32, WINDING)
}

/// The outline of a window cut top-left and bottom-right, `k` px each.
pub(crate) fn cut_points(v: RECT, k: i32) -> [POINT; 6] {
    let k = k.min((v.right - v.left) / 2).min((v.bottom - v.top) / 2);
    [(v.left + k, v.top), (v.right, v.top), (v.right, v.bottom - k), (v.right - k, v.bottom), (v.left, v.bottom), (v.left, v.top + k)].map(|(x, y)| POINT { x, y })
}

/// A popup of ours in `v` (a menu), shaped as the windows are: their cut corners, else DWM's round corner where they
/// round, else square.
pub unsafe fn popup_region(v: RECT) -> HRGN {
    let d = dims();
    popup_region_of(v, sc(d.cut), d.round.then(|| sc(dwm_corner(family()).1)))
}

unsafe fn popup_region_of(v: RECT, cut: i32, radius: Option<i32>) -> HRGN {
    match radius {
        _ if cut > 0 => cut_region(v, cut),
        Some(r) => CreateRoundRectRgn(v.left, v.top, v.right + 1, v.bottom + 1, 2 * r, 2 * r),
        None => CreateRectRgn(v.left, v.top, v.right, v.bottom),
    }
}

/// The marks outside the corners of `v`, two arms each: top-right and bottom-left, then top-left and bottom-right when
/// the marks take all four.
pub(crate) fn brackets(v: RECT, m: FrameMarks) -> impl Iterator<Item = RECT> {
    let (o, i, n) = (sc(m.gap + m.w), sc(m.gap), sc(m.len)); // outer and inner distance from the edge, arm length
    let span = |a: i32, b: i32| (a.min(b), a.max(b));
    let corner = |cx: i32, cy: i32, sx: i32, sy: i32| {
        let ((l0, r0), (t0, b0)) = (span(cx - sx * n, cx + sx * o), span(cy + sy * i, cy + sy * o));
        let ((l1, r1), (t1, b1)) = (span(cx + sx * i, cx + sx * o), span(cy - sy * n, cy + sy * o));
        [RECT { left: l0, top: t0, right: r0, bottom: b0 }, RECT { left: l1, top: t1, right: r1, bottom: b1 }]
    };
    let [a, b] = corner(v.right, v.top, 1, -1);
    let [c, d] = corner(v.left, v.bottom, -1, 1);
    let [e, f] = corner(v.left, v.top, -1, -1);
    let [g, k] = corner(v.right, v.bottom, 1, 1);
    [a, b, c, d, e, f, g, k].into_iter().take(if m.all { 8 } else { 4 })
}

/// What moves: the rule under the bar (0 dim .. 1 swept across), the one-shot accent on activation (0 .. 1 done), the
/// fade of each button, toward their targets; the sides touching the screen.
#[derive(Clone, Copy)]
// `frame`: the dark mode and border the DWM side of the frame was last set up for.
struct Anim { active: bool, line: f32, wake: f32, fade: [f32; 3], hot: Option<usize>, down: Option<usize>, tracking: bool, running: bool, at: u64, painted: bool, touch: u8, frame: Option<(u32, u8)> }

const IDLE: Anim = Anim { active: false, line: 0.0, wake: 1.0, fade: [0.0; 3], hot: None, down: None, tracking: false, running: false, at: 0, painted: false, touch: 0, frame: None };

thread_local! {
    static ANIMS: RefCell<Vec<(HWND, Anim)>> = const { RefCell::new(Vec::new()) };
    /// The title's font and the family it was made for.
    static TITLE: Cell<(isize, Family)> = const { Cell::new((0, Family::Corpo)) };
    /// The bar's off-screen picture, kept between paints: its DC, bitmap and size.
    static BUF: Cell<(isize, isize, i32, i32)> = const { Cell::new((0, 0, 0, 0)) };
}

fn anim(h: HWND) -> Anim {
    ANIMS.with_borrow(|v| v.iter().find(|s| s.0 == h).map_or(IDLE, |s| s.1))
}

fn put(h: HWND, a: Anim) {
    ANIMS.with_borrow_mut(|v| match v.iter_mut().find(|s| s.0 == h) {
        Some(s) => s.1 = a,
        None => v.push((h, a)),
    });
}

pub(crate) fn gdiplus() {
    static ON: Once = Once::new();
    ON.call_once(|| unsafe {
        let (mut token, mut input): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
        input.GdiplusVersion = 1;
        GdiplusStartup(&mut token, &input, ptr::null_mut());
    });
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Takes the window over: no system caption, the DWM side of the frame (dark, the family's corners, and a 1 px top
/// margin, which is what keeps the shadow of a window that has no caption), the cut. Again after a style change.
pub unsafe fn attach(h: HWND) {
    gdiplus();
    SetPropW(h, wide(PROP).as_ptr(), 1 as HANDLE);
    let on = GetForegroundWindow() == h;
    hairline(h, on);
    let a = anim(h);
    let frame = (!theme::of(Element::Frame).light as u32, border());
    // each of these has DWM redraw the border, for a frame in the system's accent: set only when new
    let new = a.frame != Some(frame);
    if new {
        DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, &frame.0 as *const u32 as _, size_of::<u32>() as u32);
        DwmExtendFrameIntoClientArea(h, &MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 });
    }
    put(h, Anim { active: on, line: if a.running { a.line } else { on as u8 as f32 }, touch: touch_of(h), frame: Some(frame), ..a });
    let old = TITLE.replace((0, Family::Corpo)); // the face may have changed with the style
    if old.0 != 0 {
        DeleteObject(old.0 as HGDIOBJ);
    }
    if new {
        SetWindowPos(h, ptr::null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
    clip(h);
}

/// The DWM border, one pixel around the window; none on a window that draws its own.
unsafe fn hairline(h: HWND, active: bool) {
    let r = roles();
    let c = if border() != HAIRLINE { DWMWA_COLOR_NONE } else if active { r.accent } else { r.line };
    DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR as u32, &c as *const u32 as _, size_of::<u32>() as u32);
}

/// The window's corners (DWM rounds them for Neon Street and Holo, while floating) and its region: the cut outline and
/// the marks, or none.
unsafe fn clip(h: HWND) {
    let s = dims();
    let floating = docked(h) == 0 && IsZoomed(h) == 0;
    let corner = if s.round && floating { dwm_corner(family()).0 } else { DWMWCP_DONOTROUND };
    DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &corner as *const i32 as _, size_of::<i32>() as u32);
    let marks = marks(h);
    if !owned(h) || !floating || (s.cut <= 0.0 && marks.is_none()) {
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRgnBox(h, &mut r) != 0 {
            SetWindowRgn(h, ptr::null_mut(), 1);
        }
        return;
    }
    let mut w: RECT = std::mem::zeroed();
    GetWindowRect(h, &mut w);
    let v = visible(h, RECT { left: 0, top: 0, right: w.right - w.left, bottom: w.bottom - w.top });
    let rgn = if s.cut > 0.0 { cut_region(v, sc(s.cut)) } else { CreateRectRgn(v.left, v.top, v.right, v.bottom) };
    for b in marks.into_iter().flat_map(|m| brackets(v, m)) {
        let r = CreateRectRgn(b.left, b.top, b.right, b.bottom);
        CombineRgn(rgn, rgn, r, RGN_OR);
        DeleteObject(r);
    }
    SetWindowRgn(h, rgn, 1); // the system owns the region now
}

fn has(h: HWND) -> [bool; 3] {
    let s = unsafe { GetWindowLongW(h, GWL_STYLE) } as u32;
    [s & WS_MINIMIZEBOX != 0, s & WS_MAXIMIZEBOX != 0, true]
}

/// Close flush right in the bar, then maximize / restore and minimize when the window has them, as tall as the bar.
pub(crate) fn buttons_of(bar: RECT, has: [bool; 3], bw: i32) -> [Option<RECT>; 3] {
    let mut right = bar.right;
    let mut out = [None; 3];
    for i in [CLOSE_BTN, MAX_BTN, MIN_BTN] {
        if has[i] {
            out[i] = Some(RECT { left: right - bw, right, ..bar });
            right -= bw;
        }
    }
    out
}

fn button_of(hit: WPARAM) -> Option<usize> {
    match hit as u32 {
        HTMINBUTTON => Some(MIN_BTN),
        HTMAXBUTTON => Some(MAX_BTN),
        HTCLOSE => Some(CLOSE_BTN),
        _ => None,
    }
}

pub(crate) fn step(v: &mut f32, to: f32, d: f32) -> bool {
    *v = if *v < to { (*v + d).min(to) } else { (*v - d).max(to) };
    *v != to
}

pub(crate) fn ease(t: f32) -> f32 {
    t * t * (3.0 - t * 2.0)
}

/// Neon Street's tube switching on: its brightness `t` of the way through, flickering twice before it holds.
fn flicker(t: f32) -> f32 {
    let keys = dims_of(Family::NeonStreet).flicker;
    let t = t.clamp(0.0, 1.0);
    let i = keys.iter().rposition(|k| k.0 <= t).unwrap_or(0).min(keys.len() - 2);
    let ((t0, a), (t1, b)) = (keys[i], keys[i + 1]);
    a + (b - a) * ((t - t0) / (t1 - t0))
}

unsafe fn invalidate_bar(h: HWND) {
    InvalidateRect(h, &RECT { left: 0, top: 0, right: i16::MAX as i32, bottom: bar_rect(h, client(h)).bottom }, 0);
}

/// The border drawn again at once, the window's own paint left alone.
unsafe fn redraw_frame(h: HWND) {
    let a = anim(h);
    if !a.painted {
        return;
    }
    let dc = GetDC(h);
    frame(h, dc, client(h), &a);
    ReleaseDC(h, dc);
}

/// Applies `f` to the animation state and runs the timer until everything has settled.
unsafe fn change(h: HWND, f: impl FnOnce(&mut Anim)) {
    let mut a = anim(h);
    f(&mut a);
    if !a.running {
        a.running = true;
        a.at = crate::now_ms();
        SetTimer(h, TIMER, theme::FRAME_MS, None);
    }
    put(h, a);
    invalidate_bar(h);
}

unsafe fn tick(h: HWND) {
    let mut a = anim(h);
    let t = crate::now_ms();
    let dt = t.saturating_sub(a.at).min(theme::FRAME_MS as u64 * 3) as f32;
    a.at = t;
    let d = dims();
    let mut busy = step(&mut a.line, if a.active { 1.0 } else { 0.0 }, dt / d.sweep_ms.max(1.0));
    for (i, f) in a.fade.iter_mut().enumerate() {
        busy |= step(f, if a.hot == Some(i) { 1.0 } else { 0.0 }, dt / d.fade_ms.max(1.0));
    }
    let woke = a.wake < 1.0; // its last step draws the settled edge too
    let waking = step(&mut a.wake, 1.0, dt / d.wake_ms.max(1.0));
    if !(busy || waking) {
        a.running = false;
        KillTimer(h, TIMER);
    }
    put(h, a);
    invalidate_bar(h);
    if woke {
        redraw_frame(h);
    }
}

/// The window proc's first look at a message: Some = answered here.
pub unsafe fn message(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if m == style::msg() {
        // the border may have changed: the content is laid out again
        style::reload();
        forget();
        attach(h);
        relayout(h);
        return None;
    }
    match m {
        // an owned window has its whole rectangle; otherwise the bar takes the place of the caption and the sides keep
        // the system frame
        WM_NCCALCSIZE if wp != 0 => {
            if owned(h) {
                return Some(0);
            }
            let top = (*(lp as *const NCCALCSIZE_PARAMS)).rgrc[0].top;
            let r = DefWindowProcW(h, m, wp, lp);
            // a maximized window overhangs the screen by its sizing border
            let inset = if IsZoomed(h) != 0 { GetSystemMetrics(SM_CYFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER) } else { 0 };
            (*(lp as *mut NCCALCSIZE_PARAMS)).rgrc[0].top = top + inset;
            Some(r)
        }
        WM_NCHITTEST => Some(hit_test(h, wp, lp)),
        WM_NCMOUSEMOVE => {
            let (a, hot) = (anim(h), button_of(wp));
            if !a.tracking {
                let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: h, dwHoverTime: 0 };
                TrackMouseEvent(&mut tme);
            }
            if !a.tracking || a.hot != hot {
                change(h, |a| (a.tracking, a.hot) = (true, hot));
            }
            None
        }
        WM_NCMOUSELEAVE => {
            change(h, |a| (a.tracking, a.hot, a.down) = (false, None, None));
            None
        }
        // the buttons are ours: a press is shown, the release over the same one acts
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if button_of(wp).is_some() => {
            change(h, |a| a.down = button_of(wp));
            Some(0)
        }
        WM_NCLBUTTONUP if button_of(wp).is_some() => {
            let b = button_of(wp);
            let pressed = anim(h).down == b;
            change(h, |a| a.down = None);
            if let (true, Some(b)) = (pressed, b) {
                let cmd = [SC_MINIMIZE, if IsZoomed(h) != 0 { SC_RESTORE } else { SC_MAXIMIZE }, SC_CLOSE][b];
                PostMessageW(h, WM_SYSCOMMAND, cmd as usize, 0);
            }
            Some(0)
        }
        WM_ACTIVATE => {
            let on = wp & 0xFFFF != 0;
            if on {
                style::reload(); // the settings broadcast can miss us (UIPI drops it into an elevated process)
                forget();
            }
            hairline(h, on);
            change(h, |a| (a.active, a.wake) = (on, if on && !a.active { 0.0 } else { 1.0 }));
            redraw_frame(h); // the edge and the marks light up or dim
            None
        }
        // DWM gives up the frame of a window with a region, and Windows then draws its classic one over ours on these
        // three. -1: the state changes, nothing is drawn
        WM_NCACTIVATE => Some(DefWindowProcW(h, m, wp, -1)),
        WM_SETTEXT | WM_SETICON => {
            // Windows draws no caption while redrawing is off; turned on again, it would show a hidden window
            let hold = owned(h) && IsWindowVisible(h) != 0;
            if hold {
                DefWindowProcW(h, WM_SETREDRAW, 0, 0);
            }
            let r = DefWindowProcW(h, m, wp, lp);
            if hold {
                DefWindowProcW(h, WM_SETREDRAW, 1, 0);
            }
            invalidate_bar(h);
            Some(r)
        }
        WM_TIMER if wp == TIMER => {
            tick(h);
            Some(0)
        }
        // pushed against the screen's edge or away from it: the cut, the margin and the edge change
        WM_WINDOWPOSCHANGED => {
            let t = touch_of(h);
            let mut a = anim(h);
            if a.touch != t {
                a.touch = t;
                put(h, a);
                if owned(h) {
                    clip(h);
                    relayout(h);
                }
            }
            None
        }
        WM_SIZE => {
            clip(h);
            InvalidateRect(h, ptr::null(), 0);
            None
        }
        // the bar alone to repaint, as while it animates: no need to bother the window's own paint
        WM_PAINT => {
            let mut u: RECT = std::mem::zeroed();
            if !anim(h).painted || GetUpdateRect(h, &mut u, 0) == 0 || u.bottom > bar_rect(h, client(h)).bottom {
                return None;
            }
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(h, &mut ps);
            paint(h, dc);
            EndPaint(h, &ps);
            Some(0)
        }
        WM_NCDESTROY => {
            RemovePropW(h, wide(PROP).as_ptr());
            ANIMS.with_borrow_mut(|v| v.retain(|s| s.0 != h));
            None
        }
        _ => None,
    }
}

/// The content laid out again by the window, then painted whole.
unsafe fn relayout(h: HWND) {
    let r = client(h);
    SendMessageW(h, WM_SIZE, if IsZoomed(h) != 0 { SIZE_MAXIMIZED } else { SIZE_RESTORED } as WPARAM, ((r.bottom as u32) << 16 | r.right as u16 as u32) as LPARAM);
    InvalidateRect(h, ptr::null(), 0);
}

/// The resize edge under `p` (client coordinates) of a window showing `v`: `grip` px inside its edge, the marks
/// outside it, and corners `corner` px long.
fn edge_hit(p: POINT, v: RECT, grip: i32, corner: i32) -> Option<u32> {
    let (l, r, t, b) = (p.x < v.left + grip, p.x >= v.right - grip, p.y < v.top + grip, p.y >= v.bottom - grip);
    let (nl, nr, nt, nb) = (p.x < v.left + corner, p.x >= v.right - corner, p.y < v.top + corner, p.y >= v.bottom - corner);
    Some(match () {
        _ if (t && nl) || (l && nt) => HTTOPLEFT,
        _ if (t && nr) || (r && nt) => HTTOPRIGHT,
        _ if (b && nl) || (l && nb) => HTBOTTOMLEFT,
        _ if (b && nr) || (r && nb) => HTBOTTOMRIGHT,
        _ if t => HTTOP,
        _ if b => HTBOTTOM,
        _ if l => HTLEFT,
        _ if r => HTRIGHT,
        _ => return None,
    })
}

unsafe fn hit_test(h: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
    let sizable = GetWindowLongW(h, GWL_STYLE) as u32 & WS_THICKFRAME != 0 && IsZoomed(h) == 0;
    let mut p = POINT { x, y };
    ScreenToClient(h, &mut p);
    let cr = client(h);
    let d = dims();
    if owned(h) {
        if sizable && let Some(e) = edge_hit(p, visible(h, cr), sc(d.grip), sc(d.grip_corner)) {
            return e as LRESULT;
        }
    } else {
        let mut win: RECT = std::mem::zeroed();
        GetWindowRect(h, &mut win);
        let corner = sc(d.sys_corner);
        // there is no system top edge any more: the top border and its corners are ours
        if sizable && y < win.top + sc(d.grip) {
            return (if x < win.left + corner { HTTOPLEFT } else if x >= win.right - corner { HTTOPRIGHT } else { HTTOP }) as LRESULT;
        }
        let sides = DefWindowProcW(h, WM_NCHITTEST, wp, lp);
        if sides != HTCLIENT as LRESULT {
            return sides;
        }
    }
    let bar = bar_rect(h, cr);
    let inside = |r: &RECT| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
    if !inside(&bar) {
        return HTCLIENT as LRESULT;
    }
    // HTMAXBUTTON on the maximize button is what makes Windows 11 offer its snap layouts there
    (match buttons_of(bar, has(h), sc(d.button)).iter().position(|b| b.as_ref().is_some_and(inside)) {
        Some(MIN_BTN) => HTMINBUTTON,
        Some(MAX_BTN) => HTMAXBUTTON,
        Some(_) => HTCLOSE,
        None => HTCAPTION,
    }) as LRESULT
}

pub(crate) unsafe fn rect(dc: HDC, l: i32, t: i32, r: i32, b: i32, c: u32) {
    let br = CreateSolidBrush(c);
    FillRect(dc, &RECT { left: l, top: t, right: r, bottom: b }, br);
    DeleteObject(br);
}

/// `r` filled from `a` to `b`: left to right with GRADIENT_FILL_RECT_H, top to bottom with GRADIENT_FILL_RECT_V.
unsafe fn grad(dc: HDC, r: RECT, a: u32, b: u32, way: u32) {
    let v = |x: i32, y: i32, c: u32| TRIVERTEX { x, y, Red: ((c & 255) << 8) as u16, Green: (c & 0xFF00) as u16, Blue: ((c >> 16 & 255) << 8) as u16, Alpha: 0xFF00 };
    let pts = [v(r.left, r.top, a), v(r.right, r.bottom, b)];
    let mesh = GRADIENT_RECT { UpperLeft: 0, LowerRight: 1 };
    GdiGradientFill(dc, pts.as_ptr(), 2, &mesh as *const GRADIENT_RECT as _, 1, way);
}

/// The bar's off-screen picture, at least `w` x `h`, kept for the next paint.
unsafe fn buffer(dc: HDC, w: i32, h: i32) -> HDC {
    let (mut mem, mut bmp, bw, bh) = BUF.get();
    if mem == 0 {
        mem = CreateCompatibleDC(dc) as isize;
    }
    if bw < w || bh < h {
        let (w, h) = (w.max(bw), h.max(bh));
        let new = CreateCompatibleBitmap(dc, w, h);
        SelectObject(mem as HDC, new);
        if bmp != 0 {
            DeleteObject(bmp as HGDIOBJ);
        }
        bmp = new as isize;
        BUF.set((mem, bmp, w, h));
    } else {
        BUF.set((mem, bmp, bw, bh));
    }
    mem as HDC
}

/// Draws the bar and the border over the window's own content. Call it last in the window's paint.
pub unsafe fn paint(h: HWND, dc: HDC) {
    let cr = client(h);
    let b = bar_rect(h, cr);
    let (w, ch, top) = (cr.right, cr.bottom, b.bottom);
    if w <= 0 || ch <= 0 {
        return;
    }
    let mut a = anim(h);
    a.painted = true;
    put(h, a);
    let mem = buffer(dc, w, top);
    caption(h, mem, b, &a);
    frame(h, mem, cr, &a);
    BitBlt(dc, 0, 0, w, top, mem, 0, 0, SRCCOPY);
    let saved = SaveDC(dc);
    IntersectClipRect(dc, 0, top, w, ch);
    frame(h, dc, cr, &a);
    RestoreDC(dc, saved);
}

/// The colours the buttons are drawn with, on our caption or on another program's.
#[derive(Clone, Copy)]
pub(crate) struct Ink {
    pub bg: u32,
    pub text: u32,
    pub dim: u32,
    pub accent: u32,
    pub accent2: u32,
    pub danger: u32,
    /// The symbols at rest, and under the pointer.
    pub glyph: u32,
    pub hot: u32,
}

fn light(c: u32) -> bool {
    theme::contrast(c, 0) > theme::contrast(c, 0xFF_FFFF)
}

/// Black or white, whichever reads on `c`.
fn on(c: u32) -> u32 {
    if light(c) { 0 } else { 0xFF_FFFF }
}

/// The ink of family `f` on a caption of colour `bg`; dark symbols on a light one.
pub(crate) fn ink(f: Family, bg: u32) -> Ink {
    let (r, d) = (roles(), dims_of(f));
    let (text, dim) = if light(bg) != light(r.bg) { (mix(on(bg), bg, d.off_text), mix(on(bg), bg, d.off_dim)) } else { (r.text, r.dim) };
    let (glyph, hot) = match f {
        Family::Netrunner => (mix(dim, r.accent, d.glyph), r.accent),
        Family::NeonStreet => (mix(bg, text, d.glyph), r.accent2),
        _ => (mix(text, dim, d.glyph), text),
    };
    Ink { bg, text, dim, accent: r.accent, accent2: r.accent2, danger: r.danger, glyph, hot }
}

/// The bar in `b`: the mark, the title, the buttons, and the rule under it, which sweeps in when the window becomes active.
unsafe fn caption(h: HWND, dc: HDC, b: RECT, a: &Anim) {
    let (f, r, bg, d) = (family(), roles(), bg(), dims());
    let lh = sc(1.0).max(1);
    // activating: the rule sweeps across; deactivating: the whole rule fades back to the dim one
    let (extent, glow) = if a.active { (ease(a.line), 1.0) } else { (1.0, ease(a.line)) };
    let lit = if a.active && f == Family::NeonStreet { flicker(a.wake) } else { glow };
    let plate = theme::of(Element::Frame).plate(1.0);
    grad(dc, b, over(r.bg, plate.top), over(r.bg, plate.bottom), GRADIENT_FILL_RECT_V);
    let rule = RECT { top: b.bottom - lh, ..b };
    let swept = RECT { right: b.left + ((b.right - b.left) as f32 * extent) as i32, ..rule };
    match f {
        Family::Netrunner => {
            let dots = mix(bg, r.accent, d.dots_mix);
            for x in (rule.left..rule.right).step_by(sc(d.dots.0).max(2) as usize) {
                rect(dc, x, rule.top, (x + sc(d.dots.1)).min(rule.right), rule.bottom, dots);
            }
            if glow > 0.0 {
                rect(dc, swept.left, swept.top, swept.right, swept.bottom, mix(dots, r.accent, glow));
            }
        }
        Family::Holo => {
            let base = mix(bg, r.text, d.holo_rule);
            rect(dc, rule.left, rule.top, rule.right, rule.bottom, base);
            if glow > 0.0 {
                grad(dc, swept, mix(base, r.accent, glow), mix(base, r.accent2, glow), GRADIENT_FILL_RECT_H);
            }
        }
        _ => {
            let (base, c) = if f == Family::NeonStreet { (mix(bg, r.accent2, d.neon_rule), r.accent2) } else { (r.line, r.accent) };
            rect(dc, rule.left, rule.top, rule.right, rule.bottom, base);
            if glow > 0.0 {
                rect(dc, swept.left, swept.top, swept.right, swept.bottom, mix(base, c, lit));
            }
        }
    }
    let mid = b.top + (b.bottom - b.top - lh) / 2;
    let title_x = mark(dc, f, &r, b.left, mid, lit, a.active);
    let btn = buttons_of(RECT { bottom: b.bottom - lh, ..b }, has(h), sc(d.button));
    draw_buttons(dc, f, &ink(f, bg), &btn, &a.fade, a.down, glow, IsZoomed(h) != 0);
    let mut title = [0u16; MAX_PATH as usize];
    let mut n = GetWindowTextW(h, title.as_mut_ptr(), title.len() as i32).max(0) as usize;
    let caps = f != Family::Netrunner;
    if caps && n > 0 {
        CharUpperBuffW(title.as_mut_ptr(), n as u32);
    }
    if f == Family::Netrunner && a.active && a.wake < 1.0 {
        n = (n as f32 * (a.wake * d.type_steps).ceil() / d.type_steps) as usize;
    }
    let (font, fam_font) = TITLE.get();
    let font = if font == 0 || fam_font != f {
        if font != 0 {
            DeleteObject(font as HGDIOBJ);
        }
        let (px, weight, face, _) = title_font();
        let nf = CreateFontW(-sc(px), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, wide(face).as_ptr()) as isize;
        TITLE.set((nf, f));
        nf
    } else {
        font
    };
    let right = btn.iter().flatten().map(|r| r.left).min().unwrap_or(b.right) - sc(d.title_room);
    SetBkMode(dc, TRANSPARENT as i32);
    let of = SelectObject(dc, font as HFONT);
    let (px, _, _, track) = title_font();
    SetTextCharacterExtra(dc, sc((px * track).round()));
    let mut tr = RECT { left: title_x, top: b.top, right, bottom: b.bottom - lh };
    if f == Family::Netrunner {
        let pre: Vec<u16> = "// ".encode_utf16().collect();
        SetTextColor(dc, mix(r.dim, r.accent, glow));
        let mut pr = tr;
        DrawTextW(dc, pre.as_ptr(), pre.len() as i32, &mut pr, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_CALCRECT);
        DrawTextW(dc, pre.as_ptr(), pre.len() as i32, &mut tr, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
        tr.left += pr.right - pr.left;
    }
    SetTextColor(dc, if f == Family::NeonStreet { mix(mix(r.dim, r.accent, d.neon_title), r.accent, lit) } else { mix(r.dim, r.text, glow) });
    DrawTextW(dc, title.as_ptr(), n as i32, &mut tr, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
    SetTextCharacterExtra(dc, 0);
    SelectObject(dc, of);
}

/// The title as the dock writes its labels: size, weight and face of the frame family's head, and its tracking in em.
fn title_font() -> (f32, i32, &'static str, f32) {
    let t = theme::of(Element::Frame).tokens;
    (t.scale.label.px.round(), t.head.weight as i32, look::face(t.head), t.scale.label.track)
}

/// The family's mark at the bar's left, centred on `mid`; returns where the title starts.
unsafe fn mark(dc: HDC, f: Family, r: &Roles, left: i32, mid: i32, lit: f32, active: bool) -> i32 {
    let (dark, d) = (r.line, dims());
    let (x, w, hh, gap) = (left + sc(d.mark_x), sc(d.mark.0), sc(d.mark.1), sc(d.mark_gap));
    match f {
        Family::Netrunner => {
            let c = mix(dark, r.accent, lit);
            let t = sc(1.0).max(1);
            let y = mid - hh / 2;
            for (l, tp, rt, bt) in [(x, y, x + w, y + t), (x, y + hh - t, x + w, y + hh), (x, y, x + t, y + hh), (x + w - t, y, x + w, y + hh)] {
                rect(dc, l, tp, rt, bt, c);
            }
        }
        Family::NeonStreet => {
            let (y, pitch) = (mid - sc(d.neon_rise), sc(d.neon_pitch));
            round_rect(dc, RECT { left: x, top: y, right: x + w, bottom: y + hh }, hh as f32 / 2.0, Some(mix(dark, r.accent, lit)), None);
            round_rect(dc, RECT { left: x, top: y + pitch, right: x + w, bottom: y + pitch + hh }, hh as f32 / 2.0, Some(mix(dark, r.accent2, lit)), None);
        }
        Family::Holo => {
            let c = if active { mix(r.accent, r.accent2, 0.5) } else { r.dim };
            ellipse(dc, RECT { left: x, top: mid - hh / 2, right: x + w, bottom: mid - hh / 2 + hh }, mix(r.dim, c, lit));
        }
        // a plain bar: a cut corner on so thin a mark only blurs it
        _ => rect(dc, x, mid - hh / 2, x + w.max(2), mid - hh / 2 + hh, mix(dark, r.accent, lit)),
    }
    x + w.max(2) + gap
}

/// A rounded box, filled and / or stroked (colour, width), anti-aliased.
unsafe fn round_rect(dc: HDC, r: RECT, rad: f32, fill: Option<u32>, pen: Option<(u32, f32)>) {
    shape_path(dc, r, rad, fill, pen, false);
}

unsafe fn ellipse(dc: HDC, r: RECT, fill: u32) {
    shape_path(dc, r, 0.0, Some(fill), None, true);
}

unsafe fn shape_path(dc: HDC, r: RECT, rad: f32, fill: Option<u32>, pen: Option<(u32, f32)>, round: bool) {
    let mut g: *mut GpGraphics = ptr::null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let half = pen.map_or(0.0, |p| p.1 / 2.0);
    let path = if round {
        let mut p: *mut GpPath = ptr::null_mut();
        GdipCreatePath(FillModeAlternate, &mut p);
        GdipAddPathEllipse(p, r.left as f32 + half, r.top as f32 + half, (r.right - r.left) as f32 - half * 2.0, (r.bottom - r.top) as f32 - half * 2.0);
        p
    } else {
        rounded(r, rad, half)
    };
    if let Some(c) = fill {
        let mut b: *mut GpSolidFill = ptr::null_mut();
        GdipCreateSolidFill(argb(c), &mut b);
        GdipFillPath(g, b as *mut GpBrush, path);
        GdipDeleteBrush(b as *mut GpBrush);
    }
    if let Some((c, wd)) = pen {
        let mut p: *mut GpPen = ptr::null_mut();
        GdipCreatePen1(argb(c), wd, UnitPixel, &mut p);
        GdipDrawPath(g, p, path);
        GdipDeletePen(p);
    }
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

/// The outline of `r` with corners rounded `rad` px, `inset` px inside it (half a pen's width, to stroke it).
unsafe fn rounded(r: RECT, rad: f32, inset: f32) -> *mut GpPath {
    let (x, y, w, h) = (r.left as f32 + inset, r.top as f32 + inset, (r.right - r.left) as f32 - inset * 2.0, (r.bottom - r.top) as f32 - inset * 2.0);
    look::round_path(x, y, w, h, 2.0 * rad)
}

/// The three buttons in `btn` in family `f` and the chosen look: `fade` how far the pointer lit each, `down` the one
/// pressed, `glow` how active the window is.
pub(crate) unsafe fn draw_buttons(dc: HDC, f: Family, ink: &Ink, btn: &[Option<RECT>; 3], fade: &[f32; 3], down: Option<usize>, glow: f32, zoomed: bool) {
    let (look_of, d) = (buttons(), dims_of(f));
    let mut col = [0u32; 3];
    let rest = mix(mix(ink.bg, ink.dim, d.rest), ink.glyph, glow);
    let shown_at = |base: f32, lit: f32| if look_of == BLOCKS { base + (1.0 - base) * lit } else { lit };
    for (i, r) in btn.iter().enumerate() {
        let Some(r) = *r else { continue };
        let (fd, pressed, close) = (ease(fade[i]), down == Some(i), i == CLOSE_BTN);
        let lit = if pressed { 1.0 } else { fd };
        let inset = |(dx, dy): (f32, f32)| RECT { left: r.left + sc(dx), top: r.top + sc(dy), right: r.right - sc(dx), bottom: r.bottom - sc(dy) };
        let cx = (r.left + r.right) / 2;
        col[i] = mix(rest, ink.hot, lit);
        match f {
            Family::Netrunner => {
                let c = if close { ink.danger } else { ink.accent };
                if close {
                    col[i] = mix(rest, ink.danger, lit);
                }
                let plate = inset(d.net_inset);
                if look_of == LINES {
                    if lit > d.unlit {
                        let half = ((plate.right - plate.left) as f32 * 0.5 * lit) as i32;
                        rect(dc, cx - half, plate.bottom - sc(1.0).max(1), cx + half, plate.bottom, if pressed { ink.accent } else { c });
                    }
                    continue;
                }
                let [rest_veil, lit_veil, press_veil] = d.net_veil;
                let base = if look_of == BLOCKS { rest_veil } else { 0.0 };
                let k = if pressed { press_veil } else { base + (lit_veil - base) * lit };
                if k > 0.0 {
                    rect(dc, plate.left, plate.top, plate.right, plate.bottom, mix(ink.bg, c, k));
                }
                let shown = shown_at(d.net_shown, lit);
                if shown > d.unlit {
                    // [ ] closing in on the symbol
                    let at = |a: f32, b: f32| (a - b * lit).trunc();
                    let br = inset((at(d.net_bracket.0, d.net_close.0), at(d.net_bracket.1, d.net_close.1)));
                    let (t, arm, bc) = (sc(1.0).max(1), sc(d.net_arm), mix(ink.bg, c, shown));
                    for (x, dir) in [(br.left, 1), (br.right - t, -1)] {
                        rect(dc, x, br.top, x + t, br.bottom, bc);
                        let (a0, a1) = if dir > 0 { (x, x + arm) } else { (x + t - arm, x + t) };
                        rect(dc, a0, br.top, a1, br.top + t, bc);
                        rect(dc, a0, br.bottom - t, a1, br.bottom, bc);
                    }
                }
            }
            Family::NeonStreet => {
                let c = if close { ink.danger } else { ink.accent2 };
                col[i] = if pressed { ink.text } else { mix(rest, c, lit) };
                let tube = inset(d.neon_inset);
                match look_of {
                    LINES if lit > d.unlit => {
                        let half = ((tube.right - tube.left) as f32 * 0.5 * lit) as i32;
                        let t = sc(d.neon_line);
                        round_rect(dc, RECT { left: cx - half, top: tube.bottom - t, right: cx + half, bottom: tube.bottom }, t as f32 / 2.0, Some(col[i]), None);
                    }
                    LINES => {}
                    _ => {
                        let shown = shown_at(d.neon_shown, lit);
                        if shown > d.unlit {
                            round_rect(dc, tube, sc(d.neon_cut) as f32, None, Some((mix(ink.bg, col[i], shown), sc(d.neon_stroke) as f32 / 2.0)));
                        }
                    }
                }
            }
            Family::Holo => {
                if look_of == LINES {
                    if lit > d.unlit {
                        let half = ((r.right - r.left - 2 * sc(d.holo_inset)) as f32 * 0.5 * lit) as i32;
                        let t = sc(d.holo_line);
                        let y = r.bottom - sc(d.holo_rise);
                        grad(dc, RECT { left: cx - half, top: y - t, right: cx + half, bottom: y }, if close { ink.danger } else { ink.accent }, if close { ink.danger } else { ink.accent2 }, GRADIENT_FILL_RECT_H);
                    }
                    if close {
                        col[i] = mix(rest, ink.danger, lit);
                    }
                    continue;
                }
                let [rest_veil, lit_veil, blade_veil, press_veil] = d.holo_veil;
                let base = if look_of == BLOCKS { rest_veil } else { 0.0 };
                let fill = if close && lit > 0.0 {
                    mix(mix(ink.bg, ink.text, base), ink.danger, d.holo_danger * lit)
                } else {
                    mix(ink.bg, ink.text, if pressed { press_veil } else { base + lit_veil * lit + if look_of == BLADES { blade_veil * lit } else { 0.0 } })
                };
                if close {
                    col[i] = mix(rest, on(fill), lit);
                }
                if fill != ink.bg {
                    let (disc, cy) = (sc(d.holo_disc), (r.top + r.bottom) / 2);
                    ellipse(dc, RECT { left: cx - disc / 2, top: cy - disc / 2, right: cx - disc / 2 + disc, bottom: cy - disc / 2 + disc }, fill);
                }
            }
            _ => {
                let plate = inset(d.corpo_inset);
                let [rest_veil, lit_veil, press_veil, blade_veil, blade_press] = d.corpo_veil;
                let pressed_close = mix(ink.accent, 0, d.corpo_press);
                match look_of {
                    BLOCKS => {
                        let rest_plate = mix(ink.bg, ink.text, rest_veil);
                        let c = if close { if pressed { pressed_close } else { mix(rest_plate, ink.accent, lit) } } else { mix(rest_plate, ink.text, if pressed { press_veil } else { lit_veil * fd }) };
                        look::chamfer(dc, plate, c, sc(d.corpo_cut));
                        if close {
                            col[i] = mix(rest, on(ink.accent), lit);
                        }
                    }
                    LINES => {
                        if lit > d.unlit {
                            let half = ((plate.right - plate.left) as f32 * 0.5 * lit) as i32;
                            rect(dc, cx - half, plate.bottom - sc(d.corpo_line), cx + half, plate.bottom, if close || pressed { ink.accent } else { ink.text });
                        }
                        if close {
                            col[i] = mix(rest, ink.accent, lit);
                        }
                    }
                    _ => {
                        if lit > d.unlit {
                            let c = if close { if pressed { pressed_close } else { mix(ink.bg, ink.accent, fd) } } else { mix(ink.bg, ink.text, if pressed { blade_press } else { blade_veil * fd }) };
                            look::chamfer(dc, plate, c, sc(d.corpo_cut));
                        }
                        if close {
                            col[i] = mix(rest, on(ink.accent), lit);
                        }
                    }
                }
            }
        }
    }
    let mut g: *mut GpGraphics = ptr::null_mut();
    if GdipCreateFromHDC(dc, &mut g) == 0 && !g.is_null() {
        let mid = btn.iter().flatten().next().map_or(0, |r| (r.top + r.bottom) / 2);
        symbols(g, btn, mid, zoomed, &col);
        GdipDeleteGraphics(g);
    }
}

/// The colour (COLORREF) of `c` at opacity `a` over `under`, as GDI draws it opaque.
fn over(under: u32, (c, a): (u32, f32)) -> u32 {
    mix(under, c, a)
}

/// The edge of a window in family `f` and border look `b`, as the dock's plate edge: Corpo's line, Netrunner's accent,
/// Neon's accent2 tube lit in the accent while `active`. Holo's runs `iridescent`.
pub(crate) fn edge_colour(f: Family, b: u8, active: bool) -> u32 {
    let l = theme::of(Element::Frame);
    let (r, plate, k) = (l.roles, l.plate(1.0), dims_of(f).edge_mix);
    match (f, b, active) {
        (_, BEVEL, true) => r.accent,
        (Family::Corpo, BEVEL, false) => mix(r.line, r.accent, k),
        (Family::NeonStreet, _, true) => r.accent,
        (Family::NeonStreet, _, false) => mix(r.bg, r.accent2, k),
        (Family::Netrunner, _, false) => mix(r.bg, r.accent, k),
        (Family::Holo, _, false) => mix(r.bg, r.text, k),
        _ => over(r.bg, plate.edge),
    }
}

/// Holo's iridescent edge `t` (0..1) of the way across: the accent, accent2, the light, accent2, the accent, as the
/// dock's plate runs it.
pub(crate) fn iridescent(r: &Roles, t: f32) -> u32 {
    let [a2, light, b2] = theme::IRIDESCENT;
    let stops = [(0.0, r.accent), (a2, r.accent2), (light, theme::HOLO_LIGHT), (b2, r.accent2), (1.0, r.accent)];
    let t = t.clamp(0.0, 1.0);
    let i = stops.iter().rposition(|s| s.0 <= t).unwrap_or(0).min(stops.len() - 2);
    let (a, b) = (stops[i], stops[i + 1]);
    mix(r.bg, mix(a.1, b.1, (t - a.0) / (b.0 - a.0)), dims_of(Family::Holo).iridescent)
}

/// The border: the family's edge and marks on a floating owned window, a line on the inner sides of one touching the
/// screen, the top line of the system's hairline otherwise. Corpo lights the accent mark of the dock's plate along its
/// top while active.
unsafe fn frame(h: HWND, dc: HDC, cr: RECT, a: &Anim) {
    let (f, r, bg, d) = (family(), roles(), bg(), dims());
    let on = a.active as u8 as f32;
    if !owned(h) {
        if IsZoomed(h) == 0 {
            rect(dc, 0, 0, cr.right, 1, mix(r.line, r.accent, on));
        }
        return;
    }
    let t = docked(h);
    if t != 0 {
        let (e, c) = (sc(1.0).max(1), mix(r.line, r.accent, on));
        for (i, (l, tp, rt, bt)) in [(0, 0, e, cr.bottom), (0, 0, cr.right, e), (cr.right - e, 0, cr.right, cr.bottom), (0, cr.bottom - e, cr.right, cr.bottom)].into_iter().enumerate() {
            if t >> i & 1 == 0 {
                rect(dc, l, tp, rt, bt, c);
            }
        }
        return;
    }
    let v = visible(h, cr);
    let e = edge_w(f, border());
    // the one-shot accent: marks flash bright and settle
    let flash = if a.active { 1.0 - ease(a.wake) } else { 0.0 };
    let bright = mix(r.accent, r.text, d.flash * flash);
    let rad = sc(dwm_corner(f).1) as f32;
    match f {
        Family::NeonStreet => {
            let k = if a.active { flicker(a.wake) } else { 0.0 };
            let tube = mix(edge_colour(f, border(), false), r.accent, k);
            let t = sc(d.edge_heavy);
            round_rect(dc, v, rad, None, Some((tube, t as f32)));
            if e > t {
                let inner = RECT { left: v.left + t, top: v.top + t, right: v.right - t, bottom: v.bottom - t };
                round_rect(dc, inner, (rad - t as f32).max(1.0), None, Some((mix(bg, r.accent, d.neon_glow * k), (e - t) as f32)));
            }
        }
        Family::Holo => holo_edge(dc, v, rad, e as f32, &r, a.active, ease(a.wake)),
        Family::Netrunner => {
            let c = edge_colour(f, border(), a.active);
            for (l, tp, rt, bt) in [(v.left, v.top, v.right, v.top + e), (v.left, v.bottom - e, v.right, v.bottom), (v.left, v.top, v.left + e, v.bottom), (v.right - e, v.top, v.right, v.bottom)] {
                rect(dc, l, tp, rt, bt, c);
            }
            for b in marks(h).into_iter().flat_map(|m| brackets(v, m)) {
                rect(dc, b.left, b.top, b.right, b.bottom, if a.active { bright } else { r.line });
            }
        }
        _ => {
            let rgn = cut_region(v, sc(d.cut));
            let br = CreateSolidBrush(edge_colour(f, border(), a.active));
            FrameRgn(dc, rgn, br, e, e);
            DeleteObject(br);
            DeleteObject(rgn);
            if a.active && let Some((from, len)) = theme::of(Element::Frame).plate(1.0).mark {
                let w = (v.right - v.left) as f32;
                rect(dc, v.left + (w * from) as i32, v.top, v.left + (w * (from + len)) as i32, v.top + e.max(sc(1.0)), bright);
            }
            for b in marks(h).into_iter().flat_map(|m| brackets(v, m)) {
                rect(dc, b.left, b.top, b.right, b.bottom, if a.active { bright } else { mix(r.line, r.accent, d.edge_mix) });
            }
        }
    }
}

/// Holo's iridescent edge across the window, or a neutral line while inactive; `sheen` below 1 runs a light along it.
unsafe fn holo_edge(dc: HDC, v: RECT, rad: f32, w: f32, r: &Roles, active: bool, sheen: f32) {
    if !active {
        round_rect(dc, v, rad, None, Some((edge_colour(Family::Holo, border(), false), w)));
        return;
    }
    let mut g: *mut GpGraphics = ptr::null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let mut br: *mut GpLineGradient = ptr::null_mut();
    let (p0, p1) = (PointF { X: v.left as f32, Y: v.top as f32 }, PointF { X: v.right as f32, Y: v.bottom as f32 });
    GdipCreateLineBrush(&p0, &p1, argb(r.accent), argb(r.accent), WrapModeTile, &mut br);
    let ((half, run), light) = (dims_of(Family::Holo).sheen, dims_of(Family::Holo).sheen_light);
    let s = half + run * sheen;
    let [a2, mid, b2] = theme::IRIDESCENT;
    let at = if sheen < 1.0 { [0.0, s - half, s, s + half, 1.0] } else { [0.0, a2, mid, b2, 1.0] };
    let (p, c): (Vec<f32>, Vec<u32>) = at.into_iter().map(|p| (p, argb(if sheen < 1.0 && p == s { mix(r.accent2, r.text, light) } else { iridescent(r, p) }))).unzip();
    GdipSetLinePresetBlend(br, c.as_ptr(), p.as_ptr(), p.len() as i32);
    let mut pen: *mut GpPen = ptr::null_mut();
    GdipCreatePen2(br as *mut GpBrush, w, UnitPixel, &mut pen);
    let path = rounded(v, rad, w / 2.0);
    GdipDrawPath(g, pen, path);
    GdipDeletePath(path);
    GdipDeletePen(pen);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeleteGraphics(g);
}

/// A square cut at its top-right and bottom-left corners, the ones the buttons' plates keep.
fn cut_square(x: f32, y: f32, s: f32, k: f32) -> [PointF; 6] {
    let k = k.min(s / 2.0);
    [(x, y), (x + s - k, y), (x + s, y + k), (x + s, y + s), (x + k, y + s), (x, y + s - k)].map(|(x, y)| PointF { X: x, Y: y })
}

/// A sight's measures: its centre snapped to a pixel's middle (odd stroke widths) or a pixel's edge (even ones), the half
/// side of its dot, where its strokes start and where they end. Dot and dash stay on whole pixels: crisp at any scale.
fn sight_box(cx: f32, cy: f32, e: f32, thick: i32) -> (f32, f32, f32, f32, f32) {
    let half = (thick % 2) as f32 * 0.5;
    let snap = |v: f32| (v - half).floor() + half;
    let dot = thick as f32 + half;
    (snap(cx), snap(cy), dot, dot + thick as f32, (e / 2.0).floor() + half)
}

/// Minimize as a whole dash or a sight's two strokes, close as a sight's four strokes; the sight's dot in the middle.
unsafe fn sight(g: *mut GpGraphics, pen: *mut GpPen, ink: u32, cx: f32, cy: f32, e: f32, thick: i32, cross: bool, set: u8) {
    let (x, y, d, from, to) = sight_box(cx, cy, e, thick);
    let mut b: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(argb(ink), &mut b);
    let fill = |l: f32, t: f32, r: f32, bt: f32| { GdipFillRectangle(g, b as *mut GpBrush, l, t, r - l, bt - t); };
    let w = thick as f32 / 2.0;
    match (cross, set) {
        (true, _) => {
            let end = to - w;
            for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                GdipDrawLine(g, pen, x + dx * from, y + dy * from, x + dx * end, y + dy * end);
            }
        }
        (false, CLASSIC) => fill(x - to, y - w, x + to, y + w),
        _ => {
            fill(x - to, y - w, x - from, y + w);
            fill(x + from, y - w, x + to, y + w);
        }
    }
    if set == SIGHT {
        fill(x - d, y - d, x + d, y + d);
    }
    GdipDeleteBrush(b as *mut GpBrush);
}

/// The button symbols, anti-aliased, centred on `mid`: a dash or a sight's strokes, a square (cut in Corpo,
/// two when maximized), a cross or a sight.
pub(crate) unsafe fn symbols(g: *mut GpGraphics, btn: &[Option<RECT>; 3], mid: i32, zoomed: bool, ink: &[u32; 3]) {
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf); // pixel i spans [i, i+1): a line one pixel wide sits on i + 0.5
    let dm = dims();
    let thick = sc(1.0).max(1);
    let o = if thick % 2 == 1 { 0.5 } else { 0.0 };
    let s = (sc(dm.symbol) / 2 * 2) as f32;
    let e = s - o * 2.0; // from the first line's centre to the last one's
    let d = sc(dm.symbol_offset) as f32;
    let k = if family() == Family::Corpo && !style::style().square() { sc(dm.symbol_cut) as f32 } else { 0.0 };
    let set = glyph_set();
    for (i, r) in btn.iter().enumerate() {
        let Some(r) = r else { continue };
        let mut pen: *mut GpPen = ptr::null_mut();
        GdipCreatePen1(argb(ink[i]), thick as f32, UnitPixel, &mut pen);
        let (x0, y0) = (((r.left + r.right) / 2) as f32 - s / 2.0 + o, mid as f32 - s / 2.0 + o);
        match (i, zoomed) {
            (MAX_BTN, false) => {
                let sq = cut_square(x0, y0, e, k);
                GdipDrawPolygon(g, pen, sq.as_ptr(), sq.len() as i32);
            }
            (MAX_BTN, true) => {
                let sq = cut_square(x0, y0 + d, e - d, k);
                GdipDrawPolygon(g, pen, sq.as_ptr(), sq.len() as i32);
                let k = k.min((e - d) / 2.0);
                let back = [(d, d), (d, 0.0), (e - k, 0.0), (e, k), (e, e - d), (e - d, e - d)].map(|(x, y)| PointF { X: x0 + x, Y: y0 + y });
                GdipDrawLines(g, pen, back.as_ptr(), back.len() as i32);
            }
            (CLOSE_BTN, _) if set == CLASSIC => {
                GdipDrawLine(g, pen, x0, y0, x0 + e, y0 + e);
                GdipDrawLine(g, pen, x0 + e, y0, x0, y0 + e);
            }
            _ => sight(g, pen, ink[i], x0 + e / 2.0, y0 + e / 2.0, e, thick, i == CLOSE_BTN, set),
        }
        GdipDeletePen(pen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::bgr;
    use windows_sys::Win32::{Storage::Xps::PrintWindow, UI::Input::KeyboardAndMouse::{EnableWindow, SetActiveWindow}};

    const PLAIN: u32 = 0x0033_2211;

    /// A window with our caption whose content is all `PLAIN`: any other pixel on it was painted by Windows.
    unsafe extern "system" fn plain(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if let Some(r) = message(h, m, wp, lp) {
            return r;
        }
        if m == WM_PAINT {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(h, &mut ps);
            let br = CreateSolidBrush(PLAIN);
            FillRect(dc, &client(h), br);
            DeleteObject(br);
            EndPaint(h, &ps);
            return 0;
        }
        DefWindowProcW(h, m, wp, lp)
    }

    /// How many of `h`'s pixels are not `PLAIN`: those of its window DC, or as PrintWindow gives them with `flags`.
    unsafe fn foreign(h: HWND, print: Option<u32>) -> usize {
        let mut w: RECT = std::mem::zeroed();
        GetWindowRect(h, &mut w);
        let (cx, cy) = (w.right - w.left, w.bottom - w.top);
        let from = GetWindowDC(h);
        let dc = CreateCompatibleDC(from);
        let bmp = CreateCompatibleBitmap(from, cx, cy);
        let old = SelectObject(dc, bmp as HGDIOBJ);
        match print {
            Some(flags) => assert_ne!(PrintWindow(h, dc, flags), 0),
            None => assert_ne!(BitBlt(dc, 0, 0, cx, cy, from, 0, 0, SRCCOPY), 0),
        }
        // the cut corners are not the window's
        let rgn = CreateRectRgn(0, 0, 0, 0);
        let whole = GetWindowRgn(h, rgn) == RGN_ERROR;
        SelectObject(dc, old);
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: cx, biHeight: -cy, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
        let mut px = vec![0u32; (cx * cy) as usize];
        GetDIBits(dc, bmp, 0, cy as u32, px.as_mut_ptr() as _, &mut bi, DIB_RGB_COLORS);
        let n = (0..).zip(&px).filter(|&(i, p)| (whole || PtInRegion(rgn, i % cx, i / cx) != 0) && p & 0xFF_FFFF != bgr(PLAIN)).count();
        DeleteObject(rgn);
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(h, from);
        n
    }

    #[test]
    fn windows_never_paints_its_own_frame_over_ours() {
        unsafe {
            let class = wide("CaptionTest");
            let wc = WNDCLASSW { lpfnWndProc: Some(plain), lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
            RegisterClassW(&wc);
            let [a, b] = [0, 400].map(|x| {
                let h = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), class.as_ptr(), WS_OVERLAPPEDWINDOW, 100 + x, 100, 360, 240, ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), ptr::null());
                attach(h);
                // on screen, where Windows does paint, but never shown
                DwmSetWindowAttribute(h, DWMWA_CLOAK as u32, &1i32 as *const i32 as _, size_of::<i32>() as u32);
                ShowWindow(h, SW_SHOWNOACTIVATE);
                UpdateWindow(h);
                h
            });
            let mut seen = Vec::new();
            let mut check = |what: &str, f: &dyn Fn()| {
                f();
                let n = [foreign(a, None), foreign(b, None), foreign(a, Some(0)), foreign(a, Some(PW_RENDERFULLCONTENT))];
                if n != [0; 4] {
                    seen.push(format!("{what}: {n:?}"));
                }
                for h in [a, b] {
                    RedrawWindow(h, ptr::null(), ptr::null_mut(), RDW_INVALIDATE | RDW_UPDATENOW);
                }
            };
            check("shown", &|| ());
            check("a active", &|| _ = SetActiveWindow(a));
            check("b active", &|| _ = SetActiveWindow(b));
            check("a active again", &|| _ = SetActiveWindow(a));
            check("title", &|| _ = SetWindowTextW(a, wide("Other title").as_ptr()));
            check("icon", &|| _ = SendMessageW(a, WM_SETICON, ICON_SMALL as WPARAM, LoadIconW(ptr::null_mut(), IDI_APPLICATION) as LPARAM));
            check("frame", &|| _ = RedrawWindow(a, ptr::null(), ptr::null_mut(), RDW_FRAME | RDW_INVALIDATE | RDW_UPDATENOW));
            check("frame changed", &|| _ = SetWindowPos(a, ptr::null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE));
            check("minimized and back", &|| {
                ShowWindow(a, SW_SHOWMINNOACTIVE);
                ShowWindow(a, SW_SHOWNOACTIVATE);
                UpdateWindow(a);
            });
            check("disabled", &|| _ = EnableWindow(a, 0));
            for h in [a, b] {
                DestroyWindow(h);
            }
            assert!(seen.is_empty(), "pixels of Windows' own on ours [a, b, PrintWindow a, full content a]:\n{}", seen.join("\n"));
        }
    }

    #[test]
    fn easing_reports_busy_until_it_lands() {
        let mut v = 0.0;
        assert!(step(&mut v, 1.0, 0.4) && step(&mut v, 1.0, 0.4));
        assert!(!step(&mut v, 1.0, 0.4) && v == 1.0);
        assert!(step(&mut v, 0.0, 0.5) && !step(&mut v, 0.0, 0.5) && v == 0.0);
    }

    #[test]
    fn the_buttons_sit_flush_right_and_skip_the_missing_ones() {
        let bar = RECT { left: 4, top: 4, right: 1000, bottom: 4 + height() };
        let b = buttons_of(bar, [true; 3], 46).map(Option::unwrap);
        assert_eq!((b[CLOSE_BTN].right, b[MIN_BTN].right, b[MAX_BTN].right), (1000, b[MAX_BTN].left, b[CLOSE_BTN].left));
        assert!(b.iter().all(|r| r.top == 4 && r.bottom == bar.bottom && r.right - r.left == 46));
        let no_max = buttons_of(bar, [true, false, true], 46);
        assert!(no_max[MAX_BTN].is_none() && no_max[MIN_BTN].unwrap().right == no_max[CLOSE_BTN].unwrap().left);
        assert_eq!(button_of(HTCLOSE as usize), Some(CLOSE_BTN));
        assert_eq!(button_of(HTCAPTION as usize), None);
    }

    #[test]
    fn mouse_points_move_to_the_content_and_keep_their_sign() {
        let lp = ((40u32 << 16) | 10) as LPARAM;
        let to = shift(lp, 3, 30);
        assert_eq!(((to & 0xFFFF) as i16, (to >> 16) as i16), (7, 10));
        let to = shift(lp, 20, 50);
        assert_eq!(((to & 0xFFFF) as i16, (to >> 16) as i16), (-10, -10));
    }

    #[test]
    fn a_popup_takes_the_windows_cut_else_their_round_corner_else_a_square() {
        let v = RECT { left: 2, top: 2, right: 202, bottom: 102 };
        let inside = |cut: i32, radius: Option<i32>, x: i32, y: i32| unsafe {
            let rgn = popup_region_of(v, cut, radius);
            let hit = PtInRegion(rgn, x, y) != 0;
            DeleteObject(rgn as _);
            hit
        };
        for radius in [None, Some(8)] {
            assert!(!inside(12, radius, 3, 3) && inside(12, radius, 200, 3) && !inside(12, radius, 200, 100) && inside(12, radius, 3, 100));
        }
        assert!(!inside(0, Some(8), 3, 3) && !inside(0, Some(8), 200, 100) && inside(0, Some(8), 100, 3));
        assert!(inside(0, None, 2, 2) && inside(0, None, 201, 101) && !inside(0, None, 202, 101));
    }

    #[test]
    fn the_window_is_cut_top_left_and_bottom_right_and_the_marks_sit_outside_its_corners() {
        let v = RECT { left: 10, top: 10, right: 410, bottom: 310 };
        let p = cut_points(v, 12).map(|p| (p.x, p.y));
        assert_eq!(p, [(22, 10), (410, 10), (410, 298), (398, 310), (10, 310), (10, 22)]);
        for m in [dims_of(Family::Corpo).marks.unwrap(), dims_of(Family::Netrunner).marks.unwrap()] {
            let all: Vec<RECT> = brackets(v, m).collect();
            assert_eq!(all.len(), if m.all { 8 } else { 4 });
            let out = sc(m.gap + m.w);
            for b in all {
                let outside = b.left >= v.right || b.right <= v.left || b.top >= v.bottom || b.bottom <= v.top;
                assert!(outside && b.left < b.right && b.top < b.bottom);
                assert!(b.left >= v.left - out && b.right <= v.right + out && b.top >= v.top - out && b.bottom <= v.bottom + out);
                let near = |x: i32, y: i32| (b.left - x).abs().min((b.right - x).abs()) <= sc(m.len) + out && (b.top - y).abs().min((b.bottom - y).abs()) <= sc(m.len) + out;
                assert!(near(v.right, v.top) || near(v.left, v.bottom) || (m.all && (near(v.left, v.top) || near(v.right, v.bottom))));
            }
        }
    }

    #[test]
    fn a_window_touching_the_screen_knows_which_sides() {
        let area = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        assert_eq!(touching(RECT { left: 200, top: 100, right: 900, bottom: 700 }, area), 0);
        assert_eq!(touching(RECT { left: 0, top: 0, right: 960, bottom: 1040 }, area), 0b1011); // snapped left: right is inner
        assert_eq!(touching(RECT { left: 960, top: 520, right: 1920, bottom: 1040 }, area), 0b1100); // bottom-right quarter
        assert_eq!(touching(RECT { left: -4, top: 300, right: 600, bottom: 700 }, area), 0b0001); // pushed past the left edge
    }

    #[test]
    fn neon_flickers_then_holds() {
        assert_eq!(flicker(0.0), 0.15);
        assert_eq!(flicker(0.10), 1.0);
        assert!(flicker(0.18) < 0.31 && flicker(0.44) < 0.61);
        assert!((0..=10).map(|i| flicker(0.52 + i as f32 * 0.048)).all(|v| v == 1.0));
        assert_eq!(flicker(2.0), 1.0);
    }

    #[test]
    fn the_edges_resize_and_their_corners_take_both_ways() {
        let v = RECT { left: 4, top: 4, right: 404, bottom: 304 };
        let at = |x, y| edge_hit(POINT { x, y }, v, 5, 16);
        assert_eq!(at(200, 150), None);
        assert_eq!(at(5, 150), Some(HTLEFT));
        assert_eq!(at(402, 150), Some(HTRIGHT));
        assert_eq!(at(200, 302), Some(HTBOTTOM));
        assert_eq!(at(5, 10), Some(HTTOPLEFT));
        assert_eq!(at(407, 0), Some(HTTOPRIGHT)); // on the bracket, outside the edge
        assert_eq!(at(0, 307), Some(HTBOTTOMLEFT));
        assert_eq!(at(395, 302), Some(HTBOTTOMRIGHT));
    }

    #[test]
    fn the_sight_sits_on_whole_pixels_with_a_gap_around_its_dot() {
        // 100 %: 1 px strokes on pixel middles, a 3 px dot, a 1 px gap, the dash as wide as the classic one
        assert_eq!(sight_box(14.0, 15.0, 9.0, 1), (13.5, 14.5, 1.5, 2.5, 4.5));
        // 150 %: 2 px strokes on pixel edges, a 4 px dot, a 2 px gap
        assert_eq!(sight_box(14.0, 15.0, 14.0, 2), (14.0, 15.0, 2.0, 4.0, 7.0));
    }

    #[test]
    fn the_square_is_cut_on_the_other_two_corners() {
        let p = cut_square(0.0, 0.0, 10.0, 3.0).map(|p| (p.X, p.Y));
        assert_eq!(p, [(0.0, 0.0), (7.0, 0.0), (10.0, 3.0), (10.0, 10.0), (3.0, 10.0), (0.0, 7.0)]);
        assert_eq!(cut_square(0.0, 0.0, 4.0, 3.0)[1].X, 2.0);
    }

    #[test]
    fn symbols_turn_dark_on_a_light_caption() {
        let dark = ink(Family::Corpo, 0x0C0A0A);
        let pale = ink(Family::Corpo, 0xF3F3F3);
        assert!(theme::contrast(pale.glyph, 0xF3F3F3) >= 4.5);
        assert!(theme::contrast(dark.hot, 0x0C0A0A) >= 4.5);
    }

    #[test]
    fn holo_edge_runs_accent_accent2_light_and_back_like_the_dock() {
        let r = theme::PALETTES[0].roles;
        let at = |c: u32| mix(r.bg, c, 0.7);
        assert_eq!((iridescent(&r, 0.0), iridescent(&r, 0.3), iridescent(&r, 0.5), iridescent(&r, 1.0)), (at(r.accent), at(r.accent2), at(theme::HOLO_LIGHT), at(r.accent)));
    }
}
