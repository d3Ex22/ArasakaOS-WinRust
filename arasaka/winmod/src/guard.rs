//! The frame stays ours: a held window's own program asking DWM for another edge colour, caption colour, title colour,
//! corner or, with glass on, another backdrop, while the frame sets it (`frame`), or for its frame drawn or extended
//! while it paints its band (`band`), is told yes and nothing changes; what it asked is kept for when we let go. A blur
//! asked through `SetWindowCompositionAttribute` is kept too, as is a program's own cloak while ours hides its window,
//! and a scroll bar a program moves itself has the band's frame made opaque again. Every module of the process that imports these functions, from their library or through
//! an API set, is pointed here, those loaded later as the windows they make are taken; one that looks DWM's up with
//! `GetProcAddress` gets ours as well, Windows' own modules aside. An import another hooker already points elsewhere
//! stays his.
use crate::{band, frame, hook, win};
use arasaka_winfx::wide;
use std::{
    ffi::{CStr, c_void},
    sync::{
        Mutex,
        atomic::{
            AtomicUsize,
            Ordering::{Acquire, Relaxed, Release},
        },
    },
};
use windows_sys::{
    Win32::{
        Foundation::{FARPROC, GetLastError, HMODULE, HWND, S_OK, SetLastError},
        Graphics::Dwm::DWMWA_CLOAK,
        System::{
            LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW, GetModuleHandleW, GetProcAddress},
            ProcessStatus::EnumProcessModules,
            SystemInformation::{GetSystemDirectoryW, GetSystemWow64DirectoryW, GetWindowsDirectoryW},
            Threading::GetCurrentProcess,
        },
        UI::{Controls::MARGINS, WindowsAndMessaging::SCROLLINFO},
    },
    core::{HRESULT, PCSTR},
};

type SetAttribute = unsafe extern "system" fn(HWND, u32, *const c_void, u32) -> HRESULT;
type Extend = unsafe extern "system" fn(HWND, *const MARGINS) -> HRESULT;
type Composition = unsafe extern "system" fn(HWND, *const Attribute) -> i32;
type ScrollInfo = unsafe extern "system" fn(HWND, i32, *const SCROLLINFO, i32) -> i32;
type ScrollPos = unsafe extern "system" fn(HWND, i32, i32, i32) -> i32;
type ProcAddress = unsafe extern "system" fn(HMODULE, PCSTR) -> FARPROC;

/// `SetWindowCompositionAttribute`'s argument; for `ACCENT_POLICY` its data starts with the accent.
#[repr(C)]
struct Attribute {
    attribute: u32,
    data: *const u32,
    size: usize,
}
const ACCENT_POLICY: u32 = 19;

/// The real functions, as this module calls them.
static REAL: AtomicUsize = AtomicUsize::new(0);
static REAL_EXTEND: AtomicUsize = AtomicUsize::new(0);
static REAL_COMPOSITION: AtomicUsize = AtomicUsize::new(0);
static REAL_SCROLL_INFO: AtomicUsize = AtomicUsize::new(0);
static REAL_SCROLL_POS: AtomicUsize = AtomicUsize::new(0);
/// `GetProcAddress` as kernelbase and kernel32 export it.
static REAL_PROC: AtomicUsize = AtomicUsize::new(0);
static REAL_PROC_KERNEL32: AtomicUsize = AtomicUsize::new(0);
/// The modules pointed here, as long as they stay loaded: base, size and entry point, sorted.
static SEEN: Mutex<Vec<(usize, u32, u32)>> = Mutex::new(Vec::new());

pub(crate) unsafe extern "system" fn set_attribute(h: HWND, attr: u32, value: *const c_void, size: u32) -> HRESULT {
    let mut kept = false;
    if size == 4 && !value.is_null() {
        frame::asked(h, attr, value.cast());
        let v = unsafe { value.cast::<u32>().read_unaligned() };
        kept = if attr == DWMWA_CLOAK as u32 { win::asked_cloak(h, v != 0) } else { band::asked(h, attr, v) };
    }
    if !crate::quitting() && (kept || frame::ours(h, attr)) {
        return S_OK;
    }
    match REAL.load(Relaxed) {
        0 => S_OK,
        f => unsafe { std::mem::transmute::<usize, SetAttribute>(f)(h, attr, value, size) },
    }
}

unsafe extern "system" fn extend(h: HWND, margins: *const MARGINS) -> HRESULT {
    if !margins.is_null() && !crate::quitting() && band::asked_margins(h, unsafe { margins.read_unaligned() }) {
        return S_OK;
    }
    match REAL_EXTEND.load(Relaxed) {
        0 => S_OK,
        f => unsafe { std::mem::transmute::<usize, Extend>(f)(h, margins) },
    }
}

unsafe extern "system" fn composition(h: HWND, a: *const Attribute) -> i32 {
    if let Some(a) = unsafe { a.as_ref() }
        && a.attribute == ACCENT_POLICY
        && a.size >= 4
        && !a.data.is_null()
    {
        band::asked_accent(h, unsafe { a.data.read_unaligned() });
    }
    match REAL_COMPOSITION.load(Relaxed) {
        0 => 0,
        f => unsafe { std::mem::transmute::<usize, Composition>(f)(h, a) },
    }
}

unsafe extern "system" fn scroll_info(h: HWND, bar: i32, info: *const SCROLLINFO, redraw: i32) -> i32 {
    let out = match REAL_SCROLL_INFO.load(Relaxed) {
        0 => 0,
        f => unsafe { std::mem::transmute::<usize, ScrollInfo>(f)(h, bar, info, redraw) },
    };
    if redraw != 0 {
        scrolled(h);
    }
    out
}

unsafe extern "system" fn scroll_pos(h: HWND, bar: i32, pos: i32, redraw: i32) -> i32 {
    let out = match REAL_SCROLL_POS.load(Relaxed) {
        0 => 0,
        f => unsafe { std::mem::transmute::<usize, ScrollPos>(f)(h, bar, pos, redraw) },
    };
    if redraw != 0 {
        scrolled(h);
    }
    out
}

/// `h`'s scroll bar moved: its frame made opaque, the program's last error as the call left it.
fn scrolled(h: HWND) {
    let e = unsafe { GetLastError() };
    band::finish(h);
    unsafe { SetLastError(e) };
}

/// A function looked up: ours where it is one we stand for.
unsafe extern "system" fn proc_address(m: HMODULE, name: PCSTR) -> FARPROC {
    // through the address resolved once, never this module's own import another hooker may point to his detour
    let real = REAL_PROC.load(Acquire);
    if real == 0 {
        return None;
    }
    let f = unsafe { std::mem::transmute::<usize, ProcAddress>(real)(m, name) }?;
    let ours = [(&REAL, set_attribute as *const () as usize), (&REAL_EXTEND, extend as *const () as usize), (&REAL_COMPOSITION, composition as *const () as usize)];
    match ours.iter().find(|(real, _)| real.load(Relaxed) == f as usize) {
        Some(&(_, ours)) => Some(unsafe { std::mem::transmute::<usize, unsafe extern "system" fn() -> isize>(ours) }),
        None => Some(f),
    }
}

/// The address of `func` in loaded library `lib`, 0 when it has none or when the lookup gave an address elsewhere:
/// another hooker's detour, handed by a lookup he points to himself, is never taken for the real function.
fn resolve(lib: &str, func: &CStr) -> usize {
    let m = unsafe { GetModuleHandleW(wide(lib).as_ptr()) };
    if m.is_null() {
        return 0;
    }
    let Some(f) = (unsafe { GetProcAddress(m, func.as_ptr().cast()) }) else { return 0 };
    let mut from: HMODULE = std::ptr::null_mut();
    let found = unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, f as *const u16, &mut from) } != 0;
    if found && from == m { f as usize } else { 0 }
}

/// Points the modules of the process not seen yet here, this one aside.
pub(crate) fn cover() {
    if REAL.load(Acquire) == 0 {
        let (set, extend) = (resolve("dwmapi.dll", c"DwmSetWindowAttribute"), resolve("dwmapi.dll", c"DwmExtendFrameIntoClientArea"));
        let (info, pos) = (resolve("user32.dll", c"SetScrollInfo"), resolve("user32.dll", c"SetScrollPos"));
        let (proc, kernel32) = (resolve("kernelbase.dll", c"GetProcAddress"), resolve("kernel32.dll", c"GetProcAddress"));
        if [set, extend, info, pos, proc, kernel32].contains(&0) {
            return;
        }
        REAL_PROC.store(proc, Release);
        REAL_PROC_KERNEL32.store(kernel32, Relaxed);
        REAL_COMPOSITION.store(resolve("user32.dll", c"SetWindowCompositionAttribute"), Relaxed);
        REAL_SCROLL_INFO.store(info, Relaxed);
        REAL_SCROLL_POS.store(pos, Relaxed);
        REAL_EXTEND.store(extend, Relaxed);
        REAL.store(set, Release);
    }
    let mut mods: Vec<HMODULE> = vec![std::ptr::null_mut(); 512];
    loop {
        let mut need = 0u32;
        if unsafe { EnumProcessModules(GetCurrentProcess(), mods.as_mut_ptr(), (mods.len() * size_of::<HMODULE>()) as u32, &mut need) } == 0 {
            return;
        }
        let n = need as usize / size_of::<HMODULE>();
        if n <= mods.len() {
            mods.truncate(n);
            break;
        }
        mods.resize(n + 64, std::ptr::null_mut());
    }
    let ours = crate::module();
    // a module is told by its base, size and entry point: another loaded at the same base is a new one
    let mut keys: Vec<(usize, u32, u32)> = mods.iter().filter(|&&m| m != ours).filter_map(|&m| hook::identity(m).map(|(size, entry)| (m as usize, size, entry))).collect();
    keys.sort_unstable();
    let mut new = Vec::new();
    {
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        seen.retain(|k| keys.binary_search(k).is_ok());
        for k in keys {
            if let Err(at) = seen.binary_search(&k) {
                seen.insert(at, k);
                new.push(k.0 as HMODULE);
            }
        }
    }
    if new.is_empty() {
        return;
    }
    let real = |r: &AtomicUsize| [r.load(Relaxed)];
    let (set, ext, comp, info, pos) = (real(&REAL), real(&REAL_EXTEND), real(&REAL_COMPOSITION), real(&REAL_SCROLL_INFO), real(&REAL_SCROLL_POS));
    let lookup = [REAL_PROC.load(Relaxed), REAL_PROC_KERNEL32.load(Relaxed)];
    let mut hooks: Vec<hook::Hook> = vec![
        ("DwmSetWindowAttribute", set_attribute as *const () as usize, &set),
        ("DwmExtendFrameIntoClientArea", extend as *const () as usize, &ext),
        ("SetScrollInfo", scroll_info as *const () as usize, &info),
        ("SetScrollPos", scroll_pos as *const () as usize, &pos),
    ];
    if comp[0] != 0 {
        hooks.push(("SetWindowCompositionAttribute", composition as *const () as usize, &comp));
    }
    let windows = hooks.len();
    hooks.push(("GetProcAddress", proc_address as *const () as usize, &lookup));
    let system = system_dirs();
    // patched with no lock held: taking a module's reference waits for the loader, which may be waiting for us
    for m in new {
        // the compatibility engine tells Windows' modules by the caller of a lookup, which ours would hide
        let own = system.iter().any(|dir| path(m).starts_with(dir.as_str()));
        hook::patch(m, if own { &hooks[..windows] } else { &hooks });
    }
}

/// Whether the detours are in: a lookup another hooker hands its own detour for leaves them out.
pub(crate) fn armed() -> bool {
    REAL.load(Acquire) != 0
}

/// Module `m`'s file, lower case, without the `\\?\` of a long path.
fn path(m: HMODULE) -> String {
    let mut buf = [0u16; 520];
    let n = unsafe { GetModuleFileNameW(m, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    let p = String::from_utf16_lossy(&buf[..n.min(buf.len())]).to_lowercase();
    p.strip_prefix(r"\\?\").map(str::to_owned).unwrap_or(p)
}

/// Windows' system folders and its side-by-side store, lower case, each ending with a separator.
fn system_dirs() -> Vec<String> {
    let dir = |get: unsafe extern "system" fn(*mut u16, u32) -> u32, under: &str| {
        let mut buf = [0u16; 260];
        let n = unsafe { get(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        (n > 0 && n < buf.len()).then(|| String::from_utf16_lossy(&buf[..n]).to_lowercase() + under)
    };
    [dir(GetSystemDirectoryW, "\\"), dir(GetSystemWow64DirectoryW, "\\"), dir(GetWindowsDirectoryW, "\\winsxs\\")].into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;

    #[test]
    fn a_dwm_function_looked_up_is_ours_and_the_others_stay_theirs() {
        let dwm = unsafe { LoadLibraryW(wide("dwmapi.dll").as_ptr()) };
        REAL_PROC.store(resolve("kernelbase.dll", c"GetProcAddress"), Relaxed);
        REAL_EXTEND.store(resolve("dwmapi.dll", c"DwmExtendFrameIntoClientArea"), Relaxed);
        let at = |name: &CStr| unsafe { proc_address(dwm, name.as_ptr().cast()) }.map(|f| f as usize);
        assert_eq!(at(c"DwmExtendFrameIntoClientArea"), Some(extend as *const () as usize));
        assert_eq!(at(c"DwmFlush"), Some(resolve("dwmapi.dll", c"DwmFlush")));
        assert_eq!(at(c"NoSuchFunction"), None);
    }

    #[test]
    fn each_real_function_lies_in_its_own_library() {
        unsafe { LoadLibraryW(wide("dwmapi.dll").as_ptr()) };
        let all = [
            ("dwmapi.dll", c"DwmSetWindowAttribute"),
            ("dwmapi.dll", c"DwmExtendFrameIntoClientArea"),
            ("user32.dll", c"SetScrollInfo"),
            ("user32.dll", c"SetScrollPos"),
            ("user32.dll", c"SetWindowCompositionAttribute"),
            ("kernelbase.dll", c"GetProcAddress"),
            ("kernel32.dll", c"GetProcAddress"),
        ];
        for (lib, func) in all {
            assert_ne!(resolve(lib, func), 0, "{lib} {func:?}");
        }
        assert_eq!(resolve("kernel32.dll", c"HeapAlloc"), 0, "forwarded elsewhere");
    }
}
