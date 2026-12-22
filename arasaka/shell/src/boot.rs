//! The start-ups staged as scenes on the widgets' screen: the boot log, the neon sign, the torn bands, and the sign
//! struck over the bands. Each draws the dark under the widgets, then what plays over them, from what it made when it
//! began; nothing of it outlives the scene.
use crate::{
    anim::{self, Part},
    script::Mark,
    skin::Skin,
    wall::Dice,
};
use arasaka_ui::{D2D_RECT_F, Dc, Gpu, ID2D1Bitmap1, ID2D1Brush, ID2D1Image, Strip, Text, motion, rect, rgba, turned, v};
use std::{cell::RefCell, f32::consts::TAU};
use windows::{
    Win32::Graphics::{
        Direct2D::{Common::{D2D_RECT_U, D2D1_COMPOSITE_MODE_DESTINATION_OUT, D2D1_COMPOSITE_MODE_SOURCE_OVER}, *},
        DirectWrite::DWRITE_FONT_WEIGHT_NORMAL,
    },
    core::{Interface, Result},
};
use windows_numerics::{Matrix3x2, Vector2};
use winrust_common::theme::{self, BANDS, CUTS, Cues, IGNITE, POST, SIGN, TEARS};

/// Installed with Windows: the log's columns need a face whose letters are all as wide.
const MONO: &str = "Consolas";

/// An element the scene brings in: where it stands, and when, in shares of the scene.
pub struct Item {
    pub name: &'static str,
    pub at: D2D_RECT_F,
    pub cue: (f32, f32),
}

/// How far `p` is into `cue`, 0 to 1.
fn into(p: f32, (from, long): (f32, f32)) -> f32 {
    ((p - from) / long).clamp(0.0, 1.0)
}

fn ease(p: f32) -> f32 {
    motion::ease(motion::ARRIVE, p)
}

/// The value of the last of `keys` reached at `p`.
pub fn held(keys: &[(f32, f32)], p: f32) -> f32 {
    keys.iter().rev().find(|k| k.0 <= p).map_or(0.0, |k| k.1)
}

pub enum Act {
    Post(Post),
    Ignite(Ignite),
    Bands(Bands),
    /// The sign struck in the black, then the picture resolving in bands behind it.
    Struck(Ignite, Bands),
}

impl Act {
    /// The scene `variant` stages on a screen of `size`, or `None` for those that only lift the black. `mark`: the
    /// script that stands beside the sign.
    pub fn new(gpu: &Gpu, skin: &Skin, variant: &str, size: (f32, f32), scale: f32, mark: Option<&Mark>) -> Result<Option<Self>> {
        Ok(match variant {
            "post" => Some(Act::Post(Post::new(gpu, skin, size, scale)?)),
            "ignite" => Some(Act::Ignite(Ignite::new(gpu, skin, size, scale, mark)?)),
            "materialize" => Some(Act::Bands(Bands::new(gpu, skin, variant, size, scale)?)),
            "materializeAlt" => Some(Act::Struck(Ignite::new(gpu, skin, size, scale, mark)?, Bands::new(gpu, skin, variant, size, scale)?)),
            _ => None,
        })
    }

    /// The dark, under the widgets.
    pub fn under(&self, dc: &Dc, p: f32, items: &[Item]) {
        match self {
            Act::Post(a) => a.under(dc, p),
            Act::Ignite(a) => a.under(dc, p, items),
            Act::Bands(_) | Act::Struck(..) => {}
        }
    }

    /// What plays over them.
    pub fn over(&self, gpu: &Gpu, dc: &Dc, p: f32, items: &[Item], mark: Option<&Mark>) -> Result<()> {
        match self {
            Act::Post(a) => a.over(gpu, dc, p, items)?,
            Act::Ignite(a) => a.over(dc, p, mark),
            Act::Bands(a) => a.over(dc, p),
            Act::Struck(sign, bands) => {
                bands.over(dc, p);
                sign.over(dc, p, mark);
            }
        }
        Ok(())
    }

    /// The torn bands it plays, if any.
    pub fn bands(&self) -> Option<&Bands> {
        match self {
            Act::Bands(b) | Act::Struck(_, b) => Some(b),
            _ => None,
        }
    }
}

/// The inks of the log: each line's parts are set in the text of their ink, spaces standing for the other parts.
#[derive(Clone, Copy, PartialEq)]
enum Ink {
    Faint,
    Soft,
    Plain,
    Good,
    Warn,
    Bad,
}

const INKS: &[Ink] = &[Ink::Faint, Ink::Soft, Ink::Plain, Ink::Good, Ink::Warn, Ink::Bad];

/// A line's parts: their column, ink and words.
type Line = Vec<(usize, Ink, String)>;

/// A page of the log by its number, set when its first line comes out.
struct Page(usize, Vec<(Ink, Text)>);

/// The POST: a system's boot log runs up the screen, stops dead on a fault, goes on by another way, then the desktop
/// loads piece by piece.
pub struct Post {
    size: (f32, f32),
    scale: f32,
    px: f32,
    letter: f32,
    line: f32,
    margin: f32,
    /// The lines the screen holds.
    rows: f32,
    pages: RefCell<Vec<Page>>,
    prompt: [Text; PROMPT.len()],
    black: ID2D1Brush,
    pens: [ID2D1Brush; INKS.len()],
    /// Each element's service over its frame, loading then loaded.
    labels: RefCell<Vec<(&'static str, [Text; 2])>>,
    /// Each service's line of the console as last set.
    said: RefCell<Vec<(String, Text)>>,
}

impl Post {
    fn new(gpu: &Gpu, skin: &Skin, size: (f32, f32), scale: f32) -> Result<Self> {
        let px = POST.px * scale;
        let set = |s: &str| mono(gpu, s, px);
        let one = set("0")?;
        let margin = POST.margin * scale;
        let warn = winrust_common::style::mix(skin.accent(), skin.text(), 0.5);
        let pen = |c: u32| gpu.brush(rgba(c, 1.0));
        Ok(Self {
            size,
            scale,
            px,
            letter: one.w,
            line: one.h,
            margin,
            rows: ((size.1 - margin * 2.0) / one.h).floor(),
            pages: RefCell::default(),
            prompt: [set(PROMPT[0])?, set(PROMPT[1])?, set(PROMPT[2])?],
            black: pen(0)?,
            pens: [pen(skin.dim())?, pen(skin.dim())?, pen(skin.text())?, pen(skin.accent2())?, pen(warn)?, pen(skin.danger())?],
            labels: RefCell::default(),
            said: RefCell::default(),
        })
    }

    fn pen(&self, ink: Ink, o: f32) -> &ID2D1Brush {
        let pen = &self.pens[ink as usize];
        unsafe { pen.SetOpacity(if ink == Ink::Faint { o * POST.faint } else { o }) };
        pen
    }

    fn under(&self, dc: &Dc, p: f32) {
        let (w, h) = self.size;
        // the picture comes down in rows, unevenly, at half its light until the desktop is whole
        let t = theme::boot_cues("post").map_or(1.0, |c| into(p, c.wall));
        let uneven = t - (t * TAU * 2.0).sin() / (TAU * 2.0);
        let y = ((uneven * POST.wall_rows).floor() / POST.wall_rows * h).round();
        let shade = POST.shade * (1.0 - ease(into(p, POST.light)));
        unsafe {
            self.black.SetOpacity(shade);
            dc.FillRectangle(&rect(0.0, 0.0, w, y), &self.black);
            self.black.SetOpacity(1.0);
            dc.FillRectangle(&rect(0.0, y, w, h - y), &self.black);
            if t > 0.0 && t < 1.0 {
                dc.FillRectangle(&rect(0.0, y, w, self.scale), self.pen(Ink::Good, 1.0));
            }
        }
    }

    fn over(&self, gpu: &Gpu, dc: &Dc, p: f32, items: &[Item]) -> Result<()> {
        if p < POST.clear {
            return self.log(gpu, dc, p);
        }
        self.pages.borrow_mut().clear();
        for i in items {
            self.build(gpu, dc, p, i)?;
        }
        self.console(gpu, dc, p, items)
    }

    /// The last lines out, as many as the screen holds.
    fn log(&self, gpu: &Gpu, dc: &Dc, p: f32) -> Result<()> {
        let out = anim::along(POST.rows, p).floor();
        let first = (out - self.rows).max(0.0);
        let (from, until, left) = POST.hush;
        let stuck = p >= from && p < until;
        let (w, _) = self.size;
        let y = |row: f32| self.margin + (row - first) * self.line;
        let mut pages = self.pages.borrow_mut();
        let (a, b) = (first as usize / POST.page, (out as usize).saturating_sub(1) / POST.page);
        pages.retain(|g| (a..=b).contains(&g.0));
        for n in a..=b {
            if !pages.iter().any(|g| g.0 == n) {
                pages.push(self.page(gpu, n)?);
            }
        }
        let rows = |from: f32, to: f32, o: f32| unsafe {
            dc.PushAxisAlignedClip(&rect(0.0, y(from), w, (to - from) * self.line), D2D1_ANTIALIAS_MODE_ALIASED);
            for Page(n, texts) in pages.iter() {
                for (ink, t) in texts {
                    t.decorate(dc, self.margin, y((n * POST.page) as f32), self.pen(*ink, o));
                }
            }
            dc.PopAxisAlignedClip();
        };
        if stuck {
            // silence: only what it is stuck on keeps its light
            let fault = POST.fault as f32;
            rows(first, fault, left);
            unsafe { dc.FillRectangle(&rect(0.0, y(fault), w, self.line), self.pen(Ink::Bad, POST.alarm)) };
            rows(fault, out, 1.0);
        } else {
            rows(first, out, 1.0);
        }
        // the cursor blinks while nothing comes
        if self.blinks(p) || (out > 0.0 && !stuck) {
            unsafe { dc.FillRectangle(&rect(self.margin, y(out), self.letter, self.line), self.pen(Ink::Plain, 1.0)) };
        }
        Ok(())
    }

    fn blinks(&self, p: f32) -> bool {
        (p / POST.blink) as usize % 2 == 0
    }

    fn page(&self, gpu: &Gpu, n: usize) -> Result<Page> {
        let columns = ((self.size.0 - self.margin * 2.0) / self.letter) as usize;
        let lines: Vec<Line> = (n * POST.page..((n + 1) * POST.page).min(POST.lines)).map(|i| line(i, columns)).collect();
        let mut texts = Vec::new();
        for &ink in INKS {
            let mut s = String::new();
            for l in &lines {
                let mut at = 0;
                for (x, _, part) in l.iter().filter(|r| r.1 == ink) {
                    s.extend(std::iter::repeat_n(' ', x.saturating_sub(at)));
                    s.push_str(part);
                    at = x + part.chars().count();
                }
                s.push('\n');
            }
            if !s.trim().is_empty() {
                texts.push((ink, mono(gpu, &s, self.px)?));
            }
        }
        Ok(Page(n, texts))
    }

    /// An element loading: its frame drawn round from a corner, its service's name over it; it fills in once framed.
    fn build(&self, gpu: &Gpu, dc: &Dc, p: f32, i: &Item) -> Result<()> {
        let t = into(p, i.cue);
        // the frame stays a moment after it is filled, then goes
        let gone = into(p, (i.cue.0 + i.cue.1, i.cue.1 * POST.frame));
        if t <= 0.0 || gone >= 1.0 {
            return Ok(());
        }
        let mut labels = self.labels.borrow_mut();
        if !labels.iter().any(|l| l.0 == i.name) {
            let set = |status: &str| mono(gpu, &format!("[ {status} ] {}", i.name), POST.label * self.scale);
            labels.push((i.name, [set("....")?, set(" OK ")?]));
        }
        let (room, o) = (POST.room * self.scale, 1.0 - gone);
        let r = D2D_RECT_F { left: i.at.left - room, top: i.at.top - room, right: i.at.right + room, bottom: i.at.bottom + room };
        let round = [v(r.left, r.top), v(r.right, r.top), v(r.right, r.bottom), v(r.left, r.bottom), v(r.left, r.top)];
        run(dc, &round, (0.0, t / POST.frame), self.pen(Ink::Good, o), self.scale);
        if let Some((_, l)) = labels.iter().find(|l| l.0 == i.name) {
            let (l, ink) = if t < 1.0 { (&l[0], Ink::Plain) } else { (&l[1], Ink::Good) };
            let gap = self.scale * 2.0;
            let x = r.left.clamp(0.0, (self.size.0 - l.w).max(0.0));
            let y = if r.top - l.h - gap > 0.0 { r.top - l.h - gap } else { r.bottom + gap };
            l.decorate(dc, x, y, self.pen(ink, o));
        }
        Ok(())
    }

    /// The prompt on the cleared screen, then a line for each element as it loads.
    fn console(&self, gpu: &Gpu, dc: &Dc, p: f32, items: &[Item]) -> Result<()> {
        let shut = into(p, POST.close);
        if shut >= 1.0 {
            return Ok(());
        }
        let (w, h) = self.size;
        let (wide, plate) = (POST.console.0 * self.letter, POST.console.1);
        let tall = ((items.len() + PROMPT.len() + 1) as f32) * self.line;
        let (x, y) = (((w - wide) / 2.0).round(), ((h - tall) / 2.0).round());
        let (pad, open) = (self.line, (1.0 - ease(shut)) * (tall / 2.0 + self.line));
        let frame = rect(x - pad, h / 2.0 - open, wide + pad * 2.0, open * 2.0);
        let row = |n: usize| y + n as f32 * self.line;
        let [system, login, start] = &self.prompt;
        let asked = PROMPT[1].find(':').map_or(0, |i| i + 2) as f32;
        let typed = asked + (into(p, POST.typed) * (PROMPT[1].len() as f32 - asked)).floor();
        let logged = p >= POST.typed.0 + POST.typed.1;
        unsafe {
            dc.PushAxisAlignedClip(&frame, D2D1_ANTIALIAS_MODE_ALIASED);
            self.black.SetOpacity(plate);
            dc.FillRectangle(&frame, &self.black);
            self.black.SetOpacity(1.0);
            system.decorate(dc, x, row(0), self.pen(Ink::Soft, 1.0));
            dc.PushAxisAlignedClip(&rect(x, row(1), typed * self.letter, self.line), D2D1_ANTIALIAS_MODE_ALIASED);
            login.decorate(dc, x, row(1), self.pen(Ink::Plain, 1.0));
            dc.PopAxisAlignedClip();
        }
        if logged {
            start.decorate(dc, x, row(2), self.pen(Ink::Plain, 1.0));
        }
        let mut said = self.said.borrow_mut();
        let mut order: Vec<&Item> = items.iter().filter(|i| p > i.cue.0).collect();
        order.sort_by(|a, b| a.cue.0.total_cmp(&b.cue.0));
        let last = order.len() + PROMPT.len();
        for (k, i) in order.into_iter().enumerate() {
            let (words, ink) = service(i.name, into(p, i.cue));
            if said.get(k).is_none_or(|s| s.0 != words) {
                let set = mono(gpu, &words, self.px)?;
                if k < said.len() { said[k] = (words, set) } else { said.push((words, set)) }
            }
            said[k].1.decorate(dc, x, row(k + PROMPT.len()), self.pen(ink, 1.0));
        }
        unsafe {
            if self.blinks(p) {
                let (cx, cy) = if logged { (x, row(last)) } else { (x + typed * self.letter, row(1)) };
                dc.FillRectangle(&rect(cx, cy, self.letter, self.line), self.pen(Ink::Plain, 1.0));
            }
            dc.PopAxisAlignedClip();
        }
        Ok(())
    }
}

fn mono(gpu: &Gpu, s: &str, px: f32) -> Result<Text> {
    gpu.text(s, MONO, px, DWRITE_FONT_WEIGHT_NORMAL, 0.0)
}

const PROMPT: &[&str] = &["ARASAKA OS 20.77 tty1", "arasaka login: session", "Starting desktop session..."];

/// A service's line in the console, `t` of its time in.
fn service(name: &str, t: f32) -> (String, Ink) {
    let steps = POST.bar;
    let done = (t * steps as f32) as usize;
    let bar: String = (0..steps).map(|i| if i < done { '#' } else { '.' }).collect();
    let (status, ink) = if t < 1.0 { ("....", Ink::Plain) } else { (" OK ", Ink::Good) };
    (format!("[ {status} ] {name:<width$}[{bar}] {:>3}%", done * POST.whole / steps, width = POST.name), ink)
}

/// What the firmware says before the kernel starts.
const FIRMWARE: &[&str] = &[
    "ARASAKA BIOS 4.21  Copyright (C) 2077 Arasaka Corporation",
    "",
    "CPU0: package ok, 16 threads online",
    "Memory test: 32768M OK",
    "Display adapter: primary, atomic modesetting",
    "NVMe0: boot device",
    "",
    "Loading arasaka-kernel 6.20.77 ...",
    "Loading initial ramdisk ...",
    "",
    "EFI stub: loaded initrd from LINUX_EFI_INITRD_MEDIA_GUID device path",
    "EFI stub: measured initrd data into PCR 9",
    "",
];

/// Where the boot sticks, and the way it finds round.
const FAULT: &[(Ink, &str, &str)] = &[
    (Ink::Bad, " ERR  ", "Failed to start session-link.service: primary route not responding"),
    (Ink::Soft, "      ", "See 'journalctl -xe' for details. Trying the next route in 300 ms."),
    (Ink::Warn, " WARN ", "session-link.service: rerouting through relay 02"),
    (Ink::Plain, " .... ", "Starting session-link.service, attempt 2 of 5"),
    (Ink::Good, "  OK  ", "Started session-link.service - Desktop session link."),
    (Ink::Good, "  OK  ", "Reached target session.target - Desktop session, resuming queued jobs."),
];

const UNITS: &[(&str, &str)] = &[
    ("systemd-journald.service", "Journal Service"),
    ("systemd-udevd.service", "Rule-based Manager for Device Events"),
    ("boot.mount", "/boot"),
    ("home.mount", "/home"),
    ("var-log.mount", "/var/log"),
    ("dev-hugepages.mount", "Huge Pages File System"),
    ("tmp.mount", "Temporary Directory /tmp"),
    ("swap.target", "Swaps"),
    ("local-fs.target", "Local File Systems"),
    ("cryptsetup.target", "Local Encrypted Volumes"),
    ("systemd-modules-load.service", "Load Kernel Modules"),
    ("systemd-sysctl.service", "Apply Kernel Variables"),
    ("systemd-random-seed.service", "Load/Save Random Seed"),
    ("systemd-tmpfiles-setup.service", "Create Volatile Files and Directories"),
    ("systemd-timesyncd.service", "Network Time Synchronization"),
    ("systemd-resolved.service", "Network Name Resolution"),
    ("systemd-networkd.service", "Network Configuration"),
    ("network-online.target", "Network is Online"),
    ("dbus.socket", "D-Bus System Message Bus Socket"),
    ("dbus.service", "D-Bus System Message Bus"),
    ("systemd-logind.service", "User Login Management"),
    ("polkit.service", "Authorization Manager"),
    ("udisks2.service", "Disk Manager"),
    ("upower.service", "Daemon for power management"),
    ("bluetooth.service", "Bluetooth service"),
    ("wpa-supplicant.service", "WPA supplicant"),
    ("pipewire.service", "Multimedia Service"),
    ("wireplumber.service", "Multimedia Session Manager"),
    ("cpu-governor.service", "CPU frequency governor"),
    ("thermald.service", "Thermal Daemon Service"),
    ("fan-control.service", "Fan curves"),
    ("smartd.service", "Disk health monitor"),
    ("firewall.service", "Packet filter"),
    ("ice-filter.service", "Intrusion countermeasures"),
    ("subnet-watch.service", "Subnet watcher"),
    ("relay-01.service", "Relay 01"),
    ("relay-02.service", "Relay 02"),
    ("font-cache.service", "Font cache"),
    ("icon-cache.service", "Icon cache"),
    ("wall-store.service", "Wallpaper store"),
    ("glass.service", "Backdrop blur"),
    ("compositor.service", "Desktop compositor"),
    ("gauges-feed.service", "Sensor readings"),
    ("media-watch.service", "Media session watcher"),
    ("app-index.service", "Application index"),
    ("hotkeys.service", "Global shortcuts"),
    ("notify.service", "Notification service"),
    ("sleep-watch.timer", "Idle timer"),
];

const KERNEL: &[&str] = &[
    "BIOS-e820: [mem 0x0000000000100000-0x00000000@a@afff] usable",
    "BIOS-e820: [mem 0x00000000@a@a000-0x00000000@afff] reserved",
    "ACPI: SSDT 0x00000000@a@a 00@a (v02 ARSK  CpuPm    00003000)",
    "ACPI: IRQ@d used by override.",
    "smpboot: CPU@d: booted, hwthread ok",
    "pci 0000:@x:00.0: [10de:@a] type 00 class 0x030000 PCIe Legacy Endpoint",
    "pci 0000:@x:00.0: BAR 0 [mem 0x@a0000-0x@affff 64bit]",
    "pci 0000:@x:02.1: PME# supported from D0 D3hot D3cold",
    "pcieport 0000:@x:01.2: AER: enabled with IRQ @d",
    "nvme nvme0: @d/0/0 default/read/poll queues",
    "nvme0n1: p1 p2 p3 p4",
    "EXT4-fs (nvme0n1p@d): mounted filesystem with ordered data mode",
    "usb 1-@d: new high-speed USB device number @d using xhci_hcd",
    "usb 1-@d: New USB device found, idVendor=@a, idProduct=@a, bcdDevice= 2.00",
    "hid-generic 0003:@a:@a.00@x: input,hidraw@d: USB HID v1.11 Keyboard",
    "input: Wireless receiver as /devices/pci0000:00/0000:@x:01.3/input@d",
    "amd_iommu: Adding device 0000:@x:00.0 to group @d",
    "thermal thermal_zone@d: registered as acpitz, @d C",
    "cpufreq: policy@d: governor schedutil ready",
    "random: crng init done, seed @a@a",
    "tcp_listen_portaddr_hash hash table entries: 16384 (order: @d)",
    "audit: type=1130 audit(@a.@d:@d): pid=1 uid=0 res=success",
    "Bluetooth: hci0: firmware revision 0.@d build @d",
    "r8169 0000:@x:00.0 eth0: Link is Up - 2.5Gbps/Full",
    "wlan0: associated, aid=@d, signal ok",
    "snd_hda_codec_hdmi hdaudioC@dD0: HDMI audio ready",
    "drm: initialized, @d heads, atomic modesetting",
    "drm: fb0: primary plane 0x@a@a, pitch @d",
    "zram0: detected capacity change from 0 to @a",
    "cgroup: memory.high set for desktop.slice",
    "fuse: init (API version 7.@d)",
    "ntfs3: volume 0x@a@a mounted read-write",
    "ice: filter table @x loaded, @d rules",
    "relay: handshake 0x@a@a accepted",
];

/// What the numbers of a log line are drawn from: the same log at each start.
struct Draw(Dice);

impl Draw {
    fn of(i: usize) -> Self {
        // a seed as small as a line's number would draw nearly the same as its neighbours': shaken first
        let n = i as u64 + 1;
        let mut d = Dice::seeded(n.rotate_left(u16::BITS) ^ n.rotate_left(u32::BITS) ^ n);
        (0..u8::BITS).for_each(|_| _ = d.unit());
        Self(d)
    }

    fn hex(&mut self, letters: usize) -> String {
        (0..letters).map(|_| char::from_digit(self.0.below(POST.hex as usize) as u32, POST.hex).unwrap_or('0')).collect()
    }

    /// `s` with its marks drawn: `@a` four hexadecimal digits, `@x` two, `@d` a small number.
    fn fill(&mut self, s: &str) -> String {
        let mut parts = s.split('@');
        let mut out = parts.next().unwrap_or_default().to_string();
        for part in parts {
            let (mark, rest) = part.split_at(1);
            out += &match mark {
                "a" => self.hex(2) + &self.hex(2),
                "x" => self.hex(2),
                _ => (self.0.below(POST.small) + 1).to_string(),
            };
            out += rest;
        }
        out
    }
}

/// Line `i` of the log on a screen `columns` letters wide.
fn line(i: usize, columns: usize) -> Line {
    let mut d = Draw::of(i);
    let (open, word_at, close, text_at) = POST.columns;
    let status = |ink, word: &str, text: String| vec![(open, Ink::Plain, "[".into()), (word_at, ink, word.to_string()), (close, Ink::Plain, "]".into()), (text_at, Ink::Plain, text)];
    let mut out: Line = if let Some(s) = FIRMWARE.get(i) {
        vec![(0, Ink::Plain, s.to_string())]
    } else if let Some(&(ink, word, text)) = i.checked_sub(POST.fault).and_then(|k| FAULT.get(k)) {
        let mut l = status(ink, word, text.into());
        if let (Ink::Bad | Ink::Warn | Ink::Soft, Some(t)) = (ink, l.last_mut()) {
            t.1 = ink;
        }
        l
    } else if d.0.unit() < POST.kernel {
        let (first, step) = POST.clock;
        let at = first + ((i - FIRMWARE.len()) as f32 + d.0.unit()) * step;
        let text = d.0.below(KERNEL.len());
        vec![(0, Ink::Soft, format!("[{at:>12.6}]")), (POST.stamp, Ink::Plain, d.fill(KERNEL[text]))]
    } else {
        // each has its turn: a name comes back only after all the others
        let (unit, name) = UNITS[i * POST.stride % UNITS.len()];
        let verb = match unit.rsplit('.').next() {
            Some("mount") => "Mounted",
            Some("target") => "Reached target",
            Some("socket") => "Listening on",
            _ => "Started",
        };
        // trouble comes rarely, and the next try succeeds
        let roll = d.0.unit();
        let (bad, slow, starting) = POST.odds;
        if roll < bad {
            status(Ink::Bad, " ERR  ", format!("{unit}: exited, restarted, attempt 2 succeeded"))
        } else if roll < slow {
            status(Ink::Warn, " WARN ", format!("{unit}: slow to answer, {} ms, kept", d.0.below(KERNEL.len()) * POST.small))
        } else if roll < starting {
            status(Ink::Soft, " .... ", format!("Starting {unit} - {name}..."))
        } else {
            status(Ink::Good, "  OK  ", format!("{verb} {unit} - {name}."))
        }
    };
    let (back, on, off) = POST.dump;
    let used = out.last().map_or(0, |l| l.0 + l.2.chars().count());
    if i >= FIRMWARE.len() && i % (on + off) < on && columns > back + used {
        let half = |d: &mut Draw| (0..u8::BITS).map(|_| d.hex(2)).collect::<Vec<_>>().join(" ");
        let words = format!("{}  {}  {}", d.hex(u8::BITS as usize), half(&mut d), half(&mut d));
        out.push((columns - back, Ink::Faint, words));
    }
    out
}

/// Draws the part of `points` between two shares of its length; where it ends.
fn run(dc: &Dc, points: &[Vector2], (from, to): (f32, f32), pen: &ID2D1Brush, width: f32) -> Vector2 {
    let total = length(points);
    let (from, to) = (from.max(0.0) * total, to.min(1.0) * total);
    let (mut at, mut tip) = (0.0, points[0]);
    for s in points.windows(2) {
        let long = length(s);
        let on = |d: f32| {
            let k = if long > 0.0 { ((d - at) / long).clamp(0.0, 1.0) } else { 0.0 };
            v(s[0].X + (s[1].X - s[0].X) * k, s[0].Y + (s[1].Y - s[0].Y) * k)
        };
        if to > at {
            tip = on(to);
            if from < at + long {
                unsafe { dc.DrawLine(on(from), tip, pen, width, None) };
            }
        }
        at += long;
    }
    tip
}

fn length(points: &[Vector2]) -> f32 {
    points.windows(2).map(|s| (s[1].X - s[0].X).hypot(s[1].Y - s[0].Y)).sum()
}

/// The shape `mask` in `pen` from `at`.
fn fill(dc: &Dc, mask: &ID2D1Bitmap1, pen: &ID2D1Brush, at: (f32, f32)) {
    unsafe {
        let s = mask.GetSize();
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
        dc.FillOpacityMask(mask, pen, Some(&rect(at.0, at.1, s.width, s.height)), Some(&rect(0.0, 0.0, s.width, s.height)));
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
}

/// The ignition: a spark draws the neon sign, which strikes, holds, then lights the desktop along its circuit lines.
pub struct Ignite {
    size: (f32, f32),
    scale: f32,
    sign: D2D_RECT_F,
    /// The sign with its script: the lines start from its sides.
    whole: D2D_RECT_F,
    /// The emblem's tubes: the ring, the wood, the fruits.
    tubes: Vec<Vec<Vec<Vector2>>>,
    /// The sign's shape, then it lit and the room around it for its glow.
    mask: ID2D1Bitmap1,
    lit: ID2D1Bitmap1,
    room: f32,
    halo: ID2D1Brush,
    /// A light, drawn once: it takes the dark off where it falls.
    pool: ID2D1Bitmap1,
    black: ID2D1Brush,
    pen: ID2D1Brush,
    hot: ID2D1Brush,
    /// Where the script stands beside the sign, and its size against its own.
    script: (f32, f32, f32),
}

impl Ignite {
    fn new(gpu: &Gpu, skin: &Skin, size: (f32, f32), scale: f32, mark: Option<&Mark>) -> Result<Self> {
        let wide = IGNITE.wide * scale;
        let k = wide / SIGN.size.0;
        let tall = SIGN.size.1 * k;
        let gap = IGNITE.gap * scale;
        // a script set down stands at the sign's right, one set across under it
        let beside = mark.is_some_and(|m| m.h > m.w);
        let fit = mark.map_or(0.0, |m| if beside { tall * IGNITE.script / m.h } else { (wide * IGNITE.script / m.w).min(1.0) });
        let (mw, mh) = mark.map_or((0.0, 0.0), |m| (m.w * fit, m.h * fit));
        // the emblem's ring stands at the screen's middle, the name and the script around it
        let x = size.0 / 2.0 - SIGN.ring.0 * k;
        let y = (size.1 - tall - if mark.is_some() && !beside { gap + mh } else { 0.0 }) / 2.0;
        let script = if beside { (x + wide + gap, y + (tall - mh) / 2.0, fit) } else { ((size.0 - mw) / 2.0, y + tall + gap, fit) };
        let circle = |(cx, cy, r): (f32, f32, f32)| -> Vec<Vector2> {
            // from the top, once round
            (0..=SIGN.sides).map(|i| i as f32 / SIGN.sides as f32 * TAU).map(|a| v(x + (cx + r * a.sin()) * k, y + (cy - r * a.cos()) * k)).collect()
        };
        let tubes = vec![vec![circle(SIGN.ring)], SIGN.wood.iter().map(|l| l.iter().map(|&(a, b)| v(x + a * k, y + b * k)).collect()).collect(), SIGN.fruits.map(circle).into()];
        let accent = skin.accent();
        let (pen, hot) = (gpu.brush(rgba(accent, 1.0))?, gpu.brush(rgba(winrust_common::style::mix(accent, IGNITE.white, IGNITE.heat), 1.0))?);
        let mask = crate::desk::logo(gpu, wide)?;
        let room = IGNITE.glow.0 * scale * 2.0;
        let shape = |dc: &Dc, pen: &ID2D1Brush| {
            fill(dc, &mask, pen, (room, room));
            Ok(())
        };
        let (wash, near) = (gpu.glow(IGNITE.glow.0 * scale, |dc| shape(dc, &pen))?, gpu.glow(IGNITE.glow.1 * scale, |dc| shape(dc, &pen))?);
        let lit = gpu.offscreen((wide + room * 2.0).ceil() as u32, (tall + room * 2.0).ceil() as u32, |dc| {
            for g in [&wash, &near] {
                unsafe { dc.DrawImage(g, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER) };
            }
            shape(dc, &hot)
        })?;
        let sign = rect(x, y, wide, tall);
        let (mid, rim) = (IGNITE.halo_fall, IGNITE.pool_rim);
        let side = IGNITE.pool_px;
        let light = gpu.radial(side / 2.0, side / 2.0, side / 2.0, side / 2.0, &[(0.0, rgba(0, 1.0)), (rim.0, rgba(0, rim.1)), (1.0, rgba(0, 0.0))])?;
        Ok(Self {
            size,
            scale,
            sign,
            whole: mark.map_or(sign, |_| arasaka_ui::union(sign, rect(script.0, script.1, mw, mh))),
            tubes,
            mask,
            lit,
            room,
            halo: gpu.radial(0.0, 0.0, 1.0, 1.0, &[(0.0, rgba(accent, 1.0)), (mid.0, rgba(accent, mid.1)), (1.0, rgba(accent, 0.0))])?,
            pool: gpu.offscreen(side as u32, side as u32, |dc| unsafe { Ok(dc.FillRectangle(&rect(0.0, 0.0, side, side), &light)) })?,
            black: gpu.brush(rgba(0, 1.0))?,
            pen,
            hot,
            script,
        })
    }

    fn middle(r: &D2D_RECT_F) -> (f32, f32) {
        ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
    }

    /// Where each line ends, the moment its light gets there, and where on its way it turns: the picture's parts, then
    /// the elements, on their side that faces the sign.
    fn ends<'a>(&self, items: &'a [Item]) -> impl Iterator<Item = ((f32, f32), f32, f32)> + 'a {
        let ((w, h), c) = (self.size, Self::middle(&self.whole));
        let parts = IGNITE.sectors.iter().map(move |&(x, y, at, turn)| ((x * w, y * h), at, turn));
        let count = items.len() as f32 + 1.0;
        parts.chain(items.iter().enumerate().map(move |(i, e)| ((c.0.clamp(e.at.left, e.at.right), c.1.clamp(e.at.top, e.at.bottom)), e.cue.0, (i as f32 + 1.0) / count)))
    }

    fn under(&self, dc: &Dc, p: f32, items: &[Item]) {
        let (w, h) = self.size;
        let all = rect(0.0, 0.0, w, h);
        let (left, dip) = (1.0 - ease(into(p, IGNITE.rest)), anim::along(IGNITE.surge, p));
        unsafe {
            if left > 0.0 {
                self.black.SetOpacity(left);
                dc.FillRectangle(&all, &self.black);
                let (from, to, long) = IGNITE.pool;
                for ((x, y), at, _) in self.ends(items).filter(|e| e.1 < p) {
                    let r = (from + (to - from) * ease(into(p, (at, long)))) * w;
                    let k = r * 2.0 / IGNITE.pool_px;
                    turned(dc, Matrix3x2::scale(k, k) * Matrix3x2::translation(x - r, y - r), || dc.DrawImage(&self.pool, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_DESTINATION_OUT));
                }
            }
            if dip > 0.0 {
                self.black.SetOpacity(dip);
                dc.FillRectangle(&all, &self.black);
            }
        }
        self.wires(dc, p, items, 1.0 - ease(into(p, IGNITE.leave)), dip);
    }

    fn over(&self, dc: &Dc, p: f32, mark: Option<&Mark>) {
        let o = 1.0 - ease(into(p, IGNITE.leave));
        if o <= 0.0 {
            return;
        }
        // the surge takes its light off the picture and puts it in the sign and the lines
        let boost = anim::along(IGNITE.surge, p);
        let level = held(IGNITE.strike, p) * o;
        let (cx, cy) = Self::middle(&self.sign);
        if level > 0.0 {
            self.shine(dc, v(cx, cy), IGNITE.halo.0 * self.scale * (1.0 + boost), (IGNITE.halo.1 + boost) * level);
        }
        self.trace(dc, p, o);
        unsafe {
            if level > 0.0 {
                let s = self.lit.GetSize();
                dc.DrawBitmap(&self.lit, Some(&rect(self.sign.left - self.room, self.sign.top - self.room, s.width, s.height)), level, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
            }
            if let Some(m) = mark {
                let (x, y, k) = self.script;
                turned(dc, Matrix3x2::scale(k, k) * Matrix3x2::translation(x, y), || m.draw(dc, 0.0, 0.0, held(IGNITE.script_strike, p) * o, 1.0));
            }
        }
    }

    /// The emblem's tubes, unlit behind the spark that draws them.
    fn trace(&self, dc: &Dc, p: f32, o: f32) {
        let (core, around, dim, hot) = IGNITE.tube;
        let (s, t) = (&self.sign, into(p, IGNITE.name));
        if t > 0.0 {
            let ((mid, _), half) = (Self::middle(s), (s.right - s.left) / 2.0 * t);
            let top = s.top + (s.bottom - s.top) * SIGN.name.0;
            unsafe {
                self.pen.SetOpacity(dim * dim * o);
                dc.PushAxisAlignedClip(&D2D_RECT_F { left: mid - half, top, right: mid + half, bottom: s.bottom }, D2D1_ANTIALIAS_MODE_ALIASED);
                fill(dc, &self.mask, &self.pen, (s.left, s.top));
                dc.PopAxisAlignedClip();
            }
            if t < 1.0 {
                let y = s.top + (s.bottom - s.top) * SIGN.name.1;
                self.spark(dc, v(mid - half, y), 1.0);
                self.spark(dc, v(mid + half, y), 1.0);
            }
        }
        for (tubes, cue) in self.tubes.iter().zip([IGNITE.ring, IGNITE.wood, IGNITE.fruits]) {
            let t = into(p, cue);
            for tube in tubes.iter().filter(|_| t > 0.0) {
                unsafe { self.pen.SetOpacity(dim * o) };
                let tip = run(dc, tube, (0.0, t), &self.pen, core * self.scale);
                if t < 1.0 {
                    // hot where the spark has just been
                    run(dc, tube, (t - hot, t), &self.pen, around * self.scale);
                    unsafe { self.hot.SetOpacity(1.0) };
                    run(dc, tube, (t - hot, t), &self.hot, core * self.scale);
                    self.spark(dc, tip, 1.0);
                }
            }
        }
    }

    fn shine(&self, dc: &Dc, at: Vector2, r: f32, o: f32) {
        unsafe {
            self.halo.SetTransform(&(Matrix3x2::scale(r, r) * Matrix3x2::translation(at.X, at.Y)));
            self.halo.SetOpacity(o);
            dc.FillRectangle(&rect(at.X - r, at.Y - r, r * 2.0, r * 2.0), &self.halo);
        }
    }

    fn spark(&self, dc: &Dc, at: Vector2, o: f32) {
        let (core, around) = IGNITE.spark;
        self.shine(dc, at, around * self.scale, o);
        let r = core * self.scale;
        unsafe {
            self.hot.SetOpacity(o);
            dc.FillEllipse(&D2D1_ELLIPSE { point: at, radiusX: r, radiusY: r }, &self.hot);
        }
    }

    fn wires(&self, dc: &Dc, p: f32, items: &[Item], o: f32, boost: f32) {
        let (width, dim) = (IGNITE.wire.0 * self.scale, IGNITE.wire.1);
        for (to, at, turn) in self.ends(items) {
            let t = into(p, (at - IGNITE.travel, IGNITE.travel));
            if t <= 0.0 {
                continue;
            }
            let path = self.route(to, turn);
            // it leaves fast and slows as it gets there
            let head = ease(t);
            unsafe { self.pen.SetOpacity(((dim + boost) * o).min(1.0)) };
            run(dc, &path, (0.0, head), &self.pen, width);
            if t < 1.0 {
                unsafe { self.hot.SetOpacity(o) };
                let tip = run(dc, &path, (head - IGNITE.tail * self.scale / length(&path).max(1.0), head), &self.hot, width);
                self.spark(dc, tip, o);
            } else {
                let r = IGNITE.pad * self.scale;
                unsafe { dc.DrawEllipse(&D2D1_ELLIPSE { point: v(to.0, to.1), radiusX: r, radiusY: r }, &self.pen, width, None) };
            }
        }
    }

    /// The line from the sign to `to`, as a circuit's: straight, across at 45 degrees, straight; `turn` is the share
    /// of its straight part before it turns.
    fn route(&self, to: (f32, f32), turn: f32) -> Vec<Vector2> {
        let (s, c) = (&self.whole, Self::middle(&self.whole));
        let gap = IGNITE.gap / 2.0 * self.scale;
        let (w, h) = ((s.right - s.left) / 2.0 + gap, (s.bottom - s.top) / 2.0 + gap);
        let (dx, dy) = (to.0 - c.0, to.1 - c.1);
        // it starts on the sign's side nearest its end, as far along it as that end is along the screen's
        let from = if dx.abs() * h > dy.abs() * w { (c.0 + w * dx.signum(), c.1 + h * dy / (self.size.1 / 2.0)) } else { (c.0 + w * dx / (self.size.0 / 2.0), c.1 + h * dy.signum()) };
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let bend = dx.abs().min(dy.abs());
        let first = (dx.abs().max(dy.abs()) - bend) * turn;
        let a = if dx.abs() > dy.abs() { v(from.0 + dx.signum() * first, from.1) } else { v(from.0, from.1 + dy.signum() * first) };
        vec![v(from.0, from.1), a, v(a.X + dx.signum() * bend, a.Y + dy.signum() * bend), v(to.0, to.1)]
    }
}

/// How far a strip is thrown at `p`, across and down.
fn thrown(keys: &[(f32, f32, f32)], p: f32) -> (f32, f32) {
    keys.iter().rev().find(|k| k.0 <= p).map_or((0.0, 0.0), |k| (k.1, k.2))
}

/// The materialized picture: it resolves in bands, some cut short, some thrown aside that snap back by jerks.
pub struct Bands {
    size: (f32, f32),
    scale: f32,
    line: f32,
    black: ID2D1Brush,
    pen: ID2D1Brush,
    /// A strip of the widgets, taken from what is drawn then shown where it is thrown, and that strip in the two
    /// colours a far throw parts into.
    copy: ID2D1Bitmap1,
    split: [ID2D1Image; 2],
    fringes: [ID2D1Brush; 2],
    /// When they play in the scene, in shares of it.
    run: (f32, f32),
}

impl Bands {
    fn new(gpu: &Gpu, skin: &Skin, variant: &str, size: (f32, f32), scale: f32) -> Result<Self> {
        let colors = [skin.danger(), theme::global().effects().cyan];
        let pen = |c: u32| gpu.brush(rgba(c, 1.0));
        let (wide, tall) = (size.0 as u32, TEARS.iter().map(|t| t.tall * size.1 / BANDS.count).fold(0.0, f32::max).ceil() as u32 + 1);
        let copy = gpu.bitmap(wide, tall, &vec![0; (wide * tall) as usize * size_of::<u32>()])?;
        let tint = |c: u32| gpu.tint(&copy.cast()?, rgba(c, BANDS.ghost));
        let split = [tint(colors[0])?, tint(colors[1])?];
        Ok(Self { copy, split, size, scale, line: skin.look.tokens.rule(scale), black: pen(0)?, pen: pen(skin.accent())?, fringes: [pen(colors[0])?, pen(colors[1])?], run: theme::bands_run(variant) })
    }

    /// `tall` bands from `top`, between two shares of the width, on whole pixels.
    fn strip(&self, top: f32, tall: f32, (from, to): (f32, f32)) -> D2D_RECT_F {
        let ((w, h), n) = (self.size, BANDS.count);
        D2D_RECT_F { left: (from * w).round(), top: (top * h / n).round(), right: (to * w).round(), bottom: ((top + tall) * h / n).round() }
    }

    /// The thrown strips of the picture, for the compositor to show over it, the scene lasting `ms`; the farthest ones
    /// have a second, faint, past them.
    pub fn strips(&self, ms: f32) -> Vec<Strip> {
        let mut out = Vec::new();
        for t in &TEARS {
            let at = self.strip(t.top, t.tall, t.sides);
            let keys = |k: f32| t.keys.iter().map(|&(p, dx, dy)| (theme::of_bands(self.run, p) * ms, (dx * k * self.scale).round(), (dy * self.scale).round())).collect();
            out.push(Strip { at, keys: keys(1.0), alpha: 1.0 });
            if t.keys.iter().any(|k| k.1.abs() > BANDS.far) {
                out.push(Strip { at, keys: keys(1.0 + BANDS.apart), alpha: BANDS.ghost });
            }
        }
        out
    }

    /// The widgets just drawn as the thrown strips show them, over where they stand.
    pub fn torn(&self, dc: &Dc, p: f32) -> Result<()> {
        let p = theme::in_bands(self.run, p);
        let mut on = Matrix3x2::default();
        unsafe { dc.GetTransform(&mut on) };
        let drawn: ID2D1Bitmap1 = unsafe { dc.GetTarget()? }.cast()?;
        for t in &TEARS {
            let (dx, dy) = thrown(t.keys, p);
            if (dx, dy) == (0.0, 0.0) {
                continue;
            }
            let (x, y) = ((dx * self.scale).round(), (dy * self.scale).round());
            let r = self.strip(t.top, t.tall, t.sides);
            let from = D2D_RECT_U { left: on.M31 as u32, top: (on.M32 + r.top - y) as u32, right: (on.M31 + self.size.0) as u32, bottom: (on.M32 + r.bottom - y) as u32 };
            let show = |img: &ID2D1Image, x: f32| unsafe { dc.DrawImage(img, Some(&v(x, r.top)), None, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPOSITE_MODE_SOURCE_OVER) };
            unsafe {
                // a target with a clip on is not copied from as such: what it was told is drawn first
                dc.Flush(None, None)?;
                self.copy.CopyFromBitmap(None, &drawn, Some(&from))?;
                dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED);
                dc.Clear(Some(&rgba(0, 0.0)));
                if dx.abs() > BANDS.far {
                    show(&self.split[0], x * (1.0 + BANDS.apart));
                    show(&self.split[1], x * (1.0 - BANDS.apart));
                }
                show(&self.copy, x);
                dc.PopAxisAlignedClip();
            }
        }
        Ok(())
    }

    fn over(&self, dc: &Dc, p: f32) {
        let (p, (w, h)) = (theme::in_bands(self.run, p), self.size);
        let (left, n) = (anim::covered("materialize", p), BANDS.count);
        for t in &TEARS {
            self.bare(dc, t, p);
        }
        for c in &CUTS {
            let (from, to) = thrown(c.keys, p);
            if from < to {
                let r = self.strip(c.top, c.tall, (from, to));
                unsafe {
                    dc.FillRectangle(&r, &self.black);
                    // its open ends burn like the bands' edges
                    self.pen.SetOpacity(1.0);
                    for x in [(from > 0.0).then_some(r.left - self.line), (to < 1.0).then_some(r.right)].into_iter().flatten() {
                        dc.FillRectangle(&rect(x, r.top, self.line, r.bottom - r.top), &self.pen);
                    }
                }
            }
        }
        unsafe {
            // the picture resolves in bands, the top ones first
            self.pen.SetOpacity(BANDS.edge);
            for i in 0..n as usize {
                let (y, tall) = (i as f32 * h / n, h / n);
                let dark = tall * (left * (1.0 + BANDS.lag) - BANDS.lag * (1.0 - i as f32 / n)).clamp(0.0, 1.0);
                dc.FillRectangle(&rect(0.0, y, w, dark), &self.black);
                if dark > 0.0 && dark < tall {
                    dc.FillRectangle(&rect(0.0, y + dark - self.line, w, self.line), &self.pen);
                }
            }
        }
    }

    /// What a thrown strip leaves bare, black, and where its colours part, the fringes of its end.
    fn bare(&self, dc: &Dc, t: &theme::Tear, p: f32) {
        let dx = (thrown(t.keys, p).0 * self.scale).round();
        if dx == 0.0 {
            return;
        }
        let r = self.strip(t.top, t.tall, t.sides);
        let tall = r.bottom - r.top;
        unsafe {
            dc.FillRectangle(&rect(if dx > 0.0 { r.left } else { r.right + dx }, r.top, dx.abs(), tall), &self.black);
            if dx.abs() > BANDS.far * self.scale {
                let (wide, edge) = (BANDS.fringe * self.scale, if dx > 0.0 { r.left + dx } else { r.right + dx });
                let [red, cyan] = &self.fringes;
                cyan.SetOpacity(BANDS.wash);
                dc.FillRectangle(&rect(r.left + dx.max(0.0), r.top, r.right - r.left - dx.abs(), tall), cyan);
                cyan.SetOpacity(BANDS.ghost);
                red.SetOpacity(BANDS.ghost);
                dc.FillRectangle(&rect(edge - wide, r.top, wide, tall), red);
                dc.FillRectangle(&rect(edge, r.top, wide, tall), cyan);
            }
        }
    }
}

/// How an element comes in as `variant` stages it, `q` of its own time in: its opacity and the share of it shown.
pub fn pose(variant: &str, part: &Part, q: f32) -> (f32, f32) {
    match (variant, part) {
        // nothing in the frame while it is drawn, then it fills in steps
        ("post", _) => (1.0, ((q - POST.frame) / (1.0 - POST.frame) * POST.fill).ceil().clamp(0.0, POST.fill) / POST.fill),
        (_, Part::Gauge(_)) => (held(IGNITE.falter, q), 1.0),
        _ => (ease(q), 1.0),
    }
}

/// When `part` comes in by `cues` and for how long, in shares of the scene.
pub fn cue(cues: &Cues, part: &Part) -> (f32, f32) {
    let (from, long) = part.of(&cues.parts);
    (from + cues.step * part.place() as f32, long)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_is_the_same_at_each_start_and_fits_its_columns() {
        let columns = 270;
        for i in 0..POST.lines {
            let l = line(i, columns);
            assert!(l == line(i, columns));
            assert!(l.windows(2).all(|p| p[0].0 + p[0].2.chars().count() <= p[1].0), "line {i} writes over itself");
            assert!(l.iter().all(|p| !p.2.contains('@')), "line {i} keeps a mark");
        }
        let status = |word: &str| (0..POST.lines).filter(|&i| line(i, columns).iter().any(|p| p.2.trim() == word)).count();
        assert!(status("OK") > POST.lines / 3, "{} lines are fine", status("OK"));
        assert!((1..=20).contains(&status("ERR")) && (1..=20).contains(&status("WARN")), "{} {}", status("ERR"), status("WARN"));
    }

    #[test]
    fn every_element_ends_whole() {
        for variant in ["post", "ignite"] {
            for part in [Part::Clock, Part::Gauge(2), Part::Button(3), Part::Acts] {
                assert_eq!(pose(variant, &part, 1.0), (1.0, 1.0), "{variant}");
            }
        }
    }
}
