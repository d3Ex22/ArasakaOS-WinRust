//! The task manager on the render bench (tools/render-bench), with `ARASAKA_BENCH` set:
//!   rtaskmgr-win32 --snapshot <dir>
//! opens hidden, takes no rights and no tray icon, and writes its main pages on fixed processes, services, startup
//! entries and curves instead of the machine's. Not drawing code.
use crate::{app::App, data::*, model::Page, perf, startup, sys};
use std::time::Duration;

const MB: u64 = 1 << 20;
const GB: u64 = 1 << 30;
/// Up for 3 days 4 h 12 min.
pub const UPTIME: u64 = 274_320;

/// A curve of `CAP` points between `lo` and `hi`, the same on every run.
fn curve(lo: f32, hi: f32, phase: f32) -> std::collections::VecDeque<f32> {
    (0..CAP).map(|i| lo + (hi - lo) * (0.5 + 0.5 * ((i as f32 * 0.31 + phase).sin() * 0.7 + (i as f32 * 0.07 + phase).cos() * 0.3))).collect()
}

fn proc(pid: u32, ppid: u32, name: &str, exe: &str, cpu: f32, mem_mb: u64, title: Option<&str>) -> Proc {
    Proc { pid, ppid, name: name.into(), exe: (!exe.is_empty()).then(|| exe.into()), cmd: String::new(), start_time: 0, cpu, avg: cpu, mem: mem_mb * MB, commit: mem_mb * MB, disk: 0.0, net: 0.0, gpu: 0.0, reasons: vec![], title: title.map(Into::into), user: "Arasaka".into() }
}

/// The bench's machine in `d`.
pub fn freeze(d: &mut Data) {
    let win = r"C:\Windows";
    d.procs = vec![
        proc(4, 0, "System", "", 0.4, 1, None),
        proc(812, 4, "svchost.exe", &format!(r"{win}\System32\svchost.exe"), 0.2, 38, None),
        proc(1204, 812, "explorer.exe", &format!(r"{win}\explorer.exe"), 1.6, 184, Some("Explorateur")),
        proc(2210, 1204, "notepad.exe", &format!(r"{win}\System32\notepad.exe"), 0.0, 22, Some("notes.txt - Bloc-notes")),
        proc(2318, 1204, "mspaint.exe", &format!(r"{win}\System32\mspaint.exe"), 12.8, 412, Some("Night City - plan des quartiers")),
        proc(2402, 1204, "cmd.exe", &format!(r"{win}\System32\cmd.exe"), 0.1, 6, None),
        proc(2410, 2402, "conhost.exe", &format!(r"{win}\System32\conhost.exe"), 0.0, 9, None),
        proc(3020, 812, "taskhostw.exe", &format!(r"{win}\System32\taskhostw.exe"), 0.0, 14, None),
        proc(3388, 812, "Memory Compression", "", 0.0, 640, None),
        proc(4096, 1204, "un-processus-au-nom-vraiment-tres-long-pour-voir-la-coupure.exe", "", 3.2, 96, None),
    ];
    d.procs[4].disk = 2.4e6;
    d.procs[4].gpu = 18.0;
    d.svc_pids = [(812, vec!["Dnscache".to_string(), "LanmanWorkstation".into()])].into();
    d.svcs = [("AudioSrv", "Audio Windows", 1520, true), ("Dnscache", "Client DNS", 812, true), ("LanmanWorkstation", "Station de travail", 812, true), ("Spooler", "Spouleur d'impression", 0, false), ("WSearch", "Windows Search", 2960, true)]
        .into_iter()
        .map(|(name, display, pid, running)| sys::Svc { name: name.into(), display: display.into(), pid, running })
        .collect();
    d.startup = Some([("Arasaka Sync", r#""C:\Program Files\Arasaka\sync.exe" --tray"#, 0, true), ("Kiroshi Optics", r"C:\Program Files\Kiroshi\optics.exe", 1, false), (r"\Arasaka\Mise à jour", r"C:\Program Files\Arasaka\update.exe", startup::TASK, true)]
        .into_iter()
        .map(|(name, command, source, enabled)| startup::Item { name: name.into(), command: command.into(), source, enabled })
        .collect());
    let s = &mut d.series;
    (s.cpu, s.mem, s.disk, s.rd, s.wr, s.rx, s.tx) = (curve(8.0, 46.0, 0.0), curve(40.0, 44.0, 1.0), curve(0.0, 22.0, 2.0), curve(0.0, 6.0, 3.0), curve(0.0, 3.0, 4.0), curve(20.0, 900.0, 5.0), curve(5.0, 120.0, 6.0));
    s.cores = (0..8).map(|i| curve(2.0, 60.0, i as f32)).collect();
    (d.cpu_total, d.mem_pct) = (*s.cpu.back().unwrap(), *s.mem.back().unwrap());
    d.sample = perf::Sample { disk_active: 6.0, disk_read: 1.2e6, disk_write: 3.4e5, disk_ms: 0.4, cpu_perf: 112.0, mem_modified: 180 * MB, mem_standby: 6 * GB, mem_free: 11 * GB, ..Default::default() };
    d.sysinfo = perf::SysInfo { base_mhz: 3600, sockets: 1, l1: 640 * 1024, l2: 10 * MB, l3: 24 * MB, virt: true, gpu_name: String::new(), core_kinds: None };
    d.meminfo = perf::MemInfo { commit_total: 18 * GB, commit_limit: 36 * GB, cache: 6 * GB, paged: 820 * MB, nonpaged: 410 * MB, processes: 214, threads: 3120, handles: 118_400 };
    (d.mem_total, d.mem_used) = (32 * GB, 13 * GB + 410 * MB);
    d.cpu_brand = "Arasaka Kiroshi K9 Neural 12-Core Processor @ 3.60GHz".into();
    d.cpu_count = 24;
    d.gpus.clear();
    d.pools.clear();
    d.hung.clear();
    d.disks = vec![DiskState {
        number: 0,
        letters: "C: D:".into(),
        info: crate::hw::DiskInfo { number: 0, model: "Arasaka NVMe 2TB".into(), kind: "SSD".into(), bus: "NVMe".into(), capacity: 2000 * GB, formatted: 1900 * GB },
        formatted: 1900 * GB,
        active: 6.0,
        rd: 1.2e6,
        wr: 3.4e5,
        ms: 0.4,
        s_active: curve(0.0, 22.0, 2.0),
        s_rd: curve(0.0, 6.0, 3.0),
        s_wr: curve(0.0, 3.0, 4.0),
    }];
    d.hist = [("2026-12-08 23:47", "12.8", "41.6", "1420", "112", "mspaint.exe"), ("2026-12-08 23:46", "9.4", "41.2", "880", "96", "explorer.exe"), ("2026-12-08 23:45", "46.0", "43.9", "5210", "640", "un-processus-au-nom-vraiment-tres-long-pour-voir-la-coupure.exe")]
        .into_iter()
        .map(|(t, cpu, mem, io, net, top)| [t, cpu, mem, io, net, top].map(String::from).to_vec())
        .collect();
    d.nics = vec![NicState { name: "Ethernet".into(), rx: 112_000.0, tx: 15_000.0, bw: 1e9, s_rx: curve(20.0, 900.0, 5.0), s_tx: curve(5.0, 120.0, 6.0) }];
}

/// Each main page, frozen, written to `out`.
pub fn shoot(app: &App, out: &str) {
    let Some(h) = app.win.handle.hwnd() else { return };
    let s = app.scale;
    unsafe {
        winapi::um::winuser::SetWindowPos(h, std::ptr::null_mut(), 0, 0, (1000.0 * s) as i32, (740.0 * s) as i32, winapi::um::winuser::SWP_NOMOVE | winapi::um::winuser::SWP_NOZORDER | winapi::um::winuser::SWP_NOACTIVATE);
        winrust_common::bench::lay_out(h as _);
    }
    for (page, name) in [(Page::Processes, "taskmgr-processes"), (Page::Performance, "taskmgr-performance"), (Page::History, "taskmgr-history"), (Page::Details, "taskmgr-details"), (Page::Services, "taskmgr-services"), (Page::Startup, "taskmgr-startup")] {
        app.go_page(page);
        app.startup_asked.set(app.startup_asked.get().wrapping_add(1)); // the machine's own list, still being read, is dropped
        freeze(&mut app.data.borrow_mut());
        app.rebuild();
        winrust_common::bench::settle(Duration::from_millis(400), Duration::from_secs(8));
        freeze(&mut app.data.borrow_mut()); // the first look at the machine, taken as the window opened, has landed
        app.rebuild();
        unsafe { winrust_common::bench::shoot(h as _, out, name) };
    }
}
