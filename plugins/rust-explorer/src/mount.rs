//! Disk images mounted by the virtual disk API, as Explorer's "Mount" does but without it: shell32's verb opens an
//! Explorer window on the new drive. The image stays mounted after this process ends, until it is ejected.
use std::path::Path;
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, ERROR_PRIVILEGE_NOT_HELD, HANDLE, INVALID_HANDLE_VALUE},
    Storage::{
        FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetLogicalDrives, OPEN_EXISTING},
        Vhd::*,
    },
    System::{IO::DeviceIoControl, Ioctl::{IOCTL_STORAGE_GET_DEVICE_NUMBER, STORAGE_DEVICE_NUMBER}},
};

/// The kind of virtual disk an image file holds; None for any other file. Windows mounts `.img` as an ISO.
pub fn kind(p: &Path) -> Option<u32> {
    match p.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "iso" | "img" => Some(VIRTUAL_STORAGE_TYPE_DEVICE_ISO),
        "vhd" => Some(VIRTUAL_STORAGE_TYPE_DEVICE_VHD),
        "vhdx" => Some(VIRTUAL_STORAGE_TYPE_DEVICE_VHDX),
        _ => None,
    }
}

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

struct Disk(HANDLE);
impl Drop for Disk {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn open(p: &Path, ty: u32, access: VIRTUAL_DISK_ACCESS_MASK) -> Result<Disk, u32> {
    let st = VIRTUAL_STORAGE_TYPE { DeviceId: ty, VendorId: VIRTUAL_STORAGE_TYPE_VENDOR_MICROSOFT };
    let mut h = std::ptr::null_mut();
    match unsafe { OpenVirtualDisk(&st, w(&p.to_string_lossy()).as_ptr(), access, OPEN_VIRTUAL_DISK_FLAG_NONE, std::ptr::null(), &mut h) } {
        0 => Ok(Disk(h)),
        e => Err(e),
    }
}

/// Attaches the image for good: an ISO read-only. Err with the Win32 error.
pub fn attach(p: &Path) -> Result<(), u32> {
    let ty = kind(p).ok_or(ERROR_INVALID_PARAMETER)?;
    let iso = ty == VIRTUAL_STORAGE_TYPE_DEVICE_ISO;
    let d = open(p, ty, if iso { VIRTUAL_DISK_ACCESS_READ } else { VIRTUAL_DISK_ACCESS_ALL })?;
    let flags = ATTACH_VIRTUAL_DISK_FLAG_PERMANENT_LIFETIME | if iso { ATTACH_VIRTUAL_DISK_FLAG_READ_ONLY } else { 0 };
    match unsafe { AttachVirtualDisk(d.0, std::ptr::null_mut(), flags, 0, std::ptr::null(), std::ptr::null()) } {
        0 => Ok(()),
        e => Err(e),
    }
}

/// The attach needs an administrator: asked through UAC, the elevated copy attaching and ending.
pub fn needs_admin(e: u32) -> bool {
    e == ERROR_ACCESS_DENIED || e == ERROR_PRIVILEGE_NOT_HELD
}

/// `\\.\CdRom1` -> (CD-ROM device type, 1); `\\.\PhysicalDrive3` -> (disk, 3).
fn device_of(path: &str) -> Option<(u32, u32)> {
    const CD_ROM: u32 = 2;
    const DISK: u32 = 7;
    let name = path.rsplit('\\').next()?.to_ascii_lowercase();
    let (ty, n) = if let Some(n) = name.strip_prefix("cdrom") { (CD_ROM, n) } else { (DISK, name.strip_prefix("physicaldrive")?) };
    Some((ty, n.parse().ok()?))
}

/// The drive letter the attached image `p` got, waiting a while for Windows to mount its volume.
pub fn letter(p: &Path) -> Option<char> {
    let d = open(p, kind(p)?, VIRTUAL_DISK_ACCESS_GET_INFO).ok()?;
    let mut buf = [0u16; 260];
    let mut size = (buf.len() * 2) as u32;
    if unsafe { GetVirtualDiskPhysicalPath(d.0, &mut size, buf.as_mut_ptr()) } != 0 {
        return None;
    }
    let want = device_of(&String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]))?;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let mask = unsafe { GetLogicalDrives() };
        if let Some(l) = (0..26u8).filter(|i| mask & (1 << i) != 0).map(|i| (b'A' + i) as char).find(|&l| number(l) == Some(want)) {
            return Some(l);
        }
        if std::time::Instant::now() >= until {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// The storage device behind drive `l`, as (device type, number).
fn number(l: char) -> Option<(u32, u32)> {
    unsafe {
        let h = CreateFileW(w(&format!(r"\\.\{l}:")).as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut());
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut n: STORAGE_DEVICE_NUMBER = std::mem::zeroed();
        let mut got = 0;
        let ok = DeviceIoControl(h, IOCTL_STORAGE_GET_DEVICE_NUMBER, std::ptr::null(), 0, (&mut n as *mut STORAGE_DEVICE_NUMBER).cast(), size_of::<STORAGE_DEVICE_NUMBER>() as u32, &mut got, std::ptr::null_mut());
        CloseHandle(h);
        (ok != 0).then_some((n.DeviceType, n.DeviceNumber))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_are_told_by_their_extension() {
        assert_eq!(kind(Path::new(r"C:\a\b.ISO")), Some(VIRTUAL_STORAGE_TYPE_DEVICE_ISO));
        assert_eq!(kind(Path::new("c.img")), Some(VIRTUAL_STORAGE_TYPE_DEVICE_ISO));
        assert_eq!(kind(Path::new("d.vhdx")), Some(VIRTUAL_STORAGE_TYPE_DEVICE_VHDX));
        assert_eq!(kind(Path::new("e.vhd")), Some(VIRTUAL_STORAGE_TYPE_DEVICE_VHD));
        assert_eq!(kind(Path::new("f.zip")), None);
    }

    #[test]
    fn the_attached_device_is_read_from_its_path() {
        assert_eq!(device_of(r"\\.\CdRom1"), Some((2, 1)));
        assert_eq!(device_of(r"\\.\PhysicalDrive12"), Some((7, 12)));
        assert_eq!(device_of(r"\\.\Volume{x}"), None);
    }
}
