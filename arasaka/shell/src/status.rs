//! What the status bar shows about the machine: network, Bluetooth radio and the sound outputs.
use std::{
    cell::RefCell,
    ffi::c_void,
    sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
};
use windows::{
    Win32::{
        Devices::{
            Bluetooth::{BLUETOOTH_FIND_RADIO_PARAMS, BluetoothFindFirstRadio, BluetoothFindRadioClose, BluetoothIsConnectable},
            FunctionDiscovery::PKEY_Device_FriendlyName,
        },
        Foundation::{CloseHandle, HANDLE, PROPERTYKEY},
        Media::Audio::{
            AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE, DEVICE_STATE_ACTIVE, EDataFlow, ERole,
            Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl}, IMMDeviceEnumerator, IMMNotificationClient,
            IMMNotificationClient_Impl, MMDeviceEnumerator, eMultimedia, eRender,
        },
        Networking::NetworkListManager::{INetworkListManager, NetworkListManager},
        System::Com::{CLSCTX_ALL, CoCreateInstance, STGM_READ},
    },
    core::{GUID, HRESULT, HSTRING, IUnknown, Interface, PCWSTR, Result, implement},
};

#[derive(Clone, Copy, PartialEq, Default)]
pub struct Status {
    pub net: bool,
    pub bt: bool,
    pub mute: bool,
}

use std::time::{Duration, Instant};

/// The network is asked this often: the service answers over RPC. Its own events are no way out: the process hangs as it
/// ends while they are heard. Windows tells of the sound's changes; it is asked as often all the same, should its service
/// have started again without us.
const ASK_EVERY: Duration = Duration::from_secs(5);

static SOUND_CHANGED: AtomicBool = AtomicBool::new(false);

#[implement(IAudioEndpointVolumeCallback)]
struct SoundChanges;

impl IAudioEndpointVolumeCallback_Impl for SoundChanges_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        SOUND_CHANGED.store(true, Relaxed);
        Ok(())
    }
}

pub struct Probe {
    network: Option<INetworkListManager>,
    net_at: Option<Instant>,
    /// When the sound was asked, and the `OUTPUTS` count then.
    sound_at: Option<Instant>,
    outputs: u32,
    /// The last read.
    pub last: Status,
}

impl Probe {
    pub fn new() -> Self {
        Self { network: unsafe { CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL) }.ok(), net_at: None, sound_at: None, outputs: 0, last: Status::default() }
    }

    pub fn read(&mut self) -> Status {
        let Status { mut net, mut mute, .. } = self.last;
        if self.net_at.is_none_or(|t| t.elapsed() >= ASK_EVERY) {
            net = self.network.as_ref().is_some_and(|n| unsafe { n.IsConnected() }.is_ok_and(|v| v.as_bool()));
            self.net_at = Some(Instant::now());
        }
        let outputs = OUTPUTS.load(Relaxed);
        if SOUND_CHANGED.swap(false, Relaxed) || outputs != self.outputs || self.sound_at.is_none_or(|t| t.elapsed() >= ASK_EVERY) {
            mute = level().is_some_and(|l| l.1);
            (self.sound_at, self.outputs) = (Some(Instant::now()), outputs);
        }
        self.last = Status { net, bt: bluetooth_seen(), mute };
        self.last
    }
}

thread_local! {
    /// The radio as last asked of its driver, when, and until when to ask every time: the driver can take tens of ms
    /// when the radio sleeps, so it is asked every 15 s, or at each read for a few seconds after a switch.
    static BT: std::cell::Cell<(Option<Instant>, bool, Option<Instant>)> = const { std::cell::Cell::new((None, false, None)) };
}

fn bluetooth_seen() -> bool {
    let (at, on, eager) = BT.get();
    let now = Instant::now();
    if at.is_some_and(|t| now - t < Duration::from_secs(15)) && eager.is_none_or(|e| now >= e) {
        return on;
    }
    let on = bluetooth_on();
    BT.set((Some(now), on, eager.filter(|&e| now < e)));
    on
}

/// The radio is being switched: the next reads ask its driver until it settled.
pub fn bt_changed() {
    let (at, on, _) = BT.get();
    BT.set((at, on, Some(Instant::now() + Duration::from_secs(5))));
}

/// A radio that is switched off in Windows stops being connectable.
fn bluetooth_on() -> bool {
    let params = BLUETOOTH_FIND_RADIO_PARAMS { dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32 };
    let mut radio = HANDLE::default();
    let Ok(find) = (unsafe { BluetoothFindFirstRadio(&params, &mut radio) }) else { return false };
    let on = unsafe { BluetoothIsConnectable(Some(radio)) }.as_bool();
    unsafe {
        let _ = CloseHandle(radio);
        let _ = BluetoothFindRadioClose(find);
    }
    on
}

thread_local! {
    /// The enumerator, with the client it tells of output changes, which must live as long as it.
    static DEVICES: std::cell::OnceCell<Option<(IMMDeviceEnumerator, IMMNotificationClient)>> = const { std::cell::OnceCell::new() };
    /// The default output's volume, and the `OUTPUTS` count it was asked at.
    static OUTPUT: RefCell<Option<(u32, IAudioEndpointVolume)>> = const { RefCell::new(None) };
    /// Hears the volume of each output in turn.
    static LISTENER: IAudioEndpointVolumeCallback = SoundChanges.into();
}

/// Counts the changes of outputs Windows told of: a headset plugged in becomes the default.
static OUTPUTS: AtomicU32 = AtomicU32::new(0);

#[implement(IMMNotificationClient)]
struct Changes;

impl IMMNotificationClient_Impl for Changes_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        OUTPUTS.fetch_add(1, Relaxed);
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        OUTPUTS.fetch_add(1, Relaxed);
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        OUTPUTS.fetch_add(1, Relaxed);
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

fn devices() -> Result<IMMDeviceEnumerator> {
    let e = DEVICES.with(|d| {
        d.get_or_init(|| unsafe {
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let client: IMMNotificationClient = Changes.into();
            let _ = e.RegisterEndpointNotificationCallback(&client);
            Some((e, client))
        })
        .as_ref()
        .map(|d| d.0.clone())
    });
    e.ok_or_else(|| windows::core::Error::from_hresult(HRESULT(-1)))
}

/// `f` on the default output, kept between calls until Windows tells of a change; asked again once when it failed.
fn with_output<T>(f: impl Fn(&IAudioEndpointVolume) -> Result<T>) -> Option<T> {
    let fresh = || -> Result<IAudioEndpointVolume> {
        let changes = OUTPUTS.load(Relaxed);
        let v: IAudioEndpointVolume = unsafe { devices()?.GetDefaultAudioEndpoint(eRender, eMultimedia)?.Activate(CLSCTX_ALL, None)? };
        LISTENER.with(|l| unsafe {
            if let Some((_, old)) = OUTPUT.replace(Some((changes, v.clone()))) {
                let _ = old.UnregisterControlChangeNotify(l);
            }
            let _ = v.RegisterControlChangeNotify(l);
        });
        Ok(v)
    };
    let kept = OUTPUT.with_borrow(|o| o.as_ref().filter(|o| o.0 == OUTPUTS.load(Relaxed)).map(|o| o.1.clone()));
    if let Some(r) = kept.and_then(|v| f(&v).ok()) {
        return Some(r);
    }
    f(&fresh().ok()?).ok()
}

/// A device's id, its buffer given back to COM.
fn id_of(d: &windows::Win32::Media::Audio::IMMDevice) -> String {
    unsafe {
        let Ok(p) = d.GetId() else { return String::new() };
        let s = p.to_string().unwrap_or_default();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s
    }
}

/// The volume at its loudest: levels run from 0 to it.
pub const FULL: u32 = 100;

/// Volume from 0 to `FULL`, and mute.
pub fn level() -> Option<(u32, bool)> {
    with_output(|v| unsafe { Ok(((v.GetMasterVolumeLevelScalar()? * FULL as f32).round() as u32, v.GetMute()?.as_bool())) })
}

/// Windows' own step: 2 points, landing on even values.
fn stepped(v: u32, up: bool) -> u32 {
    if up { (v / 2 + 1) * 2 } else { ((v + 1) / 2).saturating_sub(1) * 2 }.min(FULL)
}

/// A change of ours: the next read shows it without waiting for Windows to tell of it.
fn change(f: impl Fn(&IAudioEndpointVolume) -> Result<()>) {
    with_output(f);
    SOUND_CHANGED.store(true, Relaxed);
}

/// Going up unmutes, as with Windows' volume keys.
pub fn step(up: bool) {
    change(|v| unsafe {
        let now = v.GetMasterVolumeLevelScalar()?;
        v.SetMasterVolumeLevelScalar(stepped((now * FULL as f32).round() as u32, up) as f32 / FULL as f32, std::ptr::null())?;
        if up {
            let _ = v.SetMute(false, std::ptr::null());
        }
        Ok(())
    });
}

pub fn set_level(level: u32) {
    change(|v| unsafe {
        v.SetMasterVolumeLevelScalar(level.min(FULL) as f32 / FULL as f32, std::ptr::null())?;
        if level > 0 {
            let _ = v.SetMute(false, std::ptr::null());
        }
        Ok(())
    });
}

pub struct Output {
    pub id: String,
    pub name: String,
    pub default: bool,
}

/// The active sound outputs, the default one marked.
pub fn outputs() -> Vec<Output> {
    let read = || -> Result<Vec<Output>> {
        unsafe {
            let e = devices()?;
            let default = e.GetDefaultAudioEndpoint(eRender, eMultimedia).map(|d| id_of(&d)).unwrap_or_default();
            let all = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            let mut out = Vec::new();
            for i in 0..all.GetCount()? {
                let d = all.Item(i)?;
                let id = id_of(&d);
                let name = d.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?.to_string();
                out.push(Output { default: id == default, id, name });
            }
            Ok(out)
        }
    };
    read().unwrap_or_default()
}

/// Makes `id` the default output for every role, through the undocumented IPolicyConfig that Windows' own sound
/// settings use; there is no public API for it.
pub fn set_output(id: &str) {
    const CLSID: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const IID: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
    type SetDefault = unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT;
    let id = HSTRING::from(id);
    unsafe {
        let Ok(unknown) = CoCreateInstance::<_, IUnknown>(&CLSID, None, CLSCTX_ALL) else { return };
        let mut p = std::ptr::null_mut();
        if unknown.query(&IID, &mut p).is_err() || p.is_null() {
            return;
        }
        let vtable = *(p as *const *const usize);
        // SetDefaultEndpoint is the 11th method after IUnknown's three
        let set: SetDefault = std::mem::transmute(*vtable.add(13));
        for role in 0..3 {
            let _ = set(p, PCWSTR(id.as_ptr()), role);
        }
        let _ = IUnknown::from_raw(p);
    }
}

pub fn toggle_mute() {
    change(|v| unsafe { v.SetMute(!v.GetMute()?.as_bool(), std::ptr::null()) });
}

#[cfg(test)]
mod tests {
    /// Only listens: nothing of the machine's sound changes.
    #[test]
    fn windows_takes_the_listener() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        if let Some(heard) = super::with_output(|v| super::LISTENER.with(|l| unsafe { Ok(v.RegisterControlChangeNotify(l).is_ok()) })) {
            assert!(heard);
        }
    }

    #[test]
    fn steps_land_on_even_values() {
        assert_eq!(super::stepped(50, true), 52);
        assert_eq!(super::stepped(51, true), 52);
        assert_eq!(super::stepped(50, false), 48);
        assert_eq!(super::stepped(51, false), 50);
        assert_eq!(super::stepped(1, false), 0);
        assert_eq!(super::stepped(0, false), 0);
        assert_eq!(super::stepped(99, true), 100);
        assert_eq!(super::stepped(100, true), 100);
    }
}
