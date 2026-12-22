//! The status bar's panels: network, sound, Bluetooth, the calendar with the notifications, the keyboard layouts and
//! the power actions. One window, activatable like Start so it takes the Wi-Fi password typing, closed when it loses
//! the focus. Each panel is a sheet in the old theme's look: a title with its switch, a status line, the rows, the
//! buttons. Slow reads run on threads of their own (`wifi`, `radio`, `notif`) and post WM_FLYREAD when they are done.
mod bench;

use crate::{
    apps,
    bar::{Anchor, Look, draw_svg},
    icons,
    lang::{self, Tr},
    notif,
    pace::{KillTimer, SetTimer},
    radio,
    skin::Skin,
    status, wifi,
};
use arasaka_ui::*;
use winrust_common::{calendar, theme::{self, Cut, Element, FlyoutDims, Slot}};
use std::sync::{
    Arc,
    atomic::{AtomicIsize, Ordering::Relaxed},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        Graphics::Direct2D::{D2D1_ANTIALIAS_MODE_ALIASED, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC},
        System::SystemInformation::GetTickCount64,
        UI::{
            Input::KeyboardAndMouse::{HKL, ReleaseCapture, SetCapture},
            WindowsAndMessaging::{GetForegroundWindow, HWND_TOPMOST, PostMessageW, SW_HIDE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, WM_APP},
        },
    },
    core::Result,
};

pub const WM_FLYREAD: u32 = WM_APP + 9;
pub const T_FLY: usize = 12;
/// A held power action fires when this timer comes.
pub const T_HOLD: usize = 11;

/// The flyouts' sizes, before a panel is laid out too.
fn dims() -> FlyoutDims {
    theme::of(Element::Flyouts).flyouts()
}

static NOTIFY: AtomicIsize = AtomicIsize::new(0);

/// Tells the shell that fresh data is waiting; the data modules call it from their threads.
pub fn ready() {
    unsafe {
        let _ = PostMessageW(Some(HWND(NOTIFY.load(Relaxed) as *mut _)), WM_FLYREAD, WPARAM(0), LPARAM(0));
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Net,
    Sound,
    Bt,
    Cal,
    Lang,
    Power,
}

/// What the Power panel offers. Those that close the apps fire only once held down.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Power {
    Lock,
    Sleep,
    SignOut,
    Restart,
    Off,
}

const POWERS: &[(Power, Tr, &str)] = &[
    (Power::Lock, lang::LOCK, icons::LOCK),
    (Power::Sleep, lang::SLEEP, icons::MOON),
    (Power::SignOut, lang::SIGN_OUT, icons::SIGN_OUT),
    (Power::Restart, lang::RESTART, icons::RESTART),
    (Power::Off, lang::SHUT_DOWN, icons::POWER),
];

impl Power {
    fn held(self) -> bool {
        matches!(self, Power::SignOut | Power::Restart | Power::Off)
    }

    /// The powers offered: the "no-power" bar option takes away restart and shut down.
    fn offered() -> impl Iterator<Item = &'static (Power, Tr, &'static str)> {
        let all = crate::config::bar_opt("no-power") == 0;
        POWERS.iter().filter(move |p| all || !matches!(p.0, Power::Restart | Power::Off))
    }

    pub fn run(self) {
        match self {
            Power::Lock => apps::run("rundll32.exe", "user32.dll,LockWorkStation"),
            Power::Sleep => drop(std::thread::spawn(winrust_common::power::sleep_now)),
            Power::SignOut => apps::run("shutdown.exe", "/l"),
            Power::Restart => apps::run("shutdown.exe", "/r /t 0"),
            Power::Off => apps::run("shutdown.exe", "/s /hybrid /t 0"),
        }
    }
}

/// What happens to a power row: pressed, released, its hold timer come, or the pointer gone from it.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Press {
    Down,
    Up,
    Full,
    Left,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    Hold,
    Fire,
    Drop,
    Wait,
}

/// The confirmation of a power action: one that cannot be undone fires once its gauge has filled with the button
/// held, the others on release. `holding`: this row's gauge is running.
fn step(p: Power, holding: bool, e: Press) -> Step {
    match (p.held(), e) {
        (false, Press::Up) => Step::Fire,
        (false, _) => Step::Wait,
        (true, Press::Down) => Step::Hold,
        (true, Press::Full) if holding => Step::Fire,
        (true, Press::Up | Press::Left) if holding => Step::Drop,
        _ => Step::Wait,
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Switch,
    Slider,
    Row(usize),
    Dismiss(usize),
    Foot(usize),
    Prev,
    Next,
    Month,
}

#[derive(Clone, Copy, PartialEq)]
enum Foot {
    Open(&'static str),
    /// A page of Windows' own Settings, where rust-settings has one too.
    Windows(&'static str),
    Clear,
}

fn t(s: Tr) -> String {
    lang::tr(s).to_string()
}

#[derive(Default, PartialEq)]
struct Row {
    name: String,
    tag: String,
    /// Signal quality of a network, 0 to 100.
    signal: Option<u32>,
    current: bool,
    joining: bool,
    /// A picture of its own instead of the sheet's: a power action's.
    glyph: Option<&'static str>,
    /// A notification's app icon.
    icon: Option<Arc<[u8]>>,
    /// A keyboard layout's language, in three letters, in place of a picture.
    code: Option<String>,
}

/// What a panel shows, made from the data each time it changes.
#[derive(PartialEq)]
struct Sheet {
    title: String,
    switch: Option<bool>,
    status: String,
    level: Option<(u32, bool)>,
    section: Option<Tr>,
    rows: Vec<Row>,
    empty: Option<Tr>,
    /// A line under the rows, and whether it tells a failure.
    note: Option<(String, bool)>,
    feet: Vec<(Tr, Foot)>,
    glyph: &'static str,
}

/// What stands left of a row's name.
enum Lead {
    Svg(ID2D1SvgDocument),
    Picture(ID2D1Bitmap1),
    Code(Text),
}

/// The colours of a sheet, made with its layout: painting makes none.
struct Inks {
    red: ID2D1Brush,
    /// Text in the accent colour.
    title: ID2D1Brush,
    ink: ID2D1Brush,
    dim: ID2D1Brush,
    sel: ID2D1Brush,
    field: ID2D1Brush,
    /// A signal bar not lit.
    off: ID2D1Brush,
    rule: ID2D1Brush,
    edge: ID2D1Brush,
    switch_on: ID2D1Brush,
    switch_hot: ID2D1Brush,
    switch_edge: ID2D1Brush,
    switch_edge_hot: ID2D1Brush,
    slider_off: ID2D1Brush,
    slider_hot: ID2D1Brush,
    /// Today's number on its accent fill.
    on_today: ID2D1Brush,
    pass: ID2D1Brush,
    track: ID2D1Brush,
}

impl Inks {
    fn new(gpu: &Gpu, k: &Skin, d: &FlyoutDims) -> Result<Self> {
        let b = |c: u32, a: f32| k.brush(gpu, c, a);
        Ok(Self {
            red: b(k.accent(), 1.0)?,
            title: b(k.ink(), 1.0)?,
            ink: b(k.text(), 1.0)?,
            dim: b(k.dim(), 1.0)?,
            sel: b(k.accent(), d.sel_alpha)?,
            field: b(k.field(), 1.0)?,
            off: b(k.text(), d.off_alpha)?,
            rule: b(k.accent(), d.rule_alpha)?,
            edge: b(k.text(), d.edge_alpha)?,
            switch_on: b(k.tint(d.switch_tint[0]), 1.0)?,
            switch_hot: b(k.tint(d.switch_tint[1]), 1.0)?,
            switch_edge: b(k.text(), d.switch_edge[0])?,
            switch_edge_hot: b(k.text(), d.switch_edge[1])?,
            slider_off: b(k.text(), d.slider_alpha[0])?,
            slider_hot: b(k.text(), d.slider_alpha[1])?,
            on_today: b(crate::skin::hex(k.look.on_accent), 1.0)?,
            pass: b(k.accent(), d.pass_alpha)?,
            track: b(k.text(), d.track_alpha)?,
        })
    }
}

/// The texts, pictures and places of a sheet, so painting does no layout of its own.
struct Laid {
    skin: Skin,
    d: FlyoutDims,
    w: f32,
    h: f32,
    inks: Inks,
    title: Text,
    status: Option<Text>,
    section: Option<Text>,
    empty: Option<Text>,
    note: Option<(Text, bool)>,
    value: Option<Text>,
    names: Vec<Text>,
    tags: Vec<Option<Text>>,
    leads: Vec<Lead>,
    feet: Vec<Text>,
    dismiss: ID2D1SvgDocument,
    prev: ID2D1SvgDocument,
    next: ID2D1SvgDocument,
    pass: Option<(Text, Text)>,
    month: Option<Text>,
    initials: Vec<Text>,
    days: Vec<Text>,
    status_y: f32,
    switch: Option<D2D_RECT_F>,
    slider: Option<D2D_RECT_F>,
    grid: Option<(D2D_RECT_F, f32)>,
    prev_r: D2D_RECT_F,
    next_r: D2D_RECT_F,
    month_r: D2D_RECT_F,
    section_y: f32,
    rows: Vec<D2D_RECT_F>,
    /// Where each row's tag ends on its right.
    tag_end: Vec<f32>,
    pass_r: Option<D2D_RECT_F>,
    empty_y: f32,
    note_y: f32,
    feet_r: Vec<D2D_RECT_F>,
}

fn today() -> (i32, u32, u32) {
    let t = crate::local_time();
    (t.wYear as i32, t.wMonth as u32, t.wDay as u32)
}

pub struct Fly {
    pub win: HWND,
    surface: Surface,
    pub kind: Option<Kind>,
    look: Option<Look>,
    /// Where it opens: beside the status bar, or the Start menu's power button.
    anchor: Option<Anchor>,
    laid: Option<Laid>,
    sheet: Option<Sheet>,
    hover: Option<Hit>,
    nets: Vec<wifi::Net>,
    devices: Vec<radio::Device>,
    outputs: Vec<status::Output>,
    notes: Vec<notif::Note>,
    layouts: Vec<HKL>,
    powers: Vec<Power>,
    /// The window in front before the panel took the focus: a layout picked is for it.
    before: HWND,
    /// Notification icons uploaded, kept while their notification shows.
    pictures: Vec<(Arc<[u8]>, ID2D1Bitmap1)>,
    /// The network a password is being typed for, and the password.
    pass: Option<(String, String)>,
    month: (i32, u32),
    sliding: bool,
    /// The power row pressed, and the one held down with its gauge.
    pressed: Option<usize>,
    holding: Option<(usize, Surface)>,
}

impl Fly {
    pub fn new(gpu: &Gpu, win: HWND, notify: HWND) -> Result<Self> {
        NOTIFY.store(notify.0 as isize, Relaxed);
        let (y, m, _) = today();
        Ok(Self {
            win,
            surface: gpu.surface(win, 1, 1)?,
            kind: None,
            look: None,
            anchor: None,
            laid: None,
            sheet: None,
            hover: None,
            nets: Vec::new(),
            devices: Vec::new(),
            outputs: Vec::new(),
            notes: Vec::new(),
            layouts: Vec::new(),
            powers: Vec::new(),
            before: HWND::default(),
            pictures: Vec::new(),
            pass: None,
            month: (y, m),
            sliding: false,
            pressed: None,
            holding: None,
        })
    }

    fn fetch(kind: Kind, first: bool) {
        match kind {
            Kind::Net => {
                radio::refresh(false);
                wifi::refresh(first);
            }
            Kind::Bt => radio::refresh(true),
            Kind::Cal => notif::refresh(),
            Kind::Sound => status::ask_sound(),
            Kind::Lang | Kind::Power => {}
        }
    }

    /// Opens `kind` at `anchor`, or closes it when it is open.
    pub fn toggle(&mut self, gpu: &Gpu, look: Look, kind: Kind, anchor: Anchor) -> Result<()> {
        if self.kind == Some(kind) {
            self.close(gpu);
            return Ok(());
        }
        if self.kind.is_none() {
            self.before = unsafe { GetForegroundWindow() };
        }
        self.drop_hold(gpu)?;
        self.pass = None;
        self.hover = None;
        let (y, m, _) = today();
        self.month = (y, m);
        self.kind = Some(kind);
        self.look = Some(look);
        self.anchor = Some(anchor);
        // another kind replaces the open one: it unfolds as from nothing
        self.laid = None;
        Self::fetch(kind, true);
        self.rebuild(gpu)?;
        unsafe { SetTimer(Some(self.win), T_FLY, dims().every_ms, None) };
        crate::take_keyboard(self.win);
        Ok(())
    }

    pub fn close(&mut self, gpu: &Gpu) {
        if self.kind.take().is_none() {
            return;
        }
        let _ = self.drop_hold(gpu);
        self.pass = None;
        self.sliding = false;
        self.laid = None;
        self.pictures.clear();
        let had = unsafe { GetForegroundWindow() } == self.win;
        unsafe {
            let _ = KillTimer(Some(self.win), T_FLY);
            let _ = ShowWindow(self.win, SW_HIDE);
        }
        if had {
            apps::give_back(self.before);
        }
        let _ = gpu.release(&mut self.surface);
    }

    /// The periodic read of an open panel.
    pub fn tick(&mut self, gpu: &Gpu) -> Result<()> {
        match self.kind {
            Some(Kind::Power) => self.refresh(gpu),
            Some(Kind::Lang) | None => Ok(()),
            Some(k) => Ok(Self::fetch(k, false)),
        }
    }

    /// New data came in, or the sound changed: laid out again only when what the panel shows changed, as an open panel
    /// reads every few seconds.
    pub fn refresh(&mut self, gpu: &Gpu) -> Result<()> {
        let Some(kind) = self.kind.filter(|_| !self.sliding && self.holding.is_none()) else { return Ok(()) };
        let pass = self.pass.clone();
        let sheet = self.sheet(kind);
        if self.laid.is_some() && self.sheet.as_ref() == Some(&sheet) && self.pass == pass {
            return Ok(());
        }
        self.lay(gpu, sheet)
    }

    fn sheet(&mut self, kind: Kind) -> Sheet {
        let feet_sound = vec![(lang::VOLUME_MIXER, Foot::Open("ms-settings:apps-volume")), (lang::SOUND_SETTINGS, Foot::Open("ms-settings:sound"))];
        match kind {
            Kind::Net => {
                let w = wifi::STATE.lock().unwrap().clone();
                let radio_on = radio::wifi();
                let most = dims().nets;
                let mut nets: Vec<wifi::Net> = w.as_ref().map(|w| w.nets.iter().take(most).cloned().collect()).unwrap_or_default();
                if radio_on == Some(false) {
                    nets.clear();
                    self.pass = None;
                }
                if self.pass.as_ref().is_some_and(|(ssid, _)| !wifi::keep_typed(&mut nets, &self.nets, ssid)) {
                    self.pass = None;
                }
                nets.truncate(most);
                self.nets = nets;
                let joining = w.as_ref().and_then(|w| w.joining.clone());
                let hidden = w.as_ref().is_some_and(|w| w.no_access);
                let status = match (&w, radio_on) {
                    (_, Some(false)) => t(lang::WIFI_OFF),
                    (None, _) => t(lang::SEARCHING),
                    (Some(_), _) if joining.is_some() => lang::fill(lang::CONNECTING_TO, joining.as_deref().unwrap_or_default()),
                    (Some(w), _) => match &w.link {
                        Some(l) => format!("{} · {} · {} · {} Mb/s", l.ssid, l.auth, l.phy, l.mbps),
                        None => t(lang::NOT_CONNECTED),
                    },
                };
                let rows = self
                    .nets
                    .iter()
                    .map(|n| Row {
                        name: n.ssid.clone(),
                        tag: if joining.as_deref() == Some(n.ssid.as_str()) {
                            t(lang::CONNECTING)
                        } else if n.connected {
                            t(lang::CONNECTED)
                        } else if n.secure {
                            String::new()
                        } else {
                            t(lang::OPEN_NETWORK)
                        },
                        joining: joining.as_deref() == Some(n.ssid.as_str()),
                        signal: n.q,
                        current: n.connected,
                        ..Row::default()
                    })
                    .collect();
                let wifi_page = if hidden { (lang::WINDOWS_WIFI, Foot::Windows("ms-settings:network-wifi")) } else { (lang::WIFI_SETTINGS, Foot::Open("ms-settings:network-wifi")) };
                let why = (hidden && radio_on != Some(false)).then(|| (t(lang::NETWORKS_HIDDEN), false));
                Sheet {
                    title: t(lang::NETWORK),
                    switch: radio_on,
                    status,
                    level: None,
                    section: Some(if hidden { lang::KNOWN_NETWORKS } else { lang::AVAILABLE_NETWORKS }),
                    rows,
                    empty: (radio_on != Some(false)).then_some(if hidden { lang::NO_KNOWN_NETWORK } else { lang::NO_NETWORK }),
                    note: w.and_then(|w| w.note).map(|n| (n, true)).or(why),
                    feet: vec![wifi_page, (lang::NETWORK_INTERNET, Foot::Open("ms-settings:network"))],
                    glyph: icons::NETWORK,
                }
            }
            Kind::Sound => {
                let status::Sound { level, outputs } = status::sound();
                self.outputs = outputs;
                let name = self.outputs.iter().find(|o| o.default).map(|o| o.name.clone()).unwrap_or_default();
                Sheet {
                    title: t(lang::SOUND),
                    switch: level.map(|l| !l.1),
                    status: if level.is_some_and(|l| l.1) { t(lang::MUTED) } else { name },
                    level,
                    section: Some(lang::OUTPUTS),
                    rows: self.outputs.iter().map(|o| Row { name: o.name.clone(), current: o.default, ..Row::default() }).collect(),
                    empty: Some(lang::NO_OUTPUT),
                    note: None,
                    feet: feet_sound,
                    glyph: icons::SPEAKER,
                }
            }
            Kind::Bt => {
                let on = radio::bluetooth();
                let devices = radio::DEVICES.lock().unwrap().clone();
                let read = devices.is_some();
                self.devices = devices.unwrap_or_default();
                let connected = self.devices.iter().filter(|d| d.connected).count();
                let joining = radio::joining();
                let status = match (on, read) {
                    (Some(false), _) => t(lang::BLUETOOTH_OFF),
                    (_, false) => t(lang::READING_DEVICES),
                    _ if joining.is_some() => lang::fill(lang::CONNECTING_TO, joining.as_deref().unwrap_or_default()),
                    _ if connected == 0 => t(lang::NO_DEVICE_CONNECTED),
                    _ if connected == 1 => t(lang::ONE_DEVICE),
                    _ => lang::fill(lang::DEVICES, connected),
                };
                Sheet {
                    title: t(lang::BLUETOOTH),
                    switch: on,
                    status,
                    level: None,
                    section: Some(lang::PAIRED),
                    rows: self
                        .devices
                        .iter()
                        .map(|d| {
                            let busy = joining.as_deref() == Some(d.name.as_str());
                            let tag = if busy { t(lang::CONNECTING) } else if d.connected { t(lang::CONNECTED) } else { String::new() };
                            Row { tag, name: d.name.clone(), current: d.connected, joining: busy, ..Row::default() }
                        })
                        .collect(),
                    empty: Some(lang::NO_PAIRED),
                    note: None,
                    feet: vec![(lang::BLUETOOTH_SETTINGS, Foot::Open("ms-settings:bluetooth"))],
                    glyph: icons::BLUETOOTH,
                }
            }
            Kind::Cal => {
                let notes = notif::LIST.lock().unwrap().clone();
                self.notes = match &notes {
                    notif::Notes::List(v) => v.iter().take(dims().notes).cloned().collect(),
                    _ => Vec::new(),
                };
                let mut feet = Vec::new();
                if !self.notes.is_empty() {
                    feet.push((lang::CLEAR_ALL, Foot::Clear));
                }
                feet.push(match notes {
                    notif::Notes::Denied => (lang::ALLOW_ACCESS, Foot::Open("ms-settings:privacy-notifications")),
                    _ => (lang::SETTINGS, Foot::Open("ms-settings:notifications")),
                });
                Sheet {
                    title: lang::long_date(&crate::local_time()),
                    switch: None,
                    status: String::new(),
                    level: None,
                    section: Some(lang::NOTIFICATIONS),
                    rows: self.notes.iter().map(|n| Row { name: n.text.clone(), tag: n.app.clone(), icon: n.icon.clone(), ..Row::default() }).collect(),
                    empty: Some(match notes {
                        notif::Notes::Reading => lang::READING,
                        notif::Notes::Denied => lang::NOTES_DENIED,
                        notif::Notes::List(_) => lang::NO_NOTIFICATIONS,
                    }),
                    note: None,
                    feet,
                    glyph: icons::BELL,
                }
            }
            Kind::Lang => {
                self.layouts = apps::layouts();
                let now = apps::layout_of(self.before);
                Sheet {
                    title: t(lang::LANGUAGE),
                    switch: None,
                    status: t(lang::SWITCH_HINT),
                    level: None,
                    section: Some(lang::LAYOUTS),
                    rows: self
                        .layouts
                        .iter()
                        .map(|&k| {
                            let (code, name, layout) = lang::layout(k.0 as usize);
                            Row { name, tag: layout, current: k == now, code: Some(code), ..Row::default() }
                        })
                        .collect(),
                    empty: None,
                    note: None,
                    feet: vec![(lang::REGION_LANGUAGE, Foot::Open("ms-settings:regionlanguage")), (lang::KEYBOARD_SETTINGS, Foot::Open("ms-settings:keyboard"))],
                    glyph: icons::KEYBOARD,
                }
            }
            Kind::Power => {
                self.powers = Power::offered().map(|p| p.0).collect();
                Sheet {
                    title: t(lang::POWER),
                    switch: None,
                    status: lang::fill(lang::UPTIME, calendar::hours(unsafe { GetTickCount64() })),
                    level: None,
                    section: None,
                    rows: Power::offered()
                        .map(|&(p, name, glyph)| Row { name: t(name), tag: if p.held() { t(lang::HOLD) } else { String::new() }, glyph: Some(glyph), ..Row::default() })
                        .collect(),
                    empty: None,
                    note: None,
                    feet: vec![(lang::POWER_OPTIONS, Foot::Open("ms-settings:powersleep"))],
                    glyph: icons::POWER,
                }
            }
        }
    }

    /// A notification's icon on the GPU, uploaded once while it shows.
    fn picture(&mut self, gpu: &Gpu, pixels: &Arc<[u8]>) -> Option<ID2D1Bitmap1> {
        if let Some((_, b)) = self.pictures.iter().find(|p| Arc::ptr_eq(&p.0, pixels)) {
            return Some(b.clone());
        }
        let px = crate::start::ICON_PX as u32;
        let b = gpu.bitmap(px, px, pixels).ok()?;
        self.pictures.push((pixels.clone(), b.clone()));
        Some(b)
    }

    fn layout(&mut self, gpu: &Gpu, look: Look, s: &Sheet) -> Result<Laid> {
        let px = |v: f32| v * look.scale;
        let k = Skin::of(Element::Flyouts);
        let d = k.look.flyouts();
        let label = |t: &str, size: f32| k.head(gpu, t, size, look.scale);
        let body = |t: &str, size: f32| k.body(gpu, t, size, look.scale);
        let glyph = |paths: &str, colour: &str, size: f32| gpu.svg(&icons::line_art(paths, colour, d.glyph_line), px(size));
        let w = px(d.width);
        let (left, right) = (px(d.pad), w - px(d.pad));
        let (sw, sh) = d.switch;
        let title = k.head_in(gpu, &s.title, d.title, look.scale, right - left - s.switch.map_or(0.0, |_| px(sw + d.pad)))?;
        let mut y = px(d.pad);
        let head_h = px(sh).max(title.h);
        let switch = s.switch.map(|_| rect(right - px(sw), y + (head_h - px(sh)) / 2.0, px(sw), px(sh)));
        y += head_h + px(d.head_gap);
        let mut status = (!s.status.is_empty()).then(|| body(&s.status, d.small)).transpose()?;
        if let Some(t) = status.as_mut() {
            t.fit(gpu, right - left, 1)?;
        }
        let status_y = y;
        if let Some(t) = &status {
            y += t.h;
        }
        y += px(d.gap);
        let mut slider = None;
        let mut value = None;
        if let Some((level, _)) = s.level {
            let v = k.figures(gpu, &level.to_string(), d.body, look.scale, 0.0, true)?;
            slider = Some(rect(left, y, right - left - px(d.value_room), px(d.slider)));
            value = Some(v);
            y += px(d.slider + d.slider_after);
        }
        let (mut grid, mut month, mut initials, mut days) = (None, None, Vec::new(), Vec::new());
        let (mut prev_r, mut next_r, mut month_r) = (rect(0.0, 0.0, 0.0, 0.0), rect(0.0, 0.0, 0.0, 0.0), rect(0.0, 0.0, 0.0, 0.0));
        if self.kind == Some(Kind::Cal) {
            let (my, mm) = self.month;
            let a = px(d.arrow);
            next_r = rect(right - a, y, a, a);
            prev_r = rect(right - a * 2.0 - px(d.arrow_gap), y, a, a);
            let m = k.head_in(gpu, &lang::month_title(my, mm), d.small, look.scale, prev_r.left - left)?;
            month_r = month_zone(left, prev_r, m.w);
            month = Some(m);
            y += px(d.month_row);
            let first = lang::first_day();
            initials = (0..calendar::WEEK).map(|i| label(&lang::day_initial((first + i) % calendar::WEEK), d.label)).collect::<Result<_>>()?;
            days = (1..=calendar::days_in(my, mm)).map(|n| k.figures(gpu, &n.to_string(), d.small, look.scale, 0.0, false)).collect::<Result<_>>()?;
            let grid_h = px(d.initials_row) + calendar::WEEKS as f32 * px(d.cell);
            grid = Some((rect(left, y, right - left, grid_h), (right - left) / calendar::WEEK as f32));
            y += grid_h + px(d.gap);
        }
        let section = s.section.map(|t| label(lang::tr(t), d.label)).transpose()?;
        let section_y = y;
        if let Some(t) = &section {
            y += t.h + px(d.step);
        }
        let mut rows = Vec::new();
        let mut pass_r = None;
        for (i, _) in s.rows.iter().enumerate() {
            rows.push(rect(left, y, right - left, px(d.row)));
            y += px(d.row);
            if self.kind == Some(Kind::Net) && self.pass.as_ref().is_some_and(|(ssid, _)| self.nets.get(i).is_some_and(|n| n.ssid == *ssid)) {
                pass_r = Some(rect(left + px(d.inset), y + px(d.arrow_gap), right - left - px(d.inset), px(d.field)));
                y += px(d.field + d.step);
            }
        }
        let empty = s.empty.filter(|_| s.rows.is_empty()).map(|e| body(lang::tr(e), d.body)).transpose()?;
        let empty_y = y + px(d.step);
        if let Some(t) = &empty {
            y += t.h + px(d.block);
        }
        let mut note = s.note.as_ref().map(|(n, failed)| Ok::<_, windows::core::Error>((body(n, d.small)?, *failed))).transpose()?;
        if let Some((t, _)) = note.as_mut() {
            t.fit(gpu, right - left, u32::MAX)?;
        }
        let note_y = y + px(d.step);
        if let Some((t, _)) = &note {
            y += t.h + px(d.end);
        }
        y += px(d.gap);
        let mut feet: Vec<Text> = s.feet.iter().map(|f| label(lang::tr(f.0), d.label)).collect::<Result<_>>()?;
        for f in &mut feet {
            f.fit(gpu, right - left - px(d.foot_room), 1)?;
        }
        // the buttons wrap to a new line where a language makes them too long for one
        let (mut x, mut top) = (left, y + px(d.inset));
        let feet_r = feet
            .iter()
            .map(|t| {
                let bw = (t.w + px(d.foot_room)).min(right - left);
                if x > left && x + bw > right {
                    (x, top) = (left, top + px(d.foot + d.step));
                }
                let r = rect(x, top, bw, px(d.foot));
                x = r.right + px(d.step);
                r
            })
            .collect();
        y = top + px(d.foot + d.block);
        let pass = match &self.pass {
            Some((ssid, p)) if pass_r.is_some() => {
                let shown = if p.is_empty() { body(&lang::fill(lang::PASSWORD_FOR, ssid), d.body)? } else { body(&"•".repeat(p.chars().count()), d.body)? };
                Some((shown, label(lang::tr(lang::ENTER), d.tag)?))
            }
            _ => None,
        };
        // each row: its tag at the right end, past the signal bars or the dismiss cross, then its name up to the tag
        let (mut names, mut tags, mut tag_end, mut leads) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (row, r) in s.rows.iter().zip(&rows) {
            let mut end = r.right - px(d.end);
            if row.signal.is_some() {
                end -= px(d.signal_room);
            }
            if self.kind == Some(Kind::Cal) {
                end = r.right - px(d.dismiss);
            }
            tag_end.push(end);
            let mut tag = (!row.tag.is_empty()).then(|| label(&row.tag, d.tag)).transpose()?;
            if let Some(t) = tag.as_mut() {
                t.fit(gpu, px(d.tag_max), 1)?;
                end -= t.w + px(d.end);
            }
            tags.push(tag);
            let mut name = body(&row.name, d.title)?;
            name.fit(gpu, end - r.left - px(d.lead), 1)?;
            names.push(name);
            let picture = row.icon.as_ref().and_then(|p| self.picture(gpu, p));
            leads.push(match (&row.code, picture) {
                (Some(c), _) => Lead::Code(label(c, d.label)?),
                (None, Some(b)) => Lead::Picture(b),
                (None, None) => Lead::Svg(glyph(row.glyph.unwrap_or(s.glyph), &Skin::svg(if row.current { k.accent() } else { k.dim() }), d.glyph)?),
            });
        }
        self.pictures.retain(|p| s.rows.iter().any(|r| r.icon.as_ref().is_some_and(|i| Arc::ptr_eq(i, &p.0))));
        let k = k.on_popup(rect(0.0, 0.0, w, y), self.at(w, y, look.px(d.step)));
        Ok(Laid {
            w,
            h: y,
            inks: Inks::new(gpu, &k, &d)?,
            skin: k,
            d,
            title,
            status,
            section,
            empty,
            note,
            value,
            names,
            tags,
            leads,
            feet,
            dismiss: glyph(icons::CLOSE, &Skin::svg(k.text()), d.cross)?,
            prev: glyph(icons::CHEVRON_LEFT, &Skin::svg(k.text()), d.chevron)?,
            next: glyph(icons::CHEVRON_RIGHT, &Skin::svg(k.text()), d.chevron)?,
            pass,
            month,
            initials,
            days,
            status_y,
            switch,
            slider,
            grid,
            prev_r,
            next_r,
            month_r,
            section_y,
            rows,
            tag_end,
            pass_r,
            empty_y,
            note_y,
            feet_r,
        })
    }

    fn rebuild(&mut self, gpu: &Gpu) -> Result<()> {
        let Some(kind) = self.kind else { return Ok(()) };
        let sheet = self.sheet(kind);
        self.lay(gpu, sheet)
    }

    fn lay(&mut self, gpu: &Gpu, sheet: Sheet) -> Result<()> {
        let Some(look) = self.look else { return Ok(()) };
        let laid = self.layout(gpu, look, &sheet)?;
        let (w, h) = (laid.w.ceil() as i32, laid.h.ceil() as i32);
        let frame = rect(0.0, 0.0, laid.w, laid.h);
        let Some(anchor) = self.anchor else { return Ok(()) };
        let (x, y) = anchor.place(w, h, look.px(laid.d.step) as i32);
        let opening = self.laid.is_none();
        let resized = self.laid.as_ref().is_none_or(|l| (l.w.ceil() as i32, l.h.ceil() as i32) != (w, h));
        self.sheet = Some(sheet);
        self.laid = Some(laid);
        // the window takes its new size before the new picture: painted first, a taller one would lose its foot for a
        // frame in the old window
        if resized {
            gpu.resize(&mut self.surface, w as u32, h as u32)?;
            unsafe { SetWindowPos(self.win, Some(HWND_TOPMOST), x, y, w, h, SWP_SHOWWINDOW)? };
        }
        // the clip goes before the paint: painted first, the whole flyout would show for a frame
        if opening {
            // the C# theme's panels brought their content in all at once
            let k = self.laid.as_ref().map(|l| l.skin).unwrap();
            let area = k.inside(frame, look.scale);
            k.open(gpu, &self.surface, frame, anchor.unfold((x, y), (w, h)), &[(0, area)], |dc| k.glass_frame(gpu, dc, frame, look.scale, (x as f32, y as f32)), Slot::MenuOpen, look.scale)?;
        }
        self.paint(gpu)
    }

    /// Something that clicks under a point.
    pub fn hot(&self, x: f32, y: f32) -> bool {
        self.hit(x, y).is_some()
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let l = self.laid.as_ref()?;
        let inside = |r: &D2D_RECT_F| inside(r, x, y);
        if l.switch.as_ref().is_some_and(inside) {
            return Some(Hit::Switch);
        }
        if l.slider.as_ref().is_some_and(inside) {
            return Some(Hit::Slider);
        }
        if let Some(i) = l.feet_r.iter().position(inside) {
            return Some(Hit::Foot(i));
        }
        if l.grid.is_some() {
            if inside(&l.prev_r) {
                return Some(Hit::Prev);
            }
            if inside(&l.next_r) {
                return Some(Hit::Next);
            }
            if inside(&l.month_r) {
                return Some(Hit::Month);
            }
        }
        let i = l.rows.iter().position(inside)?;
        if self.kind == Some(Kind::Cal) && x >= l.rows[i].right - self.px(l.d.dismiss) {
            return Some(Hit::Dismiss(i));
        }
        Some(Hit::Row(i))
    }

    fn px(&self, v: f32) -> f32 {
        self.look.map_or(v, |l| l.px(v))
    }

    pub fn hover(&mut self, gpu: &Gpu, at: Option<(f32, f32)>) -> Result<()> {
        if self.sliding {
            if let Some((x, _)) = at {
                self.slide(gpu, x)?;
            }
            return Ok(());
        }
        let h = at.and_then(|(x, y)| self.hit(x, y));
        if let Some((i, _)) = &self.holding
            && h != Some(Hit::Row(*i))
        {
            self.power_row(gpu, *i, Press::Left)?;
        }
        if h != self.hover {
            self.hover = h;
            self.paint(gpu)?;
        }
        Ok(())
    }

    fn slide(&mut self, gpu: &Gpu, x: f32) -> Result<()> {
        let Some(r) = self.laid.as_ref().and_then(|l| l.slider) else { return Ok(()) };
        let v = (((x - r.left) / (r.right - r.left)).clamp(0.0, 1.0) * status::FULL as f32).round() as u32;
        if self.sheet.as_ref().and_then(|s| s.level).is_some_and(|l| l.0 == v) {
            return Ok(());
        }
        status::set_level(v);
        if let (Some(s), Some(l), Some(look)) = (self.sheet.as_mut(), self.laid.as_mut(), self.look) {
            s.level = Some((v, false));
            l.value = Some(l.skin.figures(gpu, &v.to_string(), l.d.body, look.scale, 0.0, true)?);
        }
        self.paint(gpu)
    }

    pub fn press(&mut self, gpu: &Gpu, x: f32, y: f32) -> Result<()> {
        match self.hit(x, y) {
            Some(Hit::Slider) => {
                self.sliding = true;
                unsafe { SetCapture(self.win) };
                self.slide(gpu, x)
            }
            Some(Hit::Row(i)) if self.kind == Some(Kind::Power) => {
                self.pressed = Some(i);
                self.power_row(gpu, i, Press::Down)
            }
            _ => Ok(()),
        }
    }

    /// The hold timer came: the row still held fires.
    pub fn held(&mut self, gpu: &Gpu) -> Result<()> {
        unsafe {
            let _ = KillTimer(Some(self.win), T_HOLD);
        }
        match &self.holding {
            Some((i, _)) => self.power_row(gpu, *i, Press::Full),
            None => Ok(()),
        }
    }

    fn power_row(&mut self, gpu: &Gpu, i: usize, e: Press) -> Result<()> {
        let Some(&p) = self.powers.get(i) else { return Ok(()) };
        let holding = self.holding.as_ref().is_some_and(|h| h.0 == i);
        match step(p, holding, e) {
            Step::Hold => {
                self.drop_hold(gpu)?;
                let Some(r) = self.laid.as_ref().and_then(|l| l.rows.get(i).copied()) else { return Ok(()) };
                let band = hold_band(r, self.px(1.0));
                let accent = self.laid.as_ref().map_or(0, |l| l.skin.accent());
                let hold = dims().hold_ms;
                let gauge = gpu.gauge(&self.surface, band, rgba(accent, 1.0), hold as f32)?;
                self.holding = Some((i, gauge));
                unsafe { SetTimer(Some(self.win), T_HOLD, hold, None) };
            }
            Step::Fire => {
                self.close(gpu);
                p.run();
            }
            Step::Drop => self.drop_hold(gpu)?,
            Step::Wait => {}
        }
        Ok(())
    }

    fn drop_hold(&mut self, gpu: &Gpu) -> Result<()> {
        let Some((_, gauge)) = self.holding.take() else { return Ok(()) };
        unsafe {
            let _ = KillTimer(Some(self.win), T_HOLD);
        }
        gpu.drop_layer(&self.surface, gauge)
    }

    pub fn release(&mut self, gpu: &Gpu, x: f32, y: f32) -> Result<()> {
        if self.sliding {
            self.sliding = false;
            unsafe {
                let _ = ReleaseCapture();
            }
            return self.rebuild(gpu);
        }
        let Some(kind) = self.kind else { return Ok(()) };
        match self.hit(x, y) {
            Some(Hit::Switch) => {
                let on = self.sheet.as_ref().and_then(|s| s.switch).unwrap_or(false);
                match kind {
                    Kind::Net => radio::set(true, !on),
                    Kind::Bt => {
                        crate::status::bt_changed();
                        radio::set(false, !on)
                    }
                    Kind::Sound => status::toggle_mute(false),
                    Kind::Cal | Kind::Lang | Kind::Power => {}
                }
            }
            Some(Hit::Row(i)) => match kind {
                Kind::Net => {
                    let Some(n) = self.nets.get(i).cloned() else { return Ok(()) };
                    if n.connected {
                        return Ok(());
                    }
                    if n.profile.is_some() {
                        wifi::connect(&n);
                    } else if !n.secure {
                        wifi::join(&n, "");
                    } else {
                        self.pass = if self.pass.as_ref().is_some_and(|p| p.0 == n.ssid) { None } else { Some((n.ssid, String::new())) };
                    }
                }
                Kind::Sound => {
                    if let Some(o) = self.outputs.get(i) {
                        status::choose_output(&o.id);
                    }
                }
                Kind::Bt => {
                    if let Some(d) = self.devices.get(i).cloned() {
                        radio::toggle(d);
                    }
                }
                Kind::Lang => {
                    let (Some(&k), before) = (self.layouts.get(i), self.before) else { return Ok(()) };
                    self.close(gpu);
                    apps::set_layout(before, k);
                    return Ok(());
                }
                Kind::Power if self.pressed.take() == Some(i) => return self.power_row(gpu, i, Press::Up),
                Kind::Power => return self.drop_hold(gpu),
                Kind::Cal => {}
            },
            Some(Hit::Dismiss(i)) => {
                if let Some(n) = self.notes.get(i) {
                    notif::dismiss(n.id);
                }
            }
            Some(Hit::Foot(i)) => match self.sheet.as_ref().and_then(|s| s.feet.get(i)).map(|f| f.1) {
                Some(Foot::Open(uri)) => {
                    self.close(gpu);
                    apps::open(uri);
                    return Ok(());
                }
                Some(Foot::Windows(uri)) => {
                    self.close(gpu);
                    winrust_common::settings::open_windows(uri);
                    return Ok(());
                }
                Some(Foot::Clear) => notif::clear(),
                None => {}
            },
            Some(Hit::Prev) => self.month = calendar::shifted(self.month, -1),
            Some(Hit::Next) => self.month = calendar::shifted(self.month, 1),
            Some(Hit::Month) => {
                let (y, m, _) = today();
                self.month = (y, m);
            }
            Some(Hit::Slider) | None => return self.drop_hold(gpu),
        }
        self.rebuild(gpu)
    }

    pub fn wheel(&mut self, gpu: &Gpu, notches: f32) -> Result<()> {
        if self.kind == Some(Kind::Sound) {
            status::step(notches > 0.0, false);
            return self.rebuild(gpu);
        }
        Ok(())
    }

    /// The network under a point, for its right-click menu.
    pub fn net_at(&self, x: f32, y: f32) -> Option<wifi::Net> {
        match (self.kind, self.hit(x, y)) {
            (Some(Kind::Net), Some(Hit::Row(i))) => self.nets.get(i).cloned(),
            _ => None,
        }
    }

    /// The password typing; Escape cancels it, then closes the panel.
    pub fn char(&mut self, gpu: &Gpu, c: u32) -> Result<()> {
        let Some((ssid, pass)) = self.pass.as_mut() else {
            if c == '\x1b' as u32 {
                self.close(gpu);
            }
            return Ok(());
        };
        match char::from_u32(c) {
            Some('\x1b') => self.pass = None,
            Some('\r') => {
                if let Some(n) = self.nets.iter().find(|n| n.ssid == *ssid).cloned() {
                    wifi::join(&n, pass);
                }
                self.pass = None;
            }
            Some('\x08') => drop(pass.pop()),
            Some(ch) if !ch.is_control() && pass.chars().count() < wifi::PASS_MAX => pass.push(ch),
            _ => return Ok(()),
        }
        self.rebuild(gpu)
    }

    fn paint(&self, gpu: &Gpu) -> Result<()> {
        if self.laid.is_none() {
            return Ok(());
        }
        gpu.frame(&self.surface, |dc| self.draw(gpu, dc))
    }

    /// A panel as shown, as raw BGRA, for `--snapshot`; the data is read on the spot.
    pub fn snapshot(&mut self, gpu: &Gpu, look: Look, kind: Kind) -> Result<(u32, u32, Vec<u8>)> {
        match kind {
            _ if crate::bench::on() => {}
            Kind::Net => {
                let w = std::thread::spawn(|| {
                    radio::load(false);
                    wifi::read()
                })
                .join()
                .ok();
                *wifi::STATE.lock().unwrap() = w;
            }
            Kind::Bt => drop(std::thread::spawn(|| radio::load(true)).join()),
            Kind::Cal => drop(std::thread::spawn(notif::load).join()),
            Kind::Sound | Kind::Lang | Kind::Power => {}
        }
        self.kind = Some(kind);
        self.look = Some(look);
        self.before = unsafe { GetForegroundWindow() };
        let sheet = if crate::bench::on() { bench::sheet(kind, self.sheet(kind)) } else { self.sheet(kind) };
        self.laid = Some(self.layout(gpu, look, &sheet)?);
        self.sheet = Some(sheet);
        self.hover = Some(Hit::Row(1));
        let l = self.laid.as_ref().unwrap();
        let (w, h) = (l.w.ceil() as u32, l.h.ceil() as u32);
        let pixels = gpu.snapshot(w, h, |dc| self.draw(gpu, dc))?;
        self.kind = None;
        Ok((w, h, pixels))
    }

    /// Where a sheet `w` x `h` px stands on the screens, `step` px from its anchor.
    fn at(&self, w: f32, h: f32, step: f32) -> (f32, f32) {
        let at = self.anchor.map_or_else(|| if crate::bench::on() { crate::bench::popup_at(w, h) } else { (0, 0) }, |a| a.place(w.ceil() as i32, h.ceil() as i32, step as i32));
        (at.0 as f32, at.1 as f32)
    }

    fn draw(&self, gpu: &Gpu, dc: &Dc) -> Result<()> {
        let (Some(l), Some(s), Some(look)) = (self.laid.as_ref(), self.sheet.as_ref(), self.look) else { return Ok(()) };
        let px = |v: f32| look.px(v);
        let (k, sk, d) = (&l.inks, &l.skin, l.d);
        sk.glass_frame(gpu, dc, rect(0.0, 0.0, l.w, l.h), look.scale, self.at(l.w, l.h, look.px(d.step)))?;
        let (left, right) = (px(d.pad), l.w - px(d.pad));
        let head_h = px(d.switch.1).max(l.title.h);
        l.title.draw(dc, left, px(d.pad) + (head_h - l.title.h) / 2.0, &k.title);

        if let (Some(r), Some(on)) = (l.switch, s.switch) {
            let hot = self.hover == Some(Hit::Switch);
            let edge = match (on, hot) {
                (true, _) => &k.red,
                (false, true) => &k.switch_edge_hot,
                (false, false) => &k.switch_edge,
            };
            sk.shape(gpu, dc, r, Cut::Control, look.scale, edge, match (on, hot) {
                (true, true) => &k.switch_hot,
                (true, false) => &k.switch_on,
                (false, _) => &k.field,
            })?;
            let i = px(d.knob_inset);
            let (kw, kh) = ((r.right - r.left) * d.knob, r.bottom - r.top - i * 2.0);
            let kx = if on { r.right - i - kw } else { r.left + i };
            let knob = if on { &k.red } else { &k.dim };
            sk.shape(gpu, dc, rect(kx, r.top + i, kw, kh), Cut::Control, look.scale, knob, knob)?;
        }
        if let Some(t) = &l.status {
            t.draw(dc, left, l.status_y, &k.dim);
        }

        if let (Some(r), Some((level, mute))) = (l.slider, s.level) {
            let (gap, n) = (px(d.segment_gap), d.segments);
            let seg = (r.right - r.left - gap * (n - 1) as f32) / n as f32;
            let lit = (level * n).div_ceil(status::FULL);
            let on = if mute { &k.dim } else { &k.red };
            let off = if self.hover == Some(Hit::Slider) { &k.slider_hot } else { &k.slider_off };
            for i in 0..n {
                let x = r.left + i as f32 * (seg + gap);
                let h = px(d.segment_min) + (r.bottom - r.top - px(d.segment_min)) * i as f32 / (n - 1) as f32;
                unsafe { dc.FillRectangle(&rect(x, r.bottom - h, seg, h), if i < lit { on } else { off }) };
            }
            if let Some(v) = &l.value {
                v.draw(dc, right - v.w, (r.top + r.bottom - v.h) / 2.0, &k.ink);
            }
        }

        if let (Some((g, cell)), Some(m)) = (l.grid, &l.month) {
            m.draw(dc, l.month_r.left, (l.month_r.top + l.month_r.bottom - m.h) / 2.0, if self.hover == Some(Hit::Month) { &k.title } else { &k.ink });
            for (r, doc, hit) in [(l.prev_r, &l.prev, Hit::Prev), (l.next_r, &l.next, Hit::Next)] {
                if self.hover == Some(hit) {
                    unsafe { dc.FillRectangle(&r, &k.sel) };
                }
                let inset = px(d.arrow - d.chevron) / 2.0;
                draw_svg(dc, doc, r.left + inset, r.top + inset);
            }
            for (i, t) in l.initials.iter().enumerate() {
                t.draw(dc, g.left + cell * i as f32 + (cell - t.w) / 2.0, g.top + (px(d.initials_row) - t.h) / 2.0, &k.dim);
            }
            let (y, m_no) = self.month;
            let first = lang::first_day();
            let (ty, tm, td) = today();
            for (n, t) in l.days.iter().enumerate() {
                let (col, row) = calendar::cell_of(y, m_no, n as u32 + 1, first);
                let c = rect(g.left + cell * col as f32, g.top + px(d.initials_row) + px(d.cell) * row as f32, cell, px(d.cell));
                let is_today = (y, m_no, n as u32 + 1) == (ty, tm, td);
                if is_today {
                    let i = px(d.today_inset);
                    let b = rect(c.left + i, c.top + i, cell - i * 2.0, px(d.cell) - i * 2.0);
                    sk.shape(gpu, dc, b, Cut::Control, look.scale, &k.red, &k.red)?;
                }
                t.draw(dc, c.left + (cell - t.w) / 2.0, c.top + (px(d.cell) - t.h) / 2.0, if is_today { &k.on_today } else if calendar::weekend(first, col) { &k.dim } else { &k.ink });
            }
        }

        if let Some(sec) = &l.section {
            sec.draw(dc, left, l.section_y, &k.dim);
            let line_x = left + sec.w + px(d.inset);
            unsafe { dc.FillRectangle(&rect(line_x, l.section_y + sec.h / 2.0, right - line_x, px(1.0)), &k.rule) };
        }

        for (i, r) in l.rows.iter().enumerate() {
            let row = &s.rows[i];
            let (y, h) = (r.top, r.bottom - r.top);
            let hot = matches!(self.hover, Some(Hit::Row(n) | Hit::Dismiss(n)) if n == i);
            if row.current {
                sk.chosen(gpu, dc, *r, look.scale)?;
            } else if hot {
                sk.hovered(gpu, dc, *r, look.scale)?;
            }
            let cy = y + h / 2.0;
            match &l.leads[i] {
                Lead::Svg(doc) => draw_svg(dc, doc, r.left + px(d.inset), cy - px(d.glyph) / 2.0),
                Lead::Picture(b) => unsafe {
                    dc.DrawBitmap(b, Some(&rect(r.left + px(d.inset), cy - px(d.picture) / 2.0, px(d.picture), px(d.picture))), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                },
                Lead::Code(t) => t.draw(dc, r.left + px(d.code_x), cy - t.h / 2.0, if row.current { &k.ink } else { &k.dim }),
            }
            if let Some(q) = row.signal {
                signal(dc, q, r.right - px(d.end), cy, look.scale, &d, &k.ink, &k.off);
            }
            if self.kind == Some(Kind::Cal) && hot {
                let b = px(d.dismiss_button);
                if self.hover == Some(Hit::Dismiss(i)) {
                    unsafe { dc.FillRectangle(&rect(r.right - b, y, b, h), &k.sel) };
                }
                draw_svg(dc, &l.dismiss, r.right - (b + px(d.cross)) / 2.0, cy - px(d.cross) / 2.0);
            }
            if self.kind == Some(Kind::Power) && self.powers.get(i).is_some_and(|p| p.held()) {
                unsafe { dc.FillRectangle(&hold_band(*r, look.scale), &k.track) };
            }
            let end = l.tag_end[i];
            if let Some(t) = &l.tags[i] {
                t.draw(dc, end - t.w, cy - t.h / 2.0, if row.joining { &k.title } else { &k.dim });
            }
            l.names[i].draw(dc, r.left + px(d.lead), cy - l.names[i].h / 2.0, &k.ink);
        }

        if let (Some(r), Some((shown, enter))) = (l.pass_r, &l.pass) {
            sk.shape(gpu, dc, r, Cut::Control, look.scale, &k.pass, &k.field)?;
            let mid = (r.top + r.bottom) / 2.0;
            let typed = self.pass.as_ref().is_some_and(|p| !p.1.is_empty());
            let tx = r.left + px(d.end);
            unsafe { dc.PushAxisAlignedClip(&rect(tx, r.top, r.right - tx - enter.w - px(d.enter_room), r.bottom - r.top), D2D1_ANTIALIAS_MODE_ALIASED) };
            shown.draw(dc, tx, mid - shown.h / 2.0, if typed { &k.ink } else { &k.dim });
            unsafe { dc.PopAxisAlignedClip() };
            let caret = if typed { tx + shown.w + px(d.caret_gap) } else { tx - px(d.arrow_gap) };
            unsafe { dc.FillRectangle(&rect(caret, mid - px(d.caret_half), px(d.caret_w), px(2.0 * d.caret_half)), &k.red) };
            enter.draw(dc, r.right - enter.w - px(d.end), mid - enter.h / 2.0, &k.dim);
        }
        if let Some(t) = &l.empty {
            t.draw(dc, left + px(d.inset), l.empty_y, &k.dim);
        }
        if let Some((t, failed)) = &l.note {
            t.draw(dc, left, l.note_y, if *failed { &k.title } else { &k.dim });
        }

        let sep = l.feet_r.first().map_or(l.h - px(d.pad), |r| r.top - px(d.inset));
        unsafe { dc.FillRectangle(&rect(left, sep, right - left, px(1.0)), &k.rule) };
        for (i, (r, t)) in l.feet_r.iter().zip(&l.feet).enumerate() {
            let hot = self.hover == Some(Hit::Foot(i));
            sk.shape(gpu, dc, *r, Cut::Control, look.scale, if hot { &k.red } else { &k.edge }, if hot { &k.sel } else { &k.field })?;
            t.draw(dc, r.left + (r.right - r.left - t.w) / 2.0, (r.top + r.bottom - t.h) / 2.0, &k.ink);
        }
        Ok(())
    }
}

impl crate::live::Restyle for Fly {
    /// An open panel is laid out again in the new look, where it stands.
    fn restyle(&mut self, gpu: &Gpu, _: &crate::live::Todo) -> Result<()> {
        if self.kind.is_some() {
            self.rebuild(gpu)?;
        }
        Ok(())
    }
}

/// A network's signal: rising bars ending at `end`, those past its quality (percent) unlit.
fn signal(dc: &Dc, q: u32, end: f32, cy: f32, scale: f32, d: &FlyoutDims, lit: &ID2D1Brush, off: &ID2D1Brush) {
    let px = |v: f32| v * scale;
    let n = d.bars;
    let bars = q.div_ceil(status::FULL / n).clamp(1, n);
    for b in 0..n {
        let bh = px(d.bar_h + d.bar_rise * b as f32);
        let x = end - px(d.bar_pitch * (n - b) as f32) + px(1.0);
        unsafe { dc.FillRectangle(&rect(x, cy + px(d.bar_y) - bh, px(d.bar_w), bh), if b < bars { lit } else { off }) };
    }
}

/// The click zone that brings the calendar back to this month: the month's name, left of the arrows.
fn month_zone(left: f32, prev: D2D_RECT_F, text_w: f32) -> D2D_RECT_F {
    rect(left, prev.top, text_w.min(prev.left - left), prev.bottom - prev.top)
}

/// Where a held power row's gauge fills: a band along its bottom.
fn hold_band(r: D2D_RECT_F, scale: f32) -> D2D_RECT_F {
    let th = (2.0 * scale).round().max(2.0);
    rect(r.left, r.bottom - th, r.right - r.left, th)
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn what_cannot_be_undone_fires_only_once_held() {
        use {Press::*, Step::*};
        assert_eq!(step(Power::Lock, false, Up), Fire);
        assert_eq!(step(Power::Sleep, false, Down), Wait);
        assert_eq!(step(Power::Off, false, Down), Hold);
        assert_eq!(step(Power::Off, true, Up), Drop);
        assert_eq!(step(Power::Restart, true, Left), Drop);
        assert_eq!(step(Power::SignOut, true, Full), Fire);
        // a release or a timer for a row no longer held does nothing
        assert_eq!(step(Power::Off, false, Up), Wait);
        assert_eq!(step(Power::Off, false, Full), Wait);
    }

    #[test]
    fn the_month_name_is_its_own_click_zone() {
        let prev = rect(300.0, 100.0, 28.0, 28.0);
        let z = month_zone(20.0, prev, 120.0);
        assert!(inside(&z, 25.0, 110.0) && inside(&z, 139.0, 127.0));
        assert!(!inside(&z, 141.0, 110.0) && !inside(&z, 290.0, 110.0));
        // a month name too long for the room stops short of the arrows
        assert_eq!(month_zone(20.0, prev, 500.0).right, 300.0);
    }
}
