//! The Wi-Fi and Bluetooth radios through Windows' radio manager, as WinRust's quick settings do, and the paired
//! Bluetooth devices with their connection, as the old theme listed them. The calls wait, so they run on a thread.
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicI8, Ordering::Relaxed},
};
use windows::Devices::{
    Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice},
    Enumeration::DeviceInformation,
    Radios::{Radio, RadioKind, RadioState},
};

/// -1: no such radio or not read yet, 0 off, 1 on.
static WIFI: AtomicI8 = AtomicI8::new(-1);
static BT: AtomicI8 = AtomicI8::new(-1);
static BUSY: AtomicBool = AtomicBool::new(false);
static AGAIN: AtomicBool = AtomicBool::new(false);
/// A read asked for the paired devices too.
static WITH_DEVICES: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: String,
    pub connected: bool,
}

/// None until the first read.
pub static DEVICES: Mutex<Option<Vec<Device>>> = Mutex::new(None);
/// The device being connected or disconnected.
static JOINING: Mutex<Option<String>> = Mutex::new(None);

pub fn joining() -> Option<String> {
    JOINING.lock().unwrap().clone()
}

/// Connects a paired audio device, or disconnects it, the way Windows' Sound settings do: a one-shot request to its
/// Bluetooth audio driver. A device with no audio driver opens the Bluetooth settings instead.
pub fn toggle(d: Device) {
    {
        let mut busy = JOINING.lock().unwrap();
        if busy.is_some() {
            return;
        }
        *busy = Some(d.name.clone());
    }
    crate::flyout::ready();
    std::thread::spawn(move || {
        mta();
        let done = audio_link(&d.name, !d.connected);
        *JOINING.lock().unwrap() = None;
        if !done {
            crate::apps::open("ms-settings:bluetooth");
        }
        refresh(true);
    });
}

/// Sends the reconnect or disconnect request to the Bluetooth audio filters named after `name`; false when none took it.
fn audio_link(name: &str, connect: bool) -> bool {
    use windows::{
        Win32::{
            Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
            Media::{
                Audio::{DEVICE_STATE, DEVICE_STATEMASK_ALL, IDeviceTopology, IMMDevice, IMMDeviceEnumerator, IPart, MMDeviceEnumerator, eAll},
                KernelStreaming::{IKsControl, KSIDENTIFIER, KSIDENTIFIER_0, KSIDENTIFIER_0_0, KSPROPERTY_ONESHOT_DISCONNECT, KSPROPERTY_ONESHOT_RECONNECT, KSPROPERTY_TYPE_GET, KSPROPSETID_BtAudio},
            },
            System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ},
        },
        core::{Interface, PCWSTR},
    };
    // an endpoint's first connector leads to the driver filter behind it
    let filter = |en: &IMMDeviceEnumerator, ep: &IMMDevice| -> Option<IMMDevice> {
        unsafe {
            let topology: IDeviceTopology = ep.Activate(CLSCTX_ALL, None).ok()?;
            let part: IPart = topology.GetConnector(0).ok()?.GetConnectedTo().ok()?.cast().ok()?;
            let id = part.GetTopologyObject().ok()?.GetDeviceId().ok()?;
            let dev = en.GetDevice(PCWSTR(id.0)).ok();
            CoTaskMemFree(Some(id.0 as _));
            dev
        }
    };
    let Ok(en) = (unsafe { CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) }) else { return false };
    let Ok(all) = (unsafe { en.EnumAudioEndpoints(eAll, DEVICE_STATE(DEVICE_STATEMASK_ALL)) }) else { return false };
    let id = if connect { KSPROPERTY_ONESHOT_RECONNECT } else { KSPROPERTY_ONESHOT_DISCONNECT };
    let prop = KSIDENTIFIER { Anonymous: KSIDENTIFIER_0 { Anonymous: KSIDENTIFIER_0_0 { Set: KSPROPSETID_BtAudio, Id: id.0 as u32, Flags: KSPROPERTY_TYPE_GET } } };
    let mut done = false;
    let paired: Vec<String> = DEVICES.lock().unwrap().iter().flatten().map(|d| d.name.clone()).collect();
    for i in 0..unsafe { all.GetCount() }.unwrap_or(0) {
        let Some(f) = unsafe { all.Item(i) }.ok().and_then(|ep| filter(&en, &ep)) else { continue };
        let named = unsafe { f.OpenPropertyStore(STGM_READ).and_then(|p| p.GetValue(&PKEY_Device_FriendlyName)) }.is_ok_and(|v| is_of(&v.to_string(), name, &paired));
        let Some(ks) = named.then(|| unsafe { f.Activate::<IKsControl>(CLSCTX_ALL, None) }.ok()).flatten() else { continue };
        let mut got = 0u32;
        done |= unsafe { ks.KsProperty(&prop, size_of::<KSIDENTIFIER>() as u32, std::ptr::null_mut(), 0, &mut got) }.is_ok();
    }
    done
}

/// Whether the audio filter called `filter` is the device `name`'s: Windows adds words around the name, which another
/// of the `paired` ones may begin with.
fn is_of(filter: &str, name: &str, paired: &[String]) -> bool {
    filter.contains(name) && !paired.iter().any(|p| p.len() > name.len() && p.contains(name) && filter.contains(p.as_str()))
}

fn mta() {
    // WinRT calls fail at once on a thread without COM
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
}

fn radios() -> Vec<Radio> {
    let _ = Radio::RequestAccessAsync().and_then(|a| a.join());
    Radio::GetRadiosAsync().and_then(|a| a.join()).map(|v| v.into_iter().collect()).unwrap_or_default()
}

fn state_of(rs: &[Radio], kind: RadioKind) -> i8 {
    let of: Vec<_> = rs.iter().filter(|r| r.Kind().is_ok_and(|k| k == kind)).collect();
    if of.is_empty() { -1 } else { of.iter().any(|r| r.State().is_ok_and(|s| s == RadioState::On)) as i8 }
}

fn paired() -> Vec<Device> {
    let mut out: Vec<Device> = Vec::new();
    let classic = BluetoothDevice::GetDeviceSelectorFromPairingState(true);
    let le = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true);
    for (selector, is_le) in [(classic, false), (le, true)] {
        let Ok(list) = selector.and_then(|s| DeviceInformation::FindAllAsyncAqsFilter(&s)).and_then(|a| a.join()) else { continue };
        for d in list {
            let (Ok(id), Ok(name)) = (d.Id(), d.Name()) else { continue };
            let status = if is_le {
                BluetoothLEDevice::FromIdAsync(&id).and_then(|a| a.join()).and_then(|b| b.ConnectionStatus())
            } else {
                BluetoothDevice::FromIdAsync(&id).and_then(|a| a.join()).and_then(|b| b.ConnectionStatus())
            };
            let dev = Device { name: name.to_string(), connected: status.is_ok_and(|s| s == BluetoothConnectionStatus::Connected) };
            // a device paired both ways shows once
            match out.iter_mut().find(|o| o.name == dev.name) {
                Some(o) => o.connected |= dev.connected,
                None => out.push(dev),
            }
        }
    }
    out.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

/// Reads the radios again, and the paired devices when `devices` is set.
pub fn refresh(devices: bool) {
    WITH_DEVICES.fetch_or(devices, Relaxed);
    crate::one_at_a_time(&BUSY, &AGAIN, || {
        load(WITH_DEVICES.swap(false, Relaxed));
        crate::flyout::ready();
    });
}

/// The reading itself, on the calling thread: it waits.
pub fn load(devices: bool) {
    mta();
    let rs = radios();
    WIFI.store(state_of(&rs, RadioKind::WiFi), Relaxed);
    BT.store(state_of(&rs, RadioKind::Bluetooth), Relaxed);
    if devices {
        *DEVICES.lock().unwrap() = Some(paired());
    }
}

fn get(a: &AtomicI8) -> Option<bool> {
    match a.load(Relaxed) {
        -1 => None,
        v => Some(v == 1),
    }
}

pub fn wifi() -> Option<bool> {
    get(&WIFI)
}

pub fn bluetooth() -> Option<bool> {
    get(&BT)
}

/// Switches a radio the way Settings does: the WLAN API alone cannot turn on a Wi-Fi radio Windows switched off.
pub fn set(wifi: bool, on: bool) {
    let (kind, cell) = if wifi { (RadioKind::WiFi, &WIFI) } else { (RadioKind::Bluetooth, &BT) };
    // the switch follows the click at once; the read after corrects it
    cell.store(on as i8, Relaxed);
    std::thread::spawn(move || {
        mta();
        let state = if on { RadioState::On } else { RadioState::Off };
        let done = winrust_common::radios::switch(radios().iter().filter(|r| r.Kind().is_ok_and(|k| k == kind)), state);
        if wifi && done != Some(true) {
            crate::wifi::radio_wlan(on);
        }
        refresh(!wifi);
        if wifi {
            crate::wifi::refresh(on);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_is_not_taken_for_one_with_a_longer_name() {
        let paired = ["Buds", "Buds Pro", "Speaker"].map(String::from);
        assert!(is_of("Buds Stereo", "Buds", &paired) && is_of("Headset (Buds Hands-Free AG Audio)", "Buds", &paired));
        assert!(!is_of("Buds Pro Stereo", "Buds", &paired));
        assert!(is_of("Buds Pro Stereo", "Buds Pro", &paired));
        assert!(!is_of("Speaker Stereo", "Buds", &paired));
    }
}
