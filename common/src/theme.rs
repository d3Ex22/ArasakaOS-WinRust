//! ArasakaOS's look: a family (shape, type, motion), a palette (colour roles) and per-element overrides, with the
//! layout and the animation set. Stored in %ProgramData%\WinRust\look.txt as `key=value` lines; a key left out is
//! inherited. `of(e)` gives an element's resolved look: global, then family defaults, then the element's override.
use crate::style::{self, PALS, Pal, Side, Style, rgb};
mod apps;
mod bars;
mod boot;
mod desk;
mod doze;
mod effects;
mod flyouts;
mod frame;
mod gauges;
mod openings;
mod peek;
mod player;
mod rail;
mod settings;
mod shards;
mod start;
mod tiles;
mod change;
pub use {apps::*, bars::*, boot::*, desk::*, doze::*, effects::*, flyouts::*, frame::*, gauges::*, openings::*, peek::*, player::*, rail::*, settings::*, shards::*, start::*, tiles::*, change::*};
use std::{
    hash::{Hash, Hasher},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering::Relaxed},
    },
};

macro_rules! names {
    ($t:ident { $($v:ident = $n:literal),+ $(,)? }) => {
        impl $t {
            pub const ALL: &'static [$t] = &[$($t::$v),+];
            pub fn name(self) -> &'static str {
                match self { $($t::$v => $n),+ }
            }
            pub fn parse(s: &str) -> Option<$t> {
                Self::ALL.iter().copied().find(|v| v.name() == s.trim())
            }
        }
    };
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Family {
    #[default]
    Corpo,
    Netrunner,
    NeonStreet,
    Holo,
}
names!(Family { Corpo = "corpo", Netrunner = "netrunner", NeonStreet = "neon", Holo = "holo" });

impl Family {
    /// Translucent panels unless the user says otherwise.
    pub fn glass(self) -> bool {
        self == Family::Holo
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Element {
    Clock,
    Gauges,
    Rail,
    Player,
    Actions,
    Dock,
    StatusBar,
    SecondBar,
    Start,
    Flyouts,
    Menus,
    Toasts,
    Osd,
    Frame,
    AltTab,
    Apps,
}
names!(Element {
    Clock = "clock", Gauges = "gauges", Rail = "rail", Player = "player", Actions = "actions", Dock = "dock",
    StatusBar = "status-bar", SecondBar = "second-bar", Start = "start", Flyouts = "flyouts", Menus = "menus",
    Toasts = "toasts", Osd = "osd", Frame = "frame", AltTab = "alt-tab", Apps = "apps",
});

pub const ELEMENTS: usize = Element::ALL.len();

/// Colours as COLORREF (0x00BBGGRR), like `style::Pal`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Roles {
    pub bg: u32,
    pub surface: u32,
    pub raised: u32,
    pub line: u32,
    pub text: u32,
    pub dim: u32,
    pub accent: u32,
    pub accent2: u32,
    pub warn: u32,
    pub danger: u32,
    pub ok: u32,
    pub glow: u32,
}

/// In the order of `Roles`' fields.
pub const ROLES: [&str; 12] = ["bg", "surface", "raised", "line", "text", "dim", "accent", "accent2", "warn", "danger", "ok", "glow"];

impl Roles {
    fn at(&mut self, i: usize) -> &mut u32 {
        let r = self;
        [&mut r.bg, &mut r.surface, &mut r.raised, &mut r.line, &mut r.text, &mut r.dim, &mut r.accent, &mut r.accent2, &mut r.warn, &mut r.danger, &mut r.ok, &mut r.glow].into_iter().nth(i).unwrap()
    }
}

pub struct Palette {
    pub id: &'static str,
    pub name: &'static str,
    pub light: bool,
    pub roles: Roles,
}

const fn hex(v: u32) -> u32 {
    rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

const fn palette(id: &'static str, name: &'static str, light: bool, c: [u32; 12]) -> Palette {
    let [bg, surface, raised, line, text, dim, accent, accent2, warn, danger, ok, glow] = c;
    Palette { id, name, light, roles: Roles { bg: hex(bg), surface: hex(surface), raised: hex(raised), line: hex(line), text: hex(text), dim: hex(dim), accent: hex(accent), accent2: hex(accent2), warn: hex(warn), danger: hex(danger), ok: hex(ok), glow: hex(glow) } }
}

/// The presets, as RRGGBB in the order of `ROLES`, from ArasakaOS-maquettes\palettes.json (the game's faction colours).
/// Arasaka first: the default.
pub static PALETTES: [Palette; 23] = [
    palette("arasaka", "Arasaka", false, [0x0A0A0C, 0x111114, 0x1A1A1F, 0x5A1220, 0xE9E5DC, 0x9A968F, 0xE0142F, 0x20D6F0, 0xFFB020, 0xFF453A, 0x30D158, 0xE0142F]),
    palette("hud", "Interface Night City", false, [0x0E0E17, 0x121221, 0x161625, 0x542226, 0xEDE7E6, 0xA09A96, 0xFF6159, 0x5EF6FF, 0xFFD741, 0xFF3E34, 0x1DED83, 0xFF6159]),
    palette("relic", "Relic", false, [0x0B0D19, 0x171927, 0x181C34, 0x324263, 0xE9EAE9, 0x95969B, 0x78ADFF, 0xFF6159, 0xFFD741, 0xFF3E34, 0x1DED83, 0x78ADFF]),
    palette("breach", "Cyberespace", false, [0x080C0D, 0x161B17, 0x1F2420, 0x4E5B2B, 0xEFEFE0, 0x989A90, 0xDFFF5E, 0x12C7A7, 0xFFB300, 0xFF3E34, 0x1DED83, 0xDFFF5E]),
    palette("nightcity", "Night City", false, [0x0B0B0F, 0x121218, 0x1B1B24, 0x4A4614, 0xF2F0E6, 0x989794, 0xFCEE0A, 0x00F0FF, 0xFF9F0A, 0xFF003C, 0x3CE88A, 0xFCEE0A]),
    palette("arasaka-white", "Arasaka Blanc", true, [0xECEBE8, 0xF7F6F4, 0xFFFFFF, 0xE9B1B9, 0x141416, 0x6F6E6F, 0xC8102E, 0x3A3A40, 0x7E6C29, 0xD0362E, 0x19814D, 0xC8102E]),
    palette("militech", "Militech", false, [0x0C0D09, 0x13150F, 0x1C1F16, 0x3E4529, 0xE4E6D6, 0x9A9E86, 0xFFB000, 0x9DB05E, 0xFF7A1A, 0xFF4836, 0x7FD35A, 0xFFB000]),
    palette("kangtao", "Kang Tao", false, [0x0B0A08, 0x13110D, 0x1C1912, 0x4A3B1E, 0xEEE6D2, 0xA0967F, 0xD9A441, 0x5FCFB8, 0xFF8A3D, 0xEF4F55, 0x46C98B, 0xD9A441]),
    palette("biotech", "Biotechnica", false, [0x050B08, 0x0A1410, 0x101E18, 0x1D3B2D, 0xDDF2E6, 0x86A797, 0x2CF58C, 0xC6FF4A, 0xFFC93C, 0xFF5470, 0x7CF29C, 0x2CF58C]),
    palette("netwatch", "Netwatch", false, [0x05080D, 0x0A111B, 0x111B29, 0x1F3A5C, 0xDCE8F5, 0x8498B0, 0x3D8EFF, 0x7FE3FF, 0xFFC24A, 0xFF4D6A, 0x2FE39A, 0x3D8EFF]),
    palette("zetatech", "Zetatech", false, [0x0A0A0B, 0x121214, 0x1B1B1E, 0x542617, 0xF1E5DC, 0x98918C, 0xFF5A1F, 0xBFC6D1, 0xFFC531, 0xFF3D5A, 0x3DDC97, 0xFF5A1F]),
    palette("petrochem", "Petrochem", false, [0x0A0B07, 0x12140D, 0x1A1D13, 0x444B16, 0xEDEDDD, 0x95968A, 0xC4D82E, 0xF5A524, 0xFF8A1F, 0xFF4B3E, 0x5BD87A, 0xC4D82E]),
    palette("kiroshi", "Kiroshi", false, [0x08090C, 0x101217, 0x181B22, 0x444850, 0xEEECE8, 0x959594, 0xC9D3E3, 0xA77BFF, 0xFFC24A, 0xFF4D6A, 0x3DDC97, 0xC9D3E3]),
    palette("trauma", "Trauma Team", true, [0xE9EFEF, 0xF6F9F9, 0xFFFFFF, 0xBFD0D0, 0x0E1A1C, 0x4A5E62, 0x00807A, 0xD11F3A, 0xA35400, 0xC4162A, 0x1D7A40, 0x00C2B8]),
    palette("ncpd", "NCPD", false, [0x070A12, 0x0D111C, 0x151A28, 0x172F5C, 0xE4E7E9, 0x8E9197, 0x2F7BFF, 0xFF3346, 0xFFC531, 0xFF3346, 0x3DDC97, 0x2F7BFF]),
    palette("maelstrom", "Maelstrom", false, [0x080809, 0x101012, 0x1A1A1D, 0x3A3A40, 0xECECEF, 0x9C9CA4, 0xFF2D2D, 0xC9CED6, 0xFFB020, 0xFF5C8A, 0x4ADE80, 0xFF2D2D]),
    palette("tyger", "Tyger Claws", false, [0x0B0710, 0x140D1A, 0x1D1426, 0x56163E, 0xF1E2E3, 0x998D93, 0xFF2E9A, 0x22D3C5, 0xFFC24A, 0xFF4D4D, 0x4ADE80, 0xFF2E9A]),
    palette("valentinos", "Valentinos", false, [0x0D0907, 0x16100C, 0x211812, 0x513E16, 0xF0EBDD, 0x999389, 0xE8B430, 0xE0444E, 0xFF8A3D, 0xFF4D5E, 0x4ADE80, 0xE8B430]),
    palette("animals", "Animals", false, [0x0C0907, 0x15110D, 0x1F1914, 0x522E11, 0xF0E7DC, 0x989189, 0xF07A1A, 0xD9C7A1, 0xFFC531, 0xFF4B3E, 0x5BD87A, 0xF07A1A]),
    palette("sixth", "6th Street", false, [0x0A0B09, 0x121410, 0x1B1E18, 0x49191D, 0xEFE2DE, 0x97908C, 0xD7263D, 0x4F7FE0, 0xFFC531, 0xFF5A3D, 0x7FD35A, 0xD7263D]),
    palette("voodoo", "Voodoo Boys", false, [0x0A0710, 0x120D1A, 0x1B1426, 0x3D2660, 0xEDE6F5, 0xA091B3, 0xA95CFF, 0x22E4C8, 0xFFB547, 0xFF4D8D, 0x4ADE80, 0xA95CFF]),
    palette("mox", "The Mox", false, [0x0E0710, 0x180C1A, 0x231226, 0x591F46, 0xF1E4E5, 0x9A8E94, 0xFF4FB8, 0xFFD23F, 0xFF9F0A, 0xFF3B3B, 0x4ADE80, 0xFF4FB8]),
    palette("aldecaldos", "Aldecaldos", true, [0xEDE4D3, 0xF7F1E6, 0xFFFBF3, 0xE3C2A9, 0x1E1812, 0x716B63, 0xB5531C, 0x16807F, 0x9A5B00, 0xB3261E, 0x2D7A3A, 0xB5531C]),
];

/// The palettes palettes.json rates low-confidence: the faction's colours as the lore suggests them, not as seen.
const INSPIRED: [&str; 13] = ["arasaka-white", "militech", "kangtao", "netwatch", "zetatech", "petrochem", "kiroshi", "tyger", "animals", "sixth", "voodoo", "mox", "aldecaldos"];

impl Palette {
    /// Shown as "inspired by the lore".
    pub fn inspired(&self) -> bool {
        INSPIRED.contains(&self.id)
    }
}

fn palette_index(id: &str) -> Option<usize> {
    PALETTES.iter().position(|p| p.id == id.trim())
}

/// What one element sets apart from the global look; `None` inherits.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Override {
    pub family: Option<Family>,
    pub palette: Option<usize>,
    pub accent: Option<u32>,
    pub accent2: Option<u32>,
    pub glass: Option<bool>,
    pub glass_strength: Option<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}
names!(Corner { TopLeft = "top-left", TopRight = "top-right", BottomLeft = "bottom-left", BottomRight = "bottom-right" });

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Edge {
    Left,
    Right,
}
names!(Edge { Left = "left", Right = "right" });

/// What the bar shows on the other screens.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SecondBar {
    Full,
    Compact,
    Off,
}
names!(SecondBar { Full = "full", Compact = "compact", Off = "off" });

/// Where things sit. The spacing factors multiply the family's spacing.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Layout {
    pub bar: Side,
    pub second_bar: SecondBar,
    pub dock_every_screen: bool,
    pub clock: Corner,
    pub gauges: Corner,
    pub player: Corner,
    pub actions: Corner,
    pub rail: Edge,
    pub edge: f32,
    pub gap: f32,
    pub actions_gap: f32,
    /// How much of its dock's length the reveal hint runs along, centred on it: 1 is all of it.
    pub reveal_hint: f32,
}

impl Default for Layout {
    fn default() -> Layout {
        Layout { bar: Side::Bottom, second_bar: SecondBar::Full, dock_every_screen: false, clock: Corner::TopLeft, gauges: Corner::TopRight, player: Corner::BottomRight, actions: Corner::BottomLeft, rail: Edge::Left, edge: 1.0, gap: 1.0, actions_gap: 1.0, reveal_hint: 1.0 }
    }
}

/// The widgets' distance from the screen's edge and from the bars at a layout factor of 1, DIP.
pub const WIDGET_SPACING: f32 = 20.0;

/// The `layout.` keys of look.txt, with the theme.json `widgets` key that held them before.
const LAYOUT: [(&str, Option<&str>); 12] = [
    ("bar", None),
    ("second-bar", None),
    ("dock-every-screen", None),
    ("clock", Some("clockAt")),
    ("gauges", Some("gaugesAt")),
    ("player", Some("playerAt")),
    ("actions", Some("actionsAt")),
    ("rail", Some("railAt")),
    ("edge", Some("edgeDistance")),
    ("gap", Some("gap")),
    ("actions-gap", Some("actionsGap")),
    ("reveal-hint", None),
];

impl Layout {
    /// Sets the `layout.` key `k`; false when `v` does not parse.
    fn set(&mut self, k: &str, v: &str) -> bool {
        fn to<T>(slot: &mut T, v: Option<T>) -> bool {
            v.map(|v| *slot = v).is_some()
        }
        match k {
            "bar" => to(&mut self.bar, parse_side(v)),
            "second-bar" => to(&mut self.second_bar, SecondBar::parse(v)),
            "dock-every-screen" => to(&mut self.dock_every_screen, parse_flag(v)),
            "clock" => to(&mut self.clock, Corner::parse(v)),
            "gauges" => to(&mut self.gauges, Corner::parse(v)),
            "player" => to(&mut self.player, Corner::parse(v)),
            "actions" => to(&mut self.actions, Corner::parse(v)),
            "rail" => to(&mut self.rail, Edge::parse(v)),
            "edge" => to(&mut self.edge, parse_factor(v)),
            "gap" => to(&mut self.gap, parse_factor(v)),
            "actions-gap" => to(&mut self.actions_gap, parse_factor(v)),
            "reveal-hint" => to(&mut self.reveal_hint, parse_factor(v).filter(|v| (0.1..=1.0).contains(v))),
            _ => false,
        }
    }
    fn text(&self, k: &str) -> String {
        match k {
            "bar" => self.bar.name().into(),
            "second-bar" => self.second_bar.name().into(),
            "dock-every-screen" => flag_text(self.dock_every_screen),
            "clock" => self.clock.name().into(),
            "gauges" => self.gauges.name().into(),
            "player" => self.player.name().into(),
            "actions" => self.actions.name().into(),
            "rail" => self.rail.name().into(),
            "edge" => self.edge.to_string(),
            "gap" => self.gap.to_string(),
            "reveal-hint" => self.reveal_hint.to_string(),
            _ => self.actions_gap.to_string(),
        }
    }
    fn key(&self) -> u64 {
        key((self.bar, self.second_bar, self.dock_every_screen, self.clock, self.gauges, self.player, self.actions, self.rail, [self.edge, self.gap, self.actions_gap, self.reveal_hint].map(f32::to_bits)))
    }
}

/// The animated moments of the animation lab (ArasakaOS-maquettes\animations.html), by its ids.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Slot {
    Boot,
    Wake,
    Idle,
    MenuOpen,
    MenuClose,
    Rows,
    StartOpen,
    DockReveal,
    DockHover,
    DockPress,
    DockLaunch,
    DockAttention,
    AltOpen,
    AltMove,
    AltClose,
    ToastIn,
    ToastOut,
    Osd,
    Wallpaper,
    Gauge,
    HoverSweep,
    Focus,
    WinOpen,
    WinClose,
    WinMinimize,
    WinMaximize,
}
names!(Slot {
    Boot = "boot", Wake = "wake", Idle = "idle",
    MenuOpen = "menuOpen", MenuClose = "menuClose", Rows = "rows", StartOpen = "startOpen", DockReveal = "dockReveal",
    DockHover = "dockHover", DockPress = "dockPress", DockLaunch = "dockLaunch", DockAttention = "dockAttention",
    AltOpen = "altOpen", AltMove = "altMove", AltClose = "altClose", ToastIn = "toastIn", ToastOut = "toastOut", Osd = "osd",
    Wallpaper = "wallpaper", Gauge = "gauge", HoverSweep = "hoverSweep", Focus = "focus",
    WinOpen = "winOpen", WinClose = "winClose", WinMinimize = "winMinimize", WinMaximize = "winMaximize",
});

pub const SLOTS: usize = Slot::ALL.len();

/// Per slot, in `Slot` order: whether it takes something off screen, its variants, and each family's own one (in
/// `Family` order).
type SlotSpec = (bool, &'static [&'static str], [&'static str; 4]);

const SPECS: [SlotSpec; SLOTS] = [
    (false, &["cascade", "fadeall", "horizon", "post", "ignite", "materialize", "materializeAlt"], ["horizon", "post", "ignite", "materialize"]),
    (false, &["strikeCur", "ramp", "wave", "scan", "steps", "strike", "depth"], ["wave", "steps", "strike", "depth"]),
    (false, &["lockdown", "rain", "blackout", "dissolve", "iris"], ["lockdown", "rain", "blackout", "dissolve"]),
    (false, &["edge", "wipe", "fade", "split", "scan", "strike", "lens"], ["edge", "scan", "strike", "lens"]),
    (true, &["fade120", "fold", "cut", "flickout", "sink"], ["fold", "cut", "flickout", "sink"]),
    (false, &["slide20", "slide30", "typeon", "strikeRows", "rise"], ["slide30", "typeon", "strikeRows", "rise"]),
    (false, &["edge", "edgeRows", "scanType", "strike", "lens"], ["edgeRows", "scanType", "strike", "lens"]),
    (false, &["slide", "rise", "scanin", "strike", "float"], ["rise", "scanin", "strike", "float"]),
    (false, &["lift", "lift2", "brackets", "grow", "tilt"], ["lift2", "brackets", "grow", "tilt"]),
    (false, &["dip", "dip96", "tighten", "pop", "squash"], ["dip96", "tighten", "pop", "squash"]),
    (false, &["loadline", "squares", "tube", "materialize"], ["loadline", "squares", "tube", "materialize"]),
    (false, &["amber", "redbrk", "buzz", "sheen"], ["amber", "redbrk", "buzz", "sheen"]),
    (false, &["unfold", "grid", "strike", "zoom"], ["unfold", "grid", "strike", "zoom"]),
    (false, &["glide", "jump", "bar", "halo"], ["glide", "jump", "bar", "halo"]),
    (true, &["gone", "cut", "flickout", "sink"], ["gone", "cut", "flickout", "sink"]),
    (false, &["rise", "wire", "transmission", "slide", "projection"], ["wire", "transmission", "slide", "projection"]),
    (true, &["fade240", "retract", "cut", "flickout", "sink"], ["retract", "cut", "flickout", "sink"]),
    (false, &["rise", "riseFill", "segs", "strike", "settle"], ["riseFill", "segs", "strike", "settle"]),
    (false, &["band", "fade", "glitch", "tear", "crt", "pixel", "rain", "breach", "edge", "wipe", "random"], ["band", "crt", "glitch", "fade"]),
    (false, &["smooth", "steps", "arrive", "steps8", "flash", "settle"], ["arrive", "steps8", "flash", "settle"]),
    (false, &["diagonal", "underline", "glow", "scanline", "brackets", "tube", "interlace"], ["scanline", "brackets", "tube", "interlace"]),
    (false, &["brackets", "stepped", "bar", "halo"], ["brackets", "stepped", "bar", "halo"]),
    (false, WINDOWS, WINDOWS_OWN),
    (true, WINDOWS, WINDOWS_OWN),
    (true, WINDOWS, WINDOWS_OWN),
    (false, WINDOWS, WINDOWS_OWN),
];

/// The other programs' windows opening, closing, minimized and maximized all play in the same four styles, one a family.
const WINDOWS: &[&str] = &["bands", "scan", "glitch", "projection"];
const WINDOWS_OWN: [&str; 4] = ["bands", "scan", "glitch", "projection"];

impl Slot {
    /// Takes something off screen: with Windows' animations off it still fades out, in `motion.gone.ms`.
    pub fn leaves(self) -> bool {
        SPECS[self as usize].0
    }
    pub fn variants(self) -> &'static [&'static str] {
        SPECS[self as usize].1
    }
    /// What `set` plays here unless a variant is picked.
    pub fn default_for(self, set: Family) -> &'static str {
        SPECS[self as usize].2[set as usize]
    }
    fn variant(self, id: &str) -> Option<&'static str> {
        self.variants().iter().copied().find(|v| *v == id.trim())
    }
    /// The motion step its duration is, at speed 1; `None`: a duration of its own among the animations' settings.
    pub fn step(self) -> Option<Tok> {
        use Slot::*;
        match self {
            Boot => Some(Tok::Sequence),
            Wake | DockReveal => None,
            Idle | DockLaunch | DockAttention | Wallpaper => Some(Tok::Scene),
            MenuOpen | Rows | StartOpen | WinOpen | WinClose | WinMinimize | WinMaximize => Some(Tok::Deploy),
            DockPress => Some(Tok::Press),
            Gauge | HoverSweep => Some(Tok::Sweep),
            DockHover | AltOpen | AltMove | ToastIn | Osd | Focus => Some(Tok::Lift),
            ToastOut | MenuClose | AltClose => Some(Tok::Gone),
        }
    }

    /// Where it plays when nothing more precise asks: the desktop's moments on the clock, its main widget.
    pub fn element(self) -> Element {
        use Slot::*;
        match self {
            Boot | Wake | Idle | Wallpaper => Element::Clock,
            Focus | WinOpen | WinClose | WinMinimize | WinMaximize => Element::Frame,
            MenuOpen | MenuClose | Rows => Element::Menus,
            StartOpen => Element::Start,
            DockReveal | DockHover | DockPress | DockLaunch | DockAttention => Element::Dock,
            AltOpen | AltMove | AltClose => Element::AltTab,
            ToastIn | ToastOut => Element::Toasts,
            Osd => Element::Osd,
            Gauge => Element::Gauges,
            HoverSweep => Element::Rail,
        }
    }
}

/// One slot off, or one of its variants, or slower or faster: stored as `off` or `:variant:dur`, either part empty.
/// `dur` multiplies the duration.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct SlotPick {
    pub off: bool,
    pub variant: Option<&'static str>,
    pub dur: Option<f32>,
}

impl SlotPick {
    /// A variant the slot does not have plays the set's own. A family before the first colon was the set to take the
    /// variant from: its own variant is kept as the one picked.
    fn parse(slot: Slot, s: &str) -> Option<SlotPick> {
        let s = s.trim();
        let mut f = s.split(':');
        let (set, variant, dur) = (f.next()?, f.next().unwrap_or(""), f.next().unwrap_or(""));
        if f.next().is_some() {
            return None;
        }
        // former names for off, each in the slots that had it
        if s == "off" || matches!(variant.trim(), "nothing" | "instant" | "direct") {
            return Some(SlotPick { off: true, ..SlotPick::default() });
        }
        let set = if set.is_empty() { None } else { Some(Family::parse(set)?) };
        Some(SlotPick {
            off: false,
            variant: slot.variant(variant).or(set.map(|f| slot.default_for(f))),
            dur: if dur.is_empty() { None } else { Some(parse_dur(dur)?) },
        })
    }
    pub fn text(&self) -> String {
        if self.off {
            return "off".into();
        }
        format!(":{}:{}", self.variant.unwrap_or(""), self.dur.map_or(String::new(), |v| v.to_string()))
    }
}

fn parse_dur(s: &str) -> Option<f32> {
    s.trim().parse::<f32>().ok().filter(|v| (0.25..=4.0).contains(v))
}

#[derive(Clone, PartialEq, Debug)]
pub struct Animations {
    /// Every element's set; `None`: each element plays its own family's.
    pub set: Option<Family>,
    /// Playback speed: 2 plays everything twice as fast.
    pub speed: f32,
    pub wake_ms: u32,
    /// How long the pointer rests on the bottom edge of a covered screen before the dock comes out over the app.
    pub reveal_delay_ms: u32,
    pub reveal_ms: u32,
    /// Off when Windows' "Show animations" is off.
    pub follow_windows: bool,
    pub slots: [SlotPick; SLOTS],
}

impl Default for Animations {
    fn default() -> Animations {
        Animations { set: None, speed: 1.0, wake_ms: 1100, reveal_delay_ms: 1200, reveal_ms: 320, follow_windows: true, slots: [SlotPick::default(); SLOTS] }
    }
}

/// Other programs' windows, through the window module ArasakaOS loads into them: `None` leaves it to the family.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct WindowFrames {
    /// The module at all: real windows animated and framed in the theme.
    pub module: Option<bool>,
    /// The caption in the system's glass instead of the frame's colour.
    pub glass: Option<bool>,
    /// Our caption and buttons on the classic windows whose caption the system draws.
    pub buttons: Option<bool>,
    /// The contour they draw themselves, one of `CONTOURS`.
    pub contour: Option<&'static str>,
}

/// The contours the other programs' windows draw around themselves: the system's edge in the theme's colours, or one
/// of ours. Each family's own follows, in `Family` order.
pub const CONTOURS: &[&str] = &["system", "line", "brackets", "stepped", "bar", "halo", "outer-bevels", "outer-brackets"];
const CONTOURS_OWN: [&str; 4] = ["brackets", "stepped", "bar", "halo"];

/// What the user set up: the content of look.txt, or of a saved theme.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Setup {
    pub family: Family,
    pub palette: usize,
    pub roles: [Option<u32>; 12],
    pub glass: Option<bool>,
    pub glass_strength: Option<u8>,
    pub elements: [Override; ELEMENTS],
    pub layout: Layout,
    pub anim: Animations,
    pub windows: WindowFrames,
    /// Token values set, by element (`ELEMENTS` for the global ones).
    pub toks: std::collections::BTreeMap<(usize, Tok), f32>,
    /// Which migration of the older settings files look.txt went through.
    pub version: u8,
}

/// The migration look.txt is at: 1, the bars' settings files read into it; 2, the bar's "primary screen only" too.
const VERSION: u8 = 2;

/// An element's look once everything is applied.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    pub family: Family,
    pub tokens: Tokens,
    /// Every token's value, user's first, then the family's.
    pub vals: [f32; TOKS_N],
    /// The animation speed, which divides durations.
    pub speed: f32,
    pub palette: &'static Palette,
    pub roles: Roles,
    pub light: bool,
    /// Text and glyphs on an accent fill.
    pub on_accent: u32,
    /// Small text in the accent colour, readable on `surface`.
    pub ink: u32,
    /// How much the glass strength thins the glass step (percent), `None` when opaque.
    pub glass: Option<u8>,
}

impl PartialEq for Palette {
    fn eq(&self, o: &Palette) -> bool {
        self.id == o.id
    }
}

impl std::fmt::Debug for Palette {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.id)
    }
}

/// An animation as it plays: which family's set, which of its variants, and the factor on its durations.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Motion {
    pub set: Family,
    pub variant: &'static str,
    pub dur: f32,
    /// Windows' animations are off: a plain fade out in `motion.gone.ms` instead of the variant.
    pub fade_only: bool,
}

fn parse_color(s: &str) -> Option<u32> {
    let s = s.trim();
    (s.len() == 6).then(|| u32::from_str_radix(s, 16).ok()).flatten().map(hex)
}

pub fn color_text(c: u32) -> String {
    format!("{:02X}{:02X}{:02X}", c & 255, (c >> 8) & 255, (c >> 16) & 255)
}

fn parse_flag(s: &str) -> Option<bool> {
    match s.trim() {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

fn flag_text(on: bool) -> String {
    (if on { "on" } else { "off" }).into()
}

fn parse_strength(s: &str) -> Option<u8> {
    s.trim().parse::<u8>().ok().filter(|v| *v <= 100)
}

fn parse_ms(s: &str) -> Option<u32> {
    s.trim().parse::<u32>().ok().filter(|v| *v <= 10_000)
}

fn parse_factor(s: &str) -> Option<f32> {
    s.trim().parse::<f32>().ok().filter(|v| (0.0..=4.0).contains(v))
}

fn parse_side(s: &str) -> Option<Side> {
    let v = Side::parse(s);
    (v.name() == s.trim()).then_some(v)
}

/// Sets `slot` from `v` (`None`: back to `default`); false, and nothing changed, when `v` does not parse.
fn put<T>(slot: &mut T, v: Option<&str>, parse: impl Fn(&str) -> Option<T>, default: T) -> bool {
    match v.map(parse) {
        None => *slot = default,
        Some(Some(x)) => *slot = x,
        Some(None) => return false,
    }
    true
}

fn put_opt<T>(slot: &mut Option<T>, v: Option<&str>, parse: impl Fn(&str) -> Option<T>) -> bool {
    put(slot, v, |s| parse(s).map(Some), None)
}

impl Setup {
    /// Sets one key of look.txt (`None` removes it); false for an unknown key or a value that does not parse.
    pub fn apply(&mut self, key: &str, v: Option<&str>) -> bool {
        let da = Animations::default();
        let a = &mut self.anim;
        match key.trim() {
            "family" => put(&mut self.family, v, Family::parse, Family::Corpo),
            "palette" => put(&mut self.palette, v, palette_index, 0),
            "glass" => put_opt(&mut self.glass, v, parse_flag),
            "glass.strength" => put_opt(&mut self.glass_strength, v, parse_strength),
            // the blur had a setting of its own beside the strength: what it asked for goes into the strength
            "glass.blur" => match v.map(|s| s.trim().parse::<f32>().ok().filter(|b| b.is_finite() && *b >= 0.0)) {
                Some(None) => false,
                Some(Some(b)) => {
                    let now = frost(self.glass_strength.unwrap_or(GLASS_STRENGTH));
                    self.glass_strength = Some(unfrost(b / GLASS_BLUR * now));
                    true
                }
                None => true,
            },
            "anim.set" => put_opt(&mut a.set, v, Family::parse),
            "anim.speed" => put(&mut a.speed, v, parse_dur, da.speed),
            // the wake's duration was `anim.wake`, the key of the wake animation's pick: a number there is the duration
            "anim.wake-ms" => put(&mut a.wake_ms, v, parse_ms, da.wake_ms),
            "anim.wake" if v.and_then(parse_ms).is_some() => put(&mut a.wake_ms, v, parse_ms, da.wake_ms),
            "anim.reveal-delay" => put(&mut a.reveal_delay_ms, v, parse_ms, da.reveal_delay_ms),
            "anim.reveal" => put(&mut a.reveal_ms, v, parse_ms, da.reveal_ms),
            "anim.windows" => put(&mut a.follow_windows, v, parse_flag, da.follow_windows),
            "windows.module" => put_opt(&mut self.windows.module, v, parse_flag),
            "windows.glass" => put_opt(&mut self.windows.glass, v, parse_flag),
            "windows.buttons" => put_opt(&mut self.windows.buttons, v, parse_flag),
            "windows.contour" => put_opt(&mut self.windows.contour, v, |s| CONTOURS.iter().copied().find(|c| *c == s.trim())),
            "version" => put(&mut self.version, v, |s| s.trim().parse().ok(), 0),
            k => {
                if let Some((e, t)) = tok_key(k) {
                    let at = (e.map_or(ELEMENTS, |e| e as usize), t);
                    match v.map(|s| spec(t).parse(s)) {
                        None => self.toks.remove(&at),
                        Some(Some(x)) => self.toks.insert(at, x),
                        Some(None) => return false,
                    };
                    return true;

                }
                if let Some(r) = k.strip_prefix("role.").and_then(|r| ROLES.iter().position(|n| *n == r)) {
                    return put_opt(&mut self.roles[r], v, parse_color);
                }
                if let Some(s) = k.strip_prefix("anim.").and_then(Slot::parse) {
                    return put(&mut a.slots[s as usize], v, |t| SlotPick::parse(s, t), SlotPick::default());
                }
                if let Some((k, _)) = k.strip_prefix("layout.").and_then(|l| LAYOUT.iter().find(|e| e.0 == l)) {
                    return match v {
                        Some(t) => self.layout.set(k, t),
                        None => self.layout.set(k, &Layout::default().text(k)),
                    };
                }
                let Some((e, field)) = k.split_once('.').and_then(|(e, f)| Some((Element::parse(e)?, f))) else { return false };
                let o = &mut self.elements[e as usize];
                match field {
                    "family" => put_opt(&mut o.family, v, Family::parse),
                    "palette" => put_opt(&mut o.palette, v, palette_index),
                    "accent" => put_opt(&mut o.accent, v, parse_color),
                    "accent2" => put_opt(&mut o.accent2, v, parse_color),
                    "glass" => put_opt(&mut o.glass, v, parse_flag),
                    "glass.strength" => put_opt(&mut o.glass_strength, v, parse_strength),
                    _ => false,
                }
            }
        }
    }

    /// The keys that differ from a fresh setup, in file order.
    fn entries(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        let mut add = |k: &str, v: Option<String>| {
            if let Some(v) = v {
                out.push((k.to_string(), v));
            }
        };
        let (da, a) = (Animations::default(), &self.anim);
        let changed = |same: bool, v: String| (!same).then_some(v);
        add("family", changed(self.family == Family::Corpo, self.family.name().into()));
        add("palette", changed(self.palette == 0, PALETTES[self.palette].id.into()));
        for (i, c) in self.roles.iter().enumerate() {
            add(&format!("role.{}", ROLES[i]), c.map(color_text));
        }
        add("glass", self.glass.map(flag_text));
        add("glass.strength", self.glass_strength.map(|v| v.to_string()));
        for (e, o) in Element::ALL.iter().zip(&self.elements) {
            let n = e.name();
            add(&format!("{n}.family"), o.family.map(|f| f.name().into()));
            add(&format!("{n}.palette"), o.palette.map(|p| PALETTES[p].id.into()));
            add(&format!("{n}.accent"), o.accent.map(color_text));
            add(&format!("{n}.accent2"), o.accent2.map(color_text));
            add(&format!("{n}.glass"), o.glass.map(flag_text));
            add(&format!("{n}.glass.strength"), o.glass_strength.map(|v| v.to_string()));
        }
        for (k, _) in LAYOUT {
            let v = self.layout.text(k);
            add(&format!("layout.{k}"), changed(v == Layout::default().text(k), v));
        }
        for (&(e, t), &v) in &self.toks {
            add(&tok_name(Element::ALL.get(e).copied(), t), Some(spec(t).text(v)));
        }
        add("anim.set", a.set.map(|f| f.name().into()));
        add("anim.speed", changed(a.speed == da.speed, a.speed.to_string()));
        add("anim.wake-ms", changed(a.wake_ms == da.wake_ms, a.wake_ms.to_string()));
        add("anim.reveal-delay", changed(a.reveal_delay_ms == da.reveal_delay_ms, a.reveal_delay_ms.to_string()));
        add("anim.reveal", changed(a.reveal_ms == da.reveal_ms, a.reveal_ms.to_string()));
        add("anim.windows", changed(a.follow_windows == da.follow_windows, flag_text(a.follow_windows)));
        for (s, p) in Slot::ALL.iter().zip(&a.slots) {
            add(&format!("anim.{}", s.name()), changed(*p == SlotPick::default(), p.text()));
        }
        add("windows.module", self.windows.module.map(flag_text));
        add("windows.glass", self.windows.glass.map(flag_text));
        add("windows.buttons", self.windows.buttons.map(flag_text));
        add("windows.contour", self.windows.contour.map(Into::into));
        add("version", (self.version != 0).then(|| self.version.to_string()));
        out
    }

    /// `key=value` pairs separated by newlines (look.txt) or by `;` (a column of themes.txt); junk is skipped.
    pub fn parse(text: &str) -> Setup {
        let mut s = Setup::default();
        let pairs: Vec<(&str, &str)> = text.split(['\n', ';']).filter_map(|l| l.split_once('=')).collect();
        // the old blur scales the strength, wherever its line stands
        for blur in [false, true] {
            for &(k, v) in pairs.iter().filter(|(k, _)| (k.trim() == "glass.blur") == blur) {
                s.apply(k, Some(v.trim()));
            }
        }
        s
    }

    pub fn text(&self, sep: char) -> String {
        self.entries().into_iter().map(|(k, v)| format!("{k}={v}{sep}")).collect()
    }

    /// The global roles: the palette with the user's colours on top.
    fn global_roles(&self) -> Roles {
        let mut r = PALETTES[self.palette].roles;
        for (i, c) in self.roles.iter().enumerate() {
            if let Some(c) = c {
                *r.at(i) = *c;
            }
        }
        r
    }

    /// The look of `e`, or the global one for `None`. An element with a palette of its own gets that palette whole,
    /// without the global colours: it asked for another set of colours.
    pub fn look(&self, e: Option<Element>) -> Look {
        let o = e.map_or(Override::default(), |e| self.elements[e as usize]);
        let family = o.family.unwrap_or(self.family);
        let (palette, mut roles) = match o.palette {
            Some(p) => (&PALETTES[p], PALETTES[p].roles),
            None => (&PALETTES[self.palette], readable(self.global_roles())),
        };
        roles.accent = o.accent.unwrap_or(roles.accent);
        roles.accent2 = o.accent2.unwrap_or(roles.accent2);
        let glass = o.glass.or(self.glass).unwrap_or(family.glass());
        let strength = o.glass_strength.or(self.glass_strength).unwrap_or(GLASS_STRENGTH);
        let vals = self.vals(e, family);
        Look { family, tokens: resolve(family, &vals), vals, speed: self.anim.speed, palette, roles, light: palette.light, on_accent: on_accent(&roles), ink: ink(&roles), glass: glass.then_some(strength) }
    }

    /// The value of `t` the user set for `e`, else globally.
    pub fn user(&self, e: Option<Element>, t: Tok) -> Option<f32> {
        e.and_then(|e| self.toks.get(&(e as usize, t))).or_else(|| self.toks.get(&(ELEMENTS, t))).copied()
    }

    /// The value of `t` set for `e` itself (`None`: globally), not inherited.
    pub fn own(&self, e: Option<Element>, t: Tok) -> Option<f32> {
        self.toks.get(&(e.map_or(ELEMENTS, |e| e as usize), t)).copied()
    }

    /// Every token's value for `e` of `family`: the user's, else the family's, times its global factor.
    fn vals(&self, e: Option<Element>, family: Family) -> [f32; TOKS_N] {
        let raw = |t: Tok| self.user(e, t).unwrap_or(spec(t).def[family as usize]);
        std::array::from_fn(|i| raw(Tok::ALL[i]) * spec(Tok::ALL[i]).factor().map_or(1.0, raw))
    }

    /// Whether the window module acts: on unless turned off.
    pub fn window_module(&self) -> bool {
        self.windows.module.unwrap_or(true)
    }

    /// Whether the classic windows get our caption and buttons: off until turned on.
    pub fn window_buttons(&self) -> bool {
        self.windows.buttons.unwrap_or(false)
    }

    /// The contour the other programs' windows draw: the frame's family's own unless picked.
    pub fn window_contour(&self) -> &'static str {
        self.windows.contour.unwrap_or(CONTOURS_OWN[self.elements[Element::Frame as usize].family.unwrap_or(self.family) as usize])
    }

    /// How `slot` plays on `e`, `None` when it is off.
    pub fn motion(&self, e: Element, slot: Slot) -> Option<Motion> {
        let p = &self.anim.slots[slot as usize];
        let set = self.anim.set.unwrap_or(self.elements[e as usize].family.unwrap_or(self.family));
        (!p.off).then(|| Motion { set, variant: p.variant.unwrap_or(slot.default_for(set)), dur: p.dur.unwrap_or(1.0) / self.anim.speed, fade_only: false })
    }
}

fn luminance(c: u32) -> f32 {
    let lin = |s: u32| {
        let s = (s & 255) as f32 / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c) + 0.7152 * lin(c >> 8) + 0.0722 * lin(c >> 16)
}

/// The contrast text and dim text keep on whatever is under them: WCAG AA, and AA for large text.
pub const LEGIBLE: (f32, f32) = (4.5, 3.0);

/// How far a Gaussian blur reaches, in standard deviations.
pub const BLUR_REACH: f32 = 3.0;

/// The glass blur, in pixels of a half size copy, from which the copy is made at a quarter size instead: the blur
/// hides the coarser grid, and the copy takes four times less memory.
pub const QUARTER_BLUR: f32 = 8.0;

/// WCAG contrast ratio, 1 to 21.
pub fn contrast(a: u32, b: u32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Black or white, whichever reads better on the accent.
pub fn on_accent(r: &Roles) -> u32 {
    let (black, white) = (rgb(0, 0, 0), rgb(255, 255, 255));
    if contrast(r.accent, black) >= contrast(r.accent, white) { black } else { white }
}

/// How far toward the text a plate over the wallpaper can drift from the background, its rims and hover shades included.
const PLATE_DRIFT: f32 = 0.12;

/// The accent's nearest shade that reads at 4.5:1 on the palette's plates.
pub fn ink(r: &Roles) -> u32 {
    legible(r.accent, r)
}

/// The shade of `c` nearest to it that `ok` takes, lighter or darker as `light` says, in 5 % steps of its lightness: a
/// colour the user chose keeps its hue instead of turning white or black.
pub fn shade(c: u32, light: bool, ok: impl Fn(u32) -> bool) -> Option<u32> {
    let (l, end) = (style::lightness(c), if light { 1.0 } else { 0.0 });
    (0..=20).map(|i| style::at_lightness(c, l + (end - l) * i as f32 * 0.05)).find(|&c| ok(c))
}

/// Light text on a dark background.
pub fn light_on(text: u32, bg: u32) -> bool {
    luminance(text) > luminance(bg)
}

/// `r` with its text at 4.5:1 and its dim at 3:1 on the plates `legible` counts: a text the user chose takes its
/// nearest shade that reads, away from the background, a dim moves toward the text, in 5 % steps.
fn readable(mut r: Roles) -> Roles {
    let worst = |c: u32, text: u32| [r.bg, r.surface, r.raised, style::mix(r.bg, text, PLATE_DRIFT)].map(|b| contrast(c, b)).into_iter().fold(f32::MAX, f32::min);
    let light = contrast(r.bg, rgb(0, 0, 0)) <= contrast(r.bg, rgb(255, 255, 255));
    r.text = shade(r.text, light, |c| worst(c, c) >= LEGIBLE.0).unwrap_or(if light { rgb(255, 255, 255) } else { rgb(0, 0, 0) });
    r.dim = (0..=20).map(|i| style::mix(r.dim, r.text, i as f32 * 0.05)).find(|&c| worst(c, r.text) >= LEGIBLE.1).unwrap_or(r.text);
    r
}

/// The nearest shade of `c` that reads at 4.5:1 on the palette's plates, or the text colour.
pub fn legible(c: u32, r: &Roles) -> u32 {
    // panels shade their plate between the surface and the raised tone, and a translucent one drifts past the
    // background: the ink holds on all of them
    let drift = style::mix(r.bg, r.text, PLATE_DRIFT);
    let worst = |c: u32| [r.bg, r.surface, r.raised, drift].map(|b| contrast(c, b)).into_iter().fold(f32::MAX, f32::min);
    shade(c, light_on(r.text, r.bg), |c| worst(c) >= LEGIBLE.0).unwrap_or(r.text)
}

/// What a token's number means, and how look.txt spells it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unit {
    /// DIP at 100 % scale.
    Px,
    Ms,
    /// 0 to 1.
    Alpha,
    Factor,
    /// One of these variants, stored by name.
    Id(&'static [&'static str]),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    /// One value for every element.
    Global,
    /// A step of a shared scale, which an element may set apart as `<element>.<key>`.
    Shared,
    /// The element its key starts with.
    Element,
}

/// On the Essentials page, or folded under its element's advanced settings.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Essential,
    Advanced,
}

/// A line of the token table: its look.txt key, unit, range and step, scope, level, the four families' defaults (in
/// `Family` order), its labels and what it changes, in a line.
#[derive(Debug)]
pub struct Spec {
    pub key: &'static str,
    pub unit: Unit,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub scope: Scope,
    pub level: Level,
    pub def: [f32; 4],
    pub en: &'static str,
    pub fr: &'static str,
    pub about_en: &'static str,
    pub about_fr: &'static str,
}

macro_rules! tokens {
    ($($id:ident = ($key:literal, $unit:expr, $min:expr, $max:expr, $step:expr, $scope:ident, $level:ident, $def:expr, $en:literal, $fr:literal, $about_en:literal, $about_fr:literal),)+) => {
        /// A design token: its line in `TOKS`.
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
        pub enum Tok { $($id),+ }
        impl Tok {
            pub const ALL: &'static [Tok] = &[$(Tok::$id),+];
        }
        pub const TOKS: &[Spec] = &[$(Spec { key: $key, unit: { use Unit::*; $unit }, min: $min, max: $max, step: $step, scope: Scope::$scope, level: Level::$level, def: $def, en: $en, fr: $fr, about_en: $about_en, about_fr: $about_fr }),+];
    };
}

const SKINS: &[&str] = &["plate", "strip", "line", "tiles"];
/// A placement of the Japanese accents, shown or not.
const ON_OFF: &[&str] = &["on", "off"];
/// A placement's own type step, opacity step and motion: "auto" keeps what its layout or the shared setting gives.
pub const SCRIPT_SIZES: &[&str] = &["auto", "label", "body", "title", "large", "display", "hero"];
pub const SCRIPT_ALPHAS: &[&str] = &["auto", "veil", "glass", "plate", "solid"];
const SCRIPT_MOTIONS: &[&str] = &["auto", "stroke", "decode", "strike", "focus"];

tokens! {
    Density = ("density", Factor, 0.5, 2.0, 0.05, Global, Essential, [1.0; 4], "Overall spacing", "Espacement général", "Tightens or loosens everything: margins, gaps, padding", "Resserre ou aère tout : marges, écarts, rembourrage"),
    TypeScale = ("type.scale", Factor, 0.7, 1.6, 0.05, Global, Essential, [1.0; 4], "Text size", "Taille du texte", "Every text of ArasakaOS", "Tous les textes d'ArasakaOS"),
    Roundness = ("shape.roundness", Factor, 0.0, 2.0, 0.05, Global, Essential, [1.0; 4], "Corners", "Coins", "Size of the cut or rounded corners, depending on the family", "Taille des coins coupés ou arrondis, selon la famille"),
    Space1 = ("space.1", Px, 0.0, 8.0, 1.0, Shared, Advanced, [2.0; 4], "Finest gap", "Écart le plus fin", "Small offsets beside lines and marks", "Petits décalages près des traits et des repères"),
    Space2 = ("space.2", Px, 0.0, 16.0, 1.0, Shared, Advanced, [4.0; 4], "Very small gap", "Très petit écart", "Room around icons and inside small controls", "Autour des icônes et dans les petits contrôles"),
    Space3 = ("space.3", Px, 0.0, 24.0, 1.0, Shared, Advanced, [6.0; 4], "Small gap", "Petit écart", "Between the items of a row", "Entre les éléments d'une ligne"),
    Space4 = ("space.4", Px, 0.0, 32.0, 1.0, Shared, Advanced, [8.0; 4], "Medium gap", "Écart moyen", "Inside buttons and cells", "À l'intérieur des boutons et des cases"),
    Space5 = ("space.5", Px, 0.0, 48.0, 1.0, Shared, Advanced, [12.0; 4], "Wide gap", "Écart large", "Margins of Start, the notifications and the volume", "Marges de Start, des notifications et du volume"),
    Space6 = ("space.6", Px, 0.0, 64.0, 1.0, Shared, Advanced, [16.0; 4], "Large gap", "Grand écart", "Margins of the dock and the panels", "Marges du dock et des volets"),
    Space7 = ("space.7", Px, 0.0, 96.0, 1.0, Shared, Advanced, [24.0; 4], "Largest gap", "Écart le plus grand", "The widest margins, and the boot and unlock script's room", "Les plus grandes marges, et la place de l'écriture au démarrage"),
    CutControl = ("shape.cut.control", Px, 0.0, 40.0, 1.0, Shared, Advanced, [5.0, 0.0, 40.0, 8.0], "Control corners", "Coins des contrôles", "Buttons, switches and fields. Corpo keeps them at 5 px at most", "Boutons, interrupteurs et champs. Corpo les limite à 5 px"),
    CutTile = ("shape.cut.tile", Px, 0.0, 40.0, 1.0, Shared, Advanced, [8.0, 0.0, 12.0, 12.0], "Tile corners", "Coins des tuiles", "The rail, Start, the status bar's cells", "Le rail, Start, les cases de la barre d'état"),
    CutBar = ("shape.cut.bar", Px, 0.0, 40.0, 1.0, Shared, Advanced, [10.0, 0.0, 4.0, 22.0], "Corners of bars and panels", "Coins des barres et des volets", "The dock, the status bar, panels, menus, the volume; the windows too in Corpo", "Dock, barre d'état, volets, menus, volume ; les fenêtres aussi en Corpo"),
    Arm = ("shape.arm", Px, 0.0, 24.0, 1.0, Shared, Advanced, [12.0, 8.0, 0.0, 0.0], "Bracket length", "Longueur des équerres", "The brackets on the bars' corners", "Les équerres aux coins des barres"),
    Hair = ("stroke.hair", Px, 0.0, 8.0, 0.5, Shared, Advanced, [1.0; 4], "Thin line", "Trait fin", "Borders and separators", "Bordures et séparateurs"),
    Rule = ("stroke.rule", Px, 0.0, 8.0, 0.5, Shared, Advanced, [2.0, 1.0, 2.0, 1.0], "Medium line", "Trait moyen", "Underlines, marks and brackets", "Soulignés, repères et équerres"),
    Veil = ("opacity.veil", Alpha, 0.0, 1.0, 0.01, Shared, Advanced, [0.14; 4], "Opacity of subtle fills", "Opacité des fonds discrets", "Light fills under chosen rows and fields", "Fonds légers sous les lignes choisies et les champs"),
    Glass = ("opacity.glass", Alpha, 0.0, 1.0, 0.01, Shared, Advanced, [0.42; 4], "Opacity of glass plates", "Opacité des plaques de verre", "Bars and widgets on glass: higher, less wallpaper shows", "Barres et widgets en verre : plus haut, moins de fond d'écran visible"),
    Plate = ("opacity.plate", Alpha, 0.0, 1.0, 0.01, Shared, Advanced, [0.74; 4], "Opacity of plates without glass", "Opacité des plaques sans verre", "Bars and widgets while the glass is off", "Barres et widgets quand le verre est coupé"),
    Solid = ("opacity.solid", Alpha, 0.0, 1.0, 0.01, Shared, Advanced, [0.95; 4], "Opacity of Alt+Tab and previews", "Opacité d'Alt+Tab et des aperçus", "And of the panels while the glass is off", "Et des volets quand le verre est coupé"),
    Hover = ("opacity.hover", Alpha, 0.0, 1.0, 0.01, Shared, Advanced, [0.06; 4], "Hover tint", "Voile de survol", "Laid under the pointer", "Posé sous le pointeur"),
    TypeLabel = ("type.label.size", Px, 8.0, 20.0, 1.0, Shared, Advanced, [12.0, 11.0, 13.0, 12.0], "Labels", "Étiquettes", "Small texts: captions, units, sub-titles", "Petits textes : légendes, unités, sous-titres"),
    TypeTitle = ("type.title.size", Px, 8.0, 24.0, 1.0, Shared, Advanced, [15.0, 13.0, 18.0, 16.0], "Titles", "Titres", "Headings of panels and menus", "En-têtes des volets et des menus"),
    TypeBody = ("type.body.size", Px, 8.0, 24.0, 1.0, Shared, Advanced, [14.0, 13.0, 15.0, 14.0], "Body text", "Texte courant", "Menus, panels and notifications", "Menus, volets et notifications"),
    TypeLarge = ("type.large.size", Px, 8.0, 28.0, 1.0, Shared, Advanced, [17.0, 15.0, 19.0, 17.0], "Search query text", "Texte tapé dans la recherche", "In Start's search", "Dans la recherche de Start"),
    TypeDisplay = ("type.display.size", Px, 8.0, 40.0, 1.0, Shared, Advanced, [22.0, 18.0, 28.0, 24.0], "Display text", "Texte d'affichage", "The apps' big titles, the word at start-up", "Grands titres des applications, mot du démarrage"),
    TypeHero = ("type.hero.size", Px, 32.0, 240.0, 1.0, Shared, Advanced, [112.0, 96.0, 128.0, 112.0], "Time size", "Taille de l'heure", "The time on the desktop, at start-up and on the lock screen", "L'heure du bureau, du démarrage et de l'écran verrouillé"),
    Gone = ("motion.gone.ms", Ms, 0.0, 3000.0, 10.0, Shared, Advanced, [120.0; 4], "Fade out", "Fondu de sortie", "What goes away: menus, notifications, windows", "Ce qui disparaît : menus, notifications, fenêtres"),
    Lift = ("motion.lift.ms", Ms, 0.0, 3000.0, 10.0, Shared, Advanced, [180.0; 4], "Hover rise", "Montée au survol", "Hovered tiles, Alt+Tab, the volume, notifications arriving", "Tuiles survolées, Alt+Tab, volume, arrivée des notifications"),
    Press = ("motion.press.ms", Ms, 0.0, 3000.0, 10.0, Shared, Advanced, [240.0; 4], "Press", "Appui", "A click on a dock tile", "Le clic sur une tuile du dock"),
    Sweep = ("motion.sweep.ms", Ms, 0.0, 3000.0, 10.0, Shared, Advanced, [350.0; 4], "Hover sweep", "Balayage de survol", "The sweep over what is hovered, the gauges moving", "Le balayage sur ce qu'on survole, le mouvement des jauges"),
    Deploy = ("motion.deploy.ms", Ms, 0.0, 3000.0, 10.0, Shared, Advanced, [450.0; 4], "Panels opening", "Ouverture des volets", "Menus, Start, windows, unlocking", "Menus, Start, fenêtres, déverrouillage"),
    Scene = ("motion.scene.ms", Ms, 0.0, 3000.0, 10.0, Shared, Advanced, [900.0; 4], "Screen transitions", "Transitions d'écran", "Going idle, a new wallpaper, an app launching", "Veille, changement de fond d'écran, lancement d'une app"),
    Sequence = ("motion.sequence.ms", Ms, 0.0, 3000.0, 10.0, Shared, Advanced, [1800.0; 4], "Start-up sequence", "Séquence de démarrage", "The whole desktop coming in at start-up", "L'arrivée de tout le bureau au démarrage"),
    Cascade = ("motion.cascade.ms", Ms, 0.0, 300.0, 5.0, Shared, Advanced, [30.0; 4], "Delay between rows", "Décalage entre lignes", "How long each row waits after the one before", "L'attente de chaque ligne après la précédente"),
    DockTile = ("dock.tile.size", Px, 24.0, 96.0, 1.0, Element, Essential, [42.0; 4], "Tile size", "Taille des tuiles", "The dock's tiles at rest", "Les tuiles du dock au repos"),
    DockMagnify = ("dock.magnify", Factor, 1.0, 2.0, 0.01, Element, Advanced, [1.22; 4], "Magnification", "Grossissement", "Size of the hovered tile", "Taille de la tuile survolée"),
    DockIcon = ("dock.icon.scale", Factor, 0.5, 1.5, 0.05, Element, Advanced, [1.0; 4], "Icon size in the tile", "Taille des icônes dans la tuile", "Against the tile's size", "Par rapport à la tuile"),
    DockPad = ("dock.tile.pad", Px, 0.0, 32.0, 1.0, Element, Advanced, [6.0; 4], "Padding around the icons", "Marge autour des icônes", "Between the icons and the dock's edge", "Entre les icônes et le bord du dock"),
    DockTileCut = ("dock.tile.cut", Px, 0.0, 40.0, 1.0, Element, Advanced, [6.0, 0.0, 12.0, 14.0], "Tile corners", "Coins des tuiles", "With the Separate tiles style", "Avec le style Tuiles séparées"),
    DockLift = ("dock.lift", Px, 0.0, 200.0, 1.0, Element, Advanced, [10.0, 10.0, 10.0, 26.0], "Distance from the edge", "Distance au bord", "Between the dock and the screen's edge", "Entre le dock et le bord de l'écran"),
    DockSide = ("dock.side", Px, 0.0, 400.0, 1.0, Element, Advanced, [10.0, 10.0, 10.0, 26.0], "Distance from the corner", "Distance au coin", "When the dock sits left or right", "Quand le dock est à gauche ou à droite"),
    DockSkin = ("dock.skin", Id(SKINS), 0.0, 3.0, 1.0, Element, Advanced, [0.0; 4], "Style", "Style", "The shape behind the dock's tiles", "La forme du fond du dock"),
    DockPlace = ("dock.place", Id(&["center", "left", "right"]), 0.0, 2.0, 1.0, Element, Essential, [0.0; 4], "Dock position", "Position du dock", "Along the screen's edge", "Le long du bord de l'écran"),
    BarHeight = ("status-bar.height", Px, 30.0, 96.0, 1.0, Element, Essential, [54.0; 4], "Status bar height", "Hauteur de la barre d'état", "And the size of what it holds", "Et la taille de ce qu'elle contient"),
    BarLift = ("status-bar.lift", Px, 0.0, 200.0, 1.0, Element, Advanced, [10.0, 10.0, 10.0, 26.0], "Distance from the edge", "Distance au bord", "Between the status bar and the screen's edge", "Entre la barre d'état et le bord de l'écran"),
    BarSide = ("status-bar.side", Px, 0.0, 400.0, 1.0, Element, Advanced, [10.0, 10.0, 10.0, 26.0], "Distance from the corner", "Distance au coin", "Between the status bar and the screen's corner", "Entre la barre d'état et le coin de l'écran"),
    BarSkin = ("status-bar.skin", Id(SKINS), 0.0, 3.0, 1.0, Element, Advanced, [0.0; 4], "Style", "Style", "The shape behind the status bar", "La forme du fond de la barre d'état"),
    BarPlace = ("status-bar.place", Id(&["right", "left"]), 0.0, 1.0, 1.0, Element, Essential, [0.0; 4], "Status bar position", "Position de la barre d'état", "In the right or the left corner", "Dans le coin droit ou gauche"),
    BarsGap = ("bars.gap", Px, 0.0, 64.0, 1.0, Global, Advanced, [8.0; 4], "Gap between the bars", "Écart entre les barres", "When both bars share a side, or meet", "Quand les deux barres sont du même côté, ou se touchent"),
    BarsOrder = ("bars.order", Id(&["status-bar-outside", "dock-outside"]), 0.0, 1.0, 1.0, Global, Advanced, [0.0; 4], "Bar nearest the corner", "Barre la plus proche du coin", "When both bars share a side", "Quand les deux barres sont du même côté"),
    FrameBar = ("frame.caption.height", Px, 20.0, 56.0, 1.0, Element, Advanced, [32.0, 28.0, 34.0, 34.0], "Title bar height", "Hauteur de la barre de titre", "ArasakaOS's windows, and the other programs' when their frame is on", "Fenêtres d'ArasakaOS, et des autres programmes si leur cadre est activé"),
    FrameButton = ("frame.button.width", Px, 32.0, 64.0, 1.0, Element, Advanced, [46.0, 40.0, 44.0, 44.0], "Title bar buttons' width", "Largeur des boutons de titre", "Minimize, maximize and close", "Réduire, agrandir et fermer"),
    WidgetScale = ("widget.scale", Factor, 0.5, 2.0, 0.05, Shared, Essential, [1.0; 4], "Widget size", "Taille des widgets", "The clock, gauges, rail, player and quick actions", "Horloge, jauges, rail, lecteur et actions rapides"),
    Script = ("script.kind", Id(&["off", "kanji", "katakana", "both"]), 0.0, 3.0, 1.0, Global, Essential, [1.0, 2.0, 3.0, 1.0], "Japanese script", "Écriture japonaise", "The decorative kanji or katakana by the clock, at start-up and in Start", "Les kanji ou katakana décoratifs près de l'horloge, au démarrage et dans Start"),
    ScriptWeight = ("script.weight", Id(&["light", "regular"]), 0.0, 1.0, 1.0, Global, Advanced, [0.0, 1.0, 1.0, 0.0], "Stroke weight", "Épaisseur du trait", "Of every Japanese script", "De toute l'écriture japonaise"),
    ScriptMotion = ("script.motion", Id(&["stroke", "decode", "strike", "focus"]), 0.0, 3.0, 1.0, Global, Advanced, [0.0, 1.0, 2.0, 3.0], "How it appears", "Apparition", "Wherever no other way is chosen below", "Partout où rien d'autre n'est choisi plus bas"),
    ScriptBoot = ("script.boot", Id(ON_OFF), 0.0, 1.0, 1.0, Global, Advanced, [0.0; 4], "At start-up and wake", "Au démarrage et au réveil", "Big, in the middle of the screen", "En grand, au milieu de l'écran"),
    ScriptBootLayout = ("script.boot.layout", Id(&["column", "row", "corner"]), 0.0, 2.0, 1.0, Global, Advanced, [0.0, 1.0, 0.0, 0.0], "Start-up layout", "Disposition au démarrage", "", ""),
    ScriptLock = ("script.lock", Id(ON_OFF), 0.0, 1.0, 1.0, Global, Advanced, [0.0; 4], "At unlock", "Au déverrouillage", "While the desktop comes back", "Pendant le retour du bureau"),
    ScriptLockLayout = ("script.lock.layout", Id(&["column", "seal", "watermark"]), 0.0, 2.0, 1.0, Global, Advanced, [0.0, 1.0, 0.0, 2.0], "Unlock layout", "Disposition au déverrouillage", "", ""),
    StartScript = ("start.script", Id(ON_OFF), 0.0, 1.0, 1.0, Element, Advanced, [0.0; 4], "In Start's header", "Dans l'en-tête de Start", "", ""),
    StartScriptLayout = ("start.script.layout", Id(&["inline", "stacked", "tab", "watermark"]), 0.0, 3.0, 1.0, Element, Advanced, [0.0, 2.0, 1.0, 3.0], "Layout in Start", "Disposition dans Start", "", ""),
    ClockScript = ("clock.script", Id(ON_OFF), 0.0, 1.0, 1.0, Element, Advanced, [0.0; 4], "By the clock", "Près de l'horloge", "", ""),
    ClockScriptLayout = ("clock.script.layout", Id(&["beside", "rule", "behind"]), 0.0, 2.0, 1.0, Element, Advanced, [0.0, 1.0, 0.0, 2.0], "Layout by the clock", "Disposition près de l'horloge", "", ""),
    LogoScript = ("dock.logo.script", Id(ON_OFF), 0.0, 1.0, 1.0, Element, Advanced, [0.0; 4], "Start logo glitch on hover", "Glitch du logo Démarrer au survol", "Its letters turn into the script for a moment", "Ses lettres passent un instant en écriture japonaise"),
    LogoScriptLayout = ("dock.logo.script.layout", Id(&["glyph", "slice", "decode"]), 0.0, 2.0, 1.0, Element, Advanced, [0.0, 2.0, 1.0, 0.0], "Glitch shape", "Forme du glitch", "Of the logo, and of the name at start-up", "Du logo, et du nom au démarrage"),
    DockScript = ("dock.script", Id(ON_OFF), 0.0, 1.0, 1.0, Element, Advanced, [0.0; 4], "On the hidden dock's tab", "Sur la languette du dock masqué", "The line left at the edge while an app covers the dock", "Le trait laissé au bord quand une app couvre le dock"),
    DockScriptLayout = ("dock.script.layout", Id(&["edge", "tab", "bare"]), 0.0, 2.0, 1.0, Element, Advanced, [0.0, 2.0, 1.0, 0.0], "Layout on the tab", "Disposition sur la languette", "", ""),
    ScriptBootSize = ("script.boot.size", Id(SCRIPT_SIZES), 0.0, 6.0, 1.0, Global, Advanced, [0.0; 4], "Start-up size", "Taille au démarrage", "", ""),
    ScriptBootAlpha = ("script.boot.opacity", Id(SCRIPT_ALPHAS), 0.0, 4.0, 1.0, Global, Advanced, [0.0; 4], "Start-up opacity", "Opacité au démarrage", "", ""),
    ScriptBootMotion = ("script.boot.motion", Id(SCRIPT_MOTIONS), 0.0, 4.0, 1.0, Global, Advanced, [0.0; 4], "Start-up appearance", "Apparition au démarrage", "", ""),
    ScriptLockSize = ("script.lock.size", Id(SCRIPT_SIZES), 0.0, 6.0, 1.0, Global, Advanced, [0.0; 4], "Unlock size", "Taille au déverrouillage", "", ""),
    ScriptLockAlpha = ("script.lock.opacity", Id(SCRIPT_ALPHAS), 0.0, 4.0, 1.0, Global, Advanced, [0.0; 4], "Unlock opacity", "Opacité au déverrouillage", "", ""),
    ScriptLockMotion = ("script.lock.motion", Id(SCRIPT_MOTIONS), 0.0, 4.0, 1.0, Global, Advanced, [0.0; 4], "Unlock appearance", "Apparition au déverrouillage", "", ""),
    StartScriptSize = ("start.script.size", Id(SCRIPT_SIZES), 0.0, 6.0, 1.0, Element, Advanced, [0.0; 4], "Size in Start", "Taille dans Start", "", ""),
    StartScriptAlpha = ("start.script.opacity", Id(SCRIPT_ALPHAS), 0.0, 4.0, 1.0, Element, Advanced, [0.0; 4], "Opacity in Start", "Opacité dans Start", "", ""),
    StartScriptMotion = ("start.script.motion", Id(SCRIPT_MOTIONS), 0.0, 4.0, 1.0, Element, Advanced, [0.0; 4], "Appearance in Start", "Apparition dans Start", "", ""),
    ClockScriptSize = ("clock.script.size", Id(SCRIPT_SIZES), 0.0, 6.0, 1.0, Element, Advanced, [0.0; 4], "Size by the clock", "Taille près de l'horloge", "", ""),
    ClockScriptAlpha = ("clock.script.opacity", Id(SCRIPT_ALPHAS), 0.0, 4.0, 1.0, Element, Advanced, [0.0; 4], "Opacity by the clock", "Opacité près de l'horloge", "Raise it if the script is too faint", "À monter si l'écriture est trop pâle"),
    ClockScriptMotion = ("clock.script.motion", Id(SCRIPT_MOTIONS), 0.0, 4.0, 1.0, Element, Advanced, [0.0; 4], "Appearance by the clock", "Apparition près de l'horloge", "", ""),
    DockScriptSize = ("dock.script.size", Id(SCRIPT_SIZES), 0.0, 6.0, 1.0, Element, Advanced, [0.0; 4], "Size on the tab", "Taille sur la languette", "", ""),
    DockScriptAlpha = ("dock.script.opacity", Id(SCRIPT_ALPHAS), 0.0, 4.0, 1.0, Element, Advanced, [0.0; 4], "Opacity on the tab", "Opacité sur la languette", "", ""),
    DockScriptMotion = ("dock.script.motion", Id(SCRIPT_MOTIONS), 0.0, 4.0, 1.0, Element, Advanced, [0.0; 4], "Appearance on the tab", "Apparition sur la languette", "", ""),
}

pub const TOKS_N: usize = TOKS.len();

pub const fn spec(t: Tok) -> &'static Spec {
    &TOKS[t as usize]
}

/// A token's Corpo default, for what reads it outside a look.
pub const fn def(t: Tok) -> f32 {
    TOKS[t as usize].def[0]
}

/// The one passage from DIP to device pixels.
pub fn px(dip: f32, scale: f32) -> f32 {
    dip * scale
}

impl Spec {
    /// The global factor the value is multiplied by: density for spacing, text size for type, roundness for corners.
    fn factor(&self) -> Option<Tok> {
        let k = self.key;
        match self.scope {
            Scope::Global => None,
            _ if k.starts_with("space.") || k.ends_with(".pad") => Some(Tok::Density),
            _ if k.starts_with("type.") && k.ends_with(".size") => Some(Tok::TypeScale),
            _ if k.contains(".cut") => Some(Tok::Roundness),
            _ => None,
        }
    }

    /// Brought into the range; a variant is a whole index.
    pub fn clamp(&self, v: f32) -> f32 {
        let v = v.clamp(self.min, self.max);
        if matches!(self.unit, Unit::Id(_)) { v.round() } else { v }
    }

    /// A value as look.txt has it: a number, or a variant's name. Out of range is brought in; junk is `None`.
    pub fn parse(&self, s: &str) -> Option<f32> {
        let s = s.trim();
        match self.unit {
            Unit::Id(names) => names.iter().position(|n| *n == s).map(|i| i as f32),
            _ => s.parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| self.clamp(v)),
        }
    }

    pub fn text(&self, v: f32) -> String {
        match self.unit {
            Unit::Id(names) => names[(v as usize).min(names.len() - 1)].into(),
            _ => v.to_string(),
        }
    }

    /// The element a token of that scope belongs to.
    pub fn element(&self) -> Option<Element> {
        (self.scope == Scope::Element).then(|| self.key.split_once('.').and_then(|(e, _)| Element::parse(e))).flatten()
    }
}

/// The token a look.txt key sets, and the element it sets it apart for.
pub fn tok_key(k: &str) -> Option<(Option<Element>, Tok)> {
    let k = k.trim();
    if let Some(i) = TOKS.iter().position(|s| s.key == k) {
        return Some((None, Tok::ALL[i]));
    }
    let (e, rest) = k.split_once('.')?;
    let e = Element::parse(e)?;
    TOKS.iter().position(|s| s.key == rest && s.scope == Scope::Shared).map(|i| (Some(e), Tok::ALL[i]))
}

/// The look.txt key of `t`, set apart for `e`.
pub fn tok_name(e: Option<Element>, t: Tok) -> String {
    match e {
        Some(e) => format!("{}.{}", e.name(), spec(t).key),
        None => spec(t).key.into(),
    }
}

/// A frame at 60 Hz: the tick of what animates on a timer.
pub const FRAME_MS: u32 = 16;

/// The glass strength left unset: the glass blur as it is.
pub const GLASS_STRENGTH: u8 = 50;

/// The glass blur at the default strength, px.
pub const GLASS_BLUR: f32 = 32.0;

/// What the glass strength does to the glass blur: a light frost at 0, where large shapes stay readable, the blur
/// at the default, twice as much at 100, where the milk does the rest.
pub fn frost(strength: u8) -> f32 {
    let t = (strength as f32 - GLASS_STRENGTH as f32) / GLASS_STRENGTH as f32;
    if t < 0.0 { 16f32.powf(t) } else { 1.0 + t }
}

/// The strength whose frost is `f`.
fn unfrost(f: f32) -> u8 {
    let t = if f < 1.0 { f.max(1e-3).log(16.0) } else { f - 1.0 };
    (GLASS_STRENGTH as f32 * (1.0 + t)).round().clamp(0.0, 100.0) as u8
}

/// The most of the surface colour the glass takes on at strength 100.
const MILK: f32 = 0.6;

/// The share of the surface colour laid over the glass, on top of what its text needs: none up to the default, where
/// the blur alone already hides the picture's detail, then growing to `MILK` at 100, so the upper half of the strength
/// still frosts the pane.
pub fn milk(strength: u8) -> f32 {
    MILK * (strength as f32 - GLASS_STRENGTH as f32).max(0.0) / (100.0 - GLASS_STRENGTH as f32)
}

/// How far, as a contrast ratio, a pane over glass may drift from its surface, light then dark: past that a darker
/// picture under a light pane greys it, a lighter one under a dark pane washes it.
pub const PANE_DRIFT: (f32, f32) = (1.1, 1.2);

/// The opacity steps for what draws outside a look.
pub const GLASS: f32 = def(Tok::Glass);
pub const PLATE: f32 = def(Tok::Plate);

/// The light in the middle of Holo's iridescent edge (COLORREF).
pub const HOLO_LIGHT: u32 = rgb(0x7F, 0xF5, 0xFF);

/// Where accent2, the light and accent2 again sit along Holo's iridescent edge, which starts and ends in the accent.
pub const IRIDESCENT: [f32; 3] = [0.3, 0.5, 0.75];

/// The dock's plate, which every surface of its family copies: the fill from top to bottom and the 1-px edge, each a
/// colour (COLORREF) and its opacity.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Plate {
    pub top: (u32, f32),
    pub bottom: (u32, f32),
    pub edge: (u32, f32),
    /// Holo's edge runs from the accent through accent2 and `HOLO_LIGHT` back to the accent.
    pub iridescent: bool,
    /// Corpo's accent mark along the top: where it starts and how long it is, as shares of the width.
    pub mark: Option<(f32, f32)>,
}

impl Look {
    /// The dock's plate in this look, `o` as opaque as the bar is set (1 for a window).
    pub fn plate(&self, o: f32) -> Plate {
        let r = &self.roles;
        let plain = Plate { top: (r.bg, o), bottom: (r.bg, o), edge: (r.line, 1.0), iridescent: false, mark: None };
        let solid = self.get(Tok::Solid);
        let mut p = match self.family {
            Family::Corpo => Plate { top: (r.surface, o), mark: Some((0.3, 0.4)), ..plain },
            Family::Netrunner => Plate { top: (r.bg, 0.6 * o), bottom: (r.bg, 0.6 * o), edge: (r.accent, 0.6), ..plain },
            Family::NeonStreet => Plate { top: (r.bg, 0.55 * o), bottom: (r.bg, 0.85 * o), edge: (r.accent2, 0.25), ..plain },
            Family::Holo => Plate { top: (style::mix(r.surface, r.text, 0.08), o), bottom: (r.surface, o), edge: (r.accent, 0.7), iridescent: true, mark: None },
        };
        // without glass under it, a thin light fill over a dark picture turns grey, where neither ink reads
        if self.light && self.glass.is_none() {
            (p.top.1, p.bottom.1) = (p.top.1.max(solid), p.bottom.1.max(solid));
        }
        p
    }

    /// This look with its text and background swapped, for what is drawn straight on a picture dark under a light
    /// palette or light under a dark one. Dim keeps its contrast with the background.
    pub fn inverted(&self) -> Look {
        let mut r = self.roles;
        let want = contrast(r.dim, r.bg);
        (r.bg, r.text) = (r.text, r.bg);
        (r.surface, r.raised) = (r.bg, style::mix(r.bg, r.text, self.get(Tok::Veil)));
        r.dim = (0..=20).map(|i| style::mix(r.text, r.bg, i as f32 * 0.05)).find(|&c| contrast(c, r.bg) <= want).unwrap_or(r.text);
        Look { roles: r, light: !self.light, on_accent: on_accent(&r), ink: ink(&r), ..*self }
    }

    /// The hover veil's opacity: the user's, lowered in 5 % steps until the text still reads at 4.5:1 on any of
    /// its veiled plates.
    pub fn hover(&self) -> f32 {
        let r = &self.roles;
        let reads = |a: f32| [r.bg, r.surface, r.raised, style::mix(r.bg, r.text, PLATE_DRIFT)].iter().all(|&b| contrast(r.text, style::mix(b, r.text, a)) >= LEGIBLE.0);
        (0..=20).map(|i| self.get(Tok::Hover) * (1.0 - i as f32 * 0.05)).find(|&a| reads(a)).unwrap_or(0.0)
    }

    /// A row under the pointer: a light veil of the text over `under`.
    pub fn hovered(&self, under: u32) -> u32 {
        style::mix(under, self.roles.text, self.hover())
    }

    pub fn get(&self, t: Tok) -> f32 {
        self.vals[t as usize]
    }

    /// `t` in device pixels at `scale`.
    pub fn px(&self, t: Tok, scale: f32) -> f32 {
        px(self.get(t), scale)
    }

    /// A duration at the animation speed.
    pub fn ms(&self, t: Tok) -> f32 {
        self.get(t) / self.speed
    }

    /// Step `n`, 1 to 8, of the spacing scale.
    pub fn space(&self, n: usize) -> f32 {
        self.spaces()[n - 1]
    }

    /// This look's family's value among four, in `Family` order.
    pub fn col<T: Copy>(&self, c: [T; 4]) -> T {
        c[self.family as usize]
    }

    /// The variant `t` names.
    pub fn pick(&self, t: Tok) -> &'static str {
        match spec(t).unit {
            Unit::Id(names) => names[(self.get(t) as usize).min(names.len() - 1)],
            _ => "",
        }
    }

    /// The durations and curves of animation set `set`, on this look's motion steps.
    pub fn timing(&self, set: Family) -> Timing {
        resolve(set, &self.vals).timing
    }

    /// A chosen row over `under`: its fill and the colour of the mark or rim the family draws on it. Holo chooses with a
    /// light veil and a pale rim: accent2 reads as an error on some palettes.
    pub fn chosen(&self, under: u32) -> (u32, u32) {
        let (r, (fill, rim)) = (&self.roles, self.chosen_alpha());
        match self.family {
            Family::Holo => (style::mix(under, r.text, fill), style::mix(under, r.text, rim)),
            _ => (style::mix(under, r.accent, fill), r.accent),
        }
    }

    /// How much of its colour a chosen row's fill and rim lay over what is under them: the text for Holo, the accent
    /// for the others, whose rim is the accent itself.
    pub fn chosen_alpha(&self) -> (f32, f32) {
        self.col([(0.16, 1.0), (0.16, 1.0), (0.22, 1.0), (0.12, 0.35)])
    }

    /// The old seven-colour view of this look, its hover and chosen colours as the family draws them.
    pub fn pal(&self) -> Pal {
        let r = &self.roles;
        Pal { bg: r.bg, line: r.line, hover: self.hovered(r.surface), active: self.chosen(r.surface).0, accent: r.accent, text: r.text, dim: r.dim }
    }
}

/// Keyframes: from each share of a period on, a level.
pub type Keys = &'static [(f32, f32)];

/// The dock's sizes (DIP), durations (ms), opacities and factors, each a step of the shared scales or a formula on
/// them and on the dock's tokens; a value one family alone takes is that family's column.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DockDims {
    /// Neon's halo reach around a tile, its tube's corner, width and blur, and its light.
    pub glow: f32,
    pub tube_cut: f32,
    pub tube_w: f32,
    pub tube_blur: f32,
    pub tube_alpha: f32,
    /// Neon's tube striking while its app starts, over `tube_period`.
    pub tube_keys: Keys,
    pub tube_period: f32,
    /// Netrunner's graduation along its baseline: its step, height and ink.
    pub tick: f32,
    pub tick_h: f32,
    pub tick_alpha: f32,
    /// What fills a tile, Corpo's lacquer being whole.
    pub tile_alpha: f32,
    pub tile_cut: f32,
    /// Holo's pool of light under the app in front: height, share of the tile across and where it starts, its light.
    pub pool_h: f32,
    pub pool_x: f32,
    pub pool_y: f32,
    pub pool_alpha: f32,
    /// Holo's attention sheen: its band, where its colours change and their light, its period.
    pub sheen_band: f32,
    pub sheen_stops: [f32; 2],
    pub sheen_alpha: f32,
    pub sheen_period: f32,
    pub sep_alpha: f32,
    /// A separator's width, how much shorter than a tile it is, its inset.
    pub sep_w: f32,
    pub sep_short: f32,
    pub sep_x: f32,
    /// How a tile let go glides into place and magnification follows the pointer: time constants.
    pub glide_ms: f32,
    pub mag_ms: f32,
    /// Magnification below this from its aim is there.
    pub mag_snap: f32,
    pub magnify: f32,
    /// No magnification past this from the pointer.
    pub reach: f32,
    /// The hover's tilt in degrees, and how far a turned tile leans.
    pub tilt: f32,
    pub lean: f32,
    /// How high a raised tile rises, by the hover's `lift` and `lift2`; the bar `lift2` grows under it, and how far from
    /// the tile its closing brackets start.
    pub rise: f32,
    pub rise2: f32,
    pub hover_bar: f32,
    pub close_from: f32,
    /// Netrunner's brackets close in this many steps.
    pub bracket_steps: f32,
    pub bracket_arm: f32,
    /// Netrunner's reticle inset at full hover, its frame's inset and ink.
    pub reticle: f32,
    pub reticle_frame: f32,
    pub reticle_alpha: f32,
    /// What the dock draws: the glyphs, their line width, Start's mark.
    pub glyph: f32,
    pub glyph_line: f32,
    pub start: f32,
    /// Search's field: the text, the room besides its glyph and label, the glyph's place, the text's, the room at the
    /// end and around the query.
    pub search_text: f32,
    pub pill: f32,
    pub lead_x: f32,
    pub lead_text: f32,
    pub lead_end: f32,
    pub lead_room: f32,
    /// The caret: its gap after the text, half its height, its width; its blink.
    pub caret_gap: f32,
    pub caret_half: f32,
    pub caret_w: f32,
    pub caret_ms: f32,
    /// How far from the bars the pointer still keeps them over an app.
    pub near: f32,
    /// The folders' and Netrunner's process names; a folder's width against a tile, the gap under its icon, its inset.
    pub small_text: f32,
    /// The least a folder's size is set at, px: a spacing step under the family's labels. Past that its tile widens.
    pub label_min: f32,
    pub folder_w: f32,
    pub folder_gap: f32,
    pub folder_inset: f32,
    /// What a folder's icon and size keep clear of the family's frame on each side: Netrunner's bracket arms, the
    /// rounded corners of Neon's tube and Holo's glass.
    pub folder_clear: f32,
    /// Room over a tile for its name, and the name's gap.
    pub tip_room: f32,
    pub tip_gap: f32,
    /// Corpo's mark under the app in front: inset at each end, height. The Line skin's inset.
    pub on_inset: f32,
    pub on_h: f32,
    pub line_inset: f32,
    /// Neon's tube at rest; Holo's veil in front and its edge from rest to hover.
    pub rest_alpha: f32,
    pub front_alpha: f32,
    pub edge_mix: [f32; 2],
    /// The marks of an app's windows: width, height, gap, how many at most.
    pub windows: [f32; 3],
    pub windows_max: usize,
    /// A launch: Corpo's line height, the squares' size, gap, count, beat and how much they hide the icon.
    pub load_h: f32,
    pub square: f32,
    pub square_gap: f32,
    pub squares: usize,
    pub square_ms: f32,
    pub squares_veil: f32,
    /// How much a launch's tube and a call's amber fill their tile.
    pub mark_fill: f32,
    /// Holo's icon coming in, over this long.
    pub materialize_ms: f32,
    /// A progress bar: inset, from the bottom, height, track opacity; busy blocks and how far one runs past.
    pub progress_inset: f32,
    pub progress_y: f32,
    pub progress_h: f32,
    pub progress_alpha: f32,
    pub blocks: f32,
    pub busy_len: f32,
    /// Attention: the blink beat, Netrunner's fast blink and when it stops, its brackets' offset; Neon's buzz; Corpo's
    /// amber line inset, offset and height.
    pub blink_ms: f32,
    pub fast_ms: f32,
    pub fast_until: f32,
    pub alarm_out: f32,
    pub buzz_keys: Keys,
    pub buzz_period: f32,
    pub amber_inset: f32,
    pub amber_y: f32,
    pub amber_h: f32,
    /// The badge: its size against a tile, its offset out of the tile, its corner, Netrunner's arm, Holo's glass, the
    /// overlay's inset.
    pub badge: f32,
    pub badge_out: f32,
    pub badge_cut: f32,
    pub badge_arm: f32,
    pub badge_alpha: f32,
    pub badge_inset: f32,
    /// A press as each variant plays it: how much smaller at its deepest, how far `dip96` pushes it down.
    pub dip: f32,
    pub dip96: f32,
    pub drop: f32,
    pub tighten: f32,
    pub pop: f32,
    pub squash: f32,
    /// A dragged tile's turn (degrees) and size.
    pub drag_turn: f32,
    pub drag_grow: f32,
    /// A wake: the first tile's delay and each tile's strike.
    pub wake_delay: f32,
    pub wake_ms: f32,
    /// An app's picture: line art and its stroke, Windows' icon asked at and drawn at, initials and their tracking.
    pub art_svg: f32,
    pub art_line: f32,
    pub art_icon: f32,
    pub art_bitmap: f32,
    pub art_letters: f32,
    pub art_track: f32,
}

impl Look {
    /// The dock's derived values in this look.
    pub fn dock(&self) -> DockDims {
        let g = |t: Tok| self.get(t);
        let f = self.family as usize;
        let col = |c: [f32; 4]| c[f];
        let sp = self.spaces();
        let s = |n: usize| sp[n - 1];
        DockDims {
            glow: s(4) + s(1),
            tube_cut: s(5),
            tube_w: g(Tok::Rule),
            tube_blur: s(2),
            tube_alpha: 0.8,
            tube_keys: &[(0.0, 0.3), (0.1, 1.0), (0.16, 0.3), (0.3, 1.0), (0.4, 0.5), (0.55, 1.0), (1.0, 1.0)],
            tube_period: 1600.0,
            tick: s(4),
            tick_h: s(2),
            tick_alpha: 0.55,
            tile_alpha: col([1.0, 0.09, 0.35, 0.07]),
            tile_cut: g(Tok::DockTileCut),
            pool_h: s(5),
            pool_x: 0.1,
            pool_y: s(1),
            pool_alpha: 0.7,
            sheen_band: s(6) + s(1),
            sheen_stops: [0.4, 0.6],
            sheen_alpha: 0.6,
            sheen_period: 800.0,
            sep_alpha: 0.2,
            sep_w: 5.0,
            sep_short: s(6),
            sep_x: s(1),
            glide_ms: 55.0,
            mag_ms: 40.0,
            mag_snap: 0.002,
            magnify: g(Tok::DockMagnify),
            reach: 110.0,
            tilt: 24.0,
            lean: 0.8,
            rise: s(5),
            rise2: s(2),
            hover_bar: 3.0,
            close_from: s(5),
            bracket_steps: 3.0,
            bracket_arm: 9.0,
            reticle: 3.0,
            reticle_frame: 1.5,
            reticle_alpha: 0.35,
            glyph: s(6) + s(1),
            glyph_line: 1.7,
            start: s(7),
            search_text: 13.0,
            pill: s(8) + s(1),
            lead_x: 14.0,
            lead_text: 22.0,
            lead_end: 10.0,
            lead_room: s(2),
            caret_gap: s(1),
            caret_half: s(4),
            caret_w: 1.5,
            caret_ms: 530.0,
            near: 32.0,
            small_text: 11.0,
            label_min: g(Tok::TypeLabel) - s(1),
            folder_w: 1.45,
            folder_gap: 3.0,
            folder_inset: s(2),
            folder_clear: col([0.0, 10.0, s(3), s(3)]),
            tip_room: s(2),
            tip_gap: 3.0,
            on_inset: s(4),
            on_h: g(Tok::Rule),
            line_inset: s(5),
            rest_alpha: 0.3,
            front_alpha: 0.3,
            edge_mix: [0.12, 0.55],
            windows: [[3.0, 3.0, 3.0], [6.0, 2.0, 2.0], [8.0, 3.0, 4.0], [4.0, 4.0, 3.0]][f],
            windows_max: 3,
            load_h: s(1),
            square: s(4),
            square_gap: s(1),
            squares: 3,
            square_ms: 300.0,
            squares_veil: 0.8,
            mark_fill: 0.35,
            materialize_ms: 1400.0,
            progress_inset: 5.0,
            progress_y: 2.5,
            progress_h: s(1),
            progress_alpha: g(Tok::Veil),
            blocks: 10.0,
            busy_len: 0.3,
            blink_ms: 300.0,
            fast_ms: 120.0,
            fast_until: 1440.0,
            alarm_out: s(1),
            buzz_keys: &[(0.0, 1.0), (0.1, 0.2), (0.15, 1.0), (0.22, 0.4), (0.3, 1.0)],
            buzz_period: 600.0,
            amber_inset: s(3),
            amber_y: s(2),
            amber_h: s(1),
            badge: 0.42,
            badge_out: 3.0,
            badge_cut: col([4.0, 0.0, CAPSULE, CAPSULE]),
            badge_arm: s(2),
            badge_alpha: 0.16,
            badge_inset: s(1),
            dip: 0.3,
            dip96: 0.04,
            drop: s(4),
            tighten: 0.4,
            pop: 0.3,
            squash: 0.5,
            drag_turn: col([0.0, 0.0, -4.0, 0.0]),
            drag_grow: col([1.0, 1.0, 1.0, 1.08]),
            wake_delay: 100.0,
            wake_ms: 500.0,
            art_svg: 0.52,
            art_line: 1.6,
            art_icon: 48.0,
            art_bitmap: 0.6,
            art_letters: 0.36,
            art_track: 0.06,
        }
    }
}

/// A typeface and the weight asked of it; only weights that exist as files are named, so none is synthesized.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Face {
    pub family: &'static str,
    /// Used when `family` is not installed.
    pub fallback: &'static str,
    pub weight: u16,
}

/// A text size in DIP and its letter spacing in em.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Type {
    pub px: f32,
    pub track: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Scale {
    pub label: Type,
    pub title: Type,
    pub body: Type,
    pub large: Type,
    pub display: Type,
    pub hero: Type,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    /// Top-left and bottom-right corners cut at 45°.
    Chamfer,
    Square,
    Round,
}

/// What a corner belongs to, smallest to largest.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cut {
    Control,
    Tile,
}

/// A rounded control as tall as it is round.
pub const CAPSULE: f32 = f32::INFINITY;
/// Radios and toggles past this read as squashed hexagons.
const CONTROL_CHAMFER_MAX: f32 = 5.0;

/// A blurred copy of a shape behind it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Blur {
    pub y: f32,
    pub radius: f32,
    pub alpha: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Glow {
    pub rest: &'static [Blur],
    pub hover: &'static [Blur],
    /// In the `accent2` role rather than `glow`.
    pub accent2: bool,
}

const NO_GLOW: Glow = Glow { rest: &[], hover: &[], accent2: false };

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Curve {
    /// What comes in or rises.
    Arrive,
    /// Every exit and every fade to nothing.
    Leave,
    /// From one place to another.
    Travel,
    /// A press or an arrival with a slight bounce.
    Settle,
    Linear,
    Steps(u8),
}

/// A CSS `cubic-bezier(x1, y1, x2, y2)` timing curve.
pub type Bezier = [f32; 4];

impl Curve {
    /// The curve's control points; `None` for the linear and stepped ones.
    pub const fn bezier(self) -> Option<Bezier> {
        match self {
            Curve::Arrive => Some([0.2, 0.8, 0.2, 1.0]),
            Curve::Leave => Some([0.4, 0.0, 1.0, 1.0]),
            Curve::Travel => Some([0.7, 0.0, 0.2, 1.0]),
            Curve::Settle => Some([0.34, 1.3, 0.5, 1.0]),
            Curve::Linear | Curve::Steps(_) => None,
        }
    }
}

/// A family's durations, ms, each one of the shared motion steps, and its curves.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Timing {
    pub lift: u32,
    pub sweep: u32,
    pub press: u32,
    pub open: u32,
    pub gone: u32,
    pub ease: Curve,
    pub sweep_ease: Curve,
    pub leave: Curve,
}

/// A family's design tokens resolved, in DIP (ArasakaOS-maquettes\design-system.md, section 4).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tokens {
    pub head: Face,
    pub body: Face,
    pub figures: Face,
    pub hero: Face,
    pub scale: Scale,
    pub shape: Shape,
    /// Control, tile: the cut or radius.
    pub cuts: [f32; 2],
    pub hair: f32,
    pub rule: f32,
    /// The arm of a corner bracket.
    pub arm: f32,
    /// The corner of the dock's plate and of the status bar, which the family's windows take too.
    pub bar: f32,
    pub glow: Glow,
    pub timing: Timing,
}

impl Tokens {
    /// The corner of a `cut` shape `h` DIP tall.
    pub fn corner(&self, cut: Cut, h: f32) -> f32 {
        let k = self.cuts[cut as usize];
        let k = if cut == Cut::Control && self.shape == Shape::Chamfer { k.min(CONTROL_CHAMFER_MAX) } else { k };
        k.min(h / 2.0)
    }
    /// Line widths in device pixels: whole, never under one.
    pub fn hair(&self, scale: f32) -> f32 {
        snap(self.hair, scale)
    }
    pub fn rule(&self, scale: f32) -> f32 {
        snap(self.rule, scale)
    }
    /// A halo does not show on a light palette: Neon draws a solid tube there instead.
    pub fn glow(&self, light: bool) -> Glow {
        if light && !self.glow.accent2 { NO_GLOW } else { self.glow }
    }
}

fn snap(w: f32, scale: f32) -> f32 {
    (w * scale).round().max(1.0)
}

const fn face(family: &'static str, fallback: &'static str, weight: u16) -> Face {
    Face { family, fallback, weight }
}

/// What a family draws with besides the token table: its faces, the letter spacing of its six type steps, its corners'
/// shape, its halo, the motion steps its lift, sweep, press, open and gone take, and its curves.
struct Base {
    head: Face,
    body: Face,
    figures: Face,
    hero: Face,
    track: [f32; 6],
    shape: Shape,
    glow: Glow,
    steps: [Tok; 5],
    ease: Curve,
    sweep_ease: Curve,
    leave: Curve,
}

/// In `Family` order.
static BASES: [Base; 4] = [
    Base {
        head: face("Chakra Petch", "Segoe UI", 500),
        body: face("Segoe UI Variable Text", "Segoe UI", 400),
        figures: face("Chakra Petch", "Segoe UI", 400),
        hero: face("Chakra Petch", "Segoe UI", 400),
        track: [0.24, 0.30, 0.0, 0.0, 0.0, 0.0],
        shape: Shape::Chamfer,
        glow: NO_GLOW,
        steps: [Tok::Lift, Tok::Sweep, Tok::Press, Tok::Deploy, Tok::Gone],
        ease: Curve::Arrive,
        sweep_ease: Curve::Arrive,
        leave: Curve::Leave,
    },
    Base {
        head: face("Cascadia Mono", "JetBrains Mono", 500),
        body: face("Cascadia Mono", "JetBrains Mono", 400),
        figures: face("Cascadia Mono", "JetBrains Mono", 400),
        hero: face("Cascadia Mono", "JetBrains Mono", 400),
        track: [0.16, 0.20, 0.0, 0.0, 0.0, 0.0],
        shape: Shape::Square,
        glow: NO_GLOW,
        steps: [Tok::Gone, Tok::Lift, Tok::Gone, Tok::Sweep, Tok::Gone],
        ease: Curve::Steps(3),
        sweep_ease: Curve::Linear,
        leave: Curve::Leave,
    },
    Base {
        head: face("Barlow Condensed", "Segoe UI", 600),
        body: face("Barlow", "Segoe UI", 500),
        figures: face("Barlow Condensed", "Segoe UI", 600),
        hero: face("Barlow Condensed", "Segoe UI", 600),
        track: [0.12, 0.08, 0.0, 0.0, 0.0, 0.0],
        shape: Shape::Round,
        glow: Glow {
            rest: &[Blur { y: 0.0, radius: 6.0, alpha: 0.35 }, Blur { y: 0.0, radius: 18.0, alpha: 0.17 }],
            hover: &[Blur { y: 0.0, radius: 6.0, alpha: 0.70 }, Blur { y: 0.0, radius: 18.0, alpha: 0.34 }],
            accent2: false,
        },
        steps: [Tok::Lift, Tok::Sweep, Tok::Lift, Tok::Deploy, Tok::Gone],
        ease: Curve::Arrive,
        sweep_ease: Curve::Arrive,
        leave: Curve::Leave,
    },
    Base {
        head: face("Exo 2", "Segoe UI", 300),
        body: face("Segoe UI Variable Display", "Segoe UI", 400),
        figures: face("Exo 2", "Segoe UI", 200),
        hero: face("Exo 2", "Segoe UI", 200),
        track: [0.20, 0.18, 0.0, 0.0, 0.0, 0.0],
        shape: Shape::Round,
        glow: Glow { rest: &[], hover: &[Blur { y: 0.0, radius: 12.0, alpha: 0.25 }], accent2: true },
        steps: [Tok::Lift, Tok::Sweep, Tok::Lift, Tok::Deploy, Tok::Gone],
        ease: Curve::Settle,
        sweep_ease: Curve::Arrive,
        leave: Curve::Leave,
    },
];

/// Family `f`'s tokens from the resolved values `v`. A round corner at the top of its range is a capsule.
fn resolve(f: Family, v: &[f32; TOKS_N]) -> Tokens {
    let b = &BASES[f as usize];
    let g = |t: Tok| v[t as usize];
    let ty = |t: Tok, i: usize| Type { px: g(t), track: b.track[i] };
    let cut = |t: Tok| if b.shape == Shape::Round && g(t) >= spec(t).max { CAPSULE } else { g(t) };
    let ms = |i: usize| g(b.steps[i]).round() as u32;
    Tokens {
        head: b.head,
        body: b.body,
        figures: b.figures,
        hero: b.hero,
        scale: Scale { label: ty(Tok::TypeLabel, 0), title: ty(Tok::TypeTitle, 1), body: ty(Tok::TypeBody, 2), large: ty(Tok::TypeLarge, 3), display: ty(Tok::TypeDisplay, 4), hero: ty(Tok::TypeHero, 5) },
        shape: b.shape,
        cuts: [cut(Tok::CutControl), cut(Tok::CutTile)],
        hair: g(Tok::Hair),
        rule: g(Tok::Rule),
        arm: g(Tok::Arm),
        bar: g(Tok::CutBar),
        glow: b.glow,
        timing: Timing { lift: ms(0), sweep: ms(1), press: ms(2), open: ms(3), gone: ms(4), ease: b.ease, sweep_ease: b.sweep_ease, leave: b.leave },
    }
}

/// Family `f`'s defaults, with nothing the user set.
fn defaults(f: Family) -> [f32; TOKS_N] {
    std::array::from_fn(|i| TOKS[i].def[f as usize])
}

/// Family `f`'s tokens as the table has them.
pub fn tokens(f: Family) -> Tokens {
    resolve(f, &defaults(f))
}

/// How each of WinRust's styles maps: family, palette, and the roles its look needs on top. The migration then
/// writes whatever else differs from the old colours, so the screen does not change.
type Migration = (Style, Family, &'static str, &'static [(usize, u32)]);

const MIGRATION: [Migration; 14] = [
    (Style::Normal, Family::Corpo, "arasaka", &[]),
    (Style::Terminal, Family::Netrunner, "arasaka", &[(7, 0xF2C6CB)]),
    (Style::Dock, Family::Holo, "maelstrom", &[]),
    (Style::Tiling, Family::Corpo, "kangtao", &[]),
    (Style::Road, Family::Corpo, "trauma", &[(1, 0xFFFFFF), (2, 0xFFFFFF)]),
    (Style::Ruby, Family::Corpo, "arasaka", &[(1, 0x2E0A10), (2, 0x3C0C15)]),
    (Style::Win98, Family::Netrunner, "maelstrom", &[(6, 0xF2F2F2), (7, 0x8A8A8A)]),
    (Style::Win7, Family::NeonStreet, "voodoo", &[]),
    (Style::Win7Dark, Family::Corpo, "arasaka", &[]),
    (Style::Win11Light, Family::Corpo, "trauma", &[]),
    (Style::Win11Dark, Family::Corpo, "arasaka", &[]),
    (Style::Mac, Family::Holo, "maelstrom", &[]),
    (Style::Sakura, Family::Corpo, "trauma", &[]),
    (Style::Lagoon, Family::Holo, "maelstrom", &[]),
];

/// The setup that shows what a WinRust style and colors.txt showed. Without colors.txt the palette's own colours
/// stay, so that picking another palette changes them.
pub fn migrate(old: Style, colors: [u32; 7]) -> Setup {
    let (_, family, id, extra) = MIGRATION.iter().find(|m| m.0 == old).unwrap();
    let mut s = Setup { family: *family, palette: palette_index(id).unwrap(), ..Setup::default() };
    for &(i, c) in *extra {
        s.roles[i] = Some(hex(c));
    }
    if colors.iter().any(|c| *c != u32::MAX) {
        for (i, c) in differing(old, colors, &s) {
            s.roles[i] = Some(c);
        }
    }
    s
}

/// The roles where `s` shows other colours than `old` with `colors` on top, with the old colour.
fn differing(old: Style, colors: [u32; 7], s: &Setup) -> Vec<(usize, u32)> {
    let was = style::custom_pal(&PALS[style::ALL.iter().position(|&v| v == old).unwrap()], colors);
    let now = s.global_roles();
    [(0, was.bg, now.bg), (3, was.line, now.line), (4, was.text, now.text), (5, was.dim, now.dim), (6, was.accent, now.accent)]
        .into_iter()
        .filter(|(_, want, have)| want != have)
        .map(|(i, want, _)| (i, want))
        .collect()
}

/// Drops the roles an earlier migration without colors.txt (`bak` holds none) froze from `old`'s own colours, which
/// kept every palette from showing: only when all of them are still there as frozen.
fn unfreeze(s: &mut Setup, old: Style, bak: [u32; 7]) {
    if bak.iter().any(|c| *c != u32::MAX) {
        return;
    }
    let frozen = differing(old, bak, &migrate(old, bak));
    if !frozen.is_empty() && frozen.iter().all(|&(i, c)| s.roles[i] == Some(c)) {
        frozen.iter().for_each(|f| s.roles[f.0] = None);
    }
}

/// The WinRust style closest to `s`, for programs that still read style.txt.
fn nearest(s: &Setup) -> Style {
    match s.family {
        _ if PALETTES[s.palette].light => Style::Road,
        Family::Netrunner => Style::Terminal,
        Family::Holo => Style::Dock,
        Family::Corpo if PALETTES[s.palette].id == "kangtao" => Style::Tiling,
        Family::Corpo | Family::NeonStreet => Style::Normal,
    }
}

fn file() -> Option<std::path::PathBuf> {
    style::data_file("look.txt")
}

fn old_style() -> Style {
    Style::parse(&style::read_file("style.txt").unwrap_or_default())
}

/// look.txt, and whether it was read; made from style.txt, colors.txt, side.txt and theme.json the first time, after
/// which colors.txt is kept as colors.txt.bak. A look.txt that is there but cannot be read gives the old files' look
/// and `false`.
fn load() -> (Setup, bool) {
    if let Ok(s) = std::env::var("WINRUST_STYLE") {
        return (migrate(Style::parse(&s), [u32::MAX; 7]), true);
    }
    let (s, read) = load_file();
    (followed(s, style::shown_look()), read)
}

/// "Follow Windows" shows its template's look, a program with its own style that one; the bars stay where look.txt puts them.
fn followed(file: Setup, template: Option<Setup>) -> Setup {
    match template {
        Some(t) => Setup { layout: file.layout, ..t },
        None => file,
    }
}

fn load_file() -> (Setup, bool) {
    let Some(f) = file() else { return (Setup::default(), true) };
    match std::fs::read_to_string(&f) {
        Ok(t) => {
            let mut s = Setup::parse(&t);
            if s.roles.iter().any(Option::is_some) {
                unfreeze(&mut s, old_style(), style::read_colors("colors.txt.bak"));
            }
            if s.version < VERSION {
                if s.version < 1 {
                    let lift = style_lift(&s);
                    take_bars(&mut s, &theme_json(), old_file, lift);
                }
                take_screens(&mut s, old_file);
                s.version = VERSION;
                let _ = write(&s);
            }
            (s, true)
        }
        Err(e) => {
            let mut s = migrate(old_style(), style::read_colors("colors.txt"));
            let json = theme_json();
            take_older(&mut s, &json, style::read_file("side.txt").as_deref());
            let lift = style_lift(&s);
            take_bars(&mut s, &json, old_file, lift);
            take_screens(&mut s, old_file);
            s.version = VERSION;
            if e.kind() != std::io::ErrorKind::NotFound {
                return (s, false);
            }
            match create(&f, &s.text('\n')) {
                Ok(()) => {
                    if let Some(c) = style::data_file("colors.txt") {
                        let _ = std::fs::rename(&c, c.with_extension("txt.bak"));
                    }
                    (s, true)
                }
                // another program migrated first, maybe before colors.txt moved away: its file is the right one
                Err(_) => std::fs::read_to_string(&f).map_or((s, false), |t| (Setup::parse(&t), true)),
            }
        }
    }
}

/// Writes `text` to `f` whole, only if `f` does not exist yet.
fn create(f: &std::path::Path, text: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(f.parent().unwrap())?;
    let mut tmp = f.as_os_str().to_owned();
    tmp.push(format!(".{}.new", std::process::id()));
    std::fs::write(&tmp, text)?;
    let made = std::fs::hard_link(&tmp, f);
    let _ = std::fs::remove_file(&tmp);
    made
}

/// Writes look.txt; what it holds has been through the migration, which the file says.
fn write(s: &Setup) -> std::io::Result<()> {
    let f = file().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "ProgramData is not set"))?;
    std::fs::create_dir_all(f.parent().unwrap())?;
    crate::arasaka::write_whole(&f, &Setup { version: VERSION, ..s.clone() }.text('\n'))
}

/// Writes look.txt and tells every WinRust window to read it again. style.txt follows a new family or palette.
/// Refused while look.txt cannot be read: the keys this process does not know of would be lost.
pub fn save(s: &Setup) -> std::io::Result<()> {
    if !state(|st| st.read) {
        return Err(std::io::Error::other("look.txt could not be read, so it is not written over"));
    }
    let shown = setup();
    if (Setup { layout: s.layout, ..(*shown).clone() }) == *s && style::following_look().is_some() {
        // moving the bars while following Windows: they move on the user's own look, the template stays shown
        let file = Setup { layout: s.layout, ..load_file().0 };
        return style::batch(|| write(&file));
    }
    // a look of one's own ends "follow Windows"
    style::stop_following();
    let was = nearest(&shown);
    style::batch(|| {
        write(s)?;
        if nearest(s) != was { style::set_style(nearest(s)) } else { Ok(()) }
    })
}

/// Sets one key of look.txt (`None`: inherited again) and tells the other windows.
pub fn set(key: &str, v: Option<&str>) -> std::io::Result<()> {
    let mut s = (*setup()).clone();
    if !s.apply(key, v) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("look.txt: {key}={}", v.unwrap_or(""))));
    }
    save(&s)
}

/// Drops everything `e` set apart: it follows the global look again.
pub fn reset_element(e: Element) -> std::io::Result<()> {
    let mut s = (*setup()).clone();
    s.elements[e as usize] = Override::default();
    save(&s)
}

/// What side.txt and theme.json held before look.txt: the layout and the dock's reveal delay.
fn take_older(s: &mut Setup, json: &str, side: Option<&str>) {
    use crate::arasaka::{section, value};
    let l = &mut s.layout;
    l.bar = side.map_or(l.bar, Side::parse);
    for (k, old) in LAYOUT {
        if let Some(v) = old.and_then(|o| value(section(json, "widgets"), o)) {
            l.set(k, v.trim_matches('"'));
        }
    }
    if let Some(ms) = value(section(json, "bar"), "revealDelayMs").and_then(parse_ms) {
        s.anim.reveal_delay_ms = ms;
    }
}

fn theme_json() -> String {
    std::fs::read_to_string(crate::arasaka::dir().join("theme.json")).unwrap_or_default()
}

/// An older settings file by name: `topbar-*` in %APPDATA%, the others in ProgramData\WinRust.
fn old_file(name: &str) -> Option<String> {
    let f = if name.starts_with("topbar-") { crate::env_dir("APPDATA").map(|d| d.join(format!("{name}.txt"))) } else { style::data_file(&format!("{name}.txt")) };
    style::read(f)
}

/// The old style's distance factor, when a style.txt set one: a look.txt alone keeps the family's own distances.
fn style_lift(s: &Setup) -> f32 {
    if old_file("style").is_some() { old_lift(nearest(s)) } else { 1.0 }
}

/// How far the old styles set their bars from the screen's edges, against theme.json's distance.
fn old_lift(old: Style) -> f32 {
    match old {
        Style::Dock => 2.6,
        Style::Tiling => 0.0,
        _ => 1.0,
    }
}

/// What the bars' settings files held before look.txt: theme.json's sizes under the size classes, the distances,
/// skins and places chosen, the gap between the bars, the icons' and the text's size. A key already set stays, and a
/// value equal to the family's default is not written.
fn take_bars(s: &mut Setup, json: &str, read: impl Fn(&str) -> Option<String>, lift: f32) {
    use crate::arasaka::{section, value};
    const CLASSES: [f32; 4] = [0.85, 1.0, 1.2, 0.7];
    const DISTANCES: [f32; 5] = [1.0, 0.0, 0.5, 2.0, 4.0];
    const GAPS: [f32; 5] = [1.0, 0.5, 1.5, 2.0, 3.0];
    let num = |n: &str| read(n).and_then(|v| v.trim().parse::<f32>().ok());
    let index = |n: &str, len: usize| num(n).map(|v| v as usize).filter(|v| *v < len);
    let held = |k: &str| value(section(json, "bar"), k).and_then(|v| v.trim().parse::<f32>().ok());
    let bar = |k: &str, d: Tok| held(k).unwrap_or(def(d));
    let (icon, pad, base) = (bar("iconPx", Tok::DockTile), bar("paddingPx", Tok::DockPad), bar("liftPx", Tok::DockLift) * lift);
    let dock = CLASSES[index("bar-size", 4).unwrap_or(1)];
    let tray = index("tray-size", 4).map_or(dock, |c| CLASSES[c]);
    let away = |n: &str| base * DISTANCES[index(n, 5).unwrap_or(0)];
    let any = |files: &[&str], keys: &[&str]| files.iter().any(|n| read(n).is_some()) || keys.iter().any(|k| held(k).is_some());
    // the old style set the distances too
    let far = |n: &str| any(&[n], &["liftPx"]) || lift != 1.0;
    // what no old file held is left to the family's own default
    let mut vals = vec![
        (Tok::DockTile, icon * dock, any(&["bar-size"], &["iconPx"])),
        (Tok::DockPad, pad * dock, any(&["bar-size"], &["paddingPx"])),
        (Tok::DockLift, away("dock-lift"), far("dock-lift")),
        (Tok::DockSide, away("dock-side"), far("dock-side")),
        (Tok::BarHeight, (icon + 2.0 * pad) * tray, any(&["bar-size", "tray-size"], &["iconPx", "paddingPx"])),
        (Tok::BarLift, away("tray-lift"), far("tray-lift")),
        (Tok::BarSide, away("tray-side"), far("tray-side")),
        (Tok::BarsGap, def(Tok::BarsGap) * GAPS[index("bars-gap", 5).unwrap_or(0)], any(&["bars-gap"], &[])),
        // the dock's place followed WinRust's left alignment until chosen apart
        (Tok::DockPlace, index("dock-place", 3).unwrap_or(usize::from(num("align-left") == Some(1.0))) as f32, any(&["dock-place", "align-left"], &[])),
    ];
    for (t, n, len) in [(Tok::DockSkin, "dock-look", 4), (Tok::BarSkin, "tray-look", 4), (Tok::BarPlace, "tray-place", 2), (Tok::BarsOrder, "bars-order", 2)] {
        vals.push((t, index(n, len).unwrap_or(0) as f32, any(&[n], &[])));
    }
    if let Some(v) = num("icon-size").filter(|v| (50.0..=100.0).contains(v)) {
        vals.push((Tok::DockIcon, v / 60.0, true));
    }
    if let Some(p) = num("topbar-font-percent").filter(|p| *p > 0.0) {
        vals.push((Tok::TypeScale, p / 100.0, true));
    }
    for (t, v, _) in vals.into_iter().filter(|v| v.2) {
        let family = spec(t).element().and_then(|e| s.elements[e as usize].family).unwrap_or(s.family);
        if (v - spec(t).def[family as usize]).abs() > 1e-3 {
            s.toks.entry((ELEMENTS, t)).or_insert(spec(t).clamp(v));
        }
    }
}

/// The bar's own "primary screen only", which took the bars off the other screens: the layout says it now.
fn take_screens(s: &mut Setup, read: impl Fn(&str) -> Option<String>) {
    if read("topbar-primary-only").is_some() {
        (s.layout.second_bar, s.layout.dock_every_screen) = (SecondBar::Off, false);
    }
}

struct State {
    generation: u32,
    /// look.txt was read; else the reading is tried again on the next reload, or a second later.
    read: bool,
    tried_ms: u64,
    setup: Arc<Setup>,
    looks: [Look; ELEMENTS],
    global: Look,
    pal: &'static Pal,
}

/// The setup and its resolved looks, read again after `style::reload()`. A look.txt that cannot be read keeps the
/// look already shown.
fn state<T>(f: impl FnOnce(&State) -> T) -> T {
    static STATE: Mutex<Option<State>> = Mutex::new(None);
    let mut st = STATE.lock().unwrap();
    let generation = style::generation();
    let now = crate::now_ms();
    if st.as_ref().is_none_or(|s| s.generation != generation || !s.read && now.saturating_sub(s.tried_ms) >= 1000) {
        let (s, read) = load();
        match st.as_mut() {
            Some(old) if !read => (old.generation, old.read, old.tried_ms) = (generation, false, now),
            Some(old) if *old.setup == s => (old.generation, old.read) = (generation, true),
            _ => {
                let (global, looks) = (s.look(None), std::array::from_fn(|i| s.look(Some(Element::ALL[i]))));
                *st = Some(State { generation, read, tried_ms: now, pal: intern(looks[Element::Apps as usize].pal()), looks, global, setup: Arc::new(s) });
            }
        }
    }
    f(st.as_ref().unwrap())
}

/// One copy per distinct palette for the life of the process: `style::pal()` hands out `&'static Pal`.
fn intern(p: Pal) -> &'static Pal {
    static SEEN: Mutex<Vec<&'static Pal>> = Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap();
    if let Some(&old) = seen.iter().find(|&&old| *old == p) {
        return old;
    }
    let new: &'static Pal = Box::leak(Box::new(p));
    seen.push(new);
    new
}

/// Windows' "Show animations": 2 until read.
static WINDOWS_ANIMATIONS: AtomicU8 = AtomicU8::new(2);

/// Reads Windows' "Show animations" again; call it on WM_SETTINGCHANGE with SPI_SETCLIENTAREAANIMATION.
pub fn windows_animations_changed() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
    let mut on = 1i32;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut on as *mut i32 as _, 0) };
    WINDOWS_ANIMATIONS.store(u8::from(on != 0), Relaxed);
}

pub fn windows_animations() -> bool {
    if WINDOWS_ANIMATIONS.load(Relaxed) == 2 {
        windows_animations_changed();
    }
    WINDOWS_ANIMATIONS.load(Relaxed) == 1
}

/// Whether the other programs' captions are in glass: as the frame is unless set.
pub fn window_glass() -> bool {
    setup().windows.glass.unwrap_or(of(Element::Frame).glass.is_some())
}

pub fn setup() -> Arc<Setup> {
    state(|s| s.setup.clone())
}

pub fn of(e: Element) -> Look {
    state(|s| s.looks[e as usize])
}

/// The shared tokens desktop widget `e` reads, what its own fine-tuning offers: the scales its drawing was seen to
/// follow (reads.txt, written by tools/render-bench), its family's motion steps and those of the animations it plays.
pub fn reads(e: Element) -> Vec<Tok> {
    let seen = include_str!("theme/reads.txt").lines().find_map(|l| l.strip_prefix(e.name())?.strip_prefix('\t')).unwrap_or("");
    let family = BASES[of(e).family as usize].steps;
    let played = Slot::ALL.iter().filter(|s| s.element() == e).filter_map(|s| s.step());
    let mut v: Vec<Tok> = seen.split(' ').filter_map(|k| TOKS.iter().position(|s| s.key == k).map(|i| Tok::ALL[i])).chain(family).chain(played).collect();
    v.sort();
    v.dedup();
    v
}

/// The look of whatever has no element of its own.
pub fn global() -> Look {
    state(|s| s.global)
}

/// The apps' colours as WinRust's seven: the WinRust programs are the `apps` element.
pub(crate) fn apps_pal() -> &'static Pal {
    state(|s| s.pal)
}

pub fn layout() -> Layout {
    state(|s| s.setup.layout)
}

/// A layout key by its old theme.json name (`clockAt`, `gap`...), as the layout resolves it.
pub fn widget_value(old: &str) -> Option<String> {
    LAYOUT.iter().find(|e| e.1 == Some(old)).map(|e| layout().text(e.0))
}

/// How `slot` plays on `e` now; with Windows' animations off, only what leaves the screen still moves, as a fade.
pub fn motion(e: Element, slot: Slot) -> Option<Motion> {
    let (m, follow) = state(|s| (s.setup.motion(e, slot), s.setup.anim.follow_windows));
    if follow && !windows_animations() {
        return m.filter(|_| slot.leaves()).map(|m| Motion { fade_only: true, ..m });
    }
    m
}

fn key(v: impl Hash) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

/// The bits of the token values whose unit is or is not an opacity.
fn tok_bits(l: &Look, alpha: bool) -> Vec<u32> {
    TOKS.iter().zip(l.vals).filter(|(s, _)| (s.unit == Unit::Alpha) == alpha).map(|(_, v)| v.to_bits()).collect()
}

/// Changes when `e` only needs new brushes and a repaint, or its animations changed: what it builds keeps the motions
/// it was built with.
pub fn paint_key(e: Element) -> u64 {
    let l = of(e);
    key((l.roles, l.light, l.glass, tok_bits(&l, true), anim_key(&setup().anim, e)))
}

/// `a`'s picks for the slots `e` plays, with what every slot follows.
fn anim_key(a: &Animations, e: Element) -> u64 {
    let picks: Vec<_> = Slot::ALL.iter().filter(|s| s.element() == e).map(|&s| a.slots[s as usize]).map(|p| (p.off, p.variant, p.dur.map(f32::to_bits))).collect();
    key((a.set.map(|f| f as u8), a.speed.to_bits(), a.follow_windows, picks))
}

/// Changes when `e` has to be built again: its shapes, type, surfaces and where things sit.
pub fn shape_key(e: Element) -> u64 {
    let l = of(e);
    key((l.family, l.glass.is_some(), layout().key(), tok_bits(&l, false)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn following_windows_shows_the_template_with_the_files_bars() {
        let mut file = migrate(Style::Normal, [u32::MAX; 7]);
        file.layout.bar = Side::Top;
        let template = migrate(Style::Road, [u32::MAX; 7]);
        let shown = followed(file.clone(), Some(template.clone()));
        assert_eq!(shown.layout.bar, Side::Top);
        assert_eq!(Setup { layout: template.layout, ..shown }, template);
        assert_eq!(followed(file.clone(), None), file);
    }

    #[test]
    fn every_animation_pick_changes_the_paint_key() {
        let base = Animations::default();
        for (i, &slot) in Slot::ALL.iter().enumerate() {
            let was = anim_key(&base, slot.element());
            let picks = slot.variants().iter().map(|&v| SlotPick { variant: Some(v), ..SlotPick::default() })
                .chain([SlotPick { off: true, ..SlotPick::default() }, SlotPick { dur: Some(2.0), ..SlotPick::default() }]);
            for p in picks {
                let mut a = base.clone();
                a.slots[i] = p;
                assert_ne!(anim_key(&a, slot.element()), was, "{slot:?} {p:?}");
            }
        }
    }

    #[test]
    fn element_overrides_win_over_the_global_look() {
        let mut s = Setup::parse("family=netrunner\npalette=nightcity\nrole.accent=112233\ndock.family=holo\ndock.accent2=445566\nmenus.palette=trauma\nmenus.accent=778899\n");
        let g = s.look(None);
        assert_eq!((g.family, g.roles.accent, g.roles.bg, g.glass), (Family::Netrunner, hex(0x112233), PALETTES[palette_index("nightcity").unwrap()].roles.bg, None));
        assert_eq!(g.tokens.shape, Shape::Square);
        let dock = s.look(Some(Element::Dock));
        assert_eq!((dock.family, dock.roles.accent, dock.roles.accent2), (Family::Holo, hex(0x112233), hex(0x445566)));
        assert_eq!(dock.glass, Some(GLASS_STRENGTH), "Holo is glass by default");
        let menus = s.look(Some(Element::Menus));
        assert_eq!((menus.family, menus.roles.accent, menus.roles.bg, menus.light), (Family::Netrunner, hex(0x778899), PALETTES[palette_index("trauma").unwrap()].roles.bg, true));
        assert_eq!(menus.roles.text, PALETTES[palette_index("trauma").unwrap()].roles.text, "its own palette drops the global colours");
        assert!(s.apply("glass", Some("on")) && s.apply("dock.glass", Some("off")) && s.apply("glass.strength", Some("40")));
        assert_eq!((s.look(None).glass, s.look(Some(Element::Dock)).glass, s.look(Some(Element::Menus)).glass), (Some(40), None, Some(40)));
        let (corpo, holo) = (Setup::default().look(None), Setup::parse("family=holo").look(None));
        let r = corpo.roles;
        assert_eq!((corpo.pal().hover, corpo.pal().active), (style::mix(r.surface, r.text, 0.06), style::mix(r.surface, r.accent, 0.16)));
        assert_eq!(holo.pal().active, style::mix(r.surface, r.text, 0.12), "Holo chooses with a light veil, not accent2");
    }

    #[test]
    fn animations_come_from_the_family_set_unless_picked() {
        let mut s = Setup::parse("dock.family=neon\nanim.speed=2\nanim.menuOpen=holo:wipe:0.5\nanim.dockHover=off\nanim.osd=:nope:\n");
        assert_eq!(s.motion(Element::Dock, Slot::DockPress), Some(Motion { set: Family::NeonStreet, variant: "pop", dur: 0.5, fade_only: false }));
        assert_eq!(s.motion(Element::Menus, Slot::MenuOpen), Some(Motion { set: Family::Corpo, variant: "wipe", dur: 0.25, fade_only: false }), "the menus' family sets the tempo");
        assert_eq!(s.motion(Element::Dock, Slot::DockHover), None);
        assert_eq!(s.motion(Element::Osd, Slot::Osd).unwrap().variant, "riseFill", "an unknown variant plays the set's own");
        assert!(s.apply("anim.set", Some("holo")));
        assert_eq!(s.motion(Element::Dock, Slot::Wake).unwrap().variant, "depth");
        assert!(!s.apply("anim.set", Some("militech")) && !s.apply("anim.speed", Some("9")) && !s.apply("anim.open", Some("holo")) && !s.apply("nope", Some("1")));
        assert_eq!(s.motion(Element::Clock, Slot::MenuOpen).unwrap().variant, "wipe");
        // a slot taken from another family's set keeps playing what that set played, as a variant of its own
        let old = Setup::parse("anim.boot=holo::2\nanim.wake=netrunner:ramp:\nanim.idle=neon:\n");
        assert_eq!(old.text('\n'), "anim.boot=:materialize:2\nanim.wake=:ramp:\nanim.idle=:blackout:\n");
        // the idles dropped play the family's own, the speed kept
        for gone in ["curtain", "breath", "sign", "drift"] {
            let s = Setup::parse(&format!("family=holo\nanim.idle=:{gone}:2\n"));
            assert_eq!(s.motion(Element::Clock, Slot::Idle).unwrap().variant, "dissolve", "{gone}");
            assert_eq!(s.text('\n'), "family=holo\nanim.idle=::2\n", "{gone}");
        }
        let both = Setup::parse("anim.wake=600\nanim.wake=:scan:\n");
        assert_eq!((both.anim.wake_ms, both.anim.slots[Slot::Wake as usize].variant), (600, Some("scan")), "the wake's duration and its animation apart");
        assert_eq!(both.text('\n'), "anim.wake-ms=600\nanim.wake=:scan:\n");
        assert_eq!(Setup::parse("anim.dockLaunch=:nothing:\n").text('\n'), "anim.dockLaunch=off\n", "no mark is off");
        for (slot, was) in [("menuClose", "instant"), ("altOpen", "direct"), ("altMove", "direct"), ("altClose", "direct")] {
            assert_eq!(Setup::parse(&format!("anim.{slot}=:{was}:\n")).text('\n'), format!("anim.{slot}=off\n"), "{slot}: at once is off");
        }
        assert_eq!(old.motion(Element::Clock, Slot::Boot), Some(Motion { set: Family::Corpo, variant: "materialize", dur: 2.0, fade_only: false }));
        let d = Animations::default();
        assert_eq!((d.wake_ms, d.reveal_delay_ms, d.reveal_ms), (1100, 1200, 320));
        assert_eq!(Slot::ALL.len(), 26);
        for slot in Slot::ALL {
            for f in Family::ALL {
                assert!(slot.variants().contains(&slot.default_for(*f)), "{slot:?} {f:?}");
            }
        }
    }

    #[test]
    fn the_glass_blur_goes_into_the_strength() {
        let strength = |t: &str| Setup::parse(t).glass_strength;
        assert_eq!((strength("glass.blur=32\n"), strength("glass.blur=64\n"), strength("glass.blur=8\n")), (Some(50), Some(100), Some(25)));
        assert_eq!(strength("glass.strength=100\nglass.blur=16\n"), Some(50), "both multiplied the blur");
        assert_eq!(strength("glass.blur=16\nglass.strength=100\n"), Some(50), "in either order");
        assert_eq!(Setup::parse("glass.blur=48\n").text('\n'), "glass.strength=75\n");
        assert!(!Setup::default().apply("glass.blur", Some("x")));
        assert_eq!(Setup::parse("shape.cut.popup=3\nshape.cut.hero=9\nstroke.mark=2\nspace.8=40\n"), Setup::default(), "settings nothing read are dropped");
    }

    #[test]
    fn a_setup_round_trips_through_its_text() {
        let mut s = Setup::default();
        for (k, v) in [
            ("family", "holo"), ("palette", "voodoo"), ("role.dim", "808080"), ("glass", "on"), ("glass.strength", "35"),
            ("alt-tab.family", "neon"), ("frame.palette", "kiroshi"), ("osd.accent", "FF0000"), ("status-bar.glass", "off"),
            ("layout.bar", "left"), ("layout.second-bar", "compact"), ("layout.dock-every-screen", "on"), ("layout.clock", "top-right"),
            ("layout.rail", "right"), ("layout.gap", "1.5"), ("anim.set", "neon"), ("anim.wake", "600"),
            ("anim.reveal", "500"), ("anim.windows", "off"), ("anim.boot", "off"), ("anim.hoverSweep", ":glow:"), ("anim.menuClose", "corpo::1.25"),
        ] {
            assert!(s.apply(k, Some(v)), "{k}={v}");
        }
        for sep in ['\n', ';'] {
            assert_eq!(Setup::parse(&s.text(sep)), s);
        }
        assert_eq!(Setup::default().text('\n'), "");
        assert!(s.apply("layout.bar", None) && s.apply("frame.palette", None));
        assert_eq!((s.layout.bar, s.elements[Element::Frame as usize].palette), (Side::Bottom, None));
        assert_eq!(Setup::parse("family=militech\nrole.bg=12\nzz\nlayout.bar=Top\n"), Setup::default());
    }

    #[test]
    fn side_txt_and_theme_json_move_into_look_txt() {
        let json = r#"{ "bar": { "gap": 9, "revealDelayMs": 800 }, "widgets": { "clockAt": "top-right", "gaugesAt": "middle", "gap": "2", "edgeDistance": 0.5 } }"#;
        let mut s = Setup::default();
        take_older(&mut s, json, Some("Top\r\n"));
        let l = s.layout;
        assert_eq!((l.bar, l.clock, l.gauges, l.gap, l.edge, s.anim.reveal_delay_ms), (Side::Top, Corner::TopRight, Corner::TopRight, 2.0, 0.5, 800));
        let mut none = Setup::default();
        take_older(&mut none, "", None);
        assert_eq!(none, Setup::default());
        let mut moved = l;
        moved.clock = Corner::TopLeft;
        assert_ne!(l.key(), moved.key());
    }

    #[test]
    fn migration_keeps_every_style_s_colours() {
        let mut custom = [u32::MAX; 7];
        custom[0] = rgb(20, 30, 40);
        custom[4] = rgb(0, 200, 100);
        for (k, old) in style::ALL.into_iter().enumerate() {
            let was = style::custom_pal(&PALS[k], custom);
            let s = Setup::parse(&migrate(old, custom).text('\n'));
            let r = s.global_roles();
            assert_eq!((r.bg, r.line, r.text, r.dim, r.accent), (was.bg, was.line, was.text, was.dim, was.accent), "{old:?}");
            // Oxid's light glass follows Windows' theme, not its palette
            if old != Style::Mac {
                assert_eq!(nearest(&s).light(), old.light(), "{old:?}");
            }
            // without colors.txt only the style's own extras are set: another palette shows its colours
            let plain = migrate(old, [u32::MAX; 7]);
            let extra = MIGRATION.iter().find(|m| m.0 == old).unwrap().3;
            assert_eq!(plain.roles.iter().filter(|r| r.is_some()).count(), extra.len(), "{old:?}");
            if old != Style::Mac {
                assert_eq!(nearest(&plain).light(), old.light(), "{old:?}");
            }
        }
        // what an earlier migration without colors.txt froze from Arasaka's own colours goes
        let mut frozen = Setup::parse("role.line=580E1A\nrole.dim=8D8B86\nrole.accent=112233\n");
        unfreeze(&mut frozen, Style::Normal, [u32::MAX; 7]);
        assert_eq!(frozen.text('\n'), "role.accent=112233\n");
        let mut kept = Setup::parse("role.line=580E1A\nrole.dim=8D8B86\n");
        unfreeze(&mut kept, Style::Normal, custom);
        assert_eq!(kept.text('\n'), "role.line=580E1A\nrole.dim=8D8B86\n", "colors.txt had colours: the migration froze them on purpose");
        let mut changed = Setup::parse("role.line=580E1A\nrole.dim=123456\n");
        unfreeze(&mut changed, Style::Normal, [u32::MAX; 7]);
        assert_eq!(changed.text('\n'), "role.line=580E1A\nrole.dim=123456\n", "a role the user changed since keeps the others");
        assert!(migrate(Style::Road, [u32::MAX; 7]).look(None).light);
        assert_eq!(migrate(Style::Terminal, [u32::MAX; 7]).family, Family::Netrunner);
        assert_eq!(nearest(&migrate(Style::Tiling, [u32::MAX; 7])), Style::Tiling);
    }

    #[test]
    fn readable_text_on_every_palette() {
        for p in &PALETTES {
            let r = &p.roles;
            assert_eq!(readable(*r), *r, "{} holds its own text and dim", p.id);
            let l = Setup::parse(&format!("palette={}", p.id)).look(None);
            assert_eq!(l.hover(), l.get(Tok::Hover), "{} reads under its hover veil", p.id);
            assert!(contrast(r.text, r.surface) >= 4.5, "{} text", p.id);
            assert!(contrast(ink(r), r.surface) >= 4.5, "{} ink", p.id);
            assert!(contrast(on_accent(r), r.accent) >= 4.5, "{} on accent", p.id);
        }
        assert!((contrast(rgb(0, 0, 0), rgb(255, 255, 255)) - 21.0).abs() < 0.01);
        // a colour the user chose keeps its hue: pale green text on a light plate turns dark green, not black
        let corpo = PALETTES[0].roles;
        let bone = Roles { bg: rgb(239, 235, 227), surface: rgb(239, 235, 227), raised: rgb(228, 223, 213), text: rgb(150, 230, 150), ..corpo };
        let t = readable(bone).text;
        let [h, s, _] = style::hsv(t);
        assert!(contrast(t, bone.bg) >= 4.5 && (h - 120.0).abs() < 2.0 && s > 0.3, "{t:06X}");
        let blue = legible(rgb(40, 60, 200), &corpo);
        assert!(contrast(blue, corpo.surface) >= 4.5 && style::hsv(blue)[0] > 200.0 && blue != corpo.text, "{blue:06X}");
        for c in [rgb(0xE0, 0x14, 0x2F), rgb(0, 0, 0), rgb(255, 255, 255), rgb(0x20, 0xD6, 0xF0)] {
            assert_eq!(style::at_lightness(c, style::lightness(c)), c, "{c:06X}");
        }
    }

    #[test]
    fn tokens_hold_the_design_rules() {
        // the weights shipped as files or installed with Windows
        let real: [(&str, &[u16]); 7] = [
            ("Chakra Petch", &[400, 500]), ("Segoe UI Variable Text", &[400]), ("Segoe UI Variable Display", &[400]), ("Cascadia Mono", &[400, 500]),
            ("Barlow Condensed", &[600]), ("Barlow", &[500]), ("Exo 2", &[200, 300, 400]),
        ];
        let shared = [Tok::Gone, Tok::Lift, Tok::Sweep, Tok::Press, Tok::Deploy].map(|t| def(t) as u32);
        for f in Family::ALL {
            let t = tokens(*f);
            for face in [t.head, t.body, t.figures, t.hero] {
                assert!(real.iter().any(|(n, w)| *n == face.family && w.contains(&face.weight)), "{f:?} {face:?}");
            }
            assert!(t.corner(Cut::Control, 36.0) <= CONTROL_CHAMFER_MAX || t.shape != Shape::Chamfer, "{f:?}");
            assert!(t.cuts.windows(2).all(|w| w[0] <= w[1] || w[0] == CAPSULE), "{f:?}");
            let m = t.timing;
            assert!([m.lift, m.sweep, m.press, m.open].iter().all(|d| shared.contains(d)) && m.gone == shared[0], "{f:?}");
            assert!(t.scale.label.px < t.scale.title.px && t.scale.display.px < t.scale.hero.px, "{f:?}");
        }
        let neon = tokens(Family::NeonStreet);
        assert_eq!(neon.corner(Cut::Control, 28.0), 14.0, "a capsule");
        assert!(neon.glow(true).rest.is_empty() && !neon.glow(false).rest.is_empty());
        let corpo = tokens(Family::Corpo);
        assert_eq!((corpo.hair(1.25), corpo.hair(1.5), corpo.rule(1.25), corpo.hair(0.5)), (1.0, 2.0, 3.0, 1.0));
    }

    #[test]
    fn look_txt_is_made_from_the_old_files_once() {
        let _alone = style::alone();
        let f = file().unwrap();
        let colors = style::data_file("colors.txt").unwrap();
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(&f);
        std::fs::write(&colors, "accent=00C864\n").unwrap();
        let mut c = [u32::MAX; 7];
        c[4] = rgb(0, 200, 100);
        let made = Setup { version: VERSION, ..migrate(Style::Normal, c) };
        assert_eq!(load(), (made.clone(), true));
        assert!(!colors.exists() && std::fs::read_to_string(colors.with_extension("txt.bak")).unwrap() == "accent=00C864\n", "colors.txt is kept aside");
        assert_eq!(load(), (made, true), "made once, then read");
        assert!(create(&f, "x").is_err(), "a second program reads the first one's file");
        let mut s = Setup::parse("family=neon\ndock.palette=netwatch\nversion=2\n");
        s.anim.wake_ms = 600;
        write(&s).unwrap();
        assert_eq!(load(), (s.clone(), true));
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "family=neon\ndock.palette=netwatch\nanim.wake-ms=600\nversion=2\n");
        style::reload();
        assert_eq!(*setup(), s);
        // a look.txt that cannot be read keeps the look shown and is not written over
        std::fs::remove_file(&f).unwrap();
        std::fs::create_dir(&f).unwrap();
        style::reload();
        assert_eq!(*setup(), s);
        assert!(set("family", Some("holo")).is_err() && f.is_dir());
        std::fs::remove_dir(&f).unwrap();
        std::fs::write(&f, "family=holo\n").unwrap();
        style::reload();
        assert_eq!(setup().family, Family::Holo);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "family=holo\nversion=2\n", "an older look.txt goes through the migration once");
        assert!(set("family", Some("corpo")).is_ok());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "version=2\n");
        // the bar's "primary screen only" becomes the layout's, once, and the bars' files are not read again
        let only = crate::env_dir("APPDATA").unwrap().join("topbar-primary-only.txt");
        std::fs::create_dir_all(only.parent().unwrap()).unwrap();
        std::fs::write(&only, "1").unwrap();
        std::fs::write(&f, "dock.tile.size=50\nversion=1\n").unwrap();
        style::reload();
        let l = layout();
        std::fs::remove_file(&only).unwrap();
        assert_eq!((l.second_bar, l.dock_every_screen), (SecondBar::Off, false));
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "layout.second-bar=off\ndock.tile.size=50\nversion=2\n");
    }

    #[test]
    fn every_token_is_complete() {
        let mut keys = std::collections::HashSet::new();
        for (s, t) in TOKS.iter().zip(Tok::ALL) {
            assert!(keys.insert(s.key), "{} twice", s.key);
            assert!(s.key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-'), "{}", s.key);
            let head = s.key.split('.').next().unwrap();
            assert_eq!(Element::parse(head).is_some(), s.scope == Scope::Element, "{}: an element's key starts with it, a shared one never", s.key);
            assert!(s.min < s.max && s.step > 0.0, "{}", s.key);
            if let Unit::Id(names) = s.unit {
                assert!(names.len() >= 2 && s.max == (names.len() - 1) as f32, "{}", s.key);
            }
            for d in s.def {
                assert!((s.min..=s.max).contains(&d) && s.parse(&s.text(d)) == Some(d), "{} {d}", s.key);
            }
            assert!(!s.en.is_empty() && !s.fr.is_empty(), "{}", s.key);
            assert_eq!(tok_key(s.key), Some((None, *t)));
        }
        assert_eq!(tok_key("dock.space.3"), Some((Some(Element::Dock), Tok::Space3)));
        assert_eq!(tok_key("dock.density"), None, "a global token is never set apart");
        assert_eq!(spec(Tok::DockTile).element(), Some(Element::Dock));
    }

    #[test]
    fn a_token_is_the_element_s_then_the_user_s_then_the_family_s() {
        let s = Setup::parse("space.3=7\ndock.space.3=9\ndensity=2\ndock.tile.size=50\nshape.cut.control=40\nmenus.motion.lift.ms=90\nanim.speed=2\nspace.4=junk\n");
        let (dock, menus) = (s.look(Some(Element::Dock)), s.look(Some(Element::Menus)));
        assert_eq!((dock.get(Tok::Space3), menus.get(Tok::Space3), menus.get(Tok::Space4)), (18.0, 14.0, 16.0), "density doubles the spacing");
        assert_eq!((dock.get(Tok::DockTile), dock.px(Tok::DockTile, 1.5)), (50.0, 75.0));
        assert_eq!((menus.ms(Tok::Lift), dock.ms(Tok::Lift), menus.timing(Family::Corpo).lift), (45.0, 90.0, 90));
        assert_eq!((dock.tokens.cuts[0], dock.tokens.corner(Cut::Control, 28.0)), (40.0, 5.0), "Corpo's chamfer is no capsule, and stays small on a control");
        assert_eq!(Setup::parse("family=neon").look(None).tokens.corner(Cut::Control, 28.0), 14.0, "Neon's round control at the top of its range is a capsule");
        assert_eq!(Setup::parse("dock.skin=line").look(None).pick(Tok::DockSkin), "line");
        assert_eq!(Setup::parse("family=holo").look(None).get(Tok::DockLift), 26.0);
        assert_eq!(Setup::parse("dock.tile.size=500").look(None).get(Tok::DockTile), 96.0, "brought into range");
        assert_eq!(Setup::parse(&s.text('\n')), s);
        assert_eq!(tokens(Family::Corpo), Setup::default().look(None).tokens);
    }

    #[test]
    fn the_bars_settings_files_move_into_look_txt() {
        // the files of a real install: a normal dock closer to the edge and the corner, a very small status bar
        let files = [("bar-size", "1"), ("dock-lift", "2"), ("dock-look", "0"), ("dock-side", "2"), ("icon-size", "60"), ("tray-lift", "0"), ("tray-look", "0"), ("tray-side", "0"), ("tray-size", "3"), ("align-left", "0")];
        let read = |n: &str| files.iter().find(|f| f.0 == n).map(|f| f.1.to_string());
        let json = r#"{ "bar": { "iconPx": 42, "paddingPx": 6, "liftPx": 10, "revealDelayMs": 1200 } }"#;
        let mut s = Setup::parse("glass.strength=24\nlayout.dock-every-screen=on\n");
        take_bars(&mut s, json, read, old_lift(Style::Normal));
        assert_eq!(s.text('\n'), "glass.strength=24\nlayout.dock-every-screen=on\ndock.lift=5\ndock.side=5\nstatus-bar.height=37.8\n");
        let mut none = Setup::default();
        take_bars(&mut none, "", |_| None, 1.0);
        assert_eq!(none, Setup::default(), "nothing set, nothing written");
        let mut holo = Setup::parse("family=holo\n");
        take_bars(&mut holo, "", |_| None, 1.0);
        assert_eq!(holo, Setup::parse("family=holo\n"), "no old file: the family's own distances stay");
        let mut more = Setup::parse("dock.lift=12\n");
        let other = [("bar-size", "2"), ("dock-lift", "3"), ("tray-look", "2"), ("dock-place", "2"), ("bars-gap", "4"), ("icon-size", "80"), ("topbar-font-percent", "120"), ("tray-place", "1"), ("bars-order", "1")];
        take_bars(&mut more, "", |n| other.iter().find(|f| f.0 == n).map(|f| f.1.to_string()), 0.0);
        let l = more.look(Some(Element::Dock));
        assert_eq!((l.get(Tok::DockTile), l.get(Tok::DockPad), l.get(Tok::DockLift), l.get(Tok::DockSide)), (42.0 * 1.2, 6.0 * 1.2, 12.0, 0.0), "a key already set stays");

        assert_eq!((l.pick(Tok::BarSkin), l.pick(Tok::DockPlace), l.get(Tok::BarsGap), l.pick(Tok::BarPlace), l.pick(Tok::BarsOrder)), ("line", "right", 24.0, "left", "dock-outside"));
        assert!((l.get(Tok::DockIcon) - 80.0 / 60.0).abs() < 1e-6 && (l.get(Tok::TypeScale) - 1.2).abs() < 1e-6);
        let mut left = Setup::default();
        take_bars(&mut left, "", |n| (n == "align-left").then(|| "1".to_string()), 1.0);
        assert_eq!(left.look(None).pick(Tok::DockPlace), "left", "WinRust's left alignment until the dock's place was chosen");
    }

}
