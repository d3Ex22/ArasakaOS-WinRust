//! The caption buttons the Windows App SDK draws for an app (`Microsoft.UI.Windowing`), in the theme's family. The
//! framework keeps them: it lays them out, follows the pointer, answers snap layouts and paints each button into its
//! own composition surface with two GDI calls, a one-pixel fill stretched over the cell, then the symbol blended on it.
//! Its library's imports of these two calls are pointed here, and the app's title bar is given fill colours of ours,
//! one per state, so a fill tells which state the framework paints: in its place goes our picture of that button in
//! that state, with its true alpha over the app's bar. What the app sets for these colours is kept for it and given
//! back. A symbol we do not recognise gives the bar back to the app. Nothing runs at rest; while a button fades, the
//! framework is asked to paint again, frame by frame.
use crate::{
    atlas::{self, FRAME_MS, Fade},
    control_msg, hook, style,
};
use arasaka_winfx::{
    buttons::{self, APP_CELL, DARK, LIGHT, SCALES},
    control, flag, wide,
};
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr::null_mut,
    sync::{
        Mutex,
        atomic::{AtomicPtr, AtomicUsize, Ordering::Relaxed},
    },
};
use windows_sys::{
    Win32::{
        Foundation::{E_FAIL, E_NOINTERFACE, HMODULE, HWND, LPARAM, LRESULT, S_OK, TRUE, WPARAM},
        Graphics::Gdi::{BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, DIB_RGB_COLORS, DIBSECTION, GdiFlush, GetCurrentObject, GetObjectW, HDC, OBJ_BITMAP, SRCCOPY},
        System::{
            LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW, GetModuleHandleW, GetProcAddress},
            SystemInformation::GetTickCount64,
            Threading::GetCurrentThreadId,
        },
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{CallWindowProcW, EnumChildWindows, GA_ROOT, GCLP_WNDPROC, GWLP_WNDPROC, GetAncestor, GetClassNameW, GetWindowThreadProcessId, IsWindow, KillTimer, PostMessageW, SetTimer, SetWindowLongPtrW, WM_NCDESTROY, WM_TIMER, WNDPROC},
        },
    },
    core::{BOOL, GUID, HRESULT},
};
#[cfg(target_pointer_width = "64")]
use windows_sys::Win32::UI::WindowsAndMessaging::GetClassLongPtrW as class_long;
#[cfg(target_pointer_width = "32")]
use windows_sys::Win32::UI::WindowsAndMessaging::GetClassLongW as class_long;

/// The window class of the framework's caption buttons.
const CLASS: &str = "ReunionWindowingCaptionControls";
const SUBCLASS_ID: usize = 0xA7A5_0F10;
const TIMER_ID: usize = 0xA7A5_0F11;
/// How long a fade waits for the framework to paint before it stops asking: a hidden bar is never painted.
const STALL_MS: u64 = 250;
const APP_WINDOW: &str = "Microsoft.UI.Windowing.AppWindow";
const IID_APP_WINDOW_STATICS: GUID = GUID::from_u128(0x3c315c24_d540_5d72_b518_b226b83627cb);
const IID_UNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
const IID_INSPECTABLE: GUID = GUID::from_u128(0xaf86e2e0_b12d_4c6a_9c5a_d7aa65101e90);
/// `IReference<Windows.UI.Color>`.
const IID_COLOR: GUID = GUID::from_u128(0xab8e5d11_b0c1_5a21_95ae_f16bf3a37624);
/// `IAppWindowStatics::GetFromWindowId`, `IAppWindow::get_TitleBar`.
const FROM_WINDOW: usize = 9;
const TITLE_BAR: usize = 16;
/// `IAppWindowTitleBar`'s button backgrounds at rest, under the pointer, pressed, in an inactive window: their getters,
/// their setters; `ResetToDefault`.
const GETS: [usize; 4] = [8, 12, 20, 16];
const PUTS: [usize; 4] = [9, 13, 21, 17];
const RESET: usize = 37;
/// `IAppWindowTitleBar`'s button foreground, get and set; `IReference::get_Value`.
const FOREGROUND: usize = 10;
const PUT_FOREGROUND: usize = 11;
const VALUE: usize = 6;
const INACTIVE: usize = 3;
/// The states of those four.
const STATES: [usize; 4] = [buttons::REST, buttons::HOT, buttons::DOWN, buttons::INACTIVE];
/// The fills that tell them, as stretched (0xAARRGGBB), then a second inactive one, which makes the framework paint
/// again. No app picks these.
const FILLS: [u32; 5] = [0xFF01_A57A, 0xFF01_A57B, 0xFF01_A57C, 0xFF01_A57D, 0xFF01_A57E];

type Stretch = unsafe extern "system" fn(HDC, i32, i32, i32, i32, i32, i32, i32, i32, *const c_void, *const BITMAPINFO, u32, u32) -> i32;
type Blend = unsafe extern "system" fn(HDC, i32, i32, i32, i32, HDC, i32, i32, i32, i32, BLENDFUNCTION) -> BOOL;
type Get = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
type Put = unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT;
type Reset = unsafe extern "system" fn(*mut c_void) -> HRESULT;
type Reference = unsafe extern "system" fn(*const u16, u32, *mut [usize; 6], *mut *mut c_void) -> HRESULT;
type Factory = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;

static STRETCH: AtomicUsize = AtomicUsize::new(0);
static BLEND: AtomicUsize = AtomicUsize::new(0);
static STATICS: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
/// The libraries whose imports point here.
static PATCHED: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// A title bar's table of functions, as it was.
#[derive(Clone, Copy)]
struct Table {
    vt: usize,
    gets: [usize; 4],
    puts: [usize; 4],
    reset: usize,
    ink: usize,
    /// Every entry of ours was written.
    whole: bool,
}

/// Title bars' tables of functions, as they were.
static TABLES: Mutex<Vec<Table>> = Mutex::new(Vec::new());
static BARS: Mutex<Vec<Bar>> = Mutex::new(Vec::new());
/// App windows whose procedure goes through ours, and the one before.
static TOPS: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

/// An app window's caption buttons.
struct Bar {
    top: usize,
    controls: usize,
    /// Its `IAppWindowTitleBar` while we hold it, and the colours the app set meanwhile, both referenced.
    title: usize,
    saved: [usize; 4],
    owned: bool,
    /// The second inactive fill is in force.
    again: bool,
    /// Whether the ink the app set for its symbols is light.
    ink: Option<bool>,
    /// Whether the app's symbols are light, as the framework drew them with the app's colours.
    tone: Option<bool>,
    fades: [Fade; 3],
    moving: [bool; 3],
    /// When our pictures were last painted, in ms.
    painted: u64,
    /// It draws something we do not know: it stays the app's.
    refused: bool,
}

fn bars() -> std::sync::MutexGuard<'static, Vec<Bar>> {
    BARS.lock().unwrap_or_else(|e| e.into_inner())
}

/// A one-pixel fill the framework stretched over a cell: the symbol blended next on that DC is that cell's. `state` is
/// the button's when the fill is ours, `None` when it is the app's colour.
#[derive(Clone, Copy)]
struct Fill {
    dc: usize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    state: Option<usize>,
}

thread_local! {
    /// The app window whose messages this thread handles: the buttons painted meanwhile are its own.
    static AT: Cell<usize> = const { Cell::new(0) };
    static PENDING: Cell<Option<Fill>> = const { Cell::new(None) };
    static PIXELS: RefCell<(Vec<u32>, Vec<u32>)> = const { RefCell::new((Vec::new(), Vec::new())) };
}

/// While it lives, the buttons painted on this thread are `top`'s.
struct Painting(usize);

impl Painting {
    fn of(top: HWND) -> Self {
        Self(AT.replace(top as usize))
    }
}

impl Drop for Painting {
    fn drop(&mut self) {
        AT.set(self.0);
    }
}

// A colour handed to the framework, as `IReference<Color>`: a static object, never freed.
#[repr(C)]
struct ColorVt {
    query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    iids: unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut GUID) -> HRESULT,
    class_name: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
    trust: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT,
    value: unsafe extern "system" fn(*mut c_void, *mut [u8; 4]) -> HRESULT,
}

#[repr(C)]
struct Colour {
    vt: &'static ColorVt,
    /// A, R, G, B.
    argb: [u8; 4],
}

unsafe extern "system" fn colour_query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let id = unsafe { *iid };
    let ok = [IID_UNKNOWN, IID_INSPECTABLE, IID_COLOR].iter().any(|g| g.data1 == id.data1 && g.data2 == id.data2 && g.data3 == id.data3 && g.data4 == id.data4);
    unsafe { *out = if ok { this } else { null_mut() } };
    if ok { S_OK } else { E_NOINTERFACE }
}

unsafe extern "system" fn colour_count(_: *mut c_void) -> u32 {
    1
}

unsafe extern "system" fn colour_iids(_: *mut c_void, n: *mut u32, iids: *mut *mut GUID) -> HRESULT {
    unsafe { (*n, *iids) = (0, null_mut()) };
    S_OK
}

unsafe extern "system" fn colour_name(_: *mut c_void, name: *mut *mut c_void) -> HRESULT {
    unsafe { *name = null_mut() };
    S_OK
}

unsafe extern "system" fn colour_trust(_: *mut c_void, t: *mut i32) -> HRESULT {
    unsafe { *t = 0 };
    S_OK
}

unsafe extern "system" fn colour_value(this: *mut c_void, out: *mut [u8; 4]) -> HRESULT {
    unsafe { *out = (*this.cast::<Colour>()).argb };
    S_OK
}

static COLOR_VT: ColorVt = ColorVt { query: colour_query, add_ref: colour_count, release: colour_count, iids: colour_iids, class_name: colour_name, trust: colour_trust, value: colour_value };

const fn colour(v: u32) -> Colour {
    Colour { vt: &COLOR_VT, argb: [(v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8] }
}

static COLOURS: [Colour; 5] = [colour(FILLS[0]), colour(FILLS[1]), colour(FILLS[2]), colour(FILLS[3]), colour(FILLS[4])];

unsafe fn vfn(obj: *mut c_void, i: usize) -> usize {
    unsafe { *(*obj.cast::<*const usize>()).add(i) }
}

unsafe fn add_ref(obj: usize) {
    if obj != 0 {
        unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(usize) -> u32>(vfn(obj as *mut c_void, 1))(obj) };
    }
}

unsafe fn release(obj: usize) {
    if obj != 0 {
        unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(usize) -> u32>(vfn(obj as *mut c_void, 2))(obj) };
    }
}

/// Whether `h` is the framework's caption buttons.
pub(crate) fn controls(h: HWND) -> bool {
    let mut buf = [0u16; 40];
    let n = unsafe { GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32) }.max(0) as usize;
    buf[..n].iter().copied().eq(CLASS.encode_utf16())
}

/// The framework made caption buttons `h`: they are an app window's, ours once the style asks.
pub(crate) fn found(h: HWND) {
    let top = unsafe { GetAncestor(h, GA_ROOT) };
    {
        let mut all = bars();
        if top.is_null() || all.iter().any(|b| b.controls == h as usize) {
            return;
        }
        // buttons of windows the module does not hold are never told they are gone
        all.retain(|b| b.owned || unsafe { IsWindow(b.controls as HWND) } != 0);
        all.push(Bar { top: top as usize, controls: h as usize, title: 0, saved: [0; 4], owned: false, again: false, ink: None, tone: None, fades: [Fade::default(); 3], moving: [false; 3], painted: 0, refused: false });
    }
    if style().has(flag::BUTTONS) {
        // the framework's first paints, in the app's colours, tell its tone
        unsafe { patch(h) };
        unsafe { PostMessageW(top, control_msg(), control::RESTYLE, 0) };
    }
}

/// An app window taken after its buttons were made: they are found.
pub(crate) fn adopt(top: HWND) {
    unsafe extern "system" fn each(h: HWND, _: LPARAM) -> BOOL {
        if controls(h) {
            found(h);
        }
        TRUE
    }
    unsafe { EnumChildWindows(top, Some(each), 0) };
}

/// The buttons of app window `top` take the style, on its own thread: ours when it asks for them and the pictures
/// are drawn, the app's otherwise.
pub(crate) fn own(top: HWND) {
    let want = style().has(flag::BUTTONS) && atlas::pictures().is_some_and(|p| p.has(DARK) && p.has(LIGHT));
    let mine: Vec<(usize, bool, bool)> = bars().iter().filter(|b| b.top == top as usize).map(|b| (b.controls, b.owned, b.refused)).collect();
    for (controls, owned, refused) in mine {
        match (want && !refused, owned) {
            (true, false) => unsafe { take(top, controls as HWND) },
            (false, true) => unsafe { give_back_one(controls as HWND) },
            (true, true) => again(top),
            _ => {}
        }
    }
}

/// Every button of `top` back to the app.
pub(crate) fn give_back(top: HWND) {
    let mine: Vec<usize> = bars().iter().filter(|b| b.top == top as usize && b.owned).map(|b| b.controls).collect();
    for controls in mine {
        unsafe { give_back_one(controls as HWND) };
    }
}

/// App window `top` is gone: nothing of its buttons kept, nor of its procedure, which its framework may have put back
/// in place of ours.
pub(crate) fn forget(top: HWND) {
    TOPS.lock().unwrap_or_else(|e| e.into_inner()).retain(|t| t.0 != top as usize);
    let gone: Vec<Bar> = {
        let mut all = bars();
        let (gone, kept) = std::mem::take(&mut *all).into_iter().partition(|b| b.top == top as usize || b.controls == top as usize);
        *all = kept;
        gone
    };
    for b in gone {
        unsafe {
            if b.owned {
                RemoveWindowSubclass(b.controls as HWND, Some(controls_proc), SUBCLASS_ID);
            }
            b.saved.into_iter().for_each(|c| release(c));
            release(b.title);
        }
    }
}

fn reals() -> bool {
    if STRETCH.load(Relaxed) == 0 {
        unsafe {
            let gdi = GetModuleHandleW(wide("gdi32.dll").as_ptr());
            let (Some(s), Some(b)) = (GetProcAddress(gdi, c"StretchDIBits".as_ptr().cast()), GetProcAddress(gdi, c"GdiAlphaBlend".as_ptr().cast())) else { return false };
            BLEND.store(b as usize, Relaxed);
            STRETCH.store(s as usize, Relaxed);
        }
    }
    true
}

/// Points the imports of the library whose window class `h` is here: false when it does not import both calls. The
/// library stays loaded for good: its title bars' tables and its imports point here.
unsafe fn patch(h: HWND) -> bool {
    let mut m: HMODULE = null_mut();
    let proc = unsafe { class_long(h, GCLP_WNDPROC) } as usize;
    if !reals() || unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN, proc as *const u16, &mut m) } == 0 {
        return false;
    }
    if PATCHED.lock().unwrap_or_else(|e| e.into_inner()).contains(&(m as usize)) {
        return true;
    }
    let ok = hook::patch(m, &[("StretchDIBits", stretch as *const () as usize, &[STRETCH.load(Relaxed)]), ("GdiAlphaBlend", blend as *const () as usize, &[BLEND.load(Relaxed)])]).iter().all(|&n| n > 0);
    if ok {
        let mut done = PATCHED.lock().unwrap_or_else(|e| e.into_inner());
        if !done.contains(&(m as usize)) {
            done.push(m as usize);
        }
    }
    ok
}

/// The app window `top`'s title bar, referenced.
unsafe fn title_bar(top: HWND) -> usize {
    unsafe {
        let mut statics = STATICS.load(Relaxed);
        if statics.is_null() {
            // the app runs WinRT already: its runtime is loaded
            let combase = GetModuleHandleW(wide("combase.dll").as_ptr());
            let (Some(reference), Some(factory)) = (GetProcAddress(combase, c"WindowsCreateStringReference".as_ptr().cast()), GetProcAddress(combase, c"RoGetActivationFactory".as_ptr().cast())) else { return 0 };
            let (reference, factory): (Reference, Factory) = (std::mem::transmute(reference), std::mem::transmute(factory));
            let name = wide(APP_WINDOW);
            let mut header = [0usize; 6];
            let mut hs = null_mut();
            if reference(name.as_ptr(), (name.len() - 1) as u32, &mut header, &mut hs) < 0 || factory(hs, &IID_APP_WINDOW_STATICS, &mut statics) < 0 || statics.is_null() {
                return 0;
            }
            STATICS.store(statics, Relaxed);
        }
        let from: unsafe extern "system" fn(*mut c_void, u64, *mut *mut c_void) -> HRESULT = std::mem::transmute(vfn(statics, FROM_WINDOW));
        let mut app = null_mut();
        if from(statics, top as u64, &mut app) < 0 || app.is_null() {
            return 0;
        }
        let get: Get = std::mem::transmute(vfn(app, TITLE_BAR));
        let mut bar = null_mut();
        let ok = get(app, &mut bar) >= 0;
        release(app as usize);
        if ok { bar as usize } else { 0 }
    }
}

/// The table `title` had before ours.
fn table(title: usize) -> Option<Table> {
    let vt = unsafe { *(title as *const usize) };
    TABLES.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|t| t.vt == vt).copied()
}

/// The title bar's colour setters and reset point here; the app's calls are kept for it while we hold its bar. False
/// when one could not be pointed here.
unsafe fn hook_table(title: usize) -> bool {
    let vt = unsafe { *(title as *const usize) } as *mut usize;
    let mut tables = TABLES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = tables.iter().find(|t| t.vt == vt as usize) {
        return t.whole;
    }
    let at = |i: usize| unsafe { *vt.add(i) };
    tables.push(Table { vt: vt as usize, gets: GETS.map(at), puts: PUTS.map(at), reset: at(RESET), ink: at(PUT_FOREGROUND), whole: false });
    let ours: [(usize, usize); 10] = [
        (GETS[0], get::<0> as *const () as usize),
        (GETS[1], get::<1> as *const () as usize),
        (GETS[2], get::<2> as *const () as usize),
        (GETS[3], get::<3> as *const () as usize),
        (PUTS[0], put::<0> as *const () as usize),
        (PUTS[1], put::<1> as *const () as usize),
        (PUTS[2], put::<2> as *const () as usize),
        (PUTS[3], put::<3> as *const () as usize),
        (RESET, reset as *const () as usize),
        (PUT_FOREGROUND, put_ink as *const () as usize),
    ];
    let whole = ours.into_iter().fold(true, |all, (i, f)| unsafe { hook::write(vt.add(i), f) } && all);
    if let Some(t) = tables.last_mut() {
        t.whole = whole;
    }
    whole
}

/// The colour `I` the app set for its held bar `title`: `None` when we do not hold it.
fn kept(title: usize, i: usize) -> Option<usize> {
    bars().iter().find(|b| b.owned && b.title == title).map(|b| b.saved[i])
}

unsafe extern "system" fn get<const I: usize>(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    if let Some(c) = kept(this as usize, I) {
        unsafe {
            add_ref(c);
            *out = c as *mut c_void;
        }
        return S_OK;
    }
    match table(this as usize) {
        Some(t) => unsafe { std::mem::transmute::<usize, Get>(t.gets[I])(this, out) },
        None => E_FAIL,
    }
}

unsafe extern "system" fn put<const I: usize>(this: *mut c_void, v: *mut c_void) -> HRESULT {
    unsafe { add_ref(v as usize) };
    let old = bars().iter_mut().find(|b| b.owned && b.title == this as usize).map(|b| std::mem::replace(&mut b.saved[I], v as usize));
    unsafe {
        match old {
            Some(old) => {
                release(old);
                S_OK
            }
            None => {
                release(v as usize);
                match table(this as usize) {
                    Some(t) => std::mem::transmute::<usize, Put>(t.puts[I])(this, v),
                    None => E_FAIL,
                }
            }
        }
    }
}

unsafe extern "system" fn reset(this: *mut c_void) -> HRESULT {
    let Some(t) = table(this as usize) else { return E_FAIL };
    let r = unsafe { std::mem::transmute::<usize, Reset>(t.reset)(this) };
    let saved = bars().iter_mut().find(|b| b.owned && b.title == this as usize).map(|b| {
        b.ink = None;
        std::mem::take(&mut b.saved)
    });
    if let Some(saved) = saved {
        unsafe {
            saved.into_iter().for_each(|c| release(c));
            tint(this as usize, t.puts);
        }
    }
    r
}

/// The app sets the ink of its symbols: the tone of its bar, known before the framework paints with it.
unsafe extern "system" fn put_ink(this: *mut c_void, v: *mut c_void) -> HRESULT {
    let Some(t) = table(this as usize) else { return E_FAIL };
    let ink = unsafe { tone_of(v) };
    for b in bars().iter_mut().filter(|b| b.title == this as usize) {
        b.ink = ink;
    }
    unsafe { std::mem::transmute::<usize, Put>(t.ink)(this, v) }
}

/// Our fills on `title`, through its setters `puts`.
unsafe fn tint(title: usize, puts: [usize; 4]) {
    for (i, put) in puts.into_iter().enumerate() {
        unsafe { std::mem::transmute::<usize, Put>(put)(title as *mut c_void, (&raw const COLOURS[i]).cast_mut().cast()) };
    }
}

unsafe fn take(top: HWND, controls: HWND) {
    unsafe {
        if IsWindow(controls) == 0 || GetWindowThreadProcessId(controls, null_mut()) != GetCurrentThreadId() {
            return;
        }
        let refused = || {
            if let Some(b) = bars().iter_mut().find(|b| b.controls == controls as usize) {
                b.refused = true;
            }
        };
        if !patch(controls) {
            return refused();
        }
        // only once the framework was seen painting through our hooks: then each of its paints is ours to replace
        if bars().iter().find(|b| b.controls == controls as usize).is_none_or(|b| b.tone.is_none()) {
            return;
        }
        let title = title_bar(top);
        if title == 0 {
            return refused();
        }
        if !hook_table(title) {
            refused();
            return release(title);
        }
        let Some(Table { gets, puts, .. }) = table(title) else { return release(title) };
        let ink = ink_of(title);
        let mut saved = [0usize; 4];
        for (i, get) in gets.into_iter().enumerate() {
            let mut c = null_mut();
            if std::mem::transmute::<usize, Get>(get)(title as *mut c_void, &mut c) >= 0 {
                saved[i] = c as usize;
            }
        }
        match bars().iter_mut().find(|b| b.controls == controls as usize) {
            Some(b) => (b.title, b.saved, b.owned, b.fades, b.ink) = (title, saved, true, [Fade::default(); 3], ink),
            None => {
                saved.into_iter().for_each(|c| release(c));
                return release(title);
            }
        }
        SetWindowSubclass(controls, Some(controls_proc), SUBCLASS_ID, top as usize);
        follow(top);
        let _at = Painting::of(top);
        tint(title, puts);
    }
}

unsafe fn give_back_one(controls: HWND) {
    let Some((title, saved)) = bars().iter_mut().find(|b| b.controls == controls as usize && b.owned).map(|b| {
        b.owned = false;
        (std::mem::take(&mut b.title), std::mem::take(&mut b.saved))
    }) else {
        return;
    };
    unsafe {
        KillTimer(controls, TIMER_ID);
        RemoveWindowSubclass(controls, Some(controls_proc), SUBCLASS_ID);
        if let Some(t) = table(title) {
            for (put, c) in t.puts.into_iter().zip(saved) {
                std::mem::transmute::<usize, Put>(put)(title as *mut c_void, c as *mut c_void);
            }
        }
        saved.into_iter().for_each(|c| release(c));
        release(title);
    }
}

/// `top`'s buttons paint again: the second inactive fill swaps with the first.
fn again(top: HWND) {
    let Some((title, again)) = bars().iter_mut().find(|b| b.top == top as usize && b.owned).map(|b| {
        b.again = !b.again;
        (b.title, b.again)
    }) else {
        return;
    };
    if let Some(t) = table(title) {
        let _at = Painting::of(top);
        let c = &COLOURS[if again { FILLS.len() - 1 } else { INACTIVE }];
        unsafe { std::mem::transmute::<usize, Put>(t.puts[INACTIVE])(title as *mut c_void, (&raw const *c).cast_mut().cast()) };
    }
}

/// `top`'s messages tell whose buttons are painted. The framework handles the pointer in a window procedure it put in
/// place of the window's, ahead of any subclass: ours goes ahead of it, and stays until the window is gone.
unsafe fn follow(top: HWND) {
    let mut tops = TOPS.lock().unwrap_or_else(|e| e.into_inner());
    if tops.iter().any(|t| t.0 == top as usize) {
        return;
    }
    let prev = unsafe { SetWindowLongPtrW(top, GWLP_WNDPROC, top_proc as *const () as _) };
    if prev != 0 {
        tops.push((top as usize, prev as usize));
    }
}

unsafe extern "system" fn top_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let prev = TOPS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|t| t.0 == h as usize).map_or(0, |t| t.1);
    let r = {
        let _at = Painting::of(h);
        unsafe { CallWindowProcW(std::mem::transmute::<usize, WNDPROC>(prev), h, msg, wp, lp) }
    };
    if msg == WM_NCDESTROY {
        TOPS.lock().unwrap_or_else(|e| e.into_inner()).retain(|t| t.0 != h as usize);
    }
    r
}

unsafe extern "system" fn controls_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, top: usize) -> LRESULT {
    match msg {
        WM_TIMER if wp == TIMER_ID => {
            let now = unsafe { GetTickCount64() };
            if bars().iter().any(|b| b.controls == h as usize && now.saturating_sub(b.painted) < STALL_MS) {
                again(top as HWND);
            } else {
                unsafe { KillTimer(h, TIMER_ID) };
            }
            0
        }
        WM_NCDESTROY => {
            forget(h);
            unsafe { DefSubclassProc(h, msg, wp, lp) }
        }
        _ => {
            let _at = Painting::of(top as HWND);
            unsafe { DefSubclassProc(h, msg, wp, lp) }
        }
    }
}

/// What a stretch paints: none when not a one-pixel fill, else the index in `FILLS` of ours, `None` for the app's.
unsafe fn fill_of(bits: *const c_void, bmi: *const BITMAPINFO, sw: i32, sh: i32, usage: u32, rop: u32) -> Option<Option<usize>> {
    if bits.is_null() || bmi.is_null() || (sw, sh) != (1, 1) || usage != DIB_RGB_COLORS || rop != SRCCOPY {
        return None;
    }
    let h = unsafe { &(*bmi).bmiHeader };
    if h.biWidth != 1 || h.biHeight.abs() != 1 || h.biBitCount != 32 || h.biCompression != BI_RGB {
        return None;
    }
    let px = unsafe { bits.cast::<u32>().read_unaligned() };
    Some(FILLS.iter().position(|&f| f == px))
}

static ONE_PIXEL: BITMAPINFO = BITMAPINFO {
    bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: 1, biHeight: -1, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, biSizeImage: 0, biXPelsPerMeter: 0, biYPelsPerMeter: 0, biClrUsed: 0, biClrImportant: 0 },
    bmiColors: [windows_sys::Win32::Graphics::Gdi::RGBQUAD { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbReserved: 0 }],
};
static CLEAR: u32 = 0;

fn real_stretch() -> Stretch {
    unsafe { std::mem::transmute::<usize, Stretch>(STRETCH.load(Relaxed)) }
}

unsafe extern "system" fn stretch(dc: HDC, x: i32, y: i32, w: i32, h: i32, sx: i32, sy: i32, sw: i32, sh: i32, bits: *const c_void, bmi: *const BITMAPINFO, usage: u32, rop: u32) -> i32 {
    let fill = unsafe { fill_of(bits, bmi, sw, sh, usage, rop) }.filter(|_| w > 0 && h > 0);
    PENDING.set(fill.map(|i| Fill { dc: dc as usize, x, y, w, h, state: i.map(|i| STATES[i.min(INACTIVE)]) }));
    if fill.is_some_and(|i| i.is_some()) {
        // the cell starts clear: our picture, or the framework's own symbol, goes on it
        return unsafe { real_stretch()(dc, x, y, w, h, 0, 0, 1, 1, (&raw const CLEAR).cast(), &ONE_PIXEL, DIB_RGB_COLORS, SRCCOPY) };
    }
    unsafe { real_stretch()(dc, x, y, w, h, sx, sy, sw, sh, bits, bmi, usage, rop) }
}

unsafe extern "system" fn blend(dc: HDC, x: i32, y: i32, w: i32, h: i32, src: HDC, sx: i32, sy: i32, sw: i32, sh: i32, f: BLENDFUNCTION) -> BOOL {
    if let Some(fill) = PENDING.take()
        && fill.dc == dc as usize
        && x >= fill.x
        && y >= fill.y
        && x + w <= fill.x + fill.w
        && y + h <= fill.y + fill.h
    {
        match fill.state {
            Some(state) if unsafe { paint(fill, state, src, sx, sy, sw, sh) } => return TRUE,
            Some(_) => {}
            None => unsafe { seen(src, sx, sy, sw, sh) },
        }
    }
    unsafe { std::mem::transmute::<usize, Blend>(BLEND.load(Relaxed))(dc, x, y, w, h, src, sx, sy, sw, sh, f) }
}

/// Which button the framework's symbol in `src` at `x`, `y`, `w` by `h` is, and whether its ink is light: from its
/// shape, never from where it was loaded.
unsafe fn symbol(src: HDC, x: i32, y: i32, w: i32, h: i32) -> Option<(usize, bool)> {
    const MOST: i32 = 64;
    unsafe {
        GdiFlush();
        let bmp = GetCurrentObject(src, OBJ_BITMAP as u32);
        let mut ds: DIBSECTION = std::mem::zeroed();
        if bmp.is_null() || GetObjectW(bmp, size_of::<DIBSECTION>() as i32, (&raw mut ds).cast()) != size_of::<DIBSECTION>() as i32 {
            return None;
        }
        let b = ds.dsBm;
        if b.bmBits.is_null() || b.bmBitsPixel != 32 || x < 0 || y < 0 || w <= 0 || h <= 0 || w > MOST || h > MOST || x + w > b.bmWidth || y + h > b.bmHeight.abs() || b.bmWidthBytes < b.bmWidth * 4 {
            return None;
        }
        let rows = b.bmHeight.abs();
        let mut mask = [false; (MOST * MOST) as usize];
        let (mut ink, mut most) = (0u32, 0u32);
        for yy in 0..h {
            let row = if ds.dsBmih.biHeight > 0 { rows - 1 - (y + yy) } else { y + yy };
            let line = b.bmBits.cast::<u8>().add(row as usize * b.bmWidthBytes as usize);
            for xx in 0..w {
                let p = line.add((x + xx) as usize * 4).cast::<u32>().read_unaligned();
                let a = p >> 24;
                mask[(yy * w + xx) as usize] = a > 128;
                if a > most {
                    (ink, most) = (p, a);
                }
            }
        }
        let kind = shape(&mask[..(w * h) as usize], w as usize, h as usize)?;
        let ch = |s: u32| ((ink >> s) & 0xFF) * 255 / most.max(1);
        Some((kind, light(ch(16), ch(8), ch(0))))
    }
}

/// The kind of caption symbol `mask` (`w` by `h`, filled pixels) draws: a dash, a cross, one square, two. Read from
/// where the strokes cross a few lines, which holds for the thin and the bold symbols at every size.
fn shape(mask: &[bool], w: usize, h: usize) -> Option<usize> {
    let at = |x: usize, y: usize| mask[y * w + x];
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in (0..w).filter(|&x| at(x, y)) {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    if x0 > x1 {
        return None;
    }
    let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
    if bh * 3 <= bw && bw * 2 >= w {
        return Some(buttons::MINIMIZE);
    }
    if bw * 2 < w || bh * 2 < h || bw.abs_diff(bh) * 4 > bw {
        return None;
    }
    let (cx, cy) = ((x0 + x1) / 2, (y0 + y1) / 2);
    let sides = [(cx, y0), (cx, y1), (x0, cy), (x1, cy)].map(|(x, y)| at(x, y));
    let (dx, dy) = (bw / 5, bh / 5);
    if at(cx, cy) && !sides.contains(&true) && [(x0 + dx, y0 + dy), (x1 - dx, y0 + dy), (x0 + dx, y1 - dy), (x1 - dx, y1 - dy)].iter().all(|&(x, y)| at(x, y)) {
        return Some(buttons::CLOSE);
    }
    let strokes = |line: &mut dyn Iterator<Item = bool>| line.fold((0, false), |(n, was), on| (n + usize::from(on && !was), on)).0;
    // one square is crossed twice each way; two, the front one ahead of the back one, three times
    let across = strokes(&mut (x0..=x1).map(|x| at(x, y0 + bh * 3 / 5)));
    let down = strokes(&mut (y0..=y1).map(|y| at(x0 + bw * 2 / 5, y)));
    match (across, down) {
        (2, 2) if !sides.contains(&false) => Some(buttons::MAXIMIZE),
        (3, 3) => Some(buttons::RESTORE),
        _ => None,
    }
}

/// Our picture in place of the framework's for the cell of `fill`, whose symbol is in `src`: false when it is not ours
/// to draw, and the framework's symbol goes on the cleared cell.
unsafe fn paint(fill: Fill, state: usize, src: HDC, sx: i32, sy: i32, sw: i32, sh: i32) -> bool {
    let top = match AT.get() {
        0 => sole(),
        t => t,
    };
    let Some((kind, light)) = (unsafe { symbol(src, sx, sy, sw, sh) }) else {
        refuse(top);
        return false;
    };
    let Some(p) = atlas::pictures() else { return false };
    let slot = match kind {
        buttons::MINIMIZE => 0,
        buttons::CLOSE => 2,
        _ => 1,
    };
    let held = bars().iter().find(|b| b.top == top && b.owned).map(|b| (b.ink.or(b.tone), b.fades[slot], b.controls));
    // with no ink of the app's own, the framework inks the symbols for our fills: the app's tone comes first
    let light = held.and_then(|h| h.0).unwrap_or(light);
    let set = if light { DARK } else { LIGHT };
    let mut fade = held.map_or(Fade::default(), |h| h.1);
    let Some(c) = p.cell(set, fill.w as u32 * SCALES[0] / APP_CELL.0) else { return false };
    let now = unsafe { GetTickCount64() };
    let moving = fade.toward(state, now, &p.atlas);
    let drawn = PIXELS.with_borrow_mut(|(pic, cell)| {
        pic.resize(c.w as usize * c.h as usize, 0);
        cell.resize(fill.w as usize * fill.h as usize, 0);
        if !fade.draw(pic, |s| p.picture(&c, kind, s)) {
            return false;
        }
        atlas::centre(cell, fill.w as usize, fill.h as usize, pic, c.w as usize, c.h as usize);
        let mut bmi = ONE_PIXEL;
        (bmi.bmiHeader.biWidth, bmi.bmiHeader.biHeight) = (fill.w, -fill.h);
        unsafe { real_stretch()(fill.dc as HDC, fill.x, fill.y, fill.w, fill.h, 0, 0, fill.w, fill.h, cell.as_ptr().cast(), &bmi, DIB_RGB_COLORS, SRCCOPY) > 0 }
    });
    if let Some((.., controls)) = held {
        let still = bars().iter_mut().find(|b| b.controls == controls).map(|b| {
            b.fades[slot] = fade;
            b.moving[slot] = moving;
            b.painted = now;
            b.moving.contains(&true)
        });
        unsafe {
            if still == Some(true) {
                SetTimer(controls as HWND, TIMER_ID, FRAME_MS, None);
            } else {
                KillTimer(controls as HWND, TIMER_ID);
            }
        }
    }
    drawn
}

/// The only app window this thread holds the buttons of: whose they are when painted outside its messages.
fn sole() -> usize {
    let me = unsafe { GetCurrentThreadId() };
    let mut on = bars().iter().filter(|b| b.owned && unsafe { GetWindowThreadProcessId(b.controls as HWND, null_mut()) } == me).map(|b| b.top).collect::<Vec<_>>();
    on.sort_unstable();
    on.dedup();
    if on.len() == 1 { on[0] } else { 0 }
}

/// Whether the ink the app set for its buttons on `title` is light: none when it leaves it to the framework. Never
/// while the framework paints, which holds the bar then.
unsafe fn ink_of(title: usize) -> Option<bool> {
    unsafe {
        let mut c = null_mut();
        if std::mem::transmute::<usize, Get>(vfn(title as *mut c_void, FOREGROUND))(title as *mut c_void, &mut c) < 0 {
            return None;
        }
        let ink = tone_of(c);
        release(c as usize);
        ink
    }
}

/// Whether colour `c` (`IReference<Color>`) is light: none when unset or clear.
unsafe fn tone_of(c: *mut c_void) -> Option<bool> {
    if c.is_null() {
        return None;
    }
    let mut argb = [0u8; 4];
    let ok = unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(*mut c_void, *mut [u8; 4]) -> HRESULT>(vfn(c, VALUE))(c, &mut argb) } >= 0;
    (ok && argb[0] > 0).then(|| light(argb[1] as u32, argb[2] as u32, argb[3] as u32))
}

fn light(r: u32, g: u32, b: u32) -> bool {
    r * 299 + g * 587 + b * 114 > 127 * 1000
}

/// The framework drew symbol `src` in the app's colours: its ink is the app's tone, kept for the app's window, whose
/// buttons may be taken now that their paints are seen.
unsafe fn seen(src: HDC, x: i32, y: i32, w: i32, h: i32) {
    let Some((_, ink)) = (unsafe { symbol(src, x, y, w, h) }) else { return };
    let (top, me) = (AT.get(), unsafe { GetCurrentThreadId() });
    let first: Vec<usize> = bars()
        .iter_mut()
        .filter(|b| !b.owned && (b.top == top || top == 0 && unsafe { GetWindowThreadProcessId(b.controls as HWND, null_mut()) } == me))
        .filter_map(|b| (b.tone.replace(ink).is_none() && !b.refused).then_some(b.top))
        .collect();
    for t in first {
        unsafe { PostMessageW(t as HWND, control_msg(), control::RESTYLE, 0) };
    }
}

/// A symbol we do not know in `top`'s buttons, or on this thread's when we cannot tell whose: their bars go back to
/// their apps.
fn refuse(top: usize) {
    let me = unsafe { GetCurrentThreadId() };
    let tops: Vec<usize> = bars()
        .iter_mut()
        .filter(|b| b.owned && (b.top == top || (top == 0 && unsafe { GetWindowThreadProcessId(b.controls as HWND, null_mut()) } == me)))
        .map(|b| {
            b.refused = true;
            b.top
        })
        .collect();
    for t in tops {
        unsafe { PostMessageW(t as HWND, control_msg(), control::RESTYLE, 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mask(art: &[&str]) -> (Vec<bool>, usize, usize) {
        (art.iter().flat_map(|r| r.chars().map(|c| c == '#')).collect(), art[0].len(), art.len())
    }

    #[test]
    fn the_framework_symbols_are_told_by_their_shape() {
        let cases: [(&[&str], Option<usize>); 6] = [
            (&["............", "............", "............", "............", "............", ".##########.", "............", "............", "............", "............", "............", "............"], Some(buttons::MINIMIZE)),
            (&["............", ".#+......+#.", ".+#+....+#+.", "..+#+..+#+..", "...+#++#+...", "....+##+....", "....+##+....", "...+#++#+...", "..+#+..+#+..", ".+#+....+#+.", ".#+......+#.", "............"], Some(buttons::CLOSE)),
            (&["............", ".+########+.", ".#........#.", ".#........#.", ".#........#.", ".#........#.", ".#........#.", ".#........#.", ".#........#.", ".#........#.", ".+########+.", "............"], Some(buttons::MAXIMIZE)),
            (&["............", "...+#####+..", ".........++.", ".+######+.#.", ".#......#.#.", ".#......#.#.", ".#......#.#.", ".#......#.#.", ".#......#.+.", ".#......#...", ".+######+...", "............"], Some(buttons::RESTORE)),
            (&["............", ".......####.", "........+##.", ".......+#+#.", "......+#+.#.", ".....+#+....", "....+#+.....", ".#.+#+......", ".#+#+.......", ".##+........", ".####.......", "............"], None),
            (&["............", ".........+#.", ".......#+#+.", ".......##+..", ".......###..", "............", "............", "..###.......", "..+##.......", ".+#+#.......", ".#+.........", "............"], None),
        ];
        for (art, want) in cases {
            let (m, w, h) = mask(art);
            assert_eq!(shape(&m, w, h), want, "{art:?}");
        }
        let restore_24 = [
            "........................", "........................", ".......+##########+.....", "......+#############....", ".................+###...", "...................##+..", "...+############+..+##..", "..+##############+..##..", "..##............##..##..", "..##............##..##..", "..##............##..##..", "..##............##..##..",
            "..##............##..##..", "..##............##..##..", "..##............##..##..", "..##............##..##..", "..##............##..#+..", "..##............##..+...", "..##............##......", "..##............##......", "..+##############+......", "...+############+.......", "........................", "........................",
        ];
        let (m, w, h) = mask(&restore_24);
        assert_eq!(shape(&m, w, h), Some(buttons::RESTORE));
        let bold_maximize_24 = [
            "........................", "........................", ".....##############.....", "....################....", "...##################...", "..####################..", "..####............####..", "..####............####..", "..####............####..", "..####............####..", "..####............####..", "..####............####..",
            "..####............####..", "..####............####..", "..####............####..", "..####............####..", "..####............####..", "..####............####..", "..####################..", "...##################...", "....################....", ".....##############.....", "........................", "........................",
        ];
        let (m, w, h) = mask(&bold_maximize_24);
        assert_eq!(shape(&m, w, h), Some(buttons::MAXIMIZE));
        let bold_restore_24 = [
            "........................", "........................", "...........#####........", "..........########......", ".........##########.....", "........############....", "...............######...", ".................####...", ".....########....#####..", "....##########....####..", "...############...####..", "..##############..####..",
            "..####......####..####..", "..####......####..###...", "..####......####..##....", "..####......####..#.....", "..####......####........", "..####......####........", "..##############........", "...############.........", "....##########..........", ".....########...........", "........................", "........................",
        ];
        let (m, w, h) = mask(&bold_restore_24);
        assert_eq!(shape(&m, w, h), Some(buttons::RESTORE), "its front square covers the middle");
        assert_eq!(shape(&[false; 4], 2, 2), None);
    }

    #[test]
    fn our_fills_answer_as_colours() {
        let c = (&raw const COLOURS[1]).cast_mut().cast::<c_void>();
        let mut out = null_mut();
        unsafe {
            assert_eq!(colour_query(c, &IID_COLOR, &mut out), S_OK);
            assert_eq!(out, c);
            assert_eq!(colour_query(c, &IID_APP_WINDOW_STATICS, &mut out), E_NOINTERFACE);
            let mut v = [0u8; 4];
            colour_value(c, &mut v);
            assert_eq!(u32::from_be_bytes(v), FILLS[1]);
        }
    }
}
