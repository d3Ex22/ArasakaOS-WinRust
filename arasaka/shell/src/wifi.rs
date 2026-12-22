//! Wi-Fi through the WLAN API, as WinRust's flyout does it: the networks around, the current link, joining with a
//! password, forgetting. While Windows hides the networks around from apps, the saved ones and the one in use, which it
//! still tells. The calls wait on the driver, so they run on a thread and the panel paints the last answer.
use std::{
    sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}},
    time::{Duration, Instant},
};
use windows::{
    Networking::Connectivity::{NetworkAuthenticationType, NetworkInformation},
    Win32::{
        Foundation::{ERROR_ACCESS_DENIED, HANDLE},
        NetworkManagement::WiFi::*,
        System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
    },
    core::{GUID, HSTRING, PCWSTR},
};

#[derive(Clone, Debug)]
pub struct Net {
    pub ssid: String,
    /// Signal quality, 0 to 100; unknown for a saved network Windows does not say is around.
    pub q: Option<u32>,
    pub secure: bool,
    pub profile: Option<String>,
    pub connected: bool,
    auth: i32,
    /// The adapter that sees it.
    g: GUID,
}

#[derive(Clone, Debug)]
pub struct Link {
    pub ssid: String,
    pub auth: &'static str,
    pub mbps: u32,
    pub phy: &'static str,
}

#[derive(Clone, Default)]
pub struct Wifi {
    pub nets: Vec<Net>,
    pub link: Option<Link>,
    /// Windows hides the networks around while location access is off for desktop apps: `nets` are the saved ones.
    pub no_access: bool,
    pub joining: Option<String>,
    pub note: Option<String>,
}

/// The longest WPA passphrase.
pub const PASS_MAX: usize = 63;

pub static STATE: Mutex<Option<Wifi>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);
static AGAIN: AtomicBool = AtomicBool::new(false);
/// A read asked for a fresh scan first.
static SCAN: AtomicBool = AtomicBool::new(false);

/// Windows refused a location-gated call: it notifies the user of each one, so none follows this session.
static REFUSED: AtomicBool = AtomicBool::new(false);

const CONSENT: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location";

/// Whether location-gated calls may be made. Settings' own switches are read first, each time as the user may turn them
/// on, so that an app told no is never asked; a refusal Windows gives anyway closes it for the session.
fn locatable() -> bool {
    let value = |root: HKEY, key: &str| {
        let mut buf = [0u16; 255];
        let mut n = size_of_val(&buf) as u32;
        unsafe { RegGetValueW(root, &HSTRING::from(key), &HSTRING::from("Value"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut n)) }
            .is_ok()
            .then(|| String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)]))
    };
    let desktop = format!(r"{CONSENT}\NonPackaged");
    !REFUSED.load(Relaxed) && !denies([value(HKEY_LOCAL_MACHINE, CONSENT), value(HKEY_CURRENT_USER, CONSENT), value(HKEY_CURRENT_USER, &desktop)])
}

fn denies(values: [Option<String>; 3]) -> bool {
    values.iter().flatten().any(|v| v.eq_ignore_ascii_case("Deny"))
}

/// Notes the outcome of a location-gated call: true when Windows refused it.
fn refused(err: u32) -> bool {
    let no = err == ERROR_ACCESS_DENIED.0;
    if no {
        REFUSED.store(true, Relaxed);
    }
    no
}

/// The error of a location-gated `call`, made only when `allowed`: `None` when Windows or its switches say no.
fn gated(allowed: bool, call: impl FnOnce() -> u32) -> Option<u32> {
    allowed.then(call).filter(|&err| !refused(err))
}

/// The network being joined.
static JOINING: Mutex<Option<String>> = Mutex::new(None);
/// How long a connection may take before the panel calls it failed.
const JOIN_WAIT: Duration = Duration::from_secs(25);

fn auth_name(a: i32) -> &'static str {
    match a {
        1 => crate::lang::tr(crate::lang::OPEN_NETWORK),
        2 => "WEP",
        3 | 4 => "WPA",
        6 | 7 => "WPA2",
        8 | 9 => "WPA3",
        _ => crate::lang::tr(crate::lang::SECURED),
    }
}

#[allow(non_upper_case_globals)]
fn phy_name(t: DOT11_PHY_TYPE) -> &'static str {
    match t {
        dot11_phy_type_ht => "Wi-Fi 4",
        dot11_phy_type_vht => "Wi-Fi 5",
        dot11_phy_type_he => "Wi-Fi 6",
        dot11_phy_type_eht => "Wi-Fi 7",
        _ => "Wi-Fi",
    }
}

fn ssid_of(s: &DOT11_SSID) -> String {
    String::from_utf8_lossy(&s.ucSSID[..(s.uSSIDLength as usize).min(s.ucSSID.len())]).into_owned()
}

/// Runs `f` for every Wi-Fi adapter with one open WLAN handle.
fn each(mut f: impl FnMut(HANDLE, &GUID)) {
    unsafe {
        let (mut h, mut ver) = (HANDLE::default(), 0u32);
        if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
            return;
        }
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(h, None, &mut list) == 0 {
            let l = &*list;
            for i in 0..l.dwNumberOfItems as usize {
                f(h, &(*l.InterfaceInfo.as_ptr().add(i)).InterfaceGuid);
            }
            WlanFreeMemory(list as *const _);
        }
        WlanCloseHandle(h, None);
    }
}

fn with_iface<T>(g: &GUID, f: impl FnOnce(HANDLE, &GUID) -> T) -> Option<T> {
    let mut out = None;
    let mut f = Some(f);
    each(|h, ig| {
        if ig == g {
            out = f.take().map(|f| f(h, ig));
        }
    });
    out
}

fn wide(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())])
}

/// The networks saved on one adapter.
fn saved(h: HANDLE, g: &GUID) -> Vec<Net> {
    let mut out = Vec::new();
    unsafe {
        let mut list: *mut WLAN_PROFILE_INFO_LIST = std::ptr::null_mut();
        if WlanGetProfileList(h, g, None, &mut list) == 0 {
            let l = &*list;
            for i in 0..l.dwNumberOfItems as usize {
                let name = wide(&(*l.ProfileInfo.as_ptr().add(i)).strProfileName);
                out.push(Net { ssid: name.clone(), q: None, secure: true, profile: Some(name), connected: false, auth: 0, g: *g });
            }
            WlanFreeMemory(list as *const _);
        }
    }
    out
}

/// The bars Windows gives a signal.
const BARS: u32 = 5;

/// The saved network one adapter is on and its signal quality, from what Windows tells every app.
fn in_use(g: &GUID) -> windows::core::Result<Option<(Link, u32)>> {
    for p in NetworkInformation::GetConnectionProfiles()? {
        let a = p.NetworkAdapter()?;
        if !p.IsWlanConnectionProfile()? || a.NetworkAdapterId()? != *g || p.WlanConnectionProfileDetails()?.GetConnectedSsid()?.is_empty() {
            continue;
        }
        let auth = match p.NetworkSecuritySettings()?.NetworkAuthenticationType()? {
            NetworkAuthenticationType::Open80211 => crate::lang::tr(crate::lang::OPEN_NETWORK),
            NetworkAuthenticationType::Wpa | NetworkAuthenticationType::WpaPsk => "WPA",
            NetworkAuthenticationType::Rsna | NetworkAuthenticationType::RsnaPsk => "WPA2",
            NetworkAuthenticationType::Wpa3 | NetworkAuthenticationType::Wpa3Sae => "WPA3",
            _ => crate::lang::tr(crate::lang::SECURED),
        };
        let link = Link { ssid: p.ProfileName()?.to_string(), auth, mbps: (a.InboundMaxBitsPerSecond()? / 1_000_000) as u32, phy: "Wi-Fi" };
        let bars = p.GetSignalBars().and_then(|b| b.Value()).unwrap_or(0);
        return Ok(Some((link, u32::from(bars) * 100 / BARS)));
    }
    Ok(None)
}

/// The networks one adapter sees, one entry per name with the strongest signal, and its current link.
fn read_one(h: HANDLE, g: &GUID, no_access: &mut bool) -> (Vec<Net>, Option<Link>) {
    let mut out: Vec<Net> = Vec::new();
    unsafe {
        let mut list: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
        let seen = gated(locatable(), || WlanGetAvailableNetworkList(h, g, 0, None, &mut list));
        let hidden = seen.is_none();
        *no_access |= hidden;
        if hidden {
            out = saved(h, g);
        }
        if seen == Some(0) {
            let l = &*list;
            for i in 0..l.dwNumberOfItems as usize {
                let n = &*l.Network.as_ptr().add(i);
                let ssid = ssid_of(&n.dot11Ssid);
                if ssid.is_empty() {
                    continue;
                }
                let name = wide(&n.strProfileName);
                let net = Net {
                    ssid,
                    q: Some(n.wlanSignalQuality),
                    secure: n.bSecurityEnabled.as_bool(),
                    profile: (n.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0 && !name.is_empty()).then_some(name),
                    connected: n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                    auth: n.dot11DefaultAuthAlgorithm.0,
                    g: *g,
                };
                match out.iter_mut().find(|o| o.ssid == net.ssid) {
                    Some(o) if o.q < net.q || (net.connected && !o.connected) => *o = net,
                    Some(_) => {}
                    None => out.push(net),
                }
            }
            WlanFreeMemory(list as *const _);
        }
        let (mut size, mut data) = (0u32, std::ptr::null_mut());
        let asked = gated(locatable(), || WlanQueryInterface(h, g, wlan_intf_opcode_current_connection, None, &mut size, &mut data, None)) == Some(0);
        let link = asked.then(|| {
            let at = &*(data as *const WLAN_CONNECTION_ATTRIBUTES);
            let a = &at.wlanAssociationAttributes;
            let auth = at.wlanSecurityAttributes.dot11AuthAlgorithm.0;
            let link = Link { ssid: ssid_of(&a.dot11Ssid), auth: auth_name(auth), mbps: a.ulRxRate / 1000, phy: phy_name(a.dot11PhyType) };
            // the network in use can be missing from the scan list (hidden, or not scanned again yet)
            if !out.iter().any(|n| n.ssid == link.ssid) {
                out.push(Net { ssid: link.ssid.clone(), q: Some(a.wlanSignalQuality), secure: auth != 1, profile: Some(link.ssid.clone()), connected: true, auth, g: *g });
            }
            WlanFreeMemory(data);
            link
        });
        let link = link.or_else(|| {
            let (link, q) = hidden.then(|| in_use(g).ok().flatten()).flatten()?;
            out.iter_mut().filter(|n| n.ssid == link.ssid).for_each(|n| n.q = Some(q));
            Some(link)
        });
        if let Some(l) = &link {
            out.iter_mut().filter(|n| n.ssid == l.ssid).for_each(|n| n.connected = true);
        }
        (out, link)
    }
}

/// The connected network first, then by signal.
fn merged(per_adapter: Vec<Vec<Net>>) -> Vec<Net> {
    let mut nets: Vec<Net> = Vec::new();
    for n in per_adapter.into_iter().flatten() {
        match nets.iter_mut().find(|x| x.ssid == n.ssid) {
            Some(x) if (n.connected && !x.connected) || (x.connected == n.connected && x.q < n.q) => *x = n,
            Some(_) => {}
            None => nets.push(n),
        }
    }
    nets.sort_by_key(|n| (!n.connected, std::cmp::Reverse(n.q)));
    nets
}

pub fn read() -> Wifi {
    let (mut all, mut link, mut no_access) = (Vec::new(), None, false);
    each(|h, g| {
        let (nets, l) = read_one(h, g, &mut no_access);
        all.push(nets);
        link = link.take().or(l);
    });
    Wifi { nets: merged(all), link, no_access, joining: JOINING.lock().unwrap().clone(), note: None }
}

/// Keeps the network a password is typed for in `nets`, in its place in `shown`, when a scan missed it: the field stays
/// under the user's fingers. False when the password has no network to go to, or the network now has a profile.
pub fn keep_typed(nets: &mut Vec<Net>, shown: &[Net], ssid: &str) -> bool {
    match (nets.iter().find(|n| n.ssid == ssid), shown.iter().position(|n| n.ssid == ssid)) {
        (Some(n), _) => n.profile.is_none(),
        (None, Some(i)) => {
            nets.insert(i.min(nets.len()), shown[i].clone());
            true
        }
        (None, None) => false,
    }
}

/// Reads the networks again on a thread, after asking the adapters for a fresh scan when `scan` is set.
pub fn refresh(scan: bool) {
    SCAN.fetch_or(scan, Relaxed);
    crate::one_at_a_time(&BUSY, &AGAIN, || {
        if SCAN.swap(false, Relaxed) && locatable() {
            each(|h, g| unsafe {
                WlanScan(h, g, None, None, None);
            });
        }
        let mut w = read();
        let mut state = STATE.lock().unwrap();
        // read under STATE: a join that ended during the read has already written its outcome there
        w.joining = JOINING.lock().unwrap().clone();
        // a failure note stays until the next attempt
        w.note = state.as_ref().and_then(|s| s.note.clone()).filter(|_| w.joining.is_none());
        *state = Some(w);
        drop(state);
        crate::flyout::ready();
    });
}

fn start_joining(ssid: &str) {
    *JOINING.lock().unwrap() = Some(ssid.to_string());
    if let Some(s) = STATE.lock().unwrap().as_mut() {
        s.joining = Some(ssid.to_string());
        s.note = None;
    }
}

fn connect_profile(g: &GUID, profile: &str) -> bool {
    let p = HSTRING::from(profile);
    with_iface(g, |h, g| unsafe {
        let params = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: PCWSTR(p.as_ptr()),
            pDot11Ssid: std::ptr::null_mut(),
            pDesiredBssidList: std::ptr::null_mut(),
            dot11BssType: dot11_BSS_type_any,
            dwFlags: 0,
        };
        WlanConnect(h, g, &params, None) == 0
    })
    .unwrap_or(false)
}

/// Connects with the saved profile.
pub fn connect(n: &Net) {
    let Some(p) = n.profile.clone() else { return };
    start_joining(&n.ssid);
    let (g, ssid) = (n.g, n.ssid.clone());
    std::thread::spawn(move || finish(g, &ssid, &p, false));
}

/// Connects with `profile` and waits for the link, here rather than when the panel opens next: by then the network may
/// be out of reach. A failure is told; a profile made for this attempt (`new`) goes with it, so a wrong password is not
/// kept.
fn finish(g: GUID, ssid: &str, profile: &str, new: bool) {
    refresh(false);
    let linked = || {
        let mut on = false;
        each(|h, g| on |= read_one(h, g, &mut false).1.is_some_and(|l| l.ssid == ssid));
        on
    };
    let since = Instant::now();
    let on = connect_profile(&g, profile)
        && loop {
            if linked() {
                break true;
            }
            if since.elapsed() > JOIN_WAIT {
                break false;
            }
            std::thread::sleep(Duration::from_secs(1));
        };
    if on {
        let _ = done_joining(ssid);
        return refresh(false);
    }
    if new {
        delete_profile(&g, profile);
    }
    // another network is being joined: its own outcome is the one to show
    let mut state = STATE.lock().unwrap();
    if done_joining(ssid) {
        if let Some(s) = state.as_mut() {
            s.joining = None;
            s.note = Some(crate::lang::fill(crate::lang::CANNOT_CONNECT, ssid));
        }
        drop(state);
        crate::flyout::ready();
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// The profile Windows saves for a network joined from the panel.
// shortcut: open and WPA/WPA2/WPA3 personal networks only; enterprise ones go through Windows settings
fn profile_xml(ssid: &str, auth: i32, pass: &str) -> String {
    let kind = match auth {
        1 => None,
        3 | 4 => Some("WPAPSK"),
        6 | 7 => Some("WPA2PSK"),
        _ => Some("WPA3SAE"),
    };
    let sec = match kind {
        None => "<authEncryption><authentication>open</authentication><encryption>none</encryption><useOneX>false</useOneX></authEncryption>".to_string(),
        Some(k) => format!(
            "<authEncryption><authentication>{k}</authentication><encryption>AES</encryption><useOneX>false</useOneX></authEncryption><sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>",
            esc(pass)
        ),
    };
    let name = esc(ssid);
    format!(
        "<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{name}</name><SSIDConfig><SSID><name>{name}</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security>{sec}</security></MSM></WLANProfile>"
    )
}

/// Saves a profile for a network not joined before, then connects; on a thread, as the driver takes its time.
pub fn join(n: &Net, pass: &str) {
    let (n, pass) = (n.clone(), pass.to_string());
    std::thread::spawn(move || {
        let xml = HSTRING::from(profile_xml(&n.ssid, n.auth, &pass));
        let mut reason = 0u32;
        let saved = with_iface(&n.g, |h, g| unsafe { WlanSetProfile(h, g, 0, &xml, None, true, None, &mut reason) == 0 }).unwrap_or(false);
        if !saved {
            if let Some(s) = STATE.lock().unwrap().as_mut() {
                s.note = Some(crate::lang::tr(crate::lang::BAD_PASSWORD).into());
            }
            return crate::flyout::ready();
        }
        start_joining(&n.ssid);
        finish(n.g, &n.ssid, &n.ssid, true);
    });
}

/// Ends the attempt on `ssid`; false when another network's has taken its place meanwhile.
#[must_use]
fn done_joining(ssid: &str) -> bool {
    let mut j = JOINING.lock().unwrap();
    let ours = j.as_deref() == Some(ssid);
    if ours {
        *j = None;
    }
    ours
}

fn delete_profile(g: &GUID, name: &str) -> bool {
    let w = HSTRING::from(name);
    with_iface(g, |h, g| unsafe { WlanDeleteProfile(h, g, &w, None) == 0 }).unwrap_or(false)
}

/// Deletes the saved profile; Windows drops the link if it is the current one.
pub fn forget(n: &Net) {
    let n = n.clone();
    std::thread::spawn(move || {
        if let Some(p) = &n.profile {
            delete_profile(&n.g, p);
        }
        refresh(false);
    });
}

pub fn disconnect() {
    std::thread::spawn(|| {
        each(|h, g| unsafe {
            WlanDisconnect(h, g, None);
        });
        refresh(false);
    });
}

/// The adapter's own radio switch, for when Windows' radio manager has no Wi-Fi radio to offer.
pub fn radio_wlan(on: bool) {
    let state = if on { dot11_radio_state_on } else { dot11_radio_state_off };
    each(|h, g| unsafe {
        let s = WLAN_PHY_RADIO_STATE { dwPhyIndex: 0, dot11SoftwareRadioState: state, dot11HardwareRadioState: dot11_radio_state_on };
        WlanSetInterface(h, g, wlan_intf_opcode_radio_state, size_of::<WLAN_PHY_RADIO_STATE>() as u32, &s as *const _ as *const _, None);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_switch_off_in_settings_closes_the_gated_calls() {
        let v = |s: &str| Some(s.to_string());
        assert!(!denies([None, None, None]));
        assert!(!denies([v("Allow"), v("Allow"), None]));
        assert!(denies([v("Allow"), v("Deny"), None]));
        assert!(denies([None, None, v("Deny")]));
    }

    #[test]
    fn a_refusal_closes_the_gated_calls_for_the_session() {
        assert_eq!(gated(false, || unreachable!("asked while switched off")), None);
        assert!(!REFUSED.load(Relaxed), "a switch turned off is no refusal: turned on again, Windows is asked");
        assert_eq!(gated(true, || 0), Some(0));
        assert!(!REFUSED.load(Relaxed));
        assert_eq!(gated(true, || ERROR_ACCESS_DENIED.0), None);
        assert!(!locatable());
        REFUSED.store(false, Relaxed);
    }

    #[test]
    fn a_late_attempt_leaves_the_newer_one_alone() {
        *JOINING.lock().unwrap() = Some("B".into());
        assert!(!done_joining("A"));
        assert_eq!(JOINING.lock().unwrap().as_deref(), Some("B"));
        assert!(done_joining("B"));
        assert!(JOINING.lock().unwrap().is_none());
    }

    fn net(ssid: &str, q: u32, connected: bool) -> Net {
        Net { ssid: ssid.into(), q: Some(q), secure: true, profile: None, connected, auth: 7, g: GUID::zeroed() }
    }

    #[test]
    fn one_entry_per_network_connected_first() {
        let m = merged(vec![vec![net("a", 40, false), net("b", 90, false)], vec![net("a", 70, false), net("c", 20, true)]]);
        let names: Vec<(&str, u32)> = m.iter().filter_map(|n| Some((n.ssid.as_str(), n.q?))).collect();
        assert_eq!(names, [("c", 20), ("b", 90), ("a", 70)]);
    }

    #[test]
    fn saved_networks_keep_their_order_after_the_one_in_use() {
        let known = |ssid: &str, q, connected| Net { q, ..net(ssid, 0, connected) };
        let m = merged(vec![vec![known("home", None, false), known("work", None, false), known("phone", Some(60), true)]]);
        assert_eq!(m.iter().map(|n| n.ssid.as_str()).collect::<Vec<_>>(), ["phone", "home", "work"]);
    }

    #[test]
    fn a_network_missed_by_one_scan_keeps_its_password_field() {
        let shown = [net("a", 80, true), net("b", 60, false), net("c", 40, false)];
        let mut nets = vec![net("a", 80, true), net("c", 40, false)];
        assert!(keep_typed(&mut nets, &shown, "b"));
        assert_eq!(nets.iter().map(|n| n.ssid.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        let mut saved = vec![Net { profile: Some("b".into()), ..net("b", 60, false) }];
        assert!(!keep_typed(&mut saved, &shown, "b"), "joined: the field goes");
        assert!(!keep_typed(&mut Vec::new(), &[], "b"));
    }

    #[test]
    fn profiles_escape_names_and_keys() {
        let x = profile_xml("Café & <co>", 7, "p\"w'd");
        assert!(x.contains("<name>Café &amp; &lt;co&gt;</name>"));
        assert!(x.contains("WPA2PSK") && x.contains("<keyMaterial>p&quot;w&apos;d</keyMaterial>"));
        assert!(profile_xml("open", 1, "").contains("<authentication>open</authentication>"));
    }
}
