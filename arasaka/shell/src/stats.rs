//! What the desktop gauges show: processor load (whole and per core), the NVIDIA graphics card, memory, network and
//! fixed drives, as the previous theme showed them.
use crate::{cpu_temp, lang, nvidia::{self, Nvidia}};
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
use windows::{
    Win32::{
        Foundation::CloseHandle,
        NetworkManagement::{
            IpHelper::{FreeMibTable, GetIfEntry2, GetIfTable2, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, MIB_IF_ROW2, MIB_IF_TABLE2},
            Ndis::{IfOperStatusUp, NET_LUID_LH},
        },
        Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES},
        System::{
            IO::DeviceIoControl,
            Ioctl::{DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_PROPERTY_QUERY, StorageDeviceSeekPenaltyProperty},
            SystemInformation::{GetLogicalProcessorInformation, GlobalMemoryStatusEx, MEMORYSTATUSEX, RelationProcessorCore, SYSTEM_LOGICAL_PROCESSOR_INFORMATION},
        },
    },
    core::HSTRING,
};

/// One gauge: how full (0 to 100), the detail line and the big figure.
#[derive(Clone, Default, PartialEq)]
pub struct Gauge {
    pub pct: f32,
    pub text: String,
    pub value: String,
}

/// Seconds between two disk readings, and between two readings of a drive that spins.
const DISK_SECONDS: (u64, u64) = (10, 60);

/// A drive's letter, its label, and whether it spins.
type Drive = (char, String, bool);

/// Counts the volumes that came or went.
pub static VOLUMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The fixed drives: telling whether one spins opens it, which can wait on it.
fn list_drives() -> Vec<Drive> {
    (b'A'..=b'Z')
        .filter(|l| unsafe { GetLogicalDrives() } >> (l - b'A') & 1 != 0)
        .map(char::from)
        .filter(|c| unsafe { GetDriveTypeW(&HSTRING::from(format!("{c}:\\"))) } == 3)
        .map(|c| {
            let hdd = spins(c);
            (c, format!("{c}: {}", if hdd { "HDD" } else { "SSD" }), hdd)
        })
        .collect()
}

/// The space used on each drive. One that spins keeps its `last` figure unless `spun`: asking a sleeping hard drive
/// wakes it.
fn read_disks(drives: &[Drive], last: &[Disk], spun: bool) -> Vec<Disk> {
    drives
        .iter()
        .map(|(c, label, spins)| {
            if *spins && !spun && let Some(d) = last.iter().find(|d| d.label == *label) {
                return d.clone();
            }
            let (mut free, mut total) = (0u64, 0u64);
            let _ = unsafe { GetDiskFreeSpaceExW(&HSTRING::from(format!("{c}:\\")), None, Some(&mut total), Some(&mut free)) };
            let used = total.saturating_sub(free);
            Disk { label: label.clone(), pct: if total > 0 { used as f32 * 100.0 / total as f32 } else { 0.0 }, text: of(used, total) }
        })
        .collect()
}

#[derive(Clone, PartialEq)]
pub struct Disk {
    pub label: String,
    pub pct: f32,
    pub text: String,
}

#[derive(Clone, Default, PartialEq)]
pub struct Reading {
    pub cpu: Gauge,
    pub cores: Vec<f32>,
    pub gpu: Option<Gauge>,
    pub ram: Gauge,
    pub net: Gauge,
    /// Bytes per second down and up over the last minute, oldest first: a link has no ceiling a bar could fill to,
    /// so the traffic is drawn against its own recent peak.
    pub net_hist: Vec<(f32, f32)>,
    pub disks: Vec<Disk>,
}

/// Percent busy between two (idle, total) readings.
fn busy(was: (u64, u64), now: (u64, u64)) -> f32 {
    let (idle, total) = (now.0.saturating_sub(was.0), now.1.saturating_sub(was.1));
    if total == 0 { 0.0 } else { (total.saturating_sub(idle) * 100) as f32 / total as f32 }
}

/// Seconds of traffic the network graph shows.
pub const NET_SECONDS: usize = 60;

/// "12,3 Go / 32 Go" in the user's units.
pub fn of(used: u64, total: u64) -> String {
    format!("{} / {}", lang::size(used), lang::size(total))
}

/// The processor's name, shortened as the previous theme showed it ("Ryzen 9 7950X3D").
fn cpu_name() -> String {
    let n = winrust_common::reg::get_text(r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").unwrap_or_default();
    let mut n = n.trim().replace("AMD ", "").replace("Intel(R) Core(TM) ", "").replace("(R)", "").replace("(TM)", "");
    if let Some(k) = n.find(" Processor") {
        n.truncate(k);
    }
    if let Some(k) = n.find("-Core") {
        if let Some(sp) = n[..k].rfind(' ') {
            n.truncate(sp);
        }
    }
    n.trim().to_string()
}

/// The logical processors of each physical core.
fn core_masks() -> Vec<u64> {
    let mut len = 0u32;
    unsafe {
        let _ = GetLogicalProcessorInformation(None, &mut len);
        let n = len as usize / size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>();
        let mut buf = vec![SYSTEM_LOGICAL_PROCESSOR_INFORMATION::default(); n];
        if GetLogicalProcessorInformation(Some(buf.as_mut_ptr()), &mut len).is_err() {
            return Vec::new();
        }
        buf.iter().filter(|i| i.Relationship == RelationProcessorCore).map(|i| i.ProcessorMask as u64).collect()
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcessorTimes {
    idle: i64,
    kernel: i64,
    user: i64,
    dpc: i64,
    interrupt: i64,
    interrupts: u32,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: u32, buf: *mut core::ffi::c_void, len: u32, ret: *mut u32) -> i32;
}

/// (idle, total) of each logical processor into `out`: SystemProcessorPerformanceInformation, kernel time including
/// idle.
fn thread_times(buf: &mut [ProcessorTimes], out: &mut Vec<(u64, u64)>) {
    out.clear();
    // every logical processor, not only those of our affinity: as WinRust's task manager asks
    let mut len = 0u32;
    if unsafe { NtQuerySystemInformation(8, buf.as_mut_ptr().cast(), size_of_val(buf) as u32, &mut len) } == 0 {
        out.extend(buf[..(len as usize / size_of::<ProcessorTimes>()).min(buf.len())].iter().map(|t| (t.idle as u64, (t.kernel + t.user) as u64)));
    }
}

/// Up, not loopback (24) nor tunnel (131), and a real adapter rather than one of its filter layers.
fn counted(row: &MIB_IF_ROW2) -> bool {
    row.OperStatus == IfOperStatusUp && row.Type != 24 && row.Type != 131 && row.InterfaceAndOperStatusFlags._bitfield & 1 != 0
}

/// Adds a reading's bytes down and up to the graph's bucket; once about a second has passed, the bar of their rate
/// over it, and the bucket starts again.
fn bucket(b: &mut (u64, u64, std::time::Instant), rx: u64, tx: u64, now: std::time::Instant) -> Option<(f32, f32)> {
    (b.0, b.1) = (b.0 + rx, b.1 + tx);
    let span = now.duration_since(b.2).as_secs_f64();
    // a timer tick may come a little early: a bar per second needs about a second, not a full one
    if span < 0.9 {
        return None;
    }
    let bar = ((b.0 as f64 / span) as f32, (b.1 as f64 / span) as f32);
    *b = (0, 0, now);
    Some(bar)
}

/// How often the gauges read while the screen idles: the slowest rate offered, the network graph's bar per second.
pub const IDLE_PERIOD: u32 = 1000;

/// How often the gauges read, in ms: `"gaugeRate"` in the widgets section of theme.json, 500 when not set.
pub fn period() -> u32 {
    ["1000", "250"].into_iter().find(|v| crate::config::widget_style("gaugeRate", v)).map_or(500, |v| v.parse().unwrap())
}

fn total(v: &[(u64, u64)]) -> (u64, u64) {
    v.iter().fold((0, 0), |a, t| (a.0 + t.0, a.1 + t.1))
}

/// The load of each core: its threads' times summed between two readings.
fn core_loads(masks: &[u64], was: &[(u64, u64)], now: &[(u64, u64)]) -> Vec<f32> {
    if was.len() != now.len() {
        return Vec::new();
    }
    masks
        .iter()
        .map(|m| {
            let sum = |v: &[(u64, u64)]| (0..v.len()).filter(|i| m >> i & 1 != 0).fold((0, 0), |a, i| (a.0 + v[i].0, a.1 + v[i].1));
            busy(sum(was), sum(now)).round()
        })
        .collect()
}

/// Rotational drives report a seek penalty.
fn spins(letter: char) -> bool {
    unsafe {
        let Ok(h) = CreateFileW(&HSTRING::from(format!(r"\\.\{letter}:")), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) else { return false };
        let q = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceSeekPenaltyProperty, QueryType: PropertyStandardQuery, ..Default::default() };
        let mut out = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
        let ok = DeviceIoControl(h, IOCTL_STORAGE_QUERY_PROPERTY, Some((&q as *const STORAGE_PROPERTY_QUERY).cast()), size_of::<STORAGE_PROPERTY_QUERY>() as u32, Some((&mut out as *mut DEVICE_SEEK_PENALTY_DESCRIPTOR).cast()), size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32, None, None).is_ok();
        let _ = CloseHandle(h);
        ok && out.IncursSeekPenalty
    }
}

/// The round trip to 1.1.1.1 in ms, measured with the disks while the network gauge shows; -1 without an answer.
static PING: AtomicI32 = AtomicI32::new(-1);

fn ping() {
    unsafe {
        if let Ok(h) = IcmpCreateFile() {
            let mut reply = [0u8; 64];
            let n = IcmpSendEcho(h, u32::from_le_bytes([1, 1, 1, 1]), b"ArasakaOS".as_ptr().cast(), 9, None, reply.as_mut_ptr().cast(), reply.len() as u32, 1000);
            // ICMP_ECHO_REPLY: address, status, round trip
            let status = u32::from_le_bytes(reply[4..8].try_into().unwrap());
            PING.store(if n > 0 && status == 0 { u32::from_le_bytes(reply[8..12].try_into().unwrap()) as i32 } else { -1 }, Relaxed);
            let _ = IcmpCloseHandle(h);
        }
    }
}

pub struct Stats {
    cpu_name: String,
    masks: Vec<u64>,
    /// The processor times at the last reading and at this one, swapped after each.
    threads: Vec<(u64, u64)>,
    threads_now: Vec<(u64, u64)>,
    /// The buffer of `thread_times`, 48 KB, kept between readings.
    times: Vec<ProcessorTimes>,
    nvidia: Option<Nvidia>,
    /// When the card was last looked for.
    nvidia_at: std::time::Instant,
    /// Bytes in and out per adapter at the last reading: an adapter that appears brings no burst of its past traffic.
    net_seen: Vec<(u64, u64, u64)>,
    net_now: Vec<(u64, u64, u64)>,
    net_at: std::time::Instant,
    /// The last scan of every adapter: in between only the known ones are asked, a twentieth of the cost.
    net_scan: Option<std::time::Instant>,
    /// The bytes down and up since the graph's last bar, and since when: a bar per second, however often it reads.
    net_bucket: (u64, u64, std::time::Instant),
    net_hist: std::collections::VecDeque<(f32, f32)>,
    drives: Vec<Drive>,
    /// The `VOLUMES` count `drives` was listed at, none before the first list.
    listed: Option<u32>,
    disks: Vec<Disk>,
    disks_at: Option<std::time::Instant>,
    spun_at: Option<std::time::Instant>,
    /// The next disk reading, made on a thread: asking a sleeping hard drive wakes it, which takes seconds.
    disks_next: std::sync::Arc<std::sync::Mutex<Option<(Vec<Drive>, Vec<Disk>)>>>,
}

impl Stats {
    pub fn new() -> Self {
        Self { cpu_name: cpu_name(), masks: core_masks(), threads: Vec::new(), threads_now: Vec::new(), times: vec![ProcessorTimes::default(); 1024], nvidia: Nvidia::load(), nvidia_at: std::time::Instant::now(), net_seen: Vec::new(), net_now: Vec::new(), net_at: std::time::Instant::now(), net_scan: None, net_bucket: (0, 0, std::time::Instant::now()), net_hist: std::collections::VecDeque::with_capacity(NET_SECONDS), drives: Vec::new(), listed: None, disks: Vec::new(), disks_at: None, spun_at: None, disks_next: Default::default() }
    }

    fn net(&mut self) -> Gauge {
        let (mut rx, mut tx) = (0u64, 0u64);
        self.net_now.clear();
        let scan = self.net_scan.is_none_or(|t| t.elapsed().as_secs() >= 5);
        unsafe {
            if scan {
                self.net_scan = Some(std::time::Instant::now());
                let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
                if GetIfTable2(&mut table).is_ok() {
                    let t = &*table;
                    let rows = std::slice::from_raw_parts(t.Table.as_ptr(), t.NumEntries as usize);
                    self.net_now.extend(rows.iter().filter(|r| counted(r)).map(|r| (r.InterfaceLuid.Value, r.InOctets, r.OutOctets)));
                    FreeMibTable(table.cast());
                }
            } else {
                for &(luid, _, _) in &self.net_seen {
                    let mut row = MIB_IF_ROW2 { InterfaceLuid: NET_LUID_LH { Value: luid }, ..Default::default() };
                    if GetIfEntry2(&mut row).is_ok() && counted(&row) {
                        self.net_now.push((luid, row.InOctets, row.OutOctets));
                    }
                }
            }
        }
        for &(luid, r, t) in &self.net_now {
            if let Some(&(_, r0, t0)) = self.net_seen.iter().find(|s| s.0 == luid) {
                rx += r.saturating_sub(r0);
                tx += t.saturating_sub(t0);
            }
        }
        let sec = self.net_at.elapsed().as_secs_f64();
        self.net_at = std::time::Instant::now();
        let first = self.net_seen.is_empty();
        std::mem::swap(&mut self.net_seen, &mut self.net_now);
        let (down, up) = if first || sec <= 0.0 { (0.0, 0.0) } else { (rx as f64 / sec, tx as f64 / sec) };
        let rate = |b: f64| lang::rate(b as u64);
        let ping = PING.load(Relaxed);
        let text = format!("↑ {}{}", rate(up), if ping >= 0 { format!(" · {ping} ms") } else { String::new() });
        if let Some(bar) = bucket(&mut self.net_bucket, rx, tx, std::time::Instant::now()) {
            if self.net_hist.len() == NET_SECONDS {
                self.net_hist.pop_front();
            }
            self.net_hist.push_back(bar);
        }
        Gauge { pct: 0.0, text, value: rate(down) }
    }

    /// The disks as last read, if they show; every `DISK_SECONDS` a new reading, and the ping, start on a thread and show
    /// at a later call: a sleeping drive would hold the UI thread while it spins up. A stuck one gets no second thread.
    fn disks(&mut self, disks: bool, net: bool) -> Vec<Disk> {
        if let Some((drives, read)) = self.disks_next.lock().unwrap().take() {
            (self.drives, self.disks) = (drives, read);
        }
        let volumes = VOLUMES.load(Relaxed);
        let stale = self.listed != Some(volumes);
        // the disks turned on after readings made for the ping alone are read at once, as are those that just came
        let whole = !stale && self.disks.len() == self.drives.len();
        let due = (disks || net) && !self.disks_at.is_some_and(|t| t.elapsed().as_secs() < DISK_SECONDS.0) || disks && !whole;
        if due && std::sync::Arc::strong_count(&self.disks_next) == 1 {
            let now = std::time::Instant::now();
            let spun = !self.spun_at.is_some_and(|t| (now - t).as_secs() < DISK_SECONDS.1);
            self.disks_at = Some(now);
            if disks && spun {
                self.spun_at = Some(now);
            }
            if disks {
                self.listed = Some(volumes);
            }
            let (drives, last, next) = (self.drives.clone(), self.disks.clone(), self.disks_next.clone());
            std::thread::spawn(move || {
                let drives = if disks && stale { list_drives() } else { drives };
                let read = if disks { read_disks(&drives, &last, spun) } else { Vec::new() };
                *next.lock().unwrap() = Some((drives, read));
                if net {
                    ping();
                }
            });
        }
        if disks { self.disks.clone() } else { Vec::new() }
    }

    /// A reading, every `period()` ms: the rates are taken over the time since the last one. The gauges turned off
    /// are not read.
    pub fn read(&mut self) -> Reading {
        let on = crate::config::widget;
        thread_times(&mut self.times, &mut self.threads_now);
        let (was, now) = (&self.threads, &self.threads_now);
        let pct = if was.len() == now.len() { busy(total(was), total(now)) } else { 0.0 };
        let cores = core_loads(&self.masks, was, now);
        std::mem::swap(&mut self.threads, &mut self.threads_now);
        let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        let _ = unsafe { GlobalMemoryStatusEx(&mut m) };
        let used = m.ullTotalPhys - m.ullAvailPhys;
        let ram_pct = used as f32 * 100.0 / m.ullTotalPhys.max(1) as f32;
        let ram = Gauge { pct: ram_pct, text: format!("{} · {}%", lang::size(m.ullTotalPhys), ram_pct.round()), value: lang::size(used) };
        let net = if on("net") {
            self.net()
        } else {
            // the first rate once it shows again is not an average over the time it was off
            self.net_seen.clear();
            Gauge::default()
        };
        if self.nvidia.is_none() && on("gpu") && self.nvidia_at.elapsed() >= nvidia::AGAIN {
            (self.nvidia, self.nvidia_at) = (Nvidia::load(), std::time::Instant::now());
        }
        Reading {
            cpu: Gauge { pct, text: on("cpu").then(cpu_temp::read).flatten().map_or_else(|| self.cpu_name.clone(), |t| format!("{} · {t} °C", self.cpu_name)), value: format!("{}%", pct.round()) },
            cores,
            gpu: self.nvidia.as_ref().filter(|_| on("gpu")).and_then(Nvidia::read),
            ram,
            net,
            net_hist: self.net_hist.iter().copied().collect(),
            disks: self.disks(on("disks"), on("net")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_network_graph_keeps_a_bar_per_second() {
        let t0 = std::time::Instant::now();
        let at = |ms: u64| t0 + std::time::Duration::from_millis(ms);
        let mut b = (0, 0, t0);
        assert_eq!(bucket(&mut b, 1000, 10, at(250)), None);
        assert_eq!(bucket(&mut b, 1000, 10, at(500)), None);
        assert_eq!(bucket(&mut b, 1000, 10, at(750)), None);
        assert_eq!(bucket(&mut b, 1000, 10, at(1000)), Some((4000.0, 40.0)));
        // a tick a little early still closes the second, over the time it really took
        assert_eq!(bucket(&mut b, 950, 0, at(1950)), Some((1000.0, 0.0)));
        assert_eq!(bucket(&mut b, 2000, 0, at(2950)), Some((2000.0, 0.0)));
    }

    #[test]
    fn disks_turned_on_show_without_waiting_for_the_next_reading() {
        let mut s = Stats::new();
        (s.drives, s.listed) = (vec![('?', "?: SSD".into(), false)], Some(VOLUMES.load(Relaxed)));
        // just read for the ping alone, with the disks off
        (s.disks, s.disks_at) = (Vec::new(), Some(std::time::Instant::now()));
        let since = std::time::Instant::now();
        while s.disks(true, false).is_empty() {
            assert!(since.elapsed().as_secs() < 5, "not read");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn a_volume_that_goes_leaves_the_list_at_the_next_reading() {
        let mut s = Stats::new();
        (s.drives, s.listed) = (vec![('?', "?: SSD".into(), false)], Some(VOLUMES.load(Relaxed)));
        (s.disks, s.disks_at) = (read_disks(&s.drives, &[], true), Some(std::time::Instant::now()));
        assert_eq!(s.disks(true, false).len(), 1);
        VOLUMES.fetch_add(1, Relaxed);
        let since = std::time::Instant::now();
        while s.disks(true, false).iter().any(|d| d.label.starts_with('?')) {
            assert!(since.elapsed().as_secs() < 10, "still listed");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn a_volume_that_comes_does_not_wake_the_sleeping_drives() {
        let mut s = Stats::new();
        let read = std::time::Instant::now();
        (s.drives, s.listed) = (vec![('?', "?: HDD".into(), true)], None);
        (s.disks, s.disks_at, s.spun_at) = (read_disks(&s.drives, &[], true), Some(read), Some(read));
        s.disks(true, false);
        assert!(s.listed.is_some() && s.disks_at != Some(read), "the list is read again");
        assert_eq!(s.spun_at, Some(read), "not the turn of the drives that spin");
    }

    #[test]
    fn a_spinning_drive_keeps_its_last_figure_between_its_own_readings() {
        let drives = [('?', "?: HDD".to_string(), true), ('!', "!: SSD".to_string(), false)];
        let last: Vec<Disk> = drives.iter().map(|d| Disk { label: d.1.clone(), pct: 42.0, text: String::new() }).collect();
        let pcts = |spun| read_disks(&drives, &last, spun).iter().map(|d| d.pct).collect::<Vec<_>>();
        assert_eq!(pcts(false), [42.0, 0.0], "the hard drive is left asleep, the other read");
        assert_eq!(pcts(true), [0.0, 0.0], "its turn: both read");
        assert!(read_disks(&drives, &[], false).iter().all(|d| d.pct == 0.0), "never read yet: read");
    }

    #[test]
    fn processor_load_is_the_share_not_idle() {
        assert_eq!(busy((100, 200), (150, 400)), 75.0);
        assert_eq!(busy((0, 0), (0, 0)), 0.0);
    }

    #[test]
    fn a_core_sums_its_threads() {
        let masks = [0b11, 0b100];
        let was = [(0, 0), (0, 0), (0, 0)];
        let now = [(50, 100), (0, 100), (100, 100)];
        assert_eq!(core_loads(&masks, &was, &now), vec![75.0, 0.0]);
        assert!(core_loads(&masks, &[], &now).is_empty());
    }
}
