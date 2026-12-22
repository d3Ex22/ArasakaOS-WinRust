//! Import-table patching of one loaded module, its delay-loaded imports included, for 32- and 64-bit images.
use std::{ffi::c_void, ptr::null_mut, sync::Mutex};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HMODULE},
    System::{
        LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GetModuleHandleExW},
        Memory::{MEMORY_BASIC_INFORMATION, PAGE_EXECUTE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualProtect, VirtualQuery},
        Diagnostics::Debug::ReadProcessMemory,
        Threading::GetCurrentProcess,
    },
};

const ORDINAL: usize = 1 << (usize::BITS - 1);
const SLOT: usize = size_of::<usize>();
/// An image's headers lie in its first page; the NT headers up to the optional header's size and entry point.
const PAGE: usize = 0x1000;
const NT: usize = 24 + 60;

/// An import to point elsewhere: its name, where to, and what its slot may hold for that (`Image::free`).
pub(crate) type Hook<'a> = (&'a str, usize, &'a [usize]);

/// One write at a time: two on the same page would each restore the protection the other lifted.
static WRITING: Mutex<()> = Mutex::new(());

/// Writes `v` into the pointer slot `slot` of a read-only page: false when the page could not be made writable.
pub(crate) unsafe fn write(slot: *mut usize, v: usize) -> bool {
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        if VirtualQuery(slot as *const c_void, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) == 0 {
            return false;
        }
        // an import table inside a code section: other threads may be running that page meanwhile; a loader or another
        // hooker protecting the page again between the two calls makes the write fault, a window of a few instructions
        let runs = info.Protect & (PAGE_EXECUTE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY) != 0;
        let mut old: PAGE_PROTECTION_FLAGS = 0;
        if VirtualProtect(slot as *const c_void, SLOT, if runs { PAGE_EXECUTE_READWRITE } else { PAGE_READWRITE }, &mut old) == 0 {
            return false;
        }
        slot.write_volatile(v);
        VirtualProtect(slot as *const c_void, SLOT, old, &mut old);
        true
    }
}

/// A loaded module's image, read only within its size.
struct Image {
    base: *const u8,
    size: usize,
}

impl Image {
    fn read<T: Copy>(&self, at: usize) -> Option<T> {
        (at.checked_add(size_of::<T>())? <= self.size).then(|| unsafe { self.base.add(at).cast::<T>().read_unaligned() })
    }

    /// The 32-bit field `at` bytes into the table entry at `entry`.
    fn field(&self, entry: usize, at: usize) -> Option<u32> {
        self.read(entry.checked_add(at)?)
    }

    /// Whether the NUL-ended ASCII name at `at` is `name`, without case.
    fn named(&self, at: usize, name: &str) -> bool {
        let b = name.as_bytes();
        let Some(end) = at.checked_add(b.len()) else { return false };
        self.read::<u8>(end) == Some(0) && b.iter().enumerate().all(|(i, c)| self.read::<u8>(at + i).is_some_and(|x| x.eq_ignore_ascii_case(c)))
    }

    /// Data directory `i`'s offset, 0 when absent or not an image of this width.
    fn directory(&self, i: usize) -> usize {
        let at = || {
            if self.read::<u16>(0)? != 0x5A4D {
                return None;
            }
            let pe = self.read::<u32>(0x3C)? as usize;
            if self.read::<u32>(pe)? != 0x4550 {
                return None;
            }
            let opt = pe.checked_add(24)?;
            let (magic, dirs) = if cfg!(target_pointer_width = "64") { (0x20B, 112) } else { (0x10B, 96) };
            if self.read::<u16>(opt)? != magic || self.read::<u32>(opt.checked_add(dirs - 4)?)? as usize <= i {
                return None;
            }
            self.read::<u32>(opt.checked_add(dirs + 8 * i)?)
        };
        at().unwrap_or(0) as usize
    }

    /// Whether import slot value `now` may be pointed elsewhere: one of `from`, or in a table of `delayed` imports the
    /// module's own thunk of one not bound yet; any value when `from` is empty. Another hooker's detour stays, and so
    /// does a program's own wrapper of a bound import.
    fn free(&self, now: usize, from: &[usize], delayed: bool) -> bool {
        from.is_empty() || from.contains(&now) || (delayed && now >= self.base as usize && now - (self.base as usize) < self.size)
    }

    /// Points the imports of `hooks` among the names at `names`, their slots at `slots`, `delayed` or not, counting in
    /// `n` those that point there now.
    fn each(&self, names: usize, slots: usize, hooks: &[Hook], delayed: bool, n: &mut [usize]) {
        for k in 0.. {
            let (Some(name), Some(slot)) = (names.checked_add(k * SLOT), slots.checked_add(k * SLOT)) else { break };
            let (Some(t), Some(now)) = (self.read::<usize>(name).filter(|&t| t != 0), self.read::<usize>(slot)) else { break };
            if t & ORDINAL != 0 {
                continue;
            }
            let Some(i) = t.checked_add(2).and_then(|at| hooks.iter().position(|h| self.named(at, h.0))) else { continue };
            let (_, new, from) = hooks[i];
            if now == new || self.free(now, from, delayed) && unsafe { write(self.base.add(slot).cast_mut().cast(), new) } {
                n[i] += 1;
            }
        }
    }

    /// Points the imports of `hooks`, in one walk: how many of each point there now.
    fn patch(&self, hooks: &[Hook]) -> Vec<usize> {
        let mut n = vec![0; hooks.len()];
        let imports = self.directory(1);
        if imports != 0 {
            let mut d = imports;
            while self.field(d, 12).is_some_and(|l| l != 0) {
                let (names, slots) = (self.field(d, 0).unwrap_or(0), self.field(d, 16).unwrap_or(0));
                // without its names table, an import is told by its address only once bound
                if slots != 0 && names != 0 {
                    self.each(names as usize, slots as usize, hooks, false, &mut n);
                }
                let Some(next) = d.checked_add(20) else { break };
                d = next;
            }
        }
        let delayed = self.directory(13);
        if delayed != 0 {
            let mut d = delayed;
            while self.field(d, 4).is_some_and(|l| l != 0) {
                let (slots, names) = (self.field(d, 12).unwrap_or(0), self.field(d, 16).unwrap_or(0));
                if slots != 0 && names != 0 {
                    self.each(names as usize, slots as usize, hooks, true, &mut n);
                }
                let Some(next) = d.checked_add(32) else { break };
                d = next;
            }
        }
        n
    }
}

/// Points every import of each of `hooks`, from whichever library or API set, in `module`: how many of each point
/// there now. The module is held meanwhile, so that no other thread unloads it under the walk.
pub(crate) fn patch(module: HMODULE, hooks: &[Hook]) -> Vec<usize> {
    unsafe {
        let mut held: HMODULE = null_mut();
        if GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, module as *const u16, &mut held) == 0 {
            return vec![0; hooks.len()];
        }
        let n = match identity(module).filter(|_| held == module) {
            Some((size, _)) => Image { base: module.cast_const().cast(), size: size as usize }.patch(hooks),
            None => vec![0; hooks.len()],
        };
        FreeLibrary(held);
        n
    }
}

/// The image size and entry point of loaded module `m`, from its headers: `None` when they are no image's. Read as from
/// another process, so that a module unloaded meanwhile fails the read instead of the program.
pub(crate) fn identity(m: HMODULE) -> Option<(u32, u32)> {
    headers(|at, buf| unsafe {
        let mut got = 0;
        ReadProcessMemory(GetCurrentProcess(), (m as usize).wrapping_add(at) as *const c_void, buf.as_mut_ptr().cast(), buf.len(), &mut got) != 0 && got == buf.len()
    })
}

/// The image size and entry point the headers `read` gives (offset, buffer) tell, for a 32- or 64-bit image.
fn headers(read: impl Fn(usize, &mut [u8]) -> bool) -> Option<(u32, u32)> {
    let mut dos = [0u8; 64];
    if !read(0, &mut dos) || dos[..2] != *b"MZ" {
        return None;
    }
    let pe = u32::from_le_bytes([dos[0x3C], dos[0x3D], dos[0x3E], dos[0x3F]]) as usize;
    if !(dos.len()..=PAGE - NT).contains(&pe) {
        return None;
    }
    let mut nt = [0u8; NT];
    if !read(pe, &mut nt) || nt[..4] != *b"PE\0\0" || ![0x10B, 0x20B].contains(&u16::from_le_bytes([nt[24], nt[25]])) {
        return None;
    }
    let field = |at: usize| u32::from_le_bytes([nt[at], nt[at + 1], nt[at + 2], nt[at + 3]]);
    Some((field(24 + 56), field(24 + 16)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small image of this width importing `GetTickCount` from kernel32: its import table at 0x200, the names at
    /// 0x280, the slots at 0x2C0.
    fn image() -> Vec<u8> {
        let mut b = vec![0u8; 0x400];
        let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
        put(0, b"MZ");
        put(0x3C, &0x80u32.to_le_bytes());
        put(0x80, b"PE\0\0");
        let (magic, dirs) = if cfg!(target_pointer_width = "64") { (0x20Bu16, 112) } else { (0x10Bu16, 96) };
        let opt = 0x80 + 24;
        put(opt, &magic.to_le_bytes());
        put(opt + dirs - 4, &16u32.to_le_bytes());
        put(opt + dirs + 8, &0x200u32.to_le_bytes());
        put(0x200, &0x280u32.to_le_bytes());
        put(0x200 + 12, &0x300u32.to_le_bytes());
        put(0x200 + 16, &0x2C0u32.to_le_bytes());
        put(0x280, &0x320usize.to_le_bytes());
        put(0x2C0, &1usize.to_le_bytes());
        put(0x300, b"KERNEL32.dll\0");
        put(0x322, b"GetTickCount\0");
        b
    }

    fn of(b: &mut [u8]) -> Image {
        Image { base: b.as_mut_ptr(), size: b.len() }
    }

    /// `func` pointed to 7 where its slot holds one of `from`: how many point there.
    fn one(img: &Image, func: &str, from: &[usize]) -> usize {
        img.patch(&[(func, 7, from)])[0]
    }

    #[test]
    fn several_imports_are_pointed_in_one_walk() {
        let mut b = image();
        assert_eq!(of(&mut b).patch(&[("GetTickCountX", 9, &[]), ("GetTickCount", 7, &[])]), [0, 1]);
    }

    #[test]
    fn the_headers_tell_the_size_and_entry_of_an_image_of_either_width() {
        let mut b = image();
        let opt = 0x80 + 24;
        b[opt + 16..opt + 20].copy_from_slice(&0x1234u32.to_le_bytes());
        b[opt + 56..opt + 60].copy_from_slice(&0x9000u32.to_le_bytes());
        let read = |b: &[u8]| {
            let b = b.to_vec();
            move |at: usize, buf: &mut [u8]| b.get(at..at + buf.len()).map(|s| buf.copy_from_slice(s)).is_some()
        };
        assert_eq!(headers(read(&b)), Some((0x9000, 0x1234)));
        b[opt..opt + 2].copy_from_slice(&0x10Bu16.to_le_bytes());
        assert_eq!(headers(read(&b)), Some((0x9000, 0x1234)), "a 32-bit image");
        let mut far = b.clone();
        far[0x3C..0x40].copy_from_slice(&0x2000u32.to_le_bytes());
        assert_eq!(headers(read(&far)), None, "NT headers past the first page");
        b[0x80] = b'X';
        assert_eq!(headers(read(&b)), None, "no PE signature");
        assert_eq!(headers(|_: usize, _: &mut [u8]| false), None, "unloaded meanwhile");
        let me = unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null_mut()) };
        assert!(identity(me).is_some_and(|(size, _)| size > 0));
    }

    #[test]
    fn an_import_is_pointed_once_and_counted() {
        let mut b = image();
        let img = of(&mut b);
        assert_eq!(one(&img, "GetTickCount", &[]), 1);
        assert_eq!(img.read::<usize>(0x2C0), Some(7));
        assert_eq!(one(&img, "GetTickCount", &[]), 1, "already pointed there");
        assert_eq!(one(&img, "GetTickCountX", &[]), 0);
    }

    #[test]
    fn only_the_real_function_or_a_thunk_of_its_own_is_pointed_elsewhere() {
        let mut b = image();
        let img = of(&mut b);
        assert_eq!(one(&img, "GetTickCount", &[5]), 0, "another hooker's detour stays");
        assert_eq!(img.read::<usize>(0x2C0), Some(1));
        assert_eq!(one(&img, "GetTickCount", &[1]), 1);
        let mut b = image();
        let inside = b.as_ptr() as usize + 0x10;
        b[0x2C0..0x2C0 + SLOT].copy_from_slice(&inside.to_le_bytes());
        let img = of(&mut b);
        assert_eq!(one(&img, "GetTickCount", &[5]), 0, "a program's own wrapper of a bound import stays");
        let mut n = [0];
        img.each(0x280, 0x2C0, &[("GetTickCount", 7, &[5])], true, &mut n);
        assert_eq!(n, [1], "a delay-load thunk inside the module");
    }

    #[test]
    fn a_delay_loaded_import_is_pointed_from_its_own_thunk() {
        let mut b = image();
        let (dirs, inside) = (if cfg!(target_pointer_width = "64") { 112 } else { 96 }, b.as_ptr() as usize + 0x10);
        let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
        put(0x80 + 24 + dirs + 13 * 8, &0x340u32.to_le_bytes());
        put(0x340 + 4, &0x300u32.to_le_bytes());
        put(0x340 + 12, &0x3A0u32.to_le_bytes());
        put(0x340 + 16, &0x380u32.to_le_bytes());
        put(0x380, &0x3C0usize.to_le_bytes());
        put(0x3A0, &inside.to_le_bytes());
        put(0x3C2, b"GetTickCount\0");
        let img = of(&mut b);
        assert_eq!(one(&img, "GetTickCount", &[5]), 1, "the delayed one only: the bound import holds another value");
        assert_eq!((img.read::<usize>(0x3A0), img.read::<usize>(0x2C0)), (Some(7), Some(1)));
    }

    #[test]
    fn a_damaged_image_is_read_within_its_size() {
        let mut b = image();
        b[0x210..0x214].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
        assert_eq!(one(&of(&mut b), "GetTickCount", &[]), 0, "slots past the image");
        let mut b = image();
        b[0x3C..0x40].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
        assert_eq!(of(&mut b).directory(1), 0, "headers past the image");
        let mut b = image();
        b[0x280..0x280 + SLOT].copy_from_slice(&(ORDINAL - 1).to_le_bytes());
        assert_eq!(one(&of(&mut b), "GetTickCount", &[]), 0, "a name past the image");
    }
}
