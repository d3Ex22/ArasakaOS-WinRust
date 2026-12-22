//! The contours drawn outside the window (`contour::outside`): the window paints them itself, in a band of its frame
//! as wide as the system's resize border, one added at its top where its client area reaches it. DWM stops drawing
//! the frame and keeps the band's alpha, the frame extended a pixel into the client area, into all of it during a live
//! resize: the gap between the contour and the window is see-through. GDI leaves alpha at 0, so what the app paints is
//! made opaque after each paint where DWM reads it, its thread's child windows included; those of another thread stay
//! see-through during a live resize. All of the band resizes the window. Nothing is drawn while maximized, nothing runs
//! at rest. A window that paints without GDI, has DWM draw glass, caption buttons or a backdrop in its frame, or may
//! have, keeps its frame: its contour is drawn on its edge (`contour::inner`).
use crate::{atlas::FRAME_MS, caption, control_msg, frame, style};
use arasaka_winfx::{
    Style,
    contour::{self, outer},
    control, flag,
};
use std::{
    ptr::null_mut,
    sync::{
        Mutex, TryLockError,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, TRUE, WPARAM},
    Graphics::{
        Dwm::{DWMNCRP_DISABLED, DWMNCRP_USEWINDOWSTYLE, DWMSBT_NONE, DWMWA_NCRENDERING_ENABLED, DWMWA_NCRENDERING_POLICY, DWMWA_SYSTEMBACKDROP_TYPE, DwmExtendFrameIntoClientArea, DwmFlush, DwmGetWindowAttribute, DwmSetWindowAttribute},
        Gdi::*,
    },
    UI::{
        Controls::MARGINS,
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const TIMER: usize = 0xA7A5_0F05;
const CHILD_ID: usize = 0xA7A5_0F06;
/// The frame extended a pixel into the client area: DWM keeps the frame's alpha. During a live resize, all of it.
const REST: MARGINS = MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 };
const SHEET: MARGINS = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
/// The Mica of Windows 11's first release, before `DWMWA_SYSTEMBACKDROP_TYPE`.
const MICA_EFFECT: u32 = 1029;
/// `SetWindowCompositionAttribute`'s accents from this one on blur what is behind the window.
const ACCENT_BLUR: u32 = 3;
/// The destination ORed with the pattern, which holds alpha only: colours untouched.
const ALPHA_OR: u32 = 0x00FA_0089;
/// A side's rows alike over this many are laid as one row stretched.
const LONG: usize = 32;
/// Hits over which the system paints classic caption buttons, where a window drawing its own caption has its top.
const BUTTONS: [u32; 4] = [HTMINBUTTON, HTMAXBUTTON, HTCLOSE, HTHELP];
/// Hits over which the system paints in the frame of a classic window: its menu bar and scroll bars.
const DRAWN: [u32; 3] = [HTMENU, HTHSCROLL, HTVSCROLL];
/// The messages a band follows; the others pass untouched.
const WATCHED: [u32; 21] = [
    WM_NCCALCSIZE,
    WM_NCHITTEST,
    WM_WINDOWPOSCHANGED,
    WM_DWMCOMPOSITIONCHANGED,
    WM_DPICHANGED,
    WM_NCPAINT,
    WM_NCACTIVATE,
    WM_PAINT,
    WM_SYSCOMMAND,
    WM_WINDOWPOSCHANGING,
    WM_SETTEXT,
    WM_SETICON,
    WM_NCMOUSEMOVE,
    WM_NCMOUSELEAVE,
    WM_NCLBUTTONDOWN,
    WM_NCLBUTTONUP,
    WM_NCLBUTTONDBLCLK,
    WM_MENUSELECT,
    WM_EXITMENULOOP,
    WM_HSCROLL,
    WM_VSCROLL,
];

struct Held {
    hwnd: usize,
    thread: u32,
    /// Its caption is ours (`caption`), which paints the band within the frame it draws.
    classic: bool,
    active: bool,
    /// When the focus started playing.
    since: Option<Instant>,
    /// In a live resize: all of the window keeps its alpha.
    sheet: bool,
    /// The frame's part under the pointer, as the system paints it.
    hot: u32,
    /// The window's region is ours (`caption::squared`).
    region: bool,
}

/// What a program asked DWM for one of its windows, held or not: given back when a band goes, and telling the windows
/// whose frame DWM draws on.
#[derive(Default)]
struct Asked {
    hwnd: usize,
    margins: Option<MARGINS>,
    policy: Option<u32>,
    /// A blur behind it: the first Mica, an accent.
    mica: bool,
    accent: bool,
    /// Taken after its program could have asked unseen: its margins are not known.
    unseen: bool,
}

static HELD: Mutex<Vec<Held>> = Mutex::new(Vec::new());
static ASKED: Mutex<Vec<Asked>> = Mutex::new(Vec::new());
/// Minimized windows that take their contour once restored.
static PENDING: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// The threads holding a band, with the hook that follows the paints of their other windows.
static THREADS: Mutex<Vec<(u32, usize)>> = Mutex::new(Vec::new());
/// A band's pixels, shared by the windows as each paints in turn: grown to the largest, dropped with the last band.
static PIXELS: Mutex<Vec<u32>> = Mutex::new(Vec::new());
/// The alpha-only pattern, made once.
static OPAQUE: AtomicUsize = AtomicUsize::new(0);

fn with<R>(h: HWND, f: impl FnOnce(&mut Held) -> R) -> Option<R> {
    HELD.lock().unwrap_or_else(|e| e.into_inner()).iter_mut().find(|w| w.hwnd == h as usize).map(f)
}

pub(crate) fn holds(h: HWND) -> bool {
    with(h, |_| ()).is_some()
}

/// The band's width on `h`: the edge of the frame our caption draws, or the system's resize border at its scale.
fn width(h: HWND, classic: bool) -> i32 {
    if classic {
        return caption::edge(h);
    }
    unsafe {
        let dpi = GetDpiForWindow(h);
        GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}

/// The band's width on `h` when it holds one.
pub(crate) fn inset(h: HWND) -> Option<i32> {
    with(h, |w| w.classic).map(|classic| width(h, classic))
}

/// `h`'s size, its band's width and its client area, in window coordinates.
struct Frame {
    w: i32,
    h: i32,
    m: i32,
    client: RECT,
}

fn frame(h: HWND, classic: bool) -> Frame {
    unsafe {
        let (mut wr, mut cr, mut o) = (RECT::default(), RECT::default(), POINT { x: 0, y: 0 });
        GetWindowRect(h, &mut wr);
        GetClientRect(h, &mut cr);
        ClientToScreen(h, &mut o);
        let (x, y) = (o.x - wr.left, o.y - wr.top);
        Frame { w: wr.right - wr.left, h: wr.bottom - wr.top, m: width(h, classic), client: RECT { left: x, top: y, right: x + cr.right, bottom: y + cr.bottom } }
    }
}

impl Frame {
    /// The frame inside the band, around the client area: a classic window's caption, menu bar and scroll bars.
    fn inner(&self) -> [RECT; 4] {
        let (m, c) = (self.m, self.client);
        [
            RECT { left: m, top: m, right: self.w - m, bottom: c.top },
            RECT { left: m, top: c.bottom, right: self.w - m, bottom: self.h - m },
            RECT { left: m, top: c.top, right: c.left, bottom: c.bottom },
            RECT { left: c.right, top: c.top, right: self.w - m, bottom: c.bottom },
        ]
    }
}

fn empty(r: &RECT) -> bool {
    r.right <= r.left || r.bottom <= r.top
}

/// Whether style `s` draws the contour outside, in a band.
pub(crate) fn outside(s: &Style) -> bool {
    s.has(flag::FRAME) && contour::outside(s.contour)
}

/// Takes `h`'s band when the style draws its contour outside, `h`'s caption is ours or its own, its client area
/// reaching its top, and it suits a band; or gives it back: true when the band holds the contour. A hidden or minimized
/// window keeps its band, or takes it once shown or restored.
pub(crate) fn own(h: HWND, s: &Style) -> bool {
    let outside = outside(s);
    let hidden = unsafe { IsWindowVisible(h) == 0 || IsIconic(h) != 0 };
    if !outside {
        give_back(h);
    }
    // a minimized window has no bounds to lay a contour on: whichever, it is laid once restored
    wait(h, s.has(flag::FRAME) && unsafe { IsIconic(h) } != 0 && !holds(h));
    if !outside || hidden {
        return outside;
    }
    let classic = caption::owned(h);
    let own_caption = || !caption::classic(h) && (holds(h) || frame(h, false).client.top <= width(h, false));
    let want = (classic || own_caption()) && suits(h, classic);
    match with(h, |w| w.classic) {
        Some(was) if want && was == classic => redraw(h),
        Some(_) => {
            give_back(h);
            if want {
                take(h, classic);
            }
        }
        None if want => take(h, classic),
        None => {}
    }
    want
}

fn wait(h: HWND, on: bool) {
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    pending.retain(|&p| p != h as usize);
    if on {
        pending.push(h as usize);
    }
}

/// Whether `h` shows a band: it paints through GDI, unmirrored, and its program has DWM draw no glass wider than the
/// band, caption buttons nor backdrop in its frame. A window drawing its own caption had no region of its own when it
/// took its band, and was seen from its start through the detours: DWM never tells the margins it was asked for
/// otherwise.
fn suits(h: HWND, classic: bool) -> bool {
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        // composed without a surface GDI draws on, or layered and updated whole
        if ex & (WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYOUTRTL) != 0 || (ex & WS_EX_LAYERED != 0 && GetLayeredWindowAttributes(h, null_mut(), null_mut(), null_mut()) == 0) {
            return false;
        }
        // once held, its region is the theme's or ours
        if !classic && !holds(h) {
            let rgn = CreateRectRgn(0, 0, 0, 0);
            let shaped = GetWindowRgn(h, rgn) != RGN_ERROR;
            DeleteObject(rgn);
            if shaped {
                return false;
            }
        }
    }
    let (margins, blur, unseen) = ASKED.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|a| a.hwnd == h as usize).map_or((None, false, false), |a| (a.margins, a.mica || a.accent, a.unseen));
    let mut mica = 0u32;
    let first_mica = unsafe { DwmGetWindowAttribute(h, MICA_EFFECT, (&raw mut mica).cast(), 4) } >= 0 && mica != 0;
    !blur && !first_mica && !((unseen || !crate::guard::armed()) && !classic) && !margins.is_some_and(|g| glass(&g, width(h, classic))) && frame::backdrop(h) <= DWMSBT_NONE as u32
}

/// Margins extending the frame past a band `m` wide, or over all of the window.
fn glass(g: &MARGINS, m: i32) -> bool {
    [g.cxLeftWidth, g.cxRightWidth, g.cyTopHeight, g.cyBottomHeight].iter().any(|&v| v < 0 || v > m)
}

fn take(h: HWND, classic: bool) {
    unsafe {
        let thread = GetWindowThreadProcessId(h, null_mut());
        let active = GetForegroundWindow() == h;
        HELD.lock().unwrap_or_else(|e| e.into_inner()).push(Held { hwnd: h as usize, thread, classic, active, since: None, sheet: false, hot: HTNOWHERE, region: false });
        follow_thread(thread);
        hold_frame(h, false);
        reframe(h);
        if active {
            play(h);
        }
    }
}

/// DWM's frame drawing off on `h` and its frame extended for the band, over all of it in a live resize.
fn hold_frame(h: HWND, sheet: bool) {
    policy(h, DWMNCRP_DISABLED as u32);
    extend(h, sheet);
}

fn extend(h: HWND, sheet: bool) {
    unsafe { DwmExtendFrameIntoClientArea(h, if sheet { &SHEET } else { &REST }) };
}

/// The frame drawing `h`'s program asked for, the system's when it asked none.
pub(crate) fn app_policy(h: HWND) -> u32 {
    ASKED.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|a| a.hwnd == h as usize).and_then(|a| a.policy).unwrap_or(DWMNCRP_USEWINDOWSTYLE as u32)
}

/// Back to the app's own frame: what it asked DWM for, its whole client area.
pub(crate) fn give_back(h: HWND) {
    wait(h, false);
    let Some(w) = remove(h) else { return };
    let margins = ASKED.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|a| a.hwnd == h as usize).and_then(|a| a.margins);
    unsafe {
        KillTimer(h, TIMER);
        if w.region {
            SetWindowRgn(h, null_mut(), 1);
        }
        DwmExtendFrameIntoClientArea(h, &margins.unwrap_or_default());
        // our caption keeps the system's frame drawing off
        policy(h, if caption::owned(h) { DWMNCRP_DISABLED as u32 } else { app_policy(h) });
        EnumChildWindows(h, Some(unfollow_each), 0);
    }
    leave_thread(w.thread);
    reframe(h);
}

/// `h` goes: nothing of it kept.
pub(crate) fn forget(h: HWND) {
    wait(h, false);
    ASKED.lock().unwrap_or_else(|e| e.into_inner()).retain(|a| a.hwnd != h as usize);
    if let Some(w) = remove(h) {
        unsafe { KillTimer(h, TIMER) };
        leave_thread(w.thread);
    }
}

fn remove(h: HWND) -> Option<Held> {
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    let w = held.iter().position(|w| w.hwnd == h as usize).map(|i| held.swap_remove(i))?;
    if held.is_empty() {
        *PIXELS.lock().unwrap_or_else(|e| e.into_inner()) = Vec::new();
    }
    Some(w)
}

fn policy(h: HWND, p: u32) {
    unsafe { DwmSetWindowAttribute(h, DWMWA_NCRENDERING_POLICY as u32, (&raw const p).cast(), 4) };
}

/// The client area laid again, the band added or taken away, and all of it painted.
fn reframe(h: HWND) {
    unsafe {
        SetWindowPos(h, null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        RedrawWindow(h, std::ptr::null(), null_mut(), RDW_FRAME | RDW_INVALIDATE | RDW_ALLCHILDREN);
    }
}

fn redraw(h: HWND) {
    unsafe { RedrawWindow(h, std::ptr::null(), null_mut(), RDW_FRAME | RDW_INVALIDATE | RDW_NOCHILDREN) };
}

/// The program of `h`, held or not, asked DWM for `f` of it.
fn ask(h: HWND, f: impl FnOnce(&mut Asked)) {
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    let at = match asked.iter().position(|a| a.hwnd == h as usize) {
        Some(at) => at,
        None => {
            asked.retain(|a| unsafe { IsWindow(a.hwnd as HWND) } != 0);
            asked.push(Asked { hwnd: h as usize, ..Asked::default() });
            asked.len() - 1
        }
    };
    f(&mut asked[at]);
}

/// The style looked at again for `h`, on its own thread.
fn restyle(h: HWND) {
    unsafe { PostMessageW(h, control_msg(), control::RESTYLE, 0) };
}

/// The program asked DWM for attribute `attr` of `h` as `v`: the frame drawing kept for when the band goes, refused
/// while it holds, a backdrop letting it go. True when refused.
pub(crate) fn asked(h: HWND, attr: u32, v: u32) -> bool {
    if attr == MICA_EFFECT {
        ask(h, |a| a.mica = v != 0);
    }
    if (attr == DWMWA_SYSTEMBACKDROP_TYPE as u32 && v > DWMSBT_NONE as u32 || attr == MICA_EFFECT && v != 0) && holds(h) {
        restyle(h);
    }
    if attr != DWMWA_NCRENDERING_POLICY as u32 {
        return false;
    }
    ask(h, |a| a.policy = Some(v));
    holds(h)
}

/// The program gave `h` accent `state` (`SetWindowCompositionAttribute`): a blur lets the band go.
pub(crate) fn asked_accent(h: HWND, state: u32) {
    ask(h, |a| a.accent = state >= ACCENT_BLUR);
    if state >= ACCENT_BLUR && holds(h) {
        restyle(h);
    }
}

/// `h` was there before the module: the margins its program asked DWM for are not known until it asks again, and
/// its frame drawing is read as it found it.
pub(crate) fn unseen(h: HWND) {
    let mut drawn = 1i32;
    let read = unsafe { DwmGetWindowAttribute(h, DWMWA_NCRENDERING_ENABLED as u32, (&raw mut drawn).cast(), 4) } >= 0;
    let captioned = unsafe { GetWindowLongPtrW(h, GWL_STYLE) } as u32 & WS_CAPTION == WS_CAPTION;
    ask(h, |a| {
        a.unseen = a.margins.is_none();
        if read && drawn == 0 && captioned && a.policy.is_none() {
            a.policy = Some(DWMNCRP_DISABLED as u32);
        }
    });
}

/// The program asked DWM to extend `h`'s frame by `m`: kept for when the band goes, refused while it holds, glass
/// letting it go. True when refused.
pub(crate) fn asked_margins(h: HWND, m: MARGINS) -> bool {
    let mut was = false;
    ask(h, |a| (a.margins, was) = (Some(m), std::mem::replace(&mut a.unseen, false)));
    let Some(band) = inset(h) else {
        // known at last: it may take a band now
        if was {
            restyle(h);
        }
        return false;
    };
    if glass(&m, band) {
        restyle(h);
    }
    true
}

fn follow_thread(thread: u32) {
    let mut threads = THREADS.lock().unwrap_or_else(|e| e.into_inner());
    if threads.iter().any(|t| t.0 == thread) {
        return;
    }
    let hook = unsafe { SetWindowsHookExW(WH_GETMESSAGE, Some(paints), crate::module(), thread) };
    if !hook.is_null() {
        threads.push((thread, hook as usize));
    }
}

fn leave_thread(thread: u32) {
    if HELD.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|w| w.thread == thread) {
        return;
    }
    THREADS.lock().unwrap_or_else(|e| e.into_inner()).retain(|&(t, hook)| {
        if t == thread {
            unsafe { UnhookWindowsHookEx(hook as HHOOK) };
        }
        t != thread
    });
}

/// A paint about to reach a window of a thread holding a band: a child of a held window is followed from it on.
unsafe extern "system" fn paints(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code >= 0 && wp == PM_REMOVE as usize {
            let m = &*(lp as *const MSG);
            if m.message == WM_PAINT {
                follow_child(m.hwnd);
            }
        }
        CallNextHookEx(null_mut(), code, wp, lp)
    }
}

/// Follows `c`'s paints when it is a child of a held window: once only, a subclass being set again in place.
fn follow_child(c: HWND) {
    unsafe {
        let root = GetAncestor(c, GA_ROOT);
        if !c.is_null() && !root.is_null() && root != c && holds(root) {
            SetWindowSubclass(c, Some(child), CHILD_ID, 0);
        }
    }
}

unsafe extern "system" fn follow_each(c: HWND, _: LPARAM) -> i32 {
    follow_child(c);
    TRUE
}

unsafe extern "system" fn unfollow_each(c: HWND, _: LPARAM) -> i32 {
    unsafe { RemoveWindowSubclass(c, Some(child), CHILD_ID) };
    TRUE
}

unsafe extern "system" fn child(c: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut r = RECT::default();
                let dirty = GetUpdateRect(c, &mut r, 0) != 0;
                let out = DefSubclassProc(c, msg, wp, lp);
                if dirty {
                    painted(GetAncestor(c, GA_ROOT), c, r);
                }
                out
            }
            WM_NCDESTROY => {
                RemoveWindowSubclass(c, Some(child), CHILD_ID);
                DefSubclassProc(c, msg, wp, lp)
            }
            _ => DefSubclassProc(c, msg, wp, lp),
        }
    }
}

fn brush() -> HBRUSH {
    let made = OPAQUE.load(Relaxed);
    if made != 0 {
        return made as HBRUSH;
    }
    #[repr(C)]
    struct Pattern {
        header: BITMAPINFOHEADER,
        px: [u32; 64],
    }
    let p = Pattern { header: header(8, 8), px: [0xFF00_0000; 64] };
    let b = unsafe { CreateDIBPatternBrushPt((&raw const p).cast(), DIB_RGB_COLORS) };
    match OPAQUE.compare_exchange(0, b as usize, Relaxed, Relaxed) {
        Ok(_) => b,
        Err(first) => {
            unsafe { DeleteObject(b) };
            first as HBRUSH
        }
    }
}

fn header(w: i32, h: i32) -> BITMAPINFOHEADER {
    BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..unsafe { std::mem::zeroed() } }
}

/// Alpha set to opaque over `rects` of `dc`, colours untouched.
fn or_alpha(dc: HDC, rects: impl IntoIterator<Item = RECT>) {
    let b = brush();
    if b.is_null() {
        return;
    }
    unsafe {
        let old = SelectObject(dc, b);
        for r in rects.into_iter().filter(|r| !empty(r)) {
            PatBlt(dc, r.left, r.top, r.right - r.left, r.bottom - r.top, ALPHA_OR);
        }
        SelectObject(dc, old);
    }
}

/// `r` of `h`, in window coordinates, made opaque, its children's pixels included.
fn opaque(h: HWND, r: RECT) {
    unsafe {
        let dc = GetDCEx(h, null_mut(), DCX_WINDOW | DCX_CACHE);
        if !dc.is_null() {
            or_alpha(dc, [r]);
            ReleaseDC(h, dc);
        }
    }
}

/// `from`, `root` or one of its children, painted `r` of its client area: made opaque where DWM reads alpha, the first
/// row of `root`'s client area at rest, all of it in a live resize.
fn painted(root: HWND, from: HWND, r: RECT) {
    let Some((classic, sheet)) = with(root, |w| (w.classic, w.sheet)) else { return };
    let mut p = [POINT { x: r.left, y: r.top }, POINT { x: r.right, y: r.bottom }];
    unsafe { MapWindowPoints(from, root, p.as_mut_ptr(), 2) };
    if !sheet && p[0].y >= 1 {
        return;
    }
    let f = frame(root, classic);
    let (x, y) = (f.client.left, f.client.top);
    let bottom = if sheet { p[1].y } else { p[1].y.min(1) };
    let r = RECT { left: p[0].x + x, top: p[0].y + y, right: p[1].x + x, bottom: bottom + y };
    if !empty(&r) {
        opaque(root, r);
    }
}

/// The frame inside `h`'s band made opaque: what the system or our caption painted there.
pub(crate) fn finish_on(h: HWND, dc: HDC) {
    if let Some(classic) = with(h, |w| w.classic) {
        or_alpha(dc, frame(h, classic).inner());
    }
}

/// `h`'s classic frame painted outside its messages, a scroll bar moved by its program: made opaque again.
pub(crate) fn finish(h: HWND) {
    let Some(classic) = with(h, |w| w.classic) else { return };
    let inner = frame(h, classic).inner();
    if inner.iter().all(empty) {
        return;
    }
    unsafe {
        let dc = GetWindowDC(h);
        if !dc.is_null() {
            or_alpha(dc, inner);
            ReleaseDC(h, dc);
        }
    }
}

/// The contour as it shows now on `h`.
fn look(s: &Style, g: &outer::Geometry, active: bool, since: Option<Instant>) -> outer::Look {
    let ms = since.filter(|_| active).map(|t| t.elapsed().as_secs_f32() * 1000.0);
    match ms.and_then(|ms| outer::share(&s.focus, ms)) {
        Some(u) => outer::focus(s.contour, g, &s.focus, s.border, s.border_inactive, u),
        None => outer::rest(s.contour, g, s.border, s.border_inactive, active),
    }
}

/// The band of `h`, `w` x `hh`, laid on its window DC `dc`.
fn lay(h: HWND, dc: HDC, w: i32, hh: i32) {
    let Some((classic, active, since)) = with(h, |held| (held.classic, held.active, held.since)) else { return };
    let s = style();
    let m = width(h, classic);
    let n = outer::len(w, hh, m);
    if n == 0 {
        return;
    }
    let g = outer::geometry(s.contour, unsafe { GetDpiForWindow(h) }, m);
    // another thread of the process painting its band meanwhile: this one paints in a buffer of its own
    let (mut shared, mut own) = (PIXELS.try_lock(), Vec::new());
    let px = match &mut shared {
        Ok(px) => &mut **px,
        Err(TryLockError::Poisoned(e)) => &mut **e.get_mut(),
        Err(TryLockError::WouldBlock) => &mut own,
    };
    if px.len() < n {
        px.resize(n, 0);
    }
    outer::paint(px, w, hh, s.contour, &g, &look(&s, &g, active, since));
    let (mu, side) = (m as usize, (hh - 2 * m) as usize);
    let (wide, sides) = px[..n].split_at(2 * w as usize * mu);
    blit(dc, 0, 0, w, m, wide);
    blit(dc, 0, hh - m, w, m, &wide[w as usize * mu..]);
    for (rows, x) in sides.chunks_exact(mu * side).zip([0, w - m]) {
        let (mut y, mut from) = (0, 0);
        while y < side {
            let row = &rows[y * mu..(y + 1) * mu];
            let end = (y + 1..side).find(|&e| rows[e * mu..(e + 1) * mu] != *row).unwrap_or(side);
            if end - y >= LONG {
                blit(dc, x, m + from as i32, m, (y - from) as i32, &rows[from * mu..]);
                stretch(dc, x, m + y as i32, (end - y) as i32, row);
                from = end;
            }
            y = end;
        }
        blit(dc, x, m + from as i32, m, (side - from) as i32, &rows[from * mu..]);
    }
}

/// `w` x `h` pixels of `px`, rows `w` long, laid at (`x`, `y`) of `dc`.
fn blit(dc: HDC, x: i32, y: i32, w: i32, h: i32, px: &[u32]) {
    if w > 0 && h > 0 {
        let bmi = BITMAPINFO { bmiHeader: header(w, h), ..unsafe { std::mem::zeroed() } };
        unsafe { SetDIBitsToDevice(dc, x, y, w as u32, h as u32, 0, 0, 0, h as u32, px.as_ptr().cast(), &bmi, DIB_RGB_COLORS) };
    }
}

/// `h` rows at (`x`, `y`) of `dc`, each as `row`: one row stretched, the cost of a narrow blit being by the row.
fn stretch(dc: HDC, x: i32, y: i32, h: i32, row: &[u32]) {
    let w = row.len() as i32;
    let bmi = BITMAPINFO { bmiHeader: header(w, 1), ..unsafe { std::mem::zeroed() } };
    unsafe { StretchDIBits(dc, x, y, w, h, 0, 0, w, 1, row.as_ptr().cast(), &bmi, DIB_RGB_COLORS, SRCCOPY) };
}

/// Paints `h`'s band on its window DC `dc`: nothing while maximized or minimized, its band off the screen.
pub(crate) fn paint_on(h: HWND, dc: HDC) {
    unsafe {
        if IsZoomed(h) != 0 || IsIconic(h) != 0 {
            return;
        }
        let mut wr = RECT::default();
        GetWindowRect(h, &mut wr);
        lay(h, dc, wr.right - wr.left, wr.bottom - wr.top);
    }
}

fn paint(h: HWND) {
    unsafe {
        let dc = GetWindowDC(h);
        if !dc.is_null() {
            paint_on(h, dc);
            ReleaseDC(h, dc);
        }
    }
}

/// A live resize about to shrink `h` to `cx` x `cy`: the band laid at that size and what falls outside it cleared, then
/// one composition waited for. DWM shows the old pixels cut to the new size for a frame before the window paints
/// again; they already look like the new size, the cleared part see-through as all of the window is meanwhile.
fn ahead(h: HWND, cx: i32, cy: i32) {
    unsafe {
        let mut wr = RECT::default();
        GetWindowRect(h, &mut wr);
        let (w, hh) = (wr.right - wr.left, wr.bottom - wr.top);
        let Some((nw, nh)) = outer::ahead(w, hh, (cx, cy)) else { return };
        if IsZoomed(h) != 0 {
            return;
        }
        let dc = GetWindowDC(h);
        if dc.is_null() {
            return;
        }
        lay(h, dc, nw, nh);
        PatBlt(dc, nw, 0, w - nw, hh, BLACKNESS);
        PatBlt(dc, 0, nh, nw, hh - nh, BLACKNESS);
        ReleaseDC(h, dc);
        DwmFlush();
    }
}

/// All of `h` keeps its alpha in a live resize, from what it painted made opaque, or its frame alone again.
fn sheet(h: HWND, on: bool) {
    let Some((was, classic)) = with(h, |w| (std::mem::replace(&mut w.sheet, on), w.classic)) else { return };
    if was == on {
        return;
    }
    unsafe {
        if on {
            EnumChildWindows(h, Some(follow_each), 0);
            let f = frame(h, classic);
            opaque(h, RECT { left: f.m, top: f.m, right: f.w - f.m, bottom: f.h - f.m });
        }
    }
    hold_frame(h, on);
}

/// `h` comes in front or leaves it: the focus plays, or the band goes back to rest.
pub(crate) fn activate(h: HWND, active: bool) {
    let changed = with(h, |w| {
        if !active {
            w.since = None;
        }
        std::mem::replace(&mut w.active, active) != active
    });
    match changed {
        Some(true) if active => play(h),
        Some(true) => {
            unsafe { KillTimer(h, TIMER) };
            paint(h);
        }
        _ => {}
    }
}

/// The focus on `h` from its start.
pub(crate) fn play(h: HWND) {
    let plays = outer::share(&style().focus, 0.0).is_some();
    if with(h, |w| w.since = plays.then(Instant::now)).is_some() && plays {
        unsafe { SetTimer(h, TIMER, FRAME_MS, None) };
    }
    paint(h);
}

/// A timer of `h`'s: true when it was the focus's.
pub(crate) fn tick(h: HWND, id: usize) -> bool {
    if id != TIMER {
        return false;
    }
    let s = style();
    let playing = with(h, |w| {
        let on = w.active && w.since.is_some_and(|t| outer::share(&s.focus, t.elapsed().as_secs_f32() * 1000.0).is_some());
        if !on {
            w.since = None;
        }
        on
    });
    if playing != Some(true) {
        unsafe { KillTimer(h, TIMER) };
    }
    paint(h);
    true
}

/// The system painted a classic caption button at `h`'s top: the band painted again, the app's top repainted.
fn scrub(h: HWND) {
    paint(h);
    unsafe { RedrawWindow(h, &top(h), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN) };
}

/// The top of `h`'s client area where the system paints a classic caption, in client coordinates.
fn top(h: HWND) -> RECT {
    unsafe {
        let dpi = GetDpiForWindow(h);
        let tall = GetSystemMetricsForDpi(SM_CYCAPTION, dpi) + GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
        let mut c = RECT::default();
        GetClientRect(h, &mut c);
        c.bottom = c.bottom.min(tall);
        c
    }
}

fn square(h: HWND) {
    if let Some(ours) = with(h, |w| w.region)
        && caption::squared(h, ours)
    {
        with(h, |w| w.region = true);
    }
}

/// A region handed to a program's `WM_NCPAINT` deleted, unless it took it: `GetDCEx` with `DCX_INTERSECTRGN` deletes
/// it with the DC.
pub(crate) fn drop_region(r: HRGN) {
    unsafe {
        if GetObjectType(r) == OBJ_REGION as u32 {
            DeleteObject(r);
        }
    }
}

/// Whether `h`'s program keeps its size fixed, its smallest and largest the same.
fn fixed(h: HWND) -> bool {
    unsafe {
        let at = |x, y| POINT { x: GetSystemMetrics(x), y: GetSystemMetrics(y) };
        let edge = -(GetSystemMetrics(SM_CXSIZEFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER));
        // filled as the system fills it before asking
        let mut mm = MINMAXINFO {
            ptReserved: POINT { x: 0, y: 0 },
            ptMaxSize: at(SM_CXMAXIMIZED, SM_CYMAXIMIZED),
            ptMaxPosition: POINT { x: edge, y: edge },
            ptMinTrackSize: at(SM_CXMINTRACK, SM_CYMINTRACK),
            ptMaxTrackSize: at(SM_CXMAXTRACK, SM_CYMAXTRACK),
        };
        SendMessageW(h, WM_GETMINMAXINFO, 0, (&raw mut mm) as LPARAM);
        mm.ptMinTrackSize.x == mm.ptMaxTrackSize.x && mm.ptMinTrackSize.y == mm.ptMaxTrackSize.y
    }
}

/// The resize handle at screen point `lp` of `h`, in its band: `None` elsewhere or when it does not resize.
fn grip(h: HWND, classic: bool, lp: LPARAM) -> Option<u32> {
    unsafe {
        if IsZoomed(h) != 0 || GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_THICKFRAME == 0 {
            return None;
        }
        let mut wr = RECT::default();
        GetWindowRect(h, &mut wr);
        let (x, y) = (lp as i16 as i32 - wr.left, (lp >> 16) as i16 as i32 - wr.top);
        Some(match outer::grip(x, y, wr.right - wr.left, wr.bottom - wr.top, width(h, classic))? {
            (-1, -1) => HTTOPLEFT,
            (0, -1) => HTTOP,
            (1, -1) => HTTOPRIGHT,
            (-1, 0) => HTLEFT,
            (1, 0) => HTRIGHT,
            (-1, 1) => HTBOTTOMLEFT,
            (0, 1) => HTBOTTOM,
            _ => HTBOTTOMRIGHT,
        })
    }
}

/// Message `msg` of `h`, `next` passing it on with its parameters: what a held window answers. A window waiting for
/// its contour takes it once restored.
pub(crate) fn message(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, next: impl FnOnce(WPARAM, LPARAM) -> LRESULT) -> LRESULT {
    if !WATCHED.contains(&msg) {
        return next(wp, lp);
    }
    let Some((classic, sheeted)) = with(h, |w| (w.classic, w.sheet)) else {
        let out = next(wp, lp);
        if msg == WM_WINDOWPOSCHANGED && unsafe { IsWindowVisible(h) != 0 && IsIconic(h) == 0 } && PENDING.lock().unwrap_or_else(|e| e.into_inner()).contains(&(h as usize)) {
            wait(h, false);
            restyle(h);
        }
        return out;
    };
    unsafe {
        match msg {
            WM_NCCALCSIZE if !classic => {
                // the band at least on each side: the top one added where the client area reaches the window's top
                let r = lp as *mut RECT;
                let win = *r;
                let out = next(wp, lp);
                if IsZoomed(h) == 0 && IsIconic(h) == 0 {
                    let (m, c) = (width(h, false), &mut *r);
                    (c.left, c.top) = (c.left.max(win.left + m), c.top.max(win.top + m));
                    (c.right, c.bottom) = (c.right.min(win.right - m).max(c.left), c.bottom.min(win.bottom - m).max(c.top));
                }
                out
            }
            WM_NCPAINT if !classic => {
                // the system paints what the app keeps of its frame inside the band, scroll bars for one
                let f = frame(h, false);
                let out = if f.inner().iter().all(empty) {
                    0
                } else {
                    let mut wr = RECT::default();
                    GetWindowRect(h, &mut wr);
                    let rest = CreateRectRgn(wr.left + f.m, wr.top + f.m, wr.right - f.m, wr.bottom - f.m);
                    if wp > 1 {
                        CombineRgn(rest, rest, wp as HRGN, RGN_AND);
                    }
                    let out = next(rest as WPARAM, lp);
                    drop_region(rest);
                    finish(h);
                    out
                };
                paint(h);
                square(h);
                out
            }
            // -1: the system does not paint its caption for the change
            WM_NCACTIVATE if !classic => {
                let out = next(wp, -1);
                activate(h, wp != 0);
                out
            }
            WM_PAINT => {
                let mut r = RECT::default();
                let dirty = GetUpdateRect(h, &mut r, 0) != 0;
                let out = next(wp, lp);
                if dirty {
                    painted(h, h, r);
                }
                out
            }
            // the live resize runs within: all of the window keeps its alpha until it ends
            WM_SYSCOMMAND if wp & 0xFFF0 == SC_SIZE as usize && IsZoomed(h) == 0 => {
                sheet(h, true);
                let out = next(wp, lp);
                sheet(h, false);
                out
            }
            WM_WINDOWPOSCHANGING => {
                let out = next(wp, lp);
                let p = &*(lp as *const WINDOWPOS);
                if sheeted && p.flags & SWP_NOSIZE == 0 {
                    ahead(h, p.cx, p.cy);
                }
                out
            }
            // the system paints its classic caption for the change, over the app's top: not while the window does not
            // redraw
            WM_SETTEXT | WM_SETICON if !classic && IsWindowVisible(h) != 0 => {
                DefWindowProcW(h, WM_SETREDRAW, 0, 0);
                let out = next(wp, lp);
                // drawing turned back on only if the program did not meanwhile; what it invalidated was dropped
                if GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_VISIBLE == 0 {
                    DefWindowProcW(h, WM_SETREDRAW, 1, 0);
                }
                RedrawWindow(h, &top(h), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
                out
            }
            // a program refuses a resize by its own answer inside its window, never in the band it does not know: its
            // answer there is taken but for a window whose size is fixed
            WM_NCHITTEST => {
                let hit = next(wp, lp);
                let take = match hit as u32 {
                    HTNOWHERE => grip(h, classic, lp),
                    HTCLIENT | HTCAPTION => grip(h, classic, lp).filter(|_| !fixed(h)),
                    _ => None,
                };
                take.map_or(hit, |g| g as LRESULT)
            }
            // a program reaching DWM other than through its imports extends its frame on such changes
            WM_WINDOWPOSCHANGED | WM_DWMCOMPOSITIONCHANGED | WM_DPICHANGED => {
                let out = next(wp, lp);
                let resized = || (*(lp as *const WINDOWPOS)).flags & (SWP_NOSIZE | SWP_FRAMECHANGED) != SWP_NOSIZE;
                if msg != WM_WINDOWPOSCHANGED {
                    hold_frame(h, sheeted);
                } else if resized() {
                    extend(h, sheeted);
                    if !classic {
                        square(h);
                    }
                }
                if msg == WM_DPICHANGED {
                    reframe(h);
                }
                out
            }
            WM_NCMOUSEMOVE | WM_NCMOUSELEAVE | WM_NCLBUTTONDOWN | WM_NCLBUTTONUP | WM_NCLBUTTONDBLCLK => {
                let hit = if msg == WM_NCMOUSELEAVE { HTNOWHERE } else { wp as u32 };
                let was = with(h, |w| std::mem::replace(&mut w.hot, hit)).unwrap_or(HTNOWHERE);
                let out = next(wp, lp);
                let over = |set: &[u32]| set.contains(&hit) || set.contains(&was);
                if classic && over(&DRAWN) {
                    finish(h);
                } else if !classic && over(&BUTTONS) && (hit != was || msg != WM_NCMOUSEMOVE) {
                    scrub(h);
                }
                out
            }
            WM_MENUSELECT | WM_EXITMENULOOP | WM_HSCROLL | WM_VSCROLL => {
                let out = next(wp, lp);
                finish(h);
                out
            }
            _ => next(wp, lp),
        }
    }
}
