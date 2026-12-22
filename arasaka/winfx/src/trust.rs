//! The module is loaded only from ArasakaOS's folder in Program Files, only when that folder and its files can be
//! changed by administrators alone, and only with the SHA-256 the installer pinned beside it. The file stays open
//! without write sharing from the check until the load, so nobody swaps it in between.
use std::{
    ffi::c_void,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_SUCCESS, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE, LocalFree},
    Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, Authorization::{ConvertStringSidToSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT}, Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash},
        DACL_SECURITY_INFORMATION, EqualSid, GetAce, INHERIT_ONLY_ACE, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    },
    Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, GetFileSizeEx, OPEN_EXISTING, ReadFile},
    System::Com::CoTaskMemFree,
    UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath},
};

pub const FOLDER: &str = "ArasakaOS";
pub const MODULE_64: &str = "arasaka-winmod64.dll";
pub const MODULE_32: &str = "arasaka-winmod32.dll";
pub const LOADER_32: &str = "arasaka-inject32.exe";
/// Lines `<file> <sha256 in hex>`, written by install.ps1.
pub const PINS: &str = "arasaka-winmod.pin";

/// SYSTEM, Administrators, TrustedInstaller: the only ones that may change what gets loaded.
const TRUSTED: [&str; 3] = ["S-1-5-18", "S-1-5-32-544", "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464"];
/// Rights that change a file or a folder's content, or its rights.
const WRITES: u32 = 0x2 | 0x4 | 0x10 | 0x40 | 0x100 | 0x1_0000 | 0x4_0000 | 0x8_0000 | 0x1000_0000 | 0x4000_0000;

#[derive(Debug, PartialEq)]
pub enum Refused {
    /// No folder, file or pin.
    Missing(String),
    /// Someone besides the administrators can change it.
    Writable(String),
    /// Its digest is not the pinned one.
    Digest(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Refused::Missing(p) => write!(f, "missing: {p}"),
            Refused::Writable(p) => write!(f, "writable by non-administrators: {p}"),
            Refused::Digest(p) => write!(f, "digest differs from the pinned one: {p}"),
        }
    }
}

/// ArasakaOS's folder in Program Files, as the system names it: never an environment variable a user can set.
pub fn program_folder() -> Option<PathBuf> {
    unsafe {
        let mut p = null_mut();
        if SHGetKnownFolderPath(&FOLDERID_ProgramFiles, 0, null_mut(), &mut p) != 0 {
            return None;
        }
        let n = (0..).take_while(|&i| *p.add(i) != 0).count();
        let dir = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
        CoTaskMemFree(p as *const c_void);
        Some(Path::new(&dir).join(FOLDER))
    }
}

fn wide(p: &Path) -> Vec<u16> {
    crate::wide(&p.to_string_lossy())
}

struct Sids(Vec<PSID>);

impl Drop for Sids {
    fn drop(&mut self) {
        for &s in &self.0 {
            unsafe { LocalFree(s) };
        }
    }
}

fn trusted_sids() -> Sids {
    Sids(
        TRUSTED
            .iter()
            .filter_map(|s| {
                let mut sid = null_mut();
                (unsafe { ConvertStringSidToSidW(crate::wide(s).as_ptr(), &mut sid) } != 0).then_some(sid)
            })
            .collect(),
    )
}

/// Only SYSTEM, the administrators and TrustedInstaller own `path` and may change it.
pub fn admin_only(path: &Path) -> bool {
    let trusted = trusted_sids();
    let is_trusted = |sid: PSID| trusted.0.iter().any(|&t| unsafe { EqualSid(t, sid) } != 0);
    unsafe {
        let (mut owner, mut dacl, mut sd): (PSID, *mut ACL, PSECURITY_DESCRIPTOR) = (null_mut(), null_mut(), null_mut());
        if GetNamedSecurityInfoW(wide(path).as_ptr(), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION, &mut owner, null_mut(), &mut dacl, null_mut(), &mut sd) != ERROR_SUCCESS {
            return false;
        }
        let mut ok = !owner.is_null() && !dacl.is_null() && is_trusted(owner) && trusted.0.len() == TRUSTED.len();
        for i in 0..if ok { (*dacl).AceCount as u32 } else { 0 } {
            let mut ace = null_mut();
            if GetAce(dacl, i, &mut ace) == 0 {
                ok = false;
                break;
            }
            let h = &*(ace as *const ACE_HEADER);
            // allowed ACEs only: a deny ACE never grants, and other types do not apply to files
            if h.AceType != 0 || h.AceFlags as u32 & INHERIT_ONLY_ACE != 0 {
                continue;
            }
            let a = &*(ace as *const ACCESS_ALLOWED_ACE);
            if a.Mask & WRITES != 0 && !is_trusted((&raw const a.SidStart) as PSID) {
                ok = false;
                break;
            }
        }
        LocalFree(sd);
        ok
    }
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, null(), 0, bytes.as_ptr(), bytes.len() as u32, out.as_mut_ptr(), 32) };
    out
}

pub fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// The digest pinned for `name` in `pins`' text.
fn pinned(pins: &str, name: &str) -> Option<String> {
    pins.lines().filter_map(|l| l.split_once(' ')).find(|(f, _)| f.trim().eq_ignore_ascii_case(name)).map(|(_, d)| d.trim().to_ascii_lowercase())
}

/// A file opened for reading with nobody able to write it, and its bytes.
struct Locked(HANDLE);

impl Drop for Locked {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn lock(path: &Path) -> Option<(Locked, Vec<u8>)> {
    unsafe {
        let h = CreateFileW(wide(path).as_ptr(), GENERIC_READ, FILE_SHARE_READ, null(), OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, null_mut());
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let f = Locked(h);
        let mut size = 0i64;
        if GetFileSizeEx(h, &mut size) == 0 || !(0..64 << 20).contains(&size) {
            return None;
        }
        let mut bytes = vec![0u8; size as usize];
        let mut read = 0u32;
        (ReadFile(h, bytes.as_mut_ptr(), bytes.len() as u32, &mut read, null_mut()) != 0 && read as usize == bytes.len()).then_some((f, bytes))
    }
}

/// The module checked and held: loadable until dropped.
pub struct Module {
    _file: Locked,
    pub path: PathBuf,
}

impl Module {
    /// `name` in `dir`, refused unless the folder, the pins and the file are the administrators' own and the file's
    /// digest is the pinned one.
    pub fn open(dir: &Path, name: &str) -> Result<Self, Refused> {
        let path = dir.join(name);
        let pins_path = dir.join(PINS);
        for p in [dir, &pins_path, &path] {
            if !p.exists() {
                return Err(Refused::Missing(p.display().to_string()));
            }
            if !admin_only(p) {
                return Err(Refused::Writable(p.display().to_string()));
            }
        }
        let (_pins_lock, pins) = lock(&pins_path).ok_or_else(|| Refused::Missing(pins_path.display().to_string()))?;
        let want = pinned(&String::from_utf8_lossy(&pins), name).ok_or_else(|| Refused::Missing(format!("{name} in {PINS}")))?;
        let (file, bytes) = lock(&path).ok_or_else(|| Refused::Missing(path.display().to_string()))?;
        if hex(&sha256(&bytes)) != want {
            return Err(Refused::Digest(path.display().to_string()));
        }
        Ok(Self { _file: file, path })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_is_the_standard_one() {
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn a_pin_is_found_by_file_name() {
        let pins = "arasaka-winmod64.dll AB12\r\narasaka-winmod32.dll cd34\n";
        assert_eq!(pinned(pins, MODULE_64).as_deref(), Some("ab12"));
        assert_eq!(pinned(pins, MODULE_32).as_deref(), Some("cd34"));
        assert_eq!(pinned(pins, "other.dll"), None);
    }

    #[test]
    fn a_folder_the_user_writes_is_refused() {
        let dir = std::env::temp_dir().join(format!("winfx-trust-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(MODULE_64), b"x").unwrap();
        std::fs::write(dir.join(PINS), format!("{MODULE_64} {}\n", hex(&sha256(b"x")))).unwrap();
        assert!(!admin_only(&dir));
        assert!(matches!(Module::open(&dir, MODULE_64), Err(Refused::Writable(_))));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(admin_only(Path::new(r"C:\Windows\System32\kernel32.dll")));
    }
}
