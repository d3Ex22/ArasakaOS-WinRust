//! What the status bar shows about the machine: network, Bluetooth radio and the sound outputs.
use std::{
    cell::RefCell,
    ffi::c_void,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Devices::{
            Bluetooth::{BLUETOOTH_FIND_RADIO_PARAMS, BluetoothFindFirstRadio, BluetoothFindRadioClose, BluetoothIsConnectable},
            FunctionDiscovery::PKEY_Device_FriendlyName,
        },
        Foundation::{CloseHandle, HANDLE, HWND, LPARAM, PROPERTYKEY, WPARAM},
        Media::Audio::{
            AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE, DEVICE_STATE_ACTIVE, EDataFlow, ERole,
            Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl}, IMMDeviceEnumerator, IMMNotificationClient,
            IMMNotificationClient_Impl, MMDeviceEnumerator, eMultimedia, eRender,
        },
        Networking::NetworkListManager::{INetworkListManager, NetworkListManager},
        System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, STGM_READ},
        UI::WindowsAndMessaging::{PostMessageW, WM_APP},
    },
    core::{GUID, HRESULT, HSTRING, IUnknown, Interface, PCWSTR, Result, implement},
};

#[derive(Clone, Copy, PartialEq, Default)]
pub struct Status {
    pub net: bool,
    pub bt: bool,
    pub mute: bool,
}

/// The network is asked this often: the service answers over RPC. Its own events are no way out: the process hangs as it
/// ends while they are heard. Windows tells of the sound's changes; it is asked as often all the same, should its service
/// have started again without us.
const ASK_EVERY: Duration = Duration::from_secs(5);
const BT_EVERY: Duration = Duration::from_secs(15);
/// How long a radio takes to settle once switched.
const BT_SETTLES: Duration = Duration::from_secs(5);

static SOUND_CHANGED: AtomicBool = AtomicBool::new(false);

#[implement(IAudioEndpointVolumeCallback)]
struct SoundChanges;

impl IAudioEndpointVolumeCallback_Impl for SoundChanges_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        SOUND_CHANGED.store(true, Relaxed);
        Ok(())
    }
}

/// The status bar's signs changed.
pub const WM_STATUS: u32 = WM_APP + 21;
/// A volume key was carried out: the level shows.
pub const WM_LEVEL: u32 = WM_APP + 22;

/// The start waits this long for the first answer, for the bar to come with the right signs.
const FIRST_ANSWER: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Change {
    Step(bool),
    Set(u32),
    Mute,
}

/// What to read of the machine.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct Read {
    net: bool,
    bt: bool,
    level: bool,
    outputs: bool,
}

enum Ask {
    Read(Read),
    /// `true`: asked by a volume key.
    Volume(Change, bool),
    Output(String),
}

/// The default output's level and mute, none without one, and the active outputs.
#[derive(Clone, PartialEq, Default)]
pub struct Sound {
    pub level: Option<(u32, bool)>,
    pub outputs: Vec<Output>,
}

/// What is known of the machine: as last read, with the changes asked since.
struct Seen {
    status: Status,
    sound: Sound,
    /// The changes asked so far: a read made before the last of them is not shown.
    changes: u32,
}

static SEEN: Mutex<Seen> = Mutex::new(Seen { status: Status { net: false, bt: false, mute: false }, sound: Sound { level: None, outputs: Vec::new() }, changes: 0 });
static DUE: Mutex<Due> = Mutex::new(Due { net: None, bt: None, bt_eager: None, sound: None, outputs: None });
static ASKED: OnceLock<mpsc::Sender<Ask>> = OnceLock::new();
/// A read is asked and not answered yet: a service or a driver that hangs gets no second one.
static READING: AtomicBool = AtomicBool::new(false);

/// When each thing was last asked.
struct Due {
    net: Option<Instant>,
    bt: Option<Instant>,
    /// Until when the radio is asked every time.
    bt_eager: Option<Instant>,
    sound: Option<Instant>,
    /// The `OUTPUTS` count then.
    outputs: Option<u32>,
}

impl Due {
    /// What to read at `now`, if anything; `heard`: Windows told of a change of volume. The radio's driver can take tens
    /// of ms when the radio sleeps, so it is asked every 15 s, or at each read for a few seconds after a switch.
    fn next(&mut self, now: Instant, heard: bool, outputs: u32) -> Option<Read> {
        let old = |at: Option<Instant>, every| at.is_none_or(|t| now - t >= every);
        let moved = self.outputs != Some(outputs);
        let read = Read {
            net: old(self.net, ASK_EVERY),
            bt: old(self.bt, BT_EVERY) || self.bt_eager.is_some_and(|e| now < e),
            level: heard || moved || old(self.sound, ASK_EVERY),
            outputs: moved,
        };
        for (at, read) in [(&mut self.net, read.net), (&mut self.bt, read.bt), (&mut self.sound, read.level)] {
            if read {
                *at = Some(now);
            }
        }
        self.outputs = Some(outputs);
        (read != Read::default()).then_some(read)
    }
}

/// Starts the thread that asks the machine, `WM_STATUS` and `WM_LEVEL` going to `host`: its services and drivers can
/// take seconds to answer. What it read first.
pub fn start(host: HWND) -> Status {
    let (tx, rx) = mpsc::channel();
    let (tell, told) = mpsc::channel();
    let host = host.0 as isize;
    if ASKED.set(tx).is_ok() {
        std::thread::spawn(move || serve(rx, host, tell));
        ask();
        let _ = told.recv_timeout(FIRST_ANSWER);
    }
    last()
}

fn serve(asked: mpsc::Receiver<Ask>, host: isize, tell: mpsc::Sender<()>) {
    let network: Option<INetworkListManager> = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL).ok()
    };
    let post = |msg| {
        let _ = unsafe { PostMessageW(Some(HWND(host as *mut _)), msg, WPARAM(0), LPARAM(0)) };
    };
    let mut done = 0;
    for ask in asked {
        let asked_read = matches!(ask, Ask::Read(_));
        let (read, key) = match ask {
            Ask::Read(read) => (read, false),
            Ask::Volume(c, key) => {
                carry_out(c);
                done += 1;
                (Read { level: true, ..Read::default() }, key)
            }
            Ask::Output(id) => {
                set_output(&id);
                OUTPUTS.fetch_add(1, Relaxed);
                done += 1;
                (Read { level: true, outputs: true, ..Read::default() }, false)
            }
        };
        let net = read.net.then(|| network.as_ref().is_some_and(|n| unsafe { n.IsConnected() }.is_ok_and(|v| v.as_bool())));
        let bt = read.bt.then(bluetooth_on);
        let level = read.level.then(level);
        let outputs = read.outputs.then(outputs);
        let (signs, sound) = {
            let mut s = SEEN.lock().unwrap();
            let (status, was) = (s.status, s.sound.clone());
            s.status.net = net.unwrap_or(status.net);
            s.status.bt = bt.unwrap_or(status.bt);
            if s.changes == done {
                s.sound.level = level.unwrap_or(was.level);
                s.sound.outputs = outputs.unwrap_or_else(|| was.outputs.clone());
                s.status.mute = s.sound.level.is_some_and(|l| l.1);
            }
            (s.status != status, s.sound != was)
        };
        if asked_read {
            READING.store(false, Relaxed);
        }
        if signs {
            post(WM_STATUS);
        }
        if sound {
            crate::flyout::ready();
        }
        if key {
            post(WM_LEVEL);
        }
        let _ = tell.send(());
    }
}

/// Asks for what is due, each second from the bar's clock.
pub fn ask() {
    if !READING.load(Relaxed) && let Some(read) = DUE.lock().unwrap().next(Instant::now(), SOUND_CHANGED.swap(false, Relaxed), OUTPUTS.load(Relaxed)) {
        send_read(read);
    }
}

/// Asks for the sound now, for its panel.
pub fn ask_sound() {
    if !READING.load(Relaxed) {
        send_read(Read { level: true, outputs: true, ..Read::default() });
    }
}

fn send_read(read: Read) {
    if let Some(tx) = ASKED.get() {
        READING.store(true, Relaxed);
        let _ = tx.send(Ask::Read(read));
    }
}

pub fn last() -> Status {
    SEEN.lock().unwrap().status
}

pub fn sound() -> Sound {
    SEEN.lock().unwrap().sound.clone()
}

/// The radio is being switched: it is asked at each read until it settled.
pub fn bt_changed() {
    DUE.lock().unwrap().bt_eager = Some(Instant::now() + BT_SETTLES);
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
fn level() -> Option<(u32, bool)> {
    with_output(|v| unsafe { Ok(((v.GetMasterVolumeLevelScalar()? * FULL as f32).round() as u32, v.GetMute()?.as_bool())) })
}

/// Windows' own step: 2 points, landing on even values.
fn stepped(v: u32, up: bool) -> u32 {
    if up { (v / 2 + 1) * 2 } else { ((v + 1) / 2).saturating_sub(1) * 2 }.min(FULL)
}

/// `level` once `c` is carried out. Going up unmutes, as with Windows' volume keys.
fn changed((v, mute): (u32, bool), c: Change) -> (u32, bool) {
    match c {
        Change::Step(up) => (stepped(v, up), mute && !up),
        Change::Set(v) => (v.min(FULL), mute && v == 0),
        Change::Mute => (v, !mute),
    }
}

fn carry_out(c: Change) {
    with_output(|v| unsafe {
        let was = ((v.GetMasterVolumeLevelScalar()? * FULL as f32).round() as u32, v.GetMute()?.as_bool());
        let (to, mute) = changed(was, c);
        if c != Change::Mute {
            v.SetMasterVolumeLevelScalar(to as f32 / FULL as f32, std::ptr::null())?;
        }
        if mute != was.1 {
            let _ = v.SetMute(mute, std::ptr::null());
        }
        Ok(())
    });
}

/// What was asked shows at once, the machine's own answer after it.
fn change(c: Change, key: bool) {
    let Some(tx) = ASKED.get() else { return };
    let mut s = SEEN.lock().unwrap();
    s.sound.level = s.sound.level.map(|l| changed(l, c));
    s.changes += 1;
    let _ = tx.send(Ask::Volume(c, key));
}

/// One step up or down; `key`: asked by a volume key, whose level shows.
pub fn step(up: bool, key: bool) {
    change(Change::Step(up), key);
}

pub fn set_level(level: u32) {
    change(Change::Set(level), false);
}

pub fn toggle_mute(key: bool) {
    change(Change::Mute, key);
}

/// Makes `id` the default output.
pub fn choose_output(id: &str) {
    let Some(tx) = ASKED.get() else { return };
    let mut s = SEEN.lock().unwrap();
    s.sound.outputs.iter_mut().for_each(|o| o.default = o.id == id);
    s.changes += 1;
    let _ = tx.send(Ask::Output(id.to_string()));
}

#[derive(Clone, PartialEq)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub default: bool,
}

/// The active sound outputs, the default one marked.
fn outputs() -> Vec<Output> {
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
fn set_output(id: &str) {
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn each_thing_is_asked_in_its_own_time() {
        let (t, s) = (Instant::now(), Duration::from_secs);
        let mut due = Due { net: None, bt: None, bt_eager: None, sound: None, outputs: None };
        assert_eq!(due.next(t, false, 0), Some(Read { net: true, bt: true, level: true, outputs: true }));
        assert_eq!(due.next(t + s(1), false, 0), None, "nothing is due: the thread is not woken");
        assert_eq!(due.next(t + s(2), true, 0), Some(Read { level: true, ..Read::default() }));
        assert_eq!(due.next(t + s(3), false, 1), Some(Read { level: true, outputs: true, ..Read::default() }), "a headset came");
        assert_eq!(due.next(t + s(5), false, 1), Some(Read { net: true, ..Read::default() }));
        due.bt_eager = Some(t + s(7));
        assert_eq!(due.next(t + s(6), false, 1), Some(Read { bt: true, ..Read::default() }));
        assert_eq!(due.next(t + s(7), false, 1), None);
        assert!(due.next(t + s(21), false, 1).unwrap().bt);
    }

    #[test]
    fn a_change_of_volume_shows_before_the_machine_answers() {
        assert_eq!(changed((50, true), Change::Step(true)), (52, false));
        assert_eq!(changed((50, true), Change::Step(false)), (48, true));
        assert_eq!(changed((50, true), Change::Set(30)), (30, false));
        assert_eq!(changed((50, true), Change::Set(0)), (0, true));
        assert_eq!(changed((50, false), Change::Mute), (50, true));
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
