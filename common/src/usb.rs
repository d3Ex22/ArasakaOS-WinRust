//! USB drives and their safe removal, as Windows' "Safely Remove Hardware" does it: the device is asked to leave through
//! Plug and Play, so its file system writes out what it still holds and refuses while a file is open. Ejecting only the
//! medium (the shell's Eject verb) can take a drive away under writes still in the cache.
use std::{collections::BTreeMap, ptr};
use windows_sys::Win32::{
    Devices::DeviceAndDriverInstallation::*,
    Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{BusTypeUsb, CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, FlushFileBuffers, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW, OPEN_EXISTING},
    System::{IO::DeviceIoControl, Ioctl::*},
};

/// A USB disk and the drive letters on it.
#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub disk: u32,
    pub letters: Vec<char>,
    /// The first volume's label, empty when it has none or no medium is in.
    pub label: String,
}

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// The disk number of a device path (`\\.\E:` or a disk interface), and whether it sits on USB.
fn disk_of(path: &[u16]) -> Option<(u32, bool)> {
    unsafe {
        // no access asked: the medium is not touched, a volume being removed is not mounted again
        let h = CreateFileW(path.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, ptr::null(), OPEN_EXISTING, 0, ptr::null_mut());
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut n = 0u32;
        let mut num: STORAGE_DEVICE_NUMBER = std::mem::zeroed();
        let got = DeviceIoControl(h, IOCTL_STORAGE_GET_DEVICE_NUMBER, ptr::null(), 0, &mut num as *mut _ as _, size_of::<STORAGE_DEVICE_NUMBER>() as u32, &mut n, ptr::null_mut()) != 0;
        let q = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceProperty, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
        let mut d: STORAGE_DEVICE_DESCRIPTOR = std::mem::zeroed();
        let usb = DeviceIoControl(h, IOCTL_STORAGE_QUERY_PROPERTY, &q as *const _ as _, size_of::<STORAGE_PROPERTY_QUERY>() as u32, &mut d as *mut _ as _, size_of::<STORAGE_DEVICE_DESCRIPTOR>() as u32, &mut n, ptr::null_mut()) != 0
            && d.BusType == BusTypeUsb;
        CloseHandle(h);
        got.then_some((num.DeviceNumber, usb))
    }
}

/// The USB disks that have a drive letter, by disk number.
pub fn drives() -> Vec<Drive> {
    let mut by_disk: BTreeMap<u32, Drive> = BTreeMap::new();
    let mask = unsafe { GetLogicalDrives() };
    for letter in (0..26u8).filter(|i| mask & (1 << i) != 0).map(|i| (b'A' + i) as char) {
        // removable and fixed only: network and optical drives never sit on a USB disk to remove
        if !matches!(unsafe { GetDriveTypeW(w(&format!("{letter}:\\")).as_ptr()) }, 2 | 3) {
            continue;
        }
        let Some((disk, true)) = disk_of(&w(&format!(r"\\.\{letter}:"))) else { continue };
        let d = by_disk.entry(disk).or_insert_with(|| Drive { disk, letters: vec![], label: String::new() });
        d.letters.push(letter);
        if d.label.is_empty() {
            let mut b = [0u16; 64];
            if unsafe { GetVolumeInformationW(w(&format!("{letter}:\\")).as_ptr(), b.as_mut_ptr(), 64, ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), 0) } != 0 {
                d.label = String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(0)]);
            }
        }
    }
    by_disk.into_values().collect()
}

/// The device node of disk `disk`.
fn disk_node(disk: u32) -> Option<u32> {
    unsafe {
        let set = SetupDiGetClassDevsW(&GUID_DEVINTERFACE_DISK, ptr::null(), ptr::null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
        if set as isize == -1 {
            return None;
        }
        let mut found = None;
        let mut i = 0;
        loop {
            let mut itf = SP_DEVICE_INTERFACE_DATA { cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..std::mem::zeroed() };
            if SetupDiEnumDeviceInterfaces(set, ptr::null(), &GUID_DEVINTERFACE_DISK, i, &mut itf) == 0 {
                break;
            }
            i += 1;
            // the detail is a header and the path after it: u64 words keep the header aligned
            let mut buf = [0u64; 256];
            let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            let mut info = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..std::mem::zeroed() };
            if SetupDiGetDeviceInterfaceDetailW(set, &itf, detail, size_of_val(&buf) as u32, ptr::null_mut(), &mut info) == 0 {
                continue;
            }
            let path = std::slice::from_raw_parts((*detail).DevicePath.as_ptr(), (size_of_val(&buf) - 4) / 2);
            let path = &path[..=path.iter().position(|&c| c == 0).unwrap_or(path.len() - 1)];
            if disk_of(path).is_some_and(|(n, _)| n == disk) {
                found = Some(info.DevInst);
                break;
            }
        }
        SetupDiDestroyDeviceInfoList(set);
        found
    }
}

/// Why the device is still there.
#[derive(Debug, PartialEq)]
pub enum Kept {
    /// No USB drive has this letter any more: it was pulled out, or removed already.
    Gone,
    /// Windows refused, most often for a file open on it. What it names is a device path, not the program.
    InUse,
}

/// Writes out what the volume still holds in the cache, where Windows lets us open it for writing. The removal below
/// does it too; this is the belt to its braces.
fn flush(letter: char) {
    unsafe {
        let h = CreateFileW(w(&format!(r"\\.\{letter}:")).as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, ptr::null(), OPEN_EXISTING, 0, ptr::null_mut());
        if h != INVALID_HANDLE_VALUE {
            FlushFileBuffers(h);
            CloseHandle(h);
        }
    }
}

/// Asks Windows to remove the USB device that holds drive `letter`, looked up now: the drive may have changed since
/// it was listed. A refusal comes back after a few tries: a window that just listed the drive may hold it a moment.
pub fn eject(letter: char) -> Result<(), Kept> {
    let drive = drives().into_iter().find(|d| d.letters.contains(&letter)).ok_or(Kept::Gone)?;
    drive.letters.iter().for_each(|&l| flush(l));
    let node = disk_node(drive.disk).ok_or(Kept::Gone)?;
    // the disk is a child of the USB mass storage device, which is what can be removed
    let mut parent = 0u32;
    if unsafe { CM_Get_Parent(&mut parent, node, 0) } != CR_SUCCESS {
        return Err(Kept::Gone);
    }
    for _ in 0..3 {
        let mut kind: PNP_VETO_TYPE = PNP_VetoTypeUnknown;
        let r = unsafe { CM_Request_Device_EjectW(parent, &mut kind, ptr::null_mut(), 0, 0) };
        if r == CR_SUCCESS && kind == PNP_VetoTypeUnknown {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
    Err(Kept::InUse)
}

/// The message arasaka-shell takes ejections by, so they end with its note whoever asked: wParam, the drive letter.
pub fn eject_message() -> u32 {
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ID.get_or_init(|| unsafe { windows_sys::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(w("ArasakaOS.Eject").as_ptr()) })
}

/// Hands the ejection of `letter` to arasaka-shell; false when it does not run.
pub fn ask_shell(letter: char) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, HWND_BROADCAST, PostMessageW};
    unsafe { !FindWindowW(w("ArasakaBar").as_ptr(), ptr::null()).is_null() && PostMessageW(HWND_BROADCAST, eject_message(), letter as usize, 0) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lists the USB drives of this machine and finds each one's device node; ejects nothing.
    #[test]
    fn usb_drives_have_a_device_to_remove() {
        for d in drives() {
            println!("disk {} {:?} {:?}", d.disk, d.letters, d.label);
            assert!(disk_node(d.disk).is_some(), "disk {} has no device node", d.disk);
        }
    }
}
