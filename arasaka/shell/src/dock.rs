//! The dock, the previews above its tiles and Alt+Tab, as their element's family draws them: Corpo's lacquered plate
//! and borderless tiles, Netrunner's graduated baseline and reticles, Neon Street's tubes, Holo's iridescent glass.
//! How tiles move comes from the animation slots (`theme::motion`): magnification is the `grow` hover and the tilt the
//! `tilt` one, so any family can take either.
use crate::{
    bar::{Art, Look, Skin, draw_svg, plate, pointer_rect, risen, solid, vertical, wake_slot, woke_ms, woken},
    config, icons, lang, marks,
    skin::{self, brackets, round, stroke_round},
};
use arasaka_ui::{Instant, motion::{self, ARRIVE}, *};
use std::{
    rc::Rc,
    time::Duration,
};
use windows::{
    Win32::Graphics::Direct2D::{Common::D2D1_COMPOSITE_MODE_SOURCE_OVER, *},
    core::{Interface, Result},
};
use windows_numerics::Matrix3x2;
use winrust_common::{
    style::Side,
    theme::{self, Cut, DockDims, TileDims, Element, Family, PeekDims, Slot as Anim, Tok},
};

/// One app tile of the dock: a pin, or an open app that is not pinned.
pub struct AppTile {
    pub art: Art,
    /// Netrunner shows it over the tile under the pointer.
    pub process: String,
    pub run: bool,
    pub on: bool,
    /// The first app that is not pinned: a separator goes before it.
    pub first_extra: bool,
    /// Its place in the shell's list of pins and open apps.
    pub entry: usize,
    /// What its app told the taskbar, and its overlay icon on the GPU.
    pub marks: marks::Tile,
    pub badge: Option<ID2D1Bitmap1>,
}

/// What a click on a tile asks for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Start,
    Search,
    TaskView,
    /// The shell's entry, by its place in the list.
    App(usize),
    Bin,
    Downloads,
}

enum Tile {
    Start(ID2D1SvgDocument),
    Sep,
    App(usize),
    /// Its icon's size, and its label beside the icon rather than under it.
    Folder { art: ID2D1SvgDocument, label: Option<Text>, icon: f32, beside: bool },
    /// Search, as a button or a wide field with its name, and Task View.
    Lead { art: ID2D1SvgDocument, label: Option<Text> },
}

/// A tile's or a plate's outline in its family's shape, made once at the origin and inset by half its edge, so a
/// stroke of that width stays inside.
#[derive(Clone)]
pub(crate) struct Form(ID2D1Geometry);

impl Form {
    pub(crate) fn new(gpu: &Gpu, f: Family, w: f32, h: f32, k: f32, edge: f32) -> Result<Self> {
        let e = edge / 2.0;
        let r = rect(e, e, w - edge, h - edge);
        let k = (k - e).max(0.0).min((h - edge) / 2.0);
        unsafe {
            Ok(Form(match f {
                Family::Corpo => gpu.chamfer(r, k)?.cast()?,
                Family::Netrunner => gpu.factory.CreateRectangleGeometry(&r)?.cast()?,
                Family::NeonStreet | Family::Holo => gpu.factory.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT { rect: r, radiusX: k, radiusY: k })?.cast()?,
            }))
        }
    }

    pub(crate) fn fill(&self, dc: &Dc, x: f32, y: f32, b: &ID2D1Brush) {
        crate::bar::moved(dc, x, y, b, b, || unsafe { dc.FillGeometry(&self.0, b, None) });
    }

    pub(crate) fn stroke(&self, dc: &Dc, x: f32, y: f32, b: &ID2D1Brush, w: f32) {
        crate::bar::moved(dc, x, y, b, b, || unsafe { dc.DrawGeometry(&self.0, b, w, None) });
    }
}

struct Slot {
    x: f32,
    w: f32,
    tile: Tile,
    action: Option<Action>,
    form: Option<Form>,
    /// 0 at rest, 1 fully raised; glides toward `aim`.
    hover: f32,
    aim: f32,
    /// 1 just clicked, back to 0 as it springs back.
    press: f32,
    /// How far the tile shows from its place while it glides there, after a drag moved it.
    dx: f32,
    /// Its size against its own under magnification, gliding toward `mag_aim`.
    mag: f32,
    mag_aim: f32,
    /// The tilt toward the pointer last seen on it, degrees about x and y.
    tilt: (f32, f32),
}

/// How the tiles move, as the dock's animation slots play: a variant (empty when the slot is off) and its length.
#[derive(Clone, Copy, Debug)]
struct Moves {
    hover: &'static str,
    hover_ms: f32,
    press: &'static str,
    press_ms: f32,
    launch: &'static str,
    attention: &'static str,
}

impl Moves {
    fn read() -> Self {
        let pick = |s: Anim| crate::slots::play(Element::Dock, s).map_or(("", 0.0), |p| (p.variant, p.ms));
        let ((hover, hover_ms), (press, press_ms)) = (pick(Anim::DockHover), pick(Anim::DockPress));
        let (launch, attention) = (pick(Anim::DockLaunch).0, pick(Anim::DockAttention).0);
        Self { hover, hover_ms, press, press_ms, launch, attention }
    }
}

/// The dock's brushes and pictures, made with it: a paint makes none.
struct Ink {
    accent: ID2D1Brush,
    accent2: ID2D1Brush,
    text: ID2D1Brush,
    dim: ID2D1Brush,
    sep: ID2D1Brush,
    /// What fills a tile: Corpo's raised lacquer, Neon's dark tube, Holo's glass.
    tile: ID2D1Brush,
    /// Recoloured for each use: the hover levels and the marks.
    a: ID2D1SolidColorBrush,
    b: ID2D1SolidColorBrush,
    /// Light blurred once: Neon's tube around a tile in the accent and in accent2, Holo's pool under the app in front.
    halo: Vec<ID2D1Bitmap1>,
    /// Netrunner's graduation along its baseline.
    ticks: Option<ID2D1BitmapBrush1>,
    /// Holo's attention sheen, moved across the tile; a reflection on glass.
    sheen: ID2D1Brush,
    gloss: ID2D1Brush,
    /// The light under a grown tile.
    under: Option<ID2D1Bitmap1>,
    badge: Form,
}

impl Ink {
    /// Only the pictures that `sk`'s family and the `hover` variant draw.
    fn new(gpu: &Gpu, sk: &skin::Skin, l: Look, hover: &str) -> Result<Self> {
        let scratch = || gpu.brush(rgba(0, 0.0))?.cast::<ID2D1SolidColorBrush>();
        let (f, ic, d) = (sk.family(), l.icon, l.dims);
        let m = l.px(d.glow);
        let r = sk.look.roles;
        let tile = match f {
            Family::Corpo => rgba(skin::hex(r.raised), d.tile_alpha),
            Family::Netrunner => rgba(sk.accent(), d.tile_alpha),
            // a light tube over the dark plate a light palette would turn grey
            Family::NeonStreet if sk.look.light => rgba(sk.surface(), sk.look.get(Tok::Plate)),
            Family::NeonStreet => rgba(0, d.tile_alpha),
            Family::Holo => rgba(sk.text(), d.tile_alpha),
        };
        let tube = |c: u32| -> Result<ID2D1Bitmap1> {
            let ring = Form::new(gpu, Family::NeonStreet, ic, ic, l.px(d.tube_cut), l.px(d.tube_w))?;
            let b = solid(gpu, rgba(c, d.tube_alpha))?;
            let lit = gpu.glow(l.px(d.tube_blur), |dc| {
                ring.stroke(dc, m, m, &b, l.px(d.tube_w));
                Ok(())
            })?;
            gpu.offscreen((ic + 2.0 * m).ceil() as u32, (ic + 2.0 * m).ceil() as u32, |dc| unsafe { Ok(dc.DrawImage(&lit, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER)) })
        };
        let halo = match f {
            Family::NeonStreet => vec![tube(sk.accent())?, tube(sk.accent2())?],
            Family::Holo => {
                let (pw, ph) = (ic.ceil() as u32, l.px(d.pool_h).ceil() as u32);
                vec![gpu.offscreen(pw, ph, |dc| {
                    let b = gpu.radial(pw as f32 / 2.0, ph as f32 / 2.0, pw as f32 / 2.0, ph as f32 / 2.0, &[(0.0, rgba(sk.accent(), d.pool_alpha)), (1.0, rgba(sk.accent(), 0.0))])?;
                    unsafe { dc.FillRectangle(&rect(0.0, 0.0, pw as f32, ph as f32), &b) };
                    Ok(())
                })?]
            }
            _ => Vec::new(),
        };
        let ticks = (f == Family::Netrunner).then(|| -> Result<_> {
            let (tw, th) = (l.px(d.tick).round().max(2.0) as u32, l.px(d.tick_h).round().max(2.0) as u32);
            let tick = gpu.offscreen(tw, th, |dc| unsafe { Ok(dc.FillRectangle(&rect(0.0, 0.0, 1.0, th as f32), &solid(gpu, rgba(sk.accent(), d.tick_alpha))?)) })?;
            let props = D2D1_BITMAP_BRUSH_PROPERTIES1 { extendModeX: D2D1_EXTEND_MODE_WRAP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR };
            unsafe { gpu.dc.CreateBitmapBrush(&tick, Some(&props), None) }
        }).transpose()?;
        let warn = skin::hex(r.warn);
        let (band, [s0, s1], a) = (l.px(d.sheen_band), d.sheen_stops, d.sheen_alpha);
        let sheen = gpu.gradient(0.0, 0.0, band, 0.0, &[(0.0, rgba(warn, 0.0)), (s0, rgba(warn, a)), (s1, rgba(sk.accent2(), a)), (1.0, rgba(sk.accent2(), 0.0))])?;
        let t = sk.look.tiles();
        let (lit, wide) = (rgba(theme::global().desk().glare, t.gloss_light), ic * t.gloss);
        let gloss = gpu.gradient(0.0, 0.0, wide, wide / 2.0, &[(0.0, rgba(0, 0.0)), (0.5, lit), (1.0, rgba(0, 0.0))])?;
        let (uw, uh) = ((ic * (1.0 + 2.0 * t.under)).ceil(), l.px(t.under_h).ceil());
        let under = (hover == "grow").then(|| gpu.offscreen(uw as u32, uh as u32, |dc| {
            let b = gpu.radial(uw / 2.0, uh / 2.0, uw / 2.0, uh / 2.0, &[(0.0, rgba(sk.accent(), t.under_light)), (1.0, rgba(sk.accent(), 0.0))])?;
            unsafe { dc.FillRectangle(&rect(0.0, 0.0, uw, uh), &b) };
            Ok(())
        })).transpose()?;
        let bs = badge_size(l);
        Ok(Self {
            accent: solid(gpu, rgba(sk.accent(), 1.0))?,
            accent2: solid(gpu, rgba(sk.accent2(), 1.0))?,
            text: solid(gpu, rgba(sk.text(), 1.0))?,
            dim: solid(gpu, rgba(sk.dim(), 1.0))?,
            sep: solid(gpu, rgba(sk.text(), d.sep_alpha))?,
            tile: solid(gpu, tile)?,
            a: scratch()?,
            b: scratch()?,
            halo,
            ticks,
            sheen,
            gloss,
            under,
            badge: Form::new(gpu, f, bs, bs, l.px(d.badge_cut), 1.0)?,
        })
    }
}

/// What depends on the dock's width, known once it is split: the plates under each part, their fill and edge.
struct Base {
    plates: Vec<(f32, f32, Form)>,
    fill: ID2D1Brush,
    edge: ID2D1Brush,
}

/// The dock is laid out along its bar and across it, the screen's edge at the bottom, and turned to its side.
pub struct Dock {
    look: Look,
    side: Side,
    sk: skin::Skin,
    moves: Moves,
    slots: Vec<Slot>,
    pub apps: Vec<AppTile>,
    /// Netrunner's process names, one per app.
    tips: Vec<Text>,
    /// The app tile being dragged, and where its left edge is.
    pub drag: Option<(usize, f32)>,
    /// The room between Start, alone in the screen's corner, and the rest.
    gap: f32,
    /// Room over the plate for what grows out of it (a magnified tile, a name), and at both ends for the row
    /// spreading as it magnifies. Both are see-through.
    pub head: f32,
    pub margin: f32,
    /// What is typed in the wide search field while its results show above; `None` when it is not in use.
    typed: Option<Option<Text>>,
    /// The field's caret is lit.
    caret: bool,
    /// The theme settings playing the launch or the attention slot on the first app, since when.
    shown_off: Option<(Anim, Instant)>,
    /// The Start logo's glitch on hover, and since when it plays.
    logo: Option<Rc<crate::script::Glitch>>,
    logo_at: Option<Instant>,
    ink: Rc<Ink>,
    base: std::cell::OnceCell<Base>,
    born: Instant,
    /// Whether the window region last given reached over the plate.
    reach: std::cell::Cell<Option<bool>>,
    /// It comes out from behind an app, its tiles moving with it.
    pub reveal: std::cell::Cell<Option<Reveal>>,
    /// Its length along the bar and its depth across.
    w: f32,
    h: f32,
}

/// The way a dock comes out: sliding along the edge, forward from its start or back from its end, or rising from it, the
/// tiles one after the other from this point along it.
#[derive(Clone, Copy, PartialEq)]
pub enum Way {
    Slides { forward: bool },
    Rises { from: f32 },
}

/// How the dock comes out from behind an app, for its tiles: since when, and in how long.
#[derive(Clone, Copy)]
pub struct Reveal {
    pub at: Instant,
    pub ms: f32,
    pub way: Way,
}

impl Reveal {
    /// Its tiles stand: in shares of its length, past the last one's delay.
    fn over(&self, tiles: usize) -> bool {
        let o = theme::of(Element::Dock).opening();
        let last = match self.way {
            Way::Rises { .. } => o.locked + o.tile + o.tile_step * tiles as f32,
            Way::Slides { .. } => 1.0 + o.sway_step * tiles as f32,
        };
        self.share() >= last
    }

    fn share(&self) -> f32 {
        self.at.elapsed().as_secs_f32() * 1000.0 / self.ms.max(1.0)
    }
}

/// Where tile `k` of `n` stands `p` into a reveal, in shares of an icon along and down, and its opacity. `pitch`: how far
/// it is from a point along the dock, in tiles.
fn revealed(o: &theme::OpeningDims, p: f32, (k, n): (usize, usize), way: Way, pitch: impl Fn(f32) -> f32) -> (f32, f32, f32) {
    match way {
        Way::Rises { from } => {
            let far = pitch(from);
            let q = ((p - o.locked - o.tile_step * far) / o.tile).clamp(0.0, 1.0);
            (0.0, o.sunk * (1.0 - motion::ease(motion::SETTLE, q)), (q * 2.0).min(1.0))
        }
        Way::Slides { forward } => {
            // counted from the tile in front
            let k = if forward { n.saturating_sub(k + 1) } else { k } as f32;
            let back = k / n.max(1) as f32;
            let q = (p - o.sway_step * k).clamp(0.0, 1.0);
            let i = o.sways.iter().rposition(|s| s.0 <= q).unwrap_or(0);
            let sway = o.sways.get(i + 1).map_or(o.sways[i].1, |next| o.sways[i].1 + (next.1 - o.sways[i].1) * motion::ease(SMOOTH, (q - o.sways[i].0) / (next.0 - o.sways[i].0)));
            let sway = if forward { -sway } else { sway };
            (sway * o.sway * (1.0 - o.sway_back * back), 0.0, 1.0)
        }
    }
}

/// A tile let go glides into its place, there once closer than this many pixels.
const GLIDE_DONE: f32 = 0.5;
/// The search field's caret blinks on this timer while the field is in use.
pub const T_CARET: usize = 41;

pub fn caret_ms() -> u32 {
    theme::of(Element::Dock).dock().caret_ms as u32
}

/// Magnification `d` from the pointer: the tile under it `magnify` times its size, its neighbours less the farther
/// they are, none past `reach` DIP.
fn magnified(d: f32, scale: f32, m: &DockDims) -> f32 {
    1.0 + (m.magnify - 1.0) * (1.0 - d.abs() / (m.reach * scale)).max(0.0)
}

/// How far the middle of tile `i` of `n` moves to make room as each tile `j` grows by `extra(j)` pixels: right by the
/// growth before it and half its own, the whole row kept centred.
fn shift(n: usize, i: usize, extra: impl Fn(usize) -> f32) -> f32 {
    let total: f32 = (0..n).map(&extra).sum();
    (0..i).map(&extra).sum::<f32>() + extra(i) / 2.0 - total / 2.0
}

/// The tilt toward the pointer at (`fx`, `fy`), its place across the tile from 0 to 1: up to `tilt` degrees about
/// each axis, the side under the pointer pressed in.
fn tilt_of(fx: f32, fy: f32, tilt: f32) -> (f32, f32) {
    (-(fy.clamp(0.0, 1.0) - 0.5) * 2.0 * tilt, (fx.clamp(0.0, 1.0) - 0.5) * 2.0 * tilt)
}

/// A tile turned `rx`, `ry` degrees about its middle (`cx`, `cy`) as a flat picture shows it: narrower across the
/// turn and leaning with it by `lean`.
fn tilted(rx: f32, ry: f32, cx: f32, cy: f32, lean: f32) -> Matrix3x2 {
    let (ax, ay) = (rx.to_radians(), ry.to_radians());
    let turn = Matrix3x2 { M11: ay.cos(), M12: ay.sin() * lean, M21: -ax.sin() * lean, M22: ax.cos(), M31: 0.0, M32: 0.0 };
    Matrix3x2::translation(-cx, -cy) * turn * Matrix3x2::translation(cx, cy)
}

impl Dock {
    /// `labels`: the recycle bin's and the downloads folder's sizes. `old`: the dock this one replaces, whose brushes and
    /// pictures it takes when its look is the same.
    /// `screen`: where it stands, for the wallpaper under a dock with no plate.
    pub fn new(gpu: &Gpu, look: Look, apps: Vec<AppTile>, labels: [&str; 2], old: Option<&Dock>, screen: windows::Win32::Foundation::RECT) -> Result<Self> {
        let sk = skin_on(look, screen);
        let (f, moves, ic, side, d) = (sk.family(), Moves::read(), look.icon, look.bar_side, look.dims);
        let sep = look.px(d.sep_w);
        let ink = skin::Skin::svg(sk.text());
        let glyph = |paths: &str| gpu.svg(&icons::art(paths, &ink, d.glyph_line), look.px(d.glyph) * look.art);
        let start = (ic, Tile::Start(gpu.svg(&icons::START.replace("#e0142f", &skin::Skin::svg(sk.accent())), look.px(d.start) * look.art)?), Some(Action::Start));
        let same = old.filter(|o| o.look == look && o.sk.look == sk.look);
        let logo = match same {
            Some(o) => o.logo.clone(),
            None if crate::script::Place::Logo.shown().is_some() => crate::script::Glitch::new(gpu, &sk, d.start * look.art, d.start * look.art, look.scale)?.map(Rc::new),
            None => None,
        };
        // WinRust's buttons before the apps
        let mut lead = Vec::new();
        if config::bar_opt("no-search") == 0 {
            let label = (config::bar_opt("search-pill") != 0 && !vertical(side)).then(|| sk.body(gpu, lang::tr(lang::SEARCH), d.search_text * look.font, look.scale)).transpose()?;
            let w = label.as_ref().map_or(ic, |t| look.px(d.pill) + look.px(d.glyph) * look.art + t.w);
            lead.push((w, Tile::Lead { art: glyph(icons::SEARCH)?, label }, Some(Action::Search)));
        }
        if config::bar_opt("no-taskview") == 0 {
            lead.push((ic, Tile::Lead { art: glyph(icons::TASK_VIEW)?, label: None }, Some(Action::TaskView)));
        }
        let mut tiles = Vec::new();
        if config::bar_opt("start-first") != 0 || winrust_common::style::start_left() {
            tiles.push(start);
            tiles.extend(lead);
        } else {
            tiles.extend(lead);
            tiles.push(start);
        }
        tiles.push((sep, Tile::Sep, None));
        for (i, a) in apps.iter().enumerate() {
            if a.first_extra {
                tiles.push((sep, Tile::Sep, None));
            }
            tiles.push((ic, Tile::App(i), Some(Action::App(a.entry))));
        }
        tiles.push((sep, Tile::Sep, None));
        // the bin's label is its size, read again when it changes
        let bin = if labels[0].is_empty() || labels[0] == lang::tr(lang::EMPTY) { "recycle-empty" } else { "recycle-full" };
        let bin = gpu.svg(&icons::named(bin, icons::BIN, &ink, d.glyph_line), look.px(d.glyph) * look.art)?;
        for (art, label, action) in [(bin, labels[0], Action::Bin), (glyph(icons::DOWNLOADS)?, labels[1], Action::Downloads)] {
            // a side bar is one icon wide: no room for the folder's size under it. A long size is set smaller to keep
            // inside its tile, clear of its frame, down to the least that reads; the tile widens past that
            let rim = if f == Family::NeonStreet { d.tube_w } else { 0.0 };
            let margin = look.px(d.folder_inset + rim + d.folder_clear) * 2.0;
            let room = ic * d.folder_w - margin;
            let label = (!label.is_empty() && !vertical(side)).then(|| sk.head_min(gpu, label, d.small_text * look.font, look.scale, room, d.label_min * look.font)).transpose()?;
            let full = look.px(d.glyph) * look.art;
            let frame = look.px(d.folder_inset + 2.0 * rim + d.folder_clear);
            // the label counts down to its baseline, its figures and capitals having nothing under it
            let under = label.as_ref().map_or(0.0, |t| look.px(d.folder_gap) + t.baseline());
            // no room under the icon at its full size: the label goes beside it, the icon at least as tall as the label
            let beside = label.is_some() && full > ic - frame - under;
            let (w, icon) = match &label {
                Some(t) if beside => {
                    let icon = full.max(t.h).min(ic - frame);
                    ((icon + look.px(d.folder_gap) + t.w + margin).max(ic * d.folder_w), icon)
                }
                // the icon gives way so that icon and label keep clear of the tile's edge
                Some(t) => ((ic * d.folder_w).max(t.w + margin), full.min(ic - frame - under)),
                None => (ic, full.min(ic - frame)),
            };
            tiles.push((w, Tile::Folder { art, label, icon, beside }, Some(action)));
        }
        // Neon's tiles are tubes, as wide as the halo's
        let (corner, edge) = (look.px(d.tile_cut), if f == Family::NeonStreet { look.px(d.tube_w) } else { 1.0 });
        let mut x = look.pad;
        let mut slots = Vec::with_capacity(tiles.len());
        for (w, tile, action) in tiles {
            let form = (!matches!(tile, Tile::Sep)).then(|| Form::new(gpu, f, w, ic, corner, edge)).transpose()?;
            slots.push(Slot { x, w, tile, action, form, hover: 0.0, aim: 0.0, press: 0.0, dx: 0.0, mag: 1.0, mag_aim: 1.0, tilt: (0.0, 0.0) });
            x += w + look.pad;
        }
        // as the folders' sizes, a side dock has no room for the process names over its tiles
        let tips = if f == Family::Netrunner && !vertical(side) { apps.iter().map(|a| sk.body(gpu, &a.process.to_lowercase(), d.small_text, look.scale)).collect::<Result<Vec<_>>>()? } else { Vec::new() };
        let grow = moves.hover == "grow";
        let mut head = if grow { ic * (d.magnify - 1.0) - look.pad } else { 0.0 };
        for t in &tips {
            head = head.max(if vertical(side) { t.w } else { t.h } + look.px(d.tip_room) - look.pad);
        }
        let head = head.max(0.0).ceil();
        let margin = if grow { spread(&slots, look.scale, &d).ceil() } else { 0.0 };
        for s in &mut slots {
            s.x += margin;
        }
        let ink = match same.filter(|o| o.moves.hover == moves.hover) {
            Some(o) => o.ink.clone(),
            None => Rc::new(Ink::new(gpu, &sk, look, moves.hover)?),
        };
        Ok(Self { look, side, sk, moves, slots, apps, tips, drag: None, gap: 0.0, head, margin, typed: None, caret: true, shown_off: None, logo, logo_at: None, ink, base: Default::default(), born: Instant::now(), reach: Default::default(), reveal: Default::default(), w: x + 2.0 * margin, h: head + look.bar_h() })
    }

    /// Start, the first tile, stays in the screen's corner and the others move `gap` away from it, on a plate of their
    /// own with the same margin at both ends.
    pub fn split(&mut self, gap: f32) {
        let shift = gap + self.look.pad;
        for s in self.slots.iter_mut().skip(1) {
            s.x += shift;
        }
        self.w += shift;
        self.gap = gap;
    }

    /// The window's size in pixels.
    pub fn size(&self) -> (f32, f32) {
        if vertical(self.side) { (self.h, self.w) } else { (self.w, self.h) }
    }

    /// From the dock's layout to its window.
    fn turn(&self) -> Matrix3x2 {
        turn(self.side, self.h)
    }

    /// A point of the window as the layout has it: along the bar, then across it.
    fn layout_at(&self, x: f32, y: f32) -> (f32, f32) {
        let m = self.turn();
        let (x, y) = (x - m.M31, y - m.M32);
        (x * m.M11 + y * m.M12, x * m.M21 + y * m.M22)
    }

    /// A point of the layout in the window.
    fn window_at(&self, u: f32, v: f32) -> (f32, f32) {
        let m = self.turn();
        (u * m.M11 + v * m.M21 + m.M31, u * m.M12 + v * m.M22 + m.M32)
    }

    fn window_rect(&self, r: D2D_RECT_F) -> D2D_RECT_F {
        let ((x0, y0), (x1, y1)) = (self.window_at(r.left, r.top), self.window_at(r.right, r.bottom));
        D2D_RECT_F { left: x0.min(x1), top: y0.min(y1), right: x0.max(x1), bottom: y0.max(y1) }
    }

    /// How far along the bar a point of the window is.
    pub fn along(&self, x: f32, y: f32) -> f32 {
        self.layout_at(x, y).0
    }

    /// The middle of a tile's icon in the window.
    pub fn middle(&self, slot: usize) -> (f32, f32) {
        self.window_at(self.center(slot), self.head + self.look.pad + self.look.icon / 2.0)
    }

    /// From a tile's middle to well inside its edge.
    pub fn reach(&self) -> f32 {
        self.look.icon * 0.5 * 0.5
    }

    /// The room over the plate takes the pointer: a tile grows into it or a name shows there.
    fn reaching(&self) -> bool {
        self.drag.is_some() || self.slots.iter().any(|s| s.mag > 1.0 || s.mag_aim > 1.0 || (!self.tips.is_empty() && matches!(s.tile, Tile::App(_)) && (s.hover > 0.0 || s.aim > 0.0)))
    }

    /// What of the window takes the pointer, in its pixels, when that changed since last asked or `all`: the plates,
    /// and the room over them only while something shows there, so the windows under it stay clickable.
    pub fn region(&self, all: bool) -> Option<Vec<D2D_RECT_F>> {
        let reach = self.reaching();
        if !all && self.reach.get() == Some(reach) {
            return None;
        }
        self.reach.set(Some(reach));
        let (top, m) = if reach { (0.0, 0.0) } else { (self.head, self.margin) };
        let spans = match self.parts() {
            Some((a, b)) => vec![(m, a), (b, self.w - m)],
            None => vec![(m, self.w - m)],
        };
        Some(spans.into_iter().map(|(a, b)| self.window_rect(rect(a, top, b - a, self.h - top))).collect())
    }

    /// What an arc strikes as it comes out: its plates, or its tiles where they have none.
    pub fn struck(&self) -> Vec<D2D_RECT_F> {
        let (top, m, l) = (self.head, self.margin, self.look);
        let row = |s: &Slot| rect(s.x, top + l.pad, s.w, l.icon);
        let all: Vec<D2D_RECT_F> = match (bare(l, self.sk.family()), self.parts()) {
            (true, _) => self.slots.iter().filter(|s| s.action.is_some()).map(row).collect(),
            (_, Some((a, b))) => vec![rect(m, top, a - m, l.bar_h()), rect(b, top, self.w - m - b, l.bar_h())],
            (_, None) => vec![rect(m, top, self.w - m - m, l.bar_h())],
        };
        all.into_iter().map(|r| self.window_rect(r)).collect()
    }

    /// Search is a wide field rather than a button.
    pub fn search_pill(&self) -> bool {
        self.slots.iter().any(|s| matches!(&s.tile, Tile::Lead { label: Some(_), .. }))
    }

    /// Shows `query` in the wide search field, or its name again (`None`). True when the dock has to be painted.
    pub fn type_in(&mut self, gpu: &Gpu, query: Option<&str>) -> Result<bool> {
        if !self.search_pill() || (query.is_none() && self.typed.is_none()) {
            return Ok(false);
        }
        let l = self.look;
        self.typed = query.map(|q| (!q.is_empty()).then(|| self.sk.body(gpu, q, l.dims.search_text * l.font, l.scale)).transpose()).transpose()?;
        self.caret = true;
        Ok(true)
    }

    /// The caret of the search field blinks: the part to paint again, `None` while the field is not in use.
    pub fn blink(&mut self) -> Option<D2D_RECT_F> {
        self.typed.as_ref()?;
        self.caret = !self.caret;
        self.slots.iter().position(|s| matches!(&s.tile, Tile::Lead { label: Some(_), .. })).map(|k| self.column(k))
    }

    /// The width of everything but Start once apart from it, the magnification's margins left out.
    pub fn rest_w(&self) -> f32 {
        self.w - self.margin * 2.0 - self.look.icon - self.look.pad * 2.0 + if self.gap > 0.0 { -self.gap } else { self.look.pad }
    }

    /// Where Start's part ends and the rest begins, when they are apart.
    pub fn parts(&self) -> Option<(f32, f32)> {
        let first = self.margin + self.look.icon + self.look.pad * 2.0;
        (self.gap > 0.0).then_some((first, first + self.gap))
    }

    /// The tile under a point of the dock window: each one's from the top of the dock to its bottom and out to the
    /// middle of the gaps beside it, so the pointer sliding along the dock never falls between two.
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        let (u, v) = self.layout_at(x, y);
        if v < 0.0 || v >= self.h {
            return None;
        }
        self.hit_along(u)
    }

    /// The tile at `u` along the bar.
    pub fn hit_along(&self, u: f32) -> Option<usize> {
        let half = self.look.pad / 2.0;
        self.slots.iter().position(|s| s.action.is_some() && u >= s.x - half && u < s.x + s.w + half)
    }

    fn app_slot(&self, app: usize) -> Option<usize> {
        self.slots.iter().position(|s| matches!(s.tile, Tile::App(k) if k == app))
    }

    /// The left edge of app tile `app`.
    pub fn app_x(&self, app: usize) -> f32 {
        self.app_slot(app).map_or(0.0, |s| self.slots[s].x)
    }

    /// The part of the dock tile `slot` paints, its marks included; all of it while tiles are magnified.
    fn column(&self, slot: usize) -> D2D_RECT_F {
        if self.slots.iter().any(|s| s.mag > 1.0) {
            return self.window_rect(rect(0.0, 0.0, self.w, self.h));
        }
        // the brackets of an alarm come from farther than the tile's own room
        let reach = self.look.px(self.sk.look.tiles().thrown + self.look.dims.alarm_out);
        let (s, half) = (&self.slots[slot], reach.max(self.look.pad / 2.0));
        self.window_rect(rect(s.x + s.dx - half, 0.0, s.w + 2.0 * half, self.h))
    }

    /// Moves a pinned tile to another place; the tiles between glide over to make room.
    pub fn move_app(&mut self, from: usize, to: usize) {
        let seen: Vec<f32> = (0..self.apps.len()).map(|k| self.app_slot(k).map_or(0.0, |s| self.slots[s].x + self.slots[s].dx)).collect();
        let t = self.apps.remove(from);
        self.apps.insert(to, t);
        if !self.tips.is_empty() {
            let t = self.tips.remove(from);
            self.tips.insert(to, t);
        }
        // the pins come first in the shell's list, each tile at its own entry's place
        for k in from.min(to)..=from.max(to) {
            self.apps[k].entry = k;
            if let Some(s) = self.app_slot(k) {
                self.slots[s].dx = if k == to { 0.0 } else { seen[came_from(k, from, to)] - self.slots[s].x };
            }
        }
    }

    /// The dragged tile `app` follows the pointer, its left edge at `x`, without leaving the pins.
    pub fn drag_to(&mut self, app: usize, x: f32) {
        let pins = self.apps.iter().position(|a| a.first_extra).unwrap_or(self.apps.len());
        let (lo, hi) = (self.app_x(0), self.app_x(pins.saturating_sub(1)));
        self.drag = Some((app, x.clamp(lo, hi.max(lo))));
    }

    /// The dragged tile is let go: it glides from where it was dropped into its place.
    pub fn drop_tile(&mut self) {
        if let Some((app, x)) = self.drag.take()
            && let Some(s) = self.app_slot(app)
        {
            self.slots[s].dx = x - self.slots[s].x;
        }
    }

    /// The middle of a tile, from the left of the dock.
    pub fn center(&self, slot: usize) -> f32 {
        self.slots.get(slot).map_or(self.w / 2.0, |s| s.x + s.w / 2.0)
    }

    /// The tile that does `a`.
    pub fn slot_of(&self, a: Action) -> Option<usize> {
        self.slots.iter().position(|s| s.action == Some(a))
    }

    pub fn action(&self, slot: usize) -> Option<Action> {
        self.slots.get(slot).and_then(|s| s.action)
    }

    /// Raises the tile under the pointer at `at` and lowers the others; magnifies around the pointer and tilts toward
    /// it when the hover does. True when something has to move.
    pub fn hover(&mut self, slot: Option<usize>, at: Option<(f32, f32)>) -> bool {
        let (grow, tilt) = (self.moves.hover == "grow", self.moves.hover == "tilt");
        let (scale, top, ic, d) = (self.look.scale, self.head + self.look.pad, self.look.icon, self.look.dims);
        let at = at.map(|(x, y)| self.layout_at(x, y));
        // the logo glitches as the pointer comes onto Start
        let mut turned = slot.and_then(|i| self.slots.get(i)).is_some_and(|s| matches!(s.tile, Tile::Start(_)) && s.aim == 0.0) && self.logo.is_some();
        if turned {
            self.logo_at = Some(Instant::now());
        }
        for (i, s) in self.slots.iter_mut().enumerate() {
            s.aim = if Some(i) == slot { 1.0 } else { 0.0 };
            if grow {
                s.mag_aim = match at {
                    Some((x, _)) if !matches!(s.tile, Tile::Sep) => magnified(x - (s.x + s.w / 2.0), scale, &d),
                    _ => 1.0,
                };
            }
            if tilt && Some(i) == slot
                && let Some((x, y)) = at
            {
                let t = tilt_of((x - s.x) / s.w, (y - top) / ic, d.tilt);
                turned |= t != s.tilt;
                s.tilt = t;
            }
        }
        turned || self.gliding()
    }

    pub fn gliding(&self) -> bool {
        self.slots.iter().any(|s| s.hover != s.aim || s.press > 0.0 || s.dx != 0.0 || s.mag != s.mag_aim)
            || self.logo.as_ref().zip(self.logo_at).is_some_and(|(g, at)| at.elapsed().as_secs_f32() * 1000.0 < g.ms() + theme::SCRIPT_FRAME_MS)
            || risen(self.slots.len() - 1) < 1.0
            || self.reveal.get().is_some()
            || woke_ms().is_some_and(|t| (0..self.slots.len()).map(|k| wake_slot(k, None)).any(|(delay, ms)| t < delay + ms))
    }

    /// App tile `i` shows `marks` and `badge`: the part to paint again when they changed.
    pub fn mark(&mut self, i: usize, marks: marks::Tile, badge: Option<ID2D1Bitmap1>) -> Option<D2D_RECT_F> {
        let a = self.apps.get_mut(i)?;
        if a.marks == marks && a.badge == badge {
            return None;
        }
        (a.marks, a.badge) = (marks, badge);
        self.app_slot(i).map(|s| self.column(s))
    }

    /// The part of the dock where marks move at `now`: a launch, an indeterminate progress, a fresh call for attention.
    pub fn moving(&self, now: Instant) -> Option<D2D_RECT_F> {
        (0..self.slots.len()).filter(|&k| matches!(self.slots[k].tile, Tile::App(i) if self.marks_of(i, now).moving(now) || (i == 0 && self.showing_off(now)))).map(|k| self.column(k)).reduce(union)
    }

    /// The theme settings show the launch or the attention slot on the first app for a while.
    pub fn show_off(&mut self, s: Anim) {
        self.shown_off = Some((s, Instant::now()));
    }

    /// A slot shown off is still on, or has just ended and its tile needs painting once more.
    fn showing_off(&self, now: Instant) -> bool {
        self.shown_off.is_some_and(|(_, at)| now - at < marks::BLINK + Duration::from_millis(2 * marks::BEAT_MS as u64))
    }

    /// App `i`'s marks as shown at `now`, with the slot being shown off.
    fn marks_of(&self, i: usize, now: Instant) -> marks::Tile {
        let mut m = self.apps[i].marks.clone();
        if let Some((s, at)) = self.shown_off.filter(|(_, at)| i == 0 && now - *at < marks::BLINK) {
            match s {
                Anim::DockLaunch => m.launching = Some(at),
                _ => m.attention = Some(at),
            }
        }
        m
    }

    /// A dock rebuilt with the same tiles (a new label for the downloads, say) keeps them where they were in their
    /// glides: the one under the pointer stays raised.
    pub fn keep_motion(&mut self, old: &Dock) {
        if old.slots.len() != self.slots.len() {
            return;
        }
        for (s, o) in self.slots.iter_mut().zip(&old.slots) {
            (s.hover, s.aim, s.press, s.dx, s.mag, s.mag_aim, s.tilt) = (o.hover, o.aim, o.press, o.dx, o.mag, o.mag_aim, o.tilt);
        }
        (self.typed, self.caret) = (old.typed.clone(), old.caret);
    }

    /// The tile at `slot` was clicked: it dips as the press slot plays. True when it has to move.
    pub fn press(&mut self, slot: usize) -> bool {
        if self.moves.press.is_empty() {
            return false;
        }
        let Some(s) = self.slots.get_mut(slot).filter(|s| s.action.is_some()) else { return false };
        s.press = 1.0;
        true
    }

    /// How long the hover and the press slots play, in ms, for the render bench's filmstrips.
    pub fn motion_ms(&self) -> (f32, f32) {
        (self.moves.hover_ms, self.moves.press_ms)
    }

    /// Moves the glides on by `ms`.
    pub fn step(&mut self, ms: f32) {
        let far = (self.w / (self.look.icon + self.look.pad)).ceil() as usize;
        self.reveal.set(self.reveal.get().filter(|r| !r.over(self.slots.len().max(far))));
        let (m, dims) = (self.moves, self.look.dims);
        let d = if m.hover_ms > 0.0 { ms / m.hover_ms } else { 1.0 };
        let (settle, grow) = ((-ms / dims.glide_ms).exp(), (-ms / dims.mag_ms).exp());
        for s in &mut self.slots {
            s.hover = if s.aim > s.hover { (s.hover + d).min(s.aim) } else { (s.hover - d).max(s.aim) };
            s.press = if m.press_ms > 0.0 { (s.press - ms / m.press_ms).max(0.0) } else { 0.0 };
            s.dx = if (s.dx * settle).abs() < GLIDE_DONE { 0.0 } else { s.dx * settle };
            s.mag = s.mag_aim + (s.mag - s.mag_aim) * grow;
            if (s.mag - s.mag_aim).abs() < dims.mag_snap {
                s.mag = s.mag_aim;
            }
        }
    }

    /// The tiles grouped as they magnify together: Start alone when apart from the rest.
    fn group(&self, i: usize) -> std::ops::Range<usize> {
        match (self.gap > 0.0, i) {
            (true, 0) => 0..1,
            (true, _) => 1..self.slots.len(),
            _ => 0..self.slots.len(),
        }
    }

    /// How much wider tile `i` shows magnified.
    fn extra(&self, i: usize) -> f32 {
        let s = &self.slots[i];
        (s.mag - 1.0) * s.w
    }

    /// How far tile `i`'s middle moves to make room for the magnified ones.
    fn mag_shift(&self, i: usize) -> f32 {
        let g = self.group(i);
        shift(g.len(), i - g.start, |j| self.extra(g.start + j))
    }

    /// The hover as the tile shows it, 0 to 1: Netrunner's brackets close in steps.
    fn shown_hover(&self, s: &Slot) -> f32 {
        let (h, n) = (motion::ease(ARRIVE, s.hover), self.look.dims.bracket_steps);
        if self.moves.hover == "brackets" { (h * n).ceil() / n } else { h }
    }

    /// How high a raised tile rises, within the dock's window.
    fn rise(&self) -> f32 {
        let d = self.look.dims;
        self.look.px(match self.moves.hover {
            "lift" => d.rise,
            "lift2" => d.rise2,
            _ => 0.0,
        })
        .min(self.head + self.look.pad - dragged_y(self.look))
    }

    /// `pos`: where the window stands on the screens, for the glass under the plates.
    fn paint_base(&self, gpu: &Gpu, dc: &Dc, pos: (f32, f32)) -> Result<()> {
        let (l, sk, k, d) = (self.look, &self.sk, &self.ink, self.look.dims);
        let (top, bh) = (self.head, self.look.bar_h());
        if self.base.get().is_none() {
            let (fill, edge) = sk.plate_brushes(gpu, rect(0.0, top, self.w, bh), false, sk.bar_alpha())?;
            let m = self.margin;
            let spans = match self.parts() {
                Some((a, b)) => vec![(m, a - m), (b, self.w - m - b)],
                None => vec![(m, self.w - m * 2.0)],
            };
            let k = |w: f32| sk.bar_corner(bh, l.scale).min(w / 2.0);
            let plates = spans.into_iter().map(|(x, w)| Ok((x, w, Form::new(gpu, sk.family(), w, bh, k(w), 1.0)?))).collect::<Result<Vec<_>>>()?;
            let _ = self.base.set(Base { plates, fill, edge });
        }
        let Some(b) = self.base.get() else { return Ok(()) };
        let th = l.px(2.0).round().max(1.0);
        for (n, (x, w, form)) in b.plates.iter().enumerate() {
            // a magnified row spreads its plate with it
            let g = if self.parts().is_some() && n == 0 { 0..1 } else if self.parts().is_some() { 1..self.slots.len() } else { 0..self.slots.len() };
            let spread: f32 = g.map(|i| self.extra(i)).sum();
            let stretch = Matrix3x2::scale_around((w + spread) / w, 1.0, v(x + w / 2.0, 0.0));
            let glass = if bare(l, sk.family()) { None } else { crate::glass::brushes(gpu, sk, rect(*x, top, *w, bh), &(stretch * self.turn()), pos)? };
            turned(dc, stretch, || unsafe {
                match (l.skin, self.sk.family()) {
                    (Skin::Plate, Family::Netrunner) => {
                        let y = top + bh - 1.0;
                        if let Some(ticks) = &k.ticks {
                            ticks.SetTransform(&Matrix3x2::translation(*x, y - l.px(d.tick_h)));
                            dc.FillRectangle(&rect(*x, y - l.px(d.tick_h), *w, l.px(d.tick_h)), ticks);
                        }
                        dc.FillRectangle(&rect(*x, y, *w, 1.0), &b.edge);
                    }
                    (Skin::Plate, _) => {
                        for under in glass.iter().flat_map(|(wall, tint)| [wall, tint]) {
                            form.fill(dc, *x, top, under);
                        }
                        form.fill(dc, *x, top, &b.fill);
                        form.stroke(dc, *x, top, &b.edge, 1.0);
                        if let Some((from, len)) = sk.look.plate(1.0).mark {
                            dc.FillRectangle(&rect(x + w * from, top, w * len, 1.0), &k.accent);
                        }
                    }
                    (Skin::Strip, _) => {
                        for under in glass.iter().flat_map(|(wall, tint)| [wall, tint]) {
                            dc.FillRectangle(&rect(*x, top, *w, bh), under);
                        }
                        dc.FillRectangle(&rect(*x, top, *w, bh), &b.fill);
                        dc.FillRectangle(&rect(*x, top, *w, th), &b.edge);
                    }
                    (Skin::Line, _) => dc.FillRectangle(&rect(x + l.px(d.line_inset), top + bh - th, w - l.px(d.line_inset) * 2.0, th), &b.edge),
                    (Skin::Tiles, _) => {}
                }
            });
        }
        Ok(())
    }

    /// What lies behind a tile's icon, `h` raised: Corpo's lacquer fading in, Netrunner's reticle closing in, Neon's
    /// tube lighting up, Holo's glass catching the accent. `tube`: Neon's flicker while its app starts.
    #[allow(clippy::too_many_arguments)]
    fn ground(&self, dc: &Dc, form: &Form, x: f32, y: f32, w: f32, h: f32, on: bool, tube: Option<f32>) {
        let (l, sk, k, d) = (self.look, &self.sk, &self.ink, self.look.dims);
        let ic = l.icon;
        let solo = l.skin == Skin::Tiles;
        if self.moves.hover == "lift" && h > 0.0 {
            // the tile leaves its layers behind as it rises, the brightest on the dock
            let (t, up) = (sk.look.tiles(), self.rise() * h);
            for i in 1..=t.layers {
                let deep = i as f32 / t.layers as f32;
                unsafe { k.b.SetColor(&rgba(sk.accent(), h * deep * deep)) };
                form.stroke(dc, x, y + up * deep, &k.b, l.px(1.0));
            }
        }
        unsafe {
            match sk.family() {
                Family::Corpo => {
                    let a = if on || solo { 1.0 } else { h };
                    if a > 0.0 {
                        k.a.SetColor(&rgba(skin::hex(sk.look.roles.raised), a));
                        form.fill(dc, x, y, &k.a);
                    }
                    if on {
                        dc.FillRectangle(&rect(x + l.px(d.on_inset), y + ic - l.px(d.on_h), w - l.px(d.on_inset) * 2.0, l.px(d.on_h)), &k.accent);
                    }
                }
                Family::Netrunner => {
                    let inset = l.px(d.reticle) * h;
                    let r = rect(x + inset, y + inset, w - inset * 2.0, ic - inset * 2.0);
                    let e = d.reticle_frame;
                    if on {
                        dc.FillRectangle(&r, &k.tile);
                        k.b.SetColor(&rgba(sk.accent(), d.reticle_alpha));
                        dc.DrawRectangle(&rect(r.left + e, r.top + e, r.right - r.left - e * 2.0, r.bottom - r.top - e * 2.0), &k.b, 1.0, None);
                    }
                    k.a.SetColor(&if on { rgba(sk.accent(), 1.0) } else { mix(rgba(sk.text(), d.reticle_alpha), rgba(sk.accent(), 1.0), h) });
                    brackets(dc, r, l.px(d.bracket_arm), 1.0, &k.a);
                }
                Family::NeonStreet => {
                    form.fill(dc, x, y, &k.tile);
                    let lit = tube.unwrap_or(if on { 1.0 } else { h });
                    let m = l.px(d.glow);
                    if lit > 0.0 {
                        let halo = &k.halo[usize::from(!on)];
                        dc.DrawBitmap(halo, Some(&rect(x - m, y - m, w + 2.0 * m, ic + 2.0 * m)), lit, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                    }
                    let (rest, hot) = if on { (rgba(sk.accent(), 1.0), rgba(sk.accent(), 1.0)) } else { (rgba(sk.accent2(), d.rest_alpha), rgba(sk.accent2(), 1.0)) };
                    k.a.SetColor(&mix(rest, hot, lit));
                    form.stroke(dc, x, y, &k.a, l.px(d.tube_w));
                }
                Family::Holo => {
                    if on {
                        dc.DrawBitmap(&k.halo[0], Some(&rect(x + w * d.pool_x, y + ic - l.px(d.pool_y), w * (1.0 - d.pool_x * 2.0), l.px(d.pool_h))), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                        k.a.SetColor(&rgba(sk.accent(), d.front_alpha));
                        form.fill(dc, x, y, &k.a);
                    } else {
                        form.fill(dc, x, y, &k.tile);
                    }
                    k.a.SetColor(&mix(rgba(sk.text(), d.edge_mix[0]), rgba(sk.accent2(), d.edge_mix[1]), h));
                    form.stroke(dc, x, y, &k.a, 1.0);
                }
            }
        }
    }

    /// `pos`: where the window stands on the screens, for the glass under the plates.
    pub fn paint(&self, gpu: &Gpu, dc: &Dc, pos: (f32, f32)) -> Result<()> {
        turned(dc, self.turn(), || self.paint_turned(gpu, dc, pos))
    }

    fn paint_turned(&self, gpu: &Gpu, dc: &Dc, pos: (f32, f32)) -> Result<()> {
        self.paint_base(gpu, dc, pos)?;
        let turn = self.turn();
        let (l, k, mv, d) = (self.look, &self.ink, self.moves, self.look.dims);
        let ic = l.icon;
        let top = self.head + l.pad;
        let now = Instant::now();
        // the dragged tile is drawn last, over the others
        let dragged = self.drag.and_then(|(i, _)| self.app_slot(i));
        let mut tip = None;
        for n in (0..self.slots.len()).filter(|&n| Some(n) != dragged).chain(dragged) {
            let s = &self.slots[n];
            let held = Some(n) == dragged;
            let w = s.w;
            let x = self.drag.filter(|_| held).map_or(s.x + s.dx + self.mag_shift(n), |d| d.1);
            let h = if held { 1.0 } else { self.shown_hover(s) };
            let y = if held { self.head + dragged_y(l) } else { top - self.rise() * h };
            let (sway, sunk, seen) = self.reveal.get().map_or((0.0, 0.0, 1.0), |r| {
                revealed(&self.sk.look.opening(), r.share(), (n, self.slots.len()), r.way, |from| (x + w / 2.0 - from).abs() / (ic + l.pad))
            });
            let (wide, tall, drop) = press_scale(s.press, mv.press, &d);
            let up = (1.0 - motion::ease(ARRIVE, risen(n))) * self.h;
            let (cx, bottom) = (x + w / 2.0, y + ic);
            let mut m = Matrix3x2::scale_around(wide * s.mag, tall * s.mag, v(cx, bottom));
            if mv.hover == "tilt" && !held && h > 0.0 {
                m = tilted(s.tilt.0 * h, s.tilt.1 * h, cx, y + ic / 2.0, d.lean) * m;
            }
            if held {
                let (turn, grow) = (d.drag_turn, d.drag_grow);
                m = Matrix3x2::rotation_around(turn, v(cx, y + ic / 2.0)) * Matrix3x2::scale_around(grow, grow, v(cx, y + ic / 2.0)) * m;
            }
            let on_screen = self.window_at(cx, y + ic / 2.0);
            let lit_pose = crate::anim::Pose { alpha: woken(n, (pos.0 + on_screen.0, pos.1 + on_screen.1)) * seen, dx: 0.0, reveal: 1.0, scale: 1.0 };
            let around = rect(-self.w, -self.h, self.w * 3.0, self.h * 3.0);
            turned(dc, m * Matrix3x2::translation(sway * ic, up + sunk * ic + l.px(drop)), || crate::anim::posed(dc, around, lit_pose, l.scale, |dc| {
                let r = rect(x, y, w, ic);
                let ground = |on: bool, tube: Option<f32>| {
                    if let Some(form) = &s.form {
                        self.ground(dc, form, x, y, w, h, on, tube);
                    }
                };
                match &s.tile {
                    Tile::Sep => unsafe {
                        let sh = ic - l.px(d.sep_short);
                        dc.FillRectangle(&rect(x + l.px(d.sep_x), top + (ic - sh) / 2.0, l.px(1.0).max(1.0), sh), &k.sep);
                    },
                    Tile::Start(doc) => {
                        ground(false, None);
                        let sz = l.px(d.start) * l.art;
                        let emblem = || draw_svg(dc, doc, x + (w - sz) / 2.0, y + (ic - sz) / 2.0);
                        upright(dc, &turn, x + w / 2.0, y + ic / 2.0, || {
                            let played = self.logo.as_ref().zip(self.logo_at).is_some_and(|(g, at)| {
                                let seed = (at - self.born).as_millis() as u32;
                                g.flicker(dc, now.saturating_duration_since(at).as_secs_f32() * 1000.0, x + w / 2.0, y + ic / 2.0, seed, emblem)
                            });
                            if !played {
                                emblem();
                            }
                        });
                    }
                    Tile::App(i) => {
                        let a = &self.apps[*i];
                        let m = &self.marks_of(*i, now);
                        let launched = m.launching.filter(|_| !mv.launch.is_empty()).map(|t| (now - t).as_secs_f32() * 1000.0);
                        ground(a.on, launched.filter(|_| mv.launch == "tube").map(|t| tube_lap(t, &d)));
                        if h > 0.0 && !held {
                            hover_mark(dc, k, l, &self.sk, r, mv.hover, h, s.tilt.1 / d.tilt);
                        }
                        match launched.filter(|_| mv.launch == "materialize") {
                            Some(t) => unsafe {
                                let (p, built) = ((t % d.materialize_ms) / d.materialize_ms, self.sk.look.tiles());
                                let ghost = crate::anim::Pose { alpha: built.ghost, ..lit_pose };
                                crate::anim::posed(dc, around, ghost, l.scale, |dc| Ok(upright(dc, &turn, x + w / 2.0, y + ic / 2.0, || a.art.draw(dc, x + w / 2.0, y + ic / 2.0, &k.text))))?;
                                dc.PushAxisAlignedClip(&rect(x, y + ic * (1.0 - p), w, ic * p), D2D1_ANTIALIAS_MODE_ALIASED);
                                upright(dc, &turn, x + w / 2.0, y + ic / 2.0, || a.art.draw(dc, x + w / 2.0, y + ic / 2.0, &k.text));
                                dc.PopAxisAlignedClip();
                                k.b.SetColor(&rgba(theme::global().desk().glare, 1.0 - p * p));
                                dc.FillRectangle(&rect(x, y + ic * (1.0 - p), w, l.px(built.front)), &k.b);
                            },
                            None => upright(dc, &turn, x + w / 2.0, y + ic / 2.0, || a.art.draw(dc, x + w / 2.0, y + ic / 2.0, &k.text)),
                        }
                        match launched {
                            Some(t) => launch_mark(dc, k, l, &self.sk, s.form.as_ref(), r, mv.launch, t),
                            None if a.run => windows_mark(dc, k, l, self.sk.family(), r, m.windows, a.on),
                            None => {}
                        }
                        if m.progress != marks::Progress::Off {
                            progress_mark(dc, k, l, &self.sk, r, m.progress, beat(now - self.born));
                        }
                        if let Some(t) = m.attention.filter(|_| !mv.attention.is_empty()) {
                            attention_mark(dc, k, l, &self.sk, s.form.as_ref(), r, mv.attention, now - t);
                        }
                        if let Some(bmp) = &a.badge {
                            let bs = badge_size(l);
                            let (bx, by) = badge_at(l, r);
                            upright(dc, &turn, bx + bs / 2.0, by + bs / 2.0, || badge_mark(dc, k, l, self.sk.family(), r, bmp));
                        }
                        if s.press > 0.0 {
                            press_mark(dc, k, l, &self.sk, s.form.as_ref(), r, mv.press, s.press);
                        }
                        if h > 0.0 && !held {
                            tip = self.tips.get(*i).map(|t| (t, x + w / 2.0, y, h));
                        }
                    }
                    &Tile::Folder { ref art, ref label, icon: sz, beside } => {
                        ground(false, None);
                        let full = l.px(d.glyph) * l.art;
                        match label {
                            Some(t) if beside => {
                                let left = x + (w - sz - l.px(d.folder_gap) - t.w) / 2.0;
                                upright(dc, &turn, x + w / 2.0, y + ic / 2.0, || {
                                    crate::bar::draw_svg_at(dc, art, left, y + (ic - sz) / 2.0, sz / full);
                                    t.draw(dc, left + sz + l.px(d.folder_gap), y + (ic - t.h) / 2.0, &k.dim);
                                });
                            }
                            _ => {
                                // half the inset on each side: the label's baseline is already clear of its box's bottom
                                let under = label.as_ref().map_or(0.0, |t| l.px(d.folder_gap) + t.baseline());
                                let top = y + (ic - sz - under) / 2.0;
                                upright(dc, &turn, x + w / 2.0, y + ic / 2.0, || {
                                    // the picture was made at the full size: it shrinks with the room, or it eats the gap
                                    crate::bar::draw_svg_at(dc, art, x + (w - sz) / 2.0, top, sz / full);
                                    if let Some(t) = label {
                                        t.draw(dc, x + (w - t.w) / 2.0, top + sz + l.px(d.folder_gap), &k.dim);
                                    }
                                });
                            }
                        }
                    }
                    Tile::Lead { art, label } => {
                        ground(false, None);
                        let sz = l.px(d.glyph) * l.art;
                        match label {
                            Some(t) => upright(dc, &turn, x + w / 2.0, y + ic / 2.0, || {
                                draw_svg(dc, art, x + l.px(d.lead_x), y + (ic - sz) / 2.0);
                                let tx = x + l.px(d.lead_text) + sz;
                                match &self.typed {
                                    None => t.draw(dc, tx, y + (ic - t.h) / 2.0, &k.dim),
                                    Some(typed) => {
                                        let field = rect(tx, y, x + w - l.px(d.lead_end) - tx, ic);
                                        unsafe { dc.PushAxisAlignedClip(&field, D2D1_ANTIALIAS_MODE_ALIASED) };
                                        // the end of a long query stays in sight, by the caret
                                        let end = typed.as_ref().map_or(tx, |q| {
                                            let qx = tx.min(field.right - l.px(d.lead_room) - q.w);
                                            q.draw(dc, qx, y + (ic - q.h) / 2.0, &k.text);
                                            qx + q.w
                                        });
                                        unsafe {
                                            if self.caret {
                                                dc.FillRectangle(&rect(end + l.px(d.caret_gap), y + ic / 2.0 - l.px(d.caret_half), l.px(d.caret_w), 2.0 * l.px(d.caret_half)), &k.accent);
                                            }
                                            dc.PopAxisAlignedClip();
                                        }
                                    }
                                }
                            }),
                            None => {
                                // a large glyph step stays inside its tile
                                let fit = sz.min(ic - l.px(d.folder_inset) * 2.0);
                                upright(dc, &turn, x + w / 2.0, y + ic / 2.0, || crate::bar::draw_svg_at(dc, art, x + (w - fit) / 2.0, y + (ic - fit) / 2.0, fit / sz))
                            }
                        }
                    }
                }
                Ok(())
            }))?;
        }
        if let Some((t, cx, y, h)) = tip {
            unsafe { k.a.SetColor(&rgba(self.sk.ink(), h)) };
            let cy = y - l.px(d.tip_gap) - if vertical(self.side) { t.w } else { t.h } / 2.0;
            upright(dc, &turn, cx, cy, || t.draw(dc, cx - t.w / 2.0, cy - t.h / 2.0, &k.a));
        }
        Ok(())
    }
}

/// A dock with no plate under its tiles, straight on the wallpaper.
fn bare(l: Look, f: Family) -> bool {
    matches!((l.skin, f), (Skin::Plate, Family::Netrunner) | (Skin::Line | Skin::Tiles, _))
}

/// The dock's skin on `screen`: a dock with no plate takes the ink that reads on the wallpaper along its edge.
pub fn skin_on(look: Look, screen: windows::Win32::Foundation::RECT) -> skin::Skin {
    let sk = crate::glass::bare_on(skin::Skin::of(Element::Dock), screen);
    if bare(look, sk.family()) { sk.on_wall(edge_band(screen, look), (0.0, 0.0)) } else { sk }
}

/// The band along the dock's edge of `screen`, as deep as the dock stands out of it.
fn edge_band(screen: windows::Win32::Foundation::RECT, l: Look) -> D2D_RECT_F {
    let (x0, y0, x1, y1) = (screen.left as f32, screen.top as f32, screen.right as f32, screen.bottom as f32);
    let d = l.lift + l.bar_h();
    match l.bar_side {
        Side::Bottom => D2D_RECT_F { left: x0, top: y1 - d, right: x1, bottom: y1 },
        Side::Top => D2D_RECT_F { left: x0, top: y0, right: x1, bottom: y0 + d },
        Side::Left => D2D_RECT_F { left: x0, top: y0, right: x0 + d, bottom: y1 },
        Side::Right => D2D_RECT_F { left: x1 - d, top: y0, right: x1, bottom: y1 },
    }
}

/// From a dock laid out along the bottom edge, `h` deep, to one on `side`.
fn turn(side: Side, h: f32) -> Matrix3x2 {
    let m = |a, b, c, d, e, f| Matrix3x2 { M11: a, M12: b, M21: c, M22: d, M31: e, M32: f };
    match side {
        Side::Bottom => m(1.0, 0.0, 0.0, 1.0, 0.0, 0.0),
        Side::Top => m(1.0, 0.0, 0.0, -1.0, 0.0, h),
        Side::Left => m(0.0, 1.0, -1.0, 0.0, h, 0.0),
        Side::Right => m(0.0, 1.0, 1.0, 0.0, 0.0, 0.0),
    }
}

/// Draws an icon or a text centred at (`cx`, `cy`) of the layout the right way up whatever side the dock is on.
fn upright(dc: &Dc, turn: &Matrix3x2, cx: f32, cy: f32, draw: impl FnOnce()) {
    if turn.M11 == 1.0 && turn.M22 == 1.0 {
        return draw();
    }
    let back = Matrix3x2 { M11: turn.M11, M12: turn.M21, M21: turn.M12, M22: turn.M22, M31: 0.0, M32: 0.0 };
    turned(dc, Matrix3x2::translation(-cx, -cy) * back * Matrix3x2::translation(cx, cy), draw);
}

/// The most the row spreads at each end as it magnifies: half its growth with the pointer over the worst tile.
fn spread(slots: &[Slot], scale: f32, d: &DockDims) -> f32 {
    let centre = |s: &Slot| s.x + s.w / 2.0;
    let grows = |s: &Slot| !matches!(s.tile, Tile::Sep);
    slots
        .iter()
        .filter(|s| grows(s))
        .map(|u| slots.iter().filter(|s| grows(s)).map(|s| (magnified(centre(s) - centre(u), scale, d) - 1.0) * s.w).sum::<f32>() / 2.0)
        .fold(0.0, f32::max)
}

/// The place app `k` had before the app at `from` moved to `to`.
fn came_from(k: usize, from: usize, to: usize) -> usize {
    match k {
        _ if k == to => from,
        _ if from < to => k + 1,
        _ => k - 1,
    }
}

/// The beats gone by in `t`.
fn beat(t: Duration) -> u32 {
    (t.as_millis() / marks::BEAT_MS as u128) as u32
}

/// A clicked tile's width, its height and its drop in DIP as the press slot's `variant` plays it, `p` from 1 (just
/// clicked) to 0; it shrinks toward the dock's floor.
fn press_scale(p: f32, variant: &str, d: &DockDims) -> (f32, f32, f32) {
    let q = p * p;
    let even = |k: f32| (k, k, 0.0);
    match variant {
        // down, then past its place and back
        "dip" => even(1.0 - d.dip * q * (std::f32::consts::PI * theme::of(Element::Dock).tiles().swing * (1.0 - p) / 2.0).cos()),
        // pushed into the dock
        "dip96" => (1.0 - d.dip96 * q, 1.0 - d.dip96 * q, d.drop * q),
        "tighten" => even(1.0 - d.tighten * (p * 2.0).ceil() / 2.0),
        // the neon tube swells, the squash flattens and springs back within the press
        "pop" => even(1.0 + d.pop * q),
        "squash" => {
            let k = d.squash * (std::f32::consts::PI * p).sin();
            (1.0 + k / 2.0, 1.0 - k, 0.0)
        }
        _ => even(1.0),
    }
}

/// How small a held button shows: half as far as a clicked tile at its smallest, as it stays so.
pub fn held() -> f32 {
    (1.0 + press_scale(1.0, Moves::read().press, &theme::of(Element::Dock).dock()).0) / 2.0
}

/// What the hover slot's `variant` adds to a tile hovered by `h`: an accent bar opening under it, brackets closing on
/// it, light under it, or a reflection sliding away from the pointer, which is `aside` of its middle. The other choice
/// moves the tile itself.
#[allow(clippy::too_many_arguments)]
fn hover_mark(dc: &Dc, k: &Ink, l: Look, sk: &skin::Skin, r: D2D_RECT_F, variant: &str, h: f32, aside: f32) {
    let (w, tall, d, t) = (r.right - r.left, r.bottom - r.top, l.dims, sk.look.tiles());
    let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let glare = theme::global().desk().glare;
    match variant {
        "lift2" => unsafe {
            let bar = rect(cx - w * h / 2.0, r.bottom, w * h, l.px(d.hover_bar));
            dc.FillRectangle(&bar, &k.accent);
            k.b.SetColor(&rgba(glare, t.white * (1.0 - h)));
            dc.FillRectangle(&bar, &k.b);
            let tick = l.px(t.tick) * ((h - t.locks) / (1.0 - t.locks)).max(0.0);
            for x in [bar.left, bar.right - l.px(1.0)] {
                dc.FillRectangle(&rect(x, bar.bottom - tick, l.px(1.0), tick), &k.accent);
            }
        },
        "grow" => {
            if let Some(under) = &k.under {
                let (size, m) = (unsafe { under.GetSize() }, w * t.under);
                unsafe { dc.DrawBitmap(under, Some(&rect(r.left - m, r.bottom - size.height / 2.0, w + 2.0 * m, size.height)), h, D2D1_INTERPOLATION_MODE_LINEAR, None, None) };
            }
        }
        "tilt" => unsafe {
            let band = w * t.gloss;
            let x = cx - band / 2.0 - aside * w / 2.0;
            k.gloss.SetTransform(&Matrix3x2::translation(x, r.top));
            k.gloss.SetOpacity(h);
            dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            dc.FillRectangle(&r, &k.gloss);
            dc.PopAxisAlignedClip();
        },
        "brackets" => {
            let o = l.px(d.close_from) * (1.0 - h) + l.px(1.0);
            unsafe { k.b.SetColor(&rgba(sk.accent(), 1.0)) };
            brackets(dc, rect(r.left - o, r.top - o, w + 2.0 * o, r.bottom - r.top + 2.0 * o), l.px(d.bracket_arm), l.px(2.0), &k.b);
            if h < 1.0 {
                let (far, near, th) = (w * t.aim, w * t.aim * h, l.px(1.0));
                unsafe {
                    for line in [rect(r.left - o + near, cy, far - near, th), rect(r.right + o - far, cy, far - near, th), rect(cx, r.top - o + near, th, far - near), rect(cx, r.bottom + o - far, th, far - near)] {
                        dc.FillRectangle(&line, &k.b);
                    }
                    k.b.SetColor(&rgba(sk.accent(), t.veil * (1.0 - h)));
                    dc.FillRectangle(&rect(r.left, r.top, w, tall), &k.b);
                }
            }
        }
        _ => {}
    }
}

/// `form` over `r` drawn `k` times its size about its middle.
fn printed(dc: &Dc, form: &Form, r: D2D_RECT_F, k: f32, b: &ID2D1Brush, w: f32) {
    turned(dc, Matrix3x2::scale_around(k, k, v((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)), || form.stroke(dc, r.left, r.top, b, w));
}

/// A lit tube along `form`: its line and the halo around it.
fn neon(dc: &Dc, k: &Ink, l: Look, t: &TileDims, form: &Form, r: D2D_RECT_F, colour: u32, a: f32) {
    for &(w, light) in t.halo {
        unsafe { k.b.SetColor(&rgba(colour, a * light)) };
        form.stroke(dc, r.left, r.top, &k.b, l.px(w));
    }
}

/// What the press slot's `variant` adds to a tile clicked, `p` from 1 to 0: the print of a seal, brackets clamping, a
/// tube surging, ripples in glass.
#[allow(clippy::too_many_arguments)]
fn press_mark(dc: &Dc, k: &Ink, l: Look, sk: &skin::Skin, form: Option<&Form>, r: D2D_RECT_F, variant: &str, p: f32) {
    let (t, gone, Some(form)) = (sk.look.tiles(), 1.0 - p, form) else { return };
    let ripple = |colour: u32, late: f32| {
        let q = (gone - late) / (1.0 - late);
        if q > 0.0 {
            unsafe { k.b.SetColor(&rgba(colour, 1.0 - q)) };
            printed(dc, form, r, 1.0 + t.print * motion::ease(ARRIVE, q), &k.b, l.px(t.print_w));
        }
    };
    match variant {
        "dip96" => {
            unsafe { k.b.SetColor(&rgba(sk.accent(), t.mark * (1.0 - gone / t.marked).max(0.0))) };
            form.fill(dc, r.left, r.top, &k.b);
            ripple(sk.accent(), 0.0);
        }
        "tighten" => {
            let held = (p * 2.0).ceil() / 2.0;
            let o = l.px(t.clamp) * (1.0 - held);
            unsafe { k.b.SetColor(&rgba(sk.accent(), t.veil * held)) };
            form.fill(dc, r.left, r.top, &k.b);
            unsafe { k.b.SetColor(&rgba(sk.accent(), 1.0)) };
            brackets(dc, rect(r.left - o, r.top - o, r.right - r.left + 2.0 * o, r.bottom - r.top + 2.0 * o), l.px(l.dims.bracket_arm), l.px(2.0), &k.b);
        }
        "pop" => {
            neon(dc, k, l, &t, form, r, sk.accent2(), p);
            unsafe { k.b.SetColor(&rgba(theme::global().desk().glare, t.veil * p * p)) };
            form.fill(dc, r.left, r.top, &k.b);
        }
        "squash" => {
            ripple(sk.accent(), 0.0);
            ripple(sk.accent2(), t.next);
        }
        _ => {}
    }
}

/// The point `p` of the way round `r`, clockwise from its top left corner.
fn on_rim(r: D2D_RECT_F, p: f32) -> (f32, f32) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let d = p.rem_euclid(1.0) * 2.0 * (w + h);
    if d < w {
        (r.left + d, r.top)
    } else if d < w + h {
        (r.right, r.top + d - w)
    } else if d < w + h + w {
        (r.right - (d - w - h), r.bottom)
    } else {
        (r.left, r.bottom - (d - w - h - w))
    }
}

/// Where a dragged tile rides, lifted off the others but inside the dock.
fn dragged_y(l: Look) -> f32 {
    l.px(1.0)
}


/// One mark per window under an open app's icon, three at most: Corpo's dots, Netrunner's dashes, Neon's lit pills,
/// Holo's glowing points; the accent for the app in front.
fn windows_mark(dc: &Dc, k: &Ink, l: Look, f: Family, r: D2D_RECT_F, n: usize, on: bool) {
    let n = n.clamp(1, l.dims.windows_max);
    let [w, h, gap] = l.dims.windows.map(|v| l.px(v));
    let span = w * n as f32 + gap * (n - 1) as f32;
    let (x0, y) = ((r.left + r.right - span) / 2.0, r.bottom + (l.pad - h) / 2.0);
    let b = match (f, on) {
        (_, true) => &k.accent,
        (Family::NeonStreet, false) => &k.accent2,
        _ => &k.dim,
    };
    for i in 0..n {
        let d = rect(x0 + i as f32 * (w + gap), y, w, h);
        unsafe {
            match f {
                Family::NeonStreet | Family::Holo => dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: d, radiusX: h / 2.0, radiusY: h / 2.0 }, b),
                _ => dc.FillRectangle(&d, b),
            }
        }
    }
}

/// A started app with no window yet, as the launch slot's `variant` plays it `t` ms in: Corpo's line sweeping under
/// the icon, Netrunner's three squares lit in turn over it, Neon's tube striking around it; Holo's materializing icon
/// draws with the tile.
#[allow(clippy::too_many_arguments)]
fn launch_mark(dc: &Dc, k: &Ink, l: Look, sk: &skin::Skin, form: Option<&Form>, r: D2D_RECT_F, variant: &str, t: f32) {
    let d = l.dims;
    let (cx, cy, more) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0, sk.look.tiles());
    let glare = theme::global().desk().glare;
    let fill = |c: u32, a: f32| {
        if let Some(form) = form {
            unsafe { k.b.SetColor(&rgba(c, a)) };
            form.fill(dc, r.left, r.top, &k.b);
        }
    };
    unsafe {
        match variant {
            "loadline" => {
                let (span, high) = (r.right - r.left, l.px(d.load_h));
                let (seg, y) = (span / 2.0, r.bottom - high);
                let x = r.left - seg + (span + seg) * (t % 1000.0) / 1000.0;
                let line = rect(r.left, y, span, high);
                dc.PushAxisAlignedClip(&line, D2D1_ANTIALIAS_MODE_ALIASED);
                dc.FillRectangle(&line, &k.sep);
                let part = seg / more.trail as f32;
                for i in 0..more.trail {
                    k.b.SetColor(&rgba(sk.accent(), (i + 1) as f32 / more.trail as f32));
                    dc.FillRectangle(&rect(x + i as f32 * part, y, part, high), &k.b);
                }
                k.b.SetColor(&rgba(glare, 1.0));
                dc.FillRectangle(&rect(x + seg - l.px(more.head), y, l.px(more.head), high), &k.b);
                dc.PopAxisAlignedClip();
            }
            "squares" => {
                let (sz, gap) = (l.px(d.square), l.px(d.square_gap));
                let beats = t / d.square_ms;
                fill(sk.surface(), d.squares_veil);
                for i in 0..d.squares {
                    let at = rect(cx - d.squares as f32 / 2.0 * sz - gap + i as f32 * (sz + gap), cy - sz / 2.0, sz, sz);
                    dc.FillRectangle(&at, &k.dim);
                    // lit at once on its beat, then dying until the next
                    let since = (beats - i as f32).rem_euclid(d.squares as f32) / d.squares as f32;
                    if beats >= i as f32 {
                        k.b.SetColor(&rgba(sk.accent(), (1.0 - since) * (1.0 - since)));
                        dc.FillRectangle(&at, &k.b);
                    }
                }
            }
            "tube" => {
                let lit = tube_lap(t, &d);
                fill(sk.accent2(), d.mark_fill * lit);
                if let Some(form) = form {
                    neon(dc, k, l, &more, form, r, sk.accent2(), lit);
                    let p = t / more.round_ms;
                    k.b.SetColor(&rgba(glare, lit));
                    for i in 0..more.trail {
                        let at = |n: usize| on_rim(r, p - more.spark * n as f32 / more.trail as f32);
                        let (a, b) = (at(i), at(i + 1));
                        dc.DrawLine(v(a.0, a.1), v(b.0, b.1), &k.b, l.px(more.print_w), None);
                    }
                }
            }
            _ => {}
        }
    }
}

/// How far Alt+Tab's selection has moved at `p` of its glide, as the move slot plays `variant`: the jump in `places`
/// whole steps, the neon bar at an even pace, the halo settling, the glide arriving.
fn glided(variant: &str, p: f32, places: f32) -> f32 {
    match variant {
        "jump" => (p * places).ceil() / places,
        "bar" => p,
        "halo" => motion::ease(motion::SETTLE, p),
        _ => motion::ease(ARRIVE, p),
    }
}

/// Neon's tube striking again and again while its app starts: its light, 0 to 1.
fn tube_lap(t: f32, d: &DockDims) -> f32 {
    let p = (t % d.tube_period) / d.tube_period;
    d.tube_keys.iter().rev().find(|k| k.0 <= p).map_or(1.0, |k| k.1)
}

/// The colour of a progress bar: the accent while it runs, dim while paused, the danger colour on an error.
fn progress_colour(sk: &skin::Skin, p: marks::Progress) -> u32 {
    match p {
        marks::Progress::Paused(_) => sk.dim(),
        marks::Progress::Error(_) => sk.danger(),
        _ => sk.accent(),
    }
}

/// A progress bar along the inside of the tile's bottom edge, in ten blocks for Netrunner; an indeterminate one is a
/// block running along it.
fn progress_mark(dc: &Dc, k: &Ink, l: Look, sk: &skin::Skin, r: D2D_RECT_F, p: marks::Progress, step: u32) {
    let d = l.dims;
    let (x0, w, y, h) = (r.left + l.px(d.progress_inset), r.right - r.left - l.px(d.progress_inset) * 2.0, r.bottom - l.px(d.progress_y), l.px(d.progress_h));
    unsafe {
        k.b.SetColor(&rgba(sk.text(), d.progress_alpha));
        dc.FillRectangle(&rect(x0, y, w, h), &k.b);
        k.b.SetColor(&rgba(progress_colour(sk, p), 1.0));
        let (n, run) = (d.blocks, d.busy_len);
        let (from, len) = match p {
            marks::Progress::Busy => ((step % n as u32) as f32 / n * w * (1.0 + run) - w * run, w * run),
            _ if sk.family() == Family::Netrunner => (0.0, w * (p.done() * n).floor() / n),
            _ => (0.0, w * p.done()),
        };
        let (a, b) = ((x0 + from).max(x0), (x0 + from + len).min(x0 + w));
        if b > a {
            dc.FillRectangle(&rect(a, y, b - a, h), &k.b);
        }
    }
}

/// A request for attention blinks four times, then stays lit.
fn attention_lit(t: Duration, d: &DockDims) -> bool {
    t >= marks::BLINK || (t.as_millis() / d.blink_ms as u128) % 2 == 0
}

/// A window asks for attention, as the attention slot's `variant` plays it `t` after: Corpo's amber line over the
/// tile, Netrunner's red brackets blinking fast, Neon's tube buzzing, Holo's sheen sweeping across. Each settles
/// within `marks::BLINK` and stays until the window comes forward.
#[allow(clippy::too_many_arguments)]
fn attention_mark(dc: &Dc, k: &Ink, l: Look, sk: &skin::Skin, form: Option<&Form>, r: D2D_RECT_F, variant: &str, t: Duration) {
    let (ms, settled, d) = (t.as_secs_f32() * 1000.0, t >= marks::BLINK, l.dims);
    let (warn, more) = (skin::hex(sk.look.roles.warn), sk.look.tiles());
    unsafe {
        match variant {
            "redbrk" => {
                if settled || ms >= d.fast_until || (ms / d.fast_ms) as u32 % 2 == 0 {
                    k.b.SetColor(&rgba(sk.danger(), 1.0));
                    // thrown onto the tile at each beat
                    let left = if settled || ms >= d.fast_until { 0.0 } else { 1.0 - (ms % d.fast_ms) / d.fast_ms };
                    let o = l.px(d.alarm_out + more.thrown * left * left);
                    brackets(dc, rect(r.left - o, r.top - o, r.right - r.left + 2.0 * o, r.bottom - r.top + 2.0 * o), l.px(d.bracket_arm), l.px(2.0), &k.b);
                }
            }
            "buzz" => {
                let p = (ms % d.buzz_period) / d.buzz_period;
                let a = if settled { 1.0 } else { d.buzz_keys.iter().rev().find(|k| k.0 <= p).map_or(1.0, |k| k.1) };
                let off = if settled { 0.0 } else { l.px(more.shake.iter().rev().find(|k| k.0 <= p).map_or(0.0, |k| k.1)) };
                if let Some(form) = form {
                    neon(dc, k, l, &more, form, rect(r.left + off, r.top, r.right - r.left, r.bottom - r.top), sk.danger(), a);
                }
            }
            "sheen" => {
                k.b.SetColor(&rgba(warn, 1.0));
                if let Some(form) = form {
                    form.stroke(dc, r.left, r.top, &k.b, 1.0);
                }
                if !settled {
                    let (w, band) = (r.right - r.left, l.px(d.sheen_band));
                    let p = (ms % d.sheen_period) / d.sheen_period;
                    dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    // a second one crosses it the other way
                    for p in [p, 1.0 - p - more.again] {
                        k.sheen.SetTransform(&Matrix3x2::translation(r.left - band + (w + band) * p, 0.0));
                        dc.FillRectangle(&r, &k.sheen);
                    }
                    dc.PopAxisAlignedClip();
                }
            }
            _ => {
                let q = if settled { 1.0 } else { (ms % d.blink_ms) / d.blink_ms };
                let lit = attention_lit(t, &d);
                if let Some(form) = form.filter(|_| lit) {
                    k.b.SetColor(&rgba(warn, d.mark_fill * if settled { 1.0 } else { 1.0 - q / 2.0 }));
                    form.fill(dc, r.left, r.top, &k.b);
                }
                k.b.SetColor(&rgba(warn, if lit { 1.0 } else { more.between }));
                let open = if lit { motion::ease(ARRIVE, (q / more.opens).min(1.0)) } else { 1.0 };
                let half = (r.right - r.left - l.px(d.amber_inset) * 2.0) / 2.0 * open;
                dc.FillRectangle(&rect((r.left + r.right) / 2.0 - half, r.top - l.px(d.amber_y), 2.0 * half, l.px(d.amber_h)), &k.b);
            }
        }
    }
}

fn badge_size(l: Look) -> f32 {
    (l.icon * l.dims.badge).round()
}

/// The app's overlay icon (an unread count, a status) at the tile's top right corner: on Corpo's accent plate,
/// between Netrunner's brackets, on Neon's lit disc, on Holo's glass.
fn badge_at(l: Look, r: D2D_RECT_F) -> (f32, f32) {
    (r.right - badge_size(l) + l.px(l.dims.badge_out), r.top - l.px(l.dims.badge_out))
}

fn badge_mark(dc: &Dc, k: &Ink, l: Look, f: Family, r: D2D_RECT_F, bmp: &ID2D1Bitmap1) {
    let (bs, d) = (badge_size(l), l.dims);
    let (x, y) = badge_at(l, r);
    unsafe {
        match f {
            Family::Netrunner => brackets(dc, rect(x, y, bs, bs), l.px(d.badge_arm), 1.0, &k.accent2),
            Family::Holo => {
                k.b.SetColor(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: d.badge_alpha });
                k.badge.fill(dc, x, y, &k.b);
                k.badge.stroke(dc, x, y, &k.sep, 1.0);
            }
            _ => k.badge.fill(dc, x, y, &k.accent),
        }
    }
    let inset = l.px(d.badge_inset);
    unsafe { dc.DrawBitmap(bmp, Some(&rect(x + inset, y + inset, bs - inset * 2.0, bs - inset * 2.0)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) };

}

/// The box `p` of the way from `a` to `b`.
fn between(a: D2D_RECT_F, b: D2D_RECT_F, p: f32) -> D2D_RECT_F {
    let at = |a: f32, b: f32| a + (b - a) * p;
    D2D_RECT_F { left: at(a.left, b.left), top: at(a.top, b.top), right: at(a.right, b.right), bottom: at(a.bottom, b.bottom) }
}

fn mix(a: D2D1_COLOR_F, b: D2D1_COLOR_F, t: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: a.a + (b.a - a.a) * t }
}

/// How the previews are laid out: an app's cards above its tile, and Alt+Tab as each family shows it.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Layout {
    Cards,
    /// Corpo: one strip of small cards, target-lock brackets gliding to the one chosen.
    Ribbon,
    /// Netrunner: a list of the windows beside a big preview of the chosen one.
    List,
    /// Neon: the cards in a row sliding under a fixed middle.
    Carousel,
    /// Holo: the cards fanned out in depth around the chosen one.
    Fan,
}

/// Live previews of windows: an app's above its tile, or all of them for Alt+Tab. The pictures are DWM thumbnails laid
/// over `thumb` slots; this draws the frame, the titles, the close buttons and the app icon a minimized window shows
/// instead of its picture.
pub struct Peek {
    look: Look,
    sk: skin::Skin,
    d: PeekDims,
    layout: Layout,
    /// One per window.
    arts: Vec<Art>,
    titles: Vec<Text>,
    close: ID2D1SvgDocument,
    /// Netrunner's close button, `[x]`.
    close_text: Option<Text>,
    cells: Vec<D2D_RECT_F>,
    /// The cards' size against the full one: they shrink to fit the screen.
    k: f32,
    /// The cell under the pointer, and whether the pointer is on its close button.
    pub hover: Option<(usize, bool)>,
    /// The card Alt+Tab's keys stand on.
    selected: Option<usize>,
    /// Where the selection glides from, since when, as the move slot plays (variant, ms).
    moved: (f32, Instant),
    glide: (&'static str, f32),
    short: std::cell::Cell<bool>,
    /// Where the mark on the frame's edge toward the bar points, along that edge: the tile the previews belong to.
    pub anchor: Option<f32>,
    /// The bar's side, and the room between the frame and the bar for that mark.
    side: Side,
    foot: f32,
    pub w: f32,
    pub h: f32,
}

/// The width of `cols` previews side by side.
pub fn peek_w(look: Look, cols: usize) -> f32 {
    let d = theme::of(Element::Dock).peek();
    look.px(d.gap * 2.0 + cols as f32 * (d.cell.0 + d.gap) - d.gap)
}

/// A card of the carousel or the fan as it shows `o` places from the selection (a fraction while it glides): its
/// box with its middle at `cx` across a window and its top at `top`, and its opacity; `None` when too far to show.
fn spun(d: &PeekDims, layout: Layout, o: f32, cx: f32, top: f32, scale: f32) -> Option<(D2D_RECT_F, f32)> {
    let a = o.abs();
    let (w, h, k, x, alpha) = match layout {
        Layout::Carousel => {
            let (cw, ch, step) = d.carousel;
            let k = 1.0 - a.min(1.0) * d.shrink;
            (cw, ch, k, o * step, 1.0 - (a * d.fade).min(1.0))
        }
        _ => {
            let (cw, ch, step) = d.fan;
            // each place deeper in the perspective and turned further
            let k = d.perspective / (d.perspective + d.depth * a);
            let turn = (o * d.turn).clamp(-d.turn_max, d.turn_max).to_radians().cos();
            (cw * turn, ch, k, o * step * k, 1.0 - a * d.fan_fade)
        }
    };
    if alpha <= d.min_alpha || a > d.places {
        return None;
    }
    let (w, h) = (w * k * scale, h * k * scale);
    let mid = top + match layout {
        Layout::Carousel => d.carousel.1,
        _ => d.fan.1,
    } * scale / 2.0;
    Some((rect(cx + x * scale - w / 2.0, mid - h / 2.0, w, h), alpha))
}

impl Peek {
    /// `e`: the dock's previews show cards in rows beside the tile, its bar on `side`, Alt+Tab as its family lays it
    /// out; within `aw` x `ah` pixels, the cards smaller when they do not fit.
    pub fn new(gpu: &Gpu, look: Look, e: Element, side: Side, arts: Vec<Art>, titles: &[String], aw: f32, ah: f32) -> Result<Self> {
        let sk = skin::Skin::of(e);
        let (f, d) = (sk.family(), sk.look.peek());
        let layout = match (e, f) {
            (Element::AltTab, Family::Corpo) => Layout::Ribbon,
            (Element::AltTab, Family::Netrunner) => Layout::List,
            (Element::AltTab, Family::NeonStreet) => Layout::Carousel,
            (Element::AltTab, Family::Holo) => Layout::Fan,
            _ => Layout::Cards,
        };
        let l = look;
        let n = titles.len().max(1);
        let foot = if layout == Layout::Cards && f != Family::Corpo { l.px(d.foot) } else { 0.0 };
        let grid = |pad: f32, cw: f32, ch: f32, gap: f32, below: f32| {
            let (cells, tw, th) = winrust_common::cards::grid(n, (aw - pad * 2.0) as i32, (ah - pad * 2.0 - below) as i32, l.px(cw) as i32, l.px(ch) as i32, l.px(gap) as i32);
            let cells: Vec<D2D_RECT_F> = cells.iter().map(|r| D2D_RECT_F { left: r.left as f32 + pad, top: r.top as f32 + pad, right: r.right as f32 + pad, bottom: r.bottom as f32 + pad }).collect();
            let k = (cells[0].right - cells[0].left) / l.px(cw);
            (cells, tw as f32 + pad * 2.0, th as f32 + pad * 2.0 + below, k)
        };
        let (cells, w, h, k, max, size) = match layout {
            Layout::Cards => {
                let (mut c, mut w, mut h, k) = grid(l.px(d.gap), d.cell.0, d.cell.1, d.gap, 0.0);
                let (dx, dy) = match side {
                    Side::Left => (foot, 0.0),
                    Side::Top => (0.0, foot),
                    _ => (0.0, 0.0),
                };
                for r in &mut c {
                    *r = rect(r.left + dx, r.top + dy, r.right - r.left, r.bottom - r.top);
                }
                if vertical(side) { w += foot } else { h += foot }
                (c, w, h, k, l.px(d.cell.0 - d.title_room[1]) * k, l.px(d.title) * k.max(d.title_min))
            }
            Layout::Ribbon => {
                let (c, w, h, k) = grid(l.px(d.ribbon_pad), d.ribbon.0, d.ribbon.1, d.ribbon_gap, 0.0);
                (c, w, h, k, l.px(d.ribbon.0 - d.ribbon_x) * k, l.px(d.ribbon_text))
            }
            Layout::List => {
                let (pad, row) = (l.px(d.list_pad), l.px(d.list_row));
                let rows = (((ah - pad * 2.0) / row).floor() as usize).clamp(1, n);
                let h = (rows as f32 * row).max(l.px(d.preview.1 + d.preview_below)) + pad * 2.0;
                let cells = (0..rows).map(|j| rect(pad, pad + j as f32 * row, l.px(d.list_w), row)).collect();
                (cells, l.px(d.list_w + d.list_pad + d.preview.0) + pad * 2.0, h, 1.0, l.px(d.list_w - d.list_room), l.px(d.list_text))
            }
            Layout::Carousel => (Vec::new(), aw.min(l.px(d.spin_w)), l.px(d.carousel_h), 1.0, l.px(d.carousel.0), l.px(d.carousel_text)),
            Layout::Fan => (Vec::new(), aw.min(l.px(d.spin_w)), l.px(d.fan_h), 1.0, l.px(d.fan.0 - d.fan_room), l.px(d.fan_text)),
        };
        let body = sk.look.tokens.body;
        let fit = |t: &String| gpu.text(t, body.family, size, DWRITE_FONT_WEIGHT(body.weight as i32), 0.0).and_then(|mut t| t.fit(gpu, max, 1).map(|_| t));
        let titles = titles.iter().map(fit).collect::<Result<Vec<_>>>()?;
        let close = gpu.svg(&icons::line_art(icons::CLOSE, &skin::Skin::svg(sk.text()), 2.0), l.px(d.cross))?;
        let close_text = (f == Family::Netrunner).then(|| sk.body(gpu, "[x]", d.cross_text, l.scale)).transpose()?;
        let glide = theme::motion(Element::AltTab, Anim::AltMove).map_or(("glide", 0.0), |m| (m.variant, sk.look.get(Tok::Sweep) * m.dur));
        Ok(Self { look, sk, d, layout, arts, titles, close, close_text, cells, k, hover: None, selected: None, moved: (0.0, Instant::now()), glide, short: Default::default(), anchor: None, side, foot, w, h })
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// The keys or the pointer chose card `i`: the selection glides there from where it shows.
    pub fn select(&mut self, i: usize) {
        let from = if self.selected.is_some() { self.shown() } else { i as f32 };
        self.moved = (from, Instant::now());
        self.selected = Some(i);
    }

    /// Where the selection shows, in cards: between two while it glides.
    fn shown(&self) -> f32 {
        self.place(self.gone())
    }

    /// How far the selection's glide has gone, 0 to 1.
    fn gone(&self) -> f32 {
        let ((_, at), (_, ms)) = (self.moved, self.glide);
        if ms <= 0.0 { 1.0 } else { (at.elapsed().as_secs_f32() * 1000.0 / ms).min(1.0) }
    }

    /// Where the selection shows at `p` of its glide.
    fn place(&self, p: f32) -> f32 {
        let Some(sel) = self.selected else { return 0.0 };
        self.moved.0 + (sel as f32 - self.moved.0) * glided(self.glide.0, p, self.d.places)
    }

    /// The selection was last painted on its way: paint and place the pictures again on the next frame.
    pub fn gliding(&self) -> bool {
        self.short.get()
    }

    fn moving(&self) -> bool {
        self.selected.is_some_and(|i| i as f32 != self.moved.0) && self.gone() < 1.0
    }

    /// Only the chosen window has a picture: a new choice takes a new thumbnail.
    pub fn single(&self) -> bool {
        self.layout == Layout::List
    }

    /// The pictures overlap, the nearest on top: a new choice registers them again, farthest first.
    pub fn stacked(&self) -> bool {
        self.layout == Layout::Fan
    }

    /// The cards in the order they are drawn and registered, farthest from the selection first.
    pub fn back_to_front(&self) -> impl Iterator<Item = usize> + '_ {
        let n = self.titles.len() as i64;
        let c = self.shown().round() as i64;
        (0..n).rev().flat_map(move |d| [c - d, c + d].into_iter().take(if d == 0 { 1 } else { 2 })).filter(move |&i| (0..n).contains(&i)).map(|i| i as usize)
    }

    /// The first window of the list in sight: the chosen one stays in.
    fn first_row(&self) -> usize {
        let (n, rows) = (self.titles.len(), self.cells.len());
        self.selected.unwrap_or(0).saturating_sub(rows / 2).min(n.saturating_sub(rows))
    }

    /// A box of card `i`, in the full card's DIP.
    fn at(&self, i: usize, [x, y, w, h]: [f32; 4]) -> D2D_RECT_F {
        let (c, s) = (self.cells[i], |v: f32| self.look.px(v) * self.k);
        rect(c.left + s(x), c.top + s(y), s(w), s(h))
    }

    fn preview(&self) -> D2D_RECT_F {
        let (l, d) = (self.look, &self.d);
        rect(l.px(d.list_pad * 2.0 + d.list_w), l.px(d.list_pad), l.px(d.preview.0), l.px(d.preview.1))
    }

    fn spun(&self, i: usize) -> Option<(D2D_RECT_F, f32)> {
        spun(&self.d, self.layout, i as f32 - self.shown(), self.w / 2.0, self.look.px(self.d.spin_top), self.look.scale)
    }

    /// The glass around a fan card's picture `c`, its title on it.
    fn pane(&self, c: D2D_RECT_F) -> D2D_RECT_F {
        let g = self.look.px(self.d.pane_out);
        rect(c.left - g, c.top - g, c.right - c.left + g * 2.0, c.bottom - c.top + g * 2.0 + self.look.px(self.d.pane_below))
    }

    /// What shows of it: its whole frame, or the cards floating with none around them.
    pub fn plate(&self) -> D2D_RECT_F {
        let cards = (0..self.titles.len()).filter(|_| self.layout == Layout::Fan).filter_map(|i| self.spun(i)).map(|c| self.pane(c.0));
        cards.reduce(union).unwrap_or(rect(0.0, 0.0, self.w, self.h))
    }

    /// Card `i`'s picture in the ribbon.
    fn ribbon_thumb(&self, i: usize) -> D2D_RECT_F {
        self.at(i, [0.0, 0.0, self.d.ribbon.0, self.d.ribbon_thumb])
    }

    /// Where window `i`'s picture goes, in pixels of the preview window, and how opaque; `None` when it shows none.
    pub fn thumb(&self, i: usize) -> Option<(D2D_RECT_F, f32)> {
        match self.layout {
            Layout::Cards => Some((self.at(i, self.d.thumb), 1.0)),
            Layout::Ribbon => Some((self.ribbon_thumb(i), 1.0 - self.d.ribbon_fade * (i as f32 - self.shown()).abs().min(1.0))),
            Layout::List => (self.selected == Some(i)).then(|| (self.preview(), 1.0)),
            Layout::Carousel | Layout::Fan => self.spun(i),
        }
    }

    fn close_box(&self, i: usize) -> D2D_RECT_F {
        self.at(i, self.d.close)
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<(usize, bool)> {
        match self.layout {
            Layout::Cards => (0..self.titles.len()).find(|&i| inside(&self.cells[i], x, y)).map(|i| (i, inside(&self.close_box(i), x, y))),
            Layout::Ribbon => (0..self.titles.len()).find(|&i| inside(&self.cells[i], x, y)).map(|i| (i, false)),
            Layout::List => self.cells.iter().position(|c| inside(c, x, y)).map(|j| (self.first_row() + j, false)),
            Layout::Carousel | Layout::Fan => {
                let order: Vec<usize> = self.back_to_front().collect();
                order.into_iter().rev().find(|&i| self.spun(i).is_some_and(|(r, _)| inside(&r, x, y))).map(|i| (i, false))
            }
        }
    }

    pub fn paint(&self, gpu: &Gpu, dc: &Dc) -> Result<()> {
        self.short.set(self.moving());
        unsafe { dc.Clear(Some(&rgba(0, 0.0))) };
        self.paint_layout(gpu, dc)?;
        self.move_mark(gpu, dc)
    }

    /// Where the selection shows, between two cards while it glides.
    fn lock(&self) -> Option<D2D_RECT_F> {
        self.card(self.shown())
    }

    /// The room of card `s`, between two cards for a fraction.
    fn card(&self, s: f32) -> Option<D2D_RECT_F> {
        if self.cells.is_empty() {
            return self.spun(s.round() as usize).map(|c| c.0);
        }
        let last = self.cells.len() - 1;
        let s = (s - if self.layout == Layout::List { self.first_row() as f32 } else { 0.0 }).clamp(0.0, last as f32);
        Some(between(self.cells[s.floor() as usize], self.cells[(s.ceil() as usize).min(last)], s.fract()))
    }

    /// `c` over `r` at `light`, thinning out back to `was`, where it comes from.
    fn smear(&self, gpu: &Gpu, dc: &Dc, was: &D2D_RECT_F, r: &D2D_RECT_F, c: u32, light: f32) -> Result<()> {
        let (dx, dy) = (r.left - was.left, r.top - was.top);
        // from the far edge of the one to the near edge of the other
        let end = |a: f32, b: f32, d: f32| if d == 0.0 { 0.0 } else if d > 0.0 { b } else { a };
        let (x0, y0) = (end(was.right, was.left, dx), end(was.bottom, was.top, dy));
        let (x1, y1) = (end(r.left, r.right, dx), end(r.top, r.bottom, dy));
        let brush = if (x0, y0) == (x1, y1) { self.sk.brush(gpu, c, light)? } else { gpu.gradient(x0, y0, x1, y1, &[(0.0, rgba(c, 0.0)), (1.0, rgba(c, light))])? };
        unsafe { dc.FillRectangle(&union(*was, *r), &brush) };
        Ok(())
    }

    /// What the move slot's choice draws on the selection while it glides: a light sliding with its wake behind a lit
    /// front, a solid block jumping out of a dying one, a neon bar running along the picture's foot and lighting it, two
    /// colours closing on it.
    fn move_mark(&self, gpu: &Gpu, dc: &Dc) -> Result<()> {
        let Some(r) = self.lock().filter(|_| self.moving()) else { return Ok(()) };
        let (l, sk, d) = (self.look, &self.sk, &self.d);
        let (gone, left) = (self.gone(), 1.0 - self.gone());
        let was = self.card(self.place((gone - d.move_late).max(0.0))).unwrap_or(r);
        // the side that leads, where the light is whitest
        let back = self.moved.0 > self.place(1.0);
        let glare = theme::global().desk().glare;
        let [ghost, block, halo] = d.move_alpha;
        // it lets go of the card over its last place
        let holds = (left * d.places).min(1.0);
        match self.glide.0 {
            "jump" => unsafe {
                let step = (gone * d.places).fract();
                if let Some(was) = self.card(self.place(gone - 1.0 / d.places)).filter(|_| gone * d.places > 1.0) {
                    dc.FillRectangle(&was, &sk.brush(gpu, sk.accent(), block * (1.0 - step) / 2.0)?);
                }
                dc.FillRectangle(&r, &sk.brush(gpu, sk.accent(), block * holds)?);
            },
            "bar" => unsafe {
                // the ribbon's titles stand under their pictures: the bar stays clear of them
                let foot = |r: &D2D_RECT_F| if self.layout == Layout::Ribbon { r.top + l.px(d.ribbon_thumb) * self.k } else { r.bottom };
                let bar = |r: &D2D_RECT_F| rect(r.left, foot(r) - l.px(d.move_bar), r.right - r.left, l.px(d.move_bar));
                let (at, lit) = (bar(&r), D2D_RECT_F { bottom: foot(&r), ..r });
                dc.FillRectangle(&lit, &gpu.gradient(0.0, lit.bottom, 0.0, lit.top, &[(0.0, rgba(sk.accent(), block * holds)), (1.0, rgba(sk.accent(), 0.0))])?);
                self.smear(gpu, dc, &bar(&was), &at, sk.accent(), holds)?;
                let head = (at.right - at.left) * d.move_head;
                let x = if back { at.left } else { at.right - head };
                dc.FillRectangle(&rect(x, at.top, head, at.bottom - at.top), &sk.brush(gpu, glare, left)?);
            },
            "halo" => {
                let off = (r.right - r.left) * d.move_apart * left;
                unsafe { dc.FillRectangle(&r, &sk.brush(gpu, sk.accent2(), ghost * left)?) };
                for (c, x) in [(sk.accent(), -off), (sk.accent2(), off)] {
                    stroke_round(gpu, dc, rect(r.left + x, r.top, r.right - r.left, r.bottom - r.top), l.px(d.tube_cut), &sk.brush(gpu, c, halo * left.sqrt())?, l.px(d.move_halo) / 2.0)?;
                }
            }
            _ => {
                self.smear(gpu, dc, &was, &r, sk.accent(), halo * holds / 2.0)?;
                // the edge it goes toward, across its way
                let (w, tall) = (r.right - r.left, r.bottom - r.top);
                let edge = l.px(d.lead);
                let front = match (r.left != was.left, back) {
                    (true, true) => rect(r.left, r.top, edge, tall),
                    (true, false) => rect(r.right - edge, r.top, edge, tall),
                    (false, true) => rect(r.left, r.top, w, edge),
                    (false, false) => rect(r.left, r.bottom - edge, w, edge),
                };
                unsafe { dc.FillRectangle(&front, &sk.brush(gpu, glare, holds)?) };
            }
        }
        Ok(())
    }

    fn paint_layout(&self, gpu: &Gpu, dc: &Dc) -> Result<()> {
        let (l, d) = (self.look, &self.d);
        match self.layout {
            Layout::Cards => self.paint_cards(gpu, dc),
            Layout::Ribbon => self.paint_ribbon(gpu, dc),
            Layout::List => self.paint_list(gpu, dc),
            Layout::Carousel | Layout::Fan => {
                let sk = &self.sk;
                let text = sk.brush(gpu, sk.text(), 1.0)?;
                // Neon's carousel stands on the dock's plate; Holo's cards float, each a pane of glass
                if self.layout == Layout::Carousel {
                    sk.frame(gpu, dc, rect(0.0, 0.0, self.w, self.h), l.scale)?;
                }
                let (pane, rim) = if sk.look.light { (sk.fill().a.max(sk.look.get(Tok::Plate)), sk.look.get(Tok::Glass)) } else { (sk.fill().a, d.rim_alpha) };
                for i in self.back_to_front() {
                    let Some((c, alpha)) = self.spun(i) else { continue };
                    let near = (1.0 - (i as f32 - self.shown()).abs() * 2.0).max(0.0);
                    if self.layout == Layout::Fan {
                        let card = self.pane(c);
                        let ring = mix(rgba(sk.text(), rim * alpha), rgba(sk.accent2(), d.ring_alpha), near);
                        round(gpu, dc, card, l.px(d.pane_cut), &solid(gpu, ring)?, &solid(gpu, D2D1_COLOR_F { a: pane * alpha, ..sk.fill() })?)?;
                    }
                    unsafe { dc.FillRectangle(&c, &sk.brush(gpu, sk.text(), d.back_alpha * alpha)?) };
                    if let Some(a) = self.arts.get(i) {
                        a.draw(dc, (c.left + c.right) / 2.0, (c.top + c.bottom) / 2.0, &text);
                    }
                    if self.layout == Layout::Carousel {
                        // the dock's tubes: unlit in accent2 at rest, lit in the accent as the card comes to the front
                        let (k, rest) = (l.px(d.tube_cut), rgba(sk.accent2(), d.tube_rest * alpha));
                        if near > 0.0 {
                            stroke_round(gpu, dc, c, k, &solid(gpu, rgba(sk.accent(), d.glow_alpha * near))?, l.px(d.glow_w))?;
                        }
                        stroke_round(gpu, dc, c, k, &solid(gpu, mix(rest, rgba(sk.accent(), 1.0), near))?, l.px(sk.look.get(Tok::Rule)))?;
                    }
                    if near > 0.0 {
                        let t = &self.titles[i];
                        let b = solid(gpu, rgba(self.sk.text(), near))?;
                        t.draw(dc, (c.left + c.right - t.w) / 2.0, c.bottom + l.px(d.spin_title), &b);
                    }
                }
                Ok(())
            }
        }
    }

    fn paint_cards(&self, gpu: &Gpu, dc: &Dc) -> Result<()> {
        let (l, sk, d) = (self.look, &self.sk, &self.d);
        let f = sk.family();
        let (w, h, foot) = (self.w, self.h, self.foot);
        let frame = match self.side {
            Side::Bottom => rect(0.0, 0.0, w, h - foot),
            Side::Top => rect(0.0, foot, w, h - foot),
            Side::Left => rect(foot, 0.0, w - foot, h),
            Side::Right => rect(0.0, 0.0, w - foot, h),
        };
        if f != Family::Holo {
            sk.frame(gpu, dc, frame, l.scale)?;
        }
        let (text, back) = (sk.brush(gpu, sk.text(), 1.0)?, sk.brush(gpu, sk.text(), d.back_alpha)?);
        let line = sk.brush(gpu, skin::hex(sk.look.roles.line), 1.0)?;
        // no glass is laid under Holo's cards: a thin light one over the windows turns grey, as a frame would
        let card = if sk.look.light { rgba(sk.surface(), sk.look.get(Tok::Solid)) } else { sk.fill() };
        for (i, t) in self.titles.iter().enumerate() {
            let c = self.cells[i];
            let hovered = self.hover.is_some_and(|h| h.0 == i);
            let chosen = self.selected == Some(i);
            if f == Family::Holo {
                round(gpu, dc, c, l.px(d.card_cut), &sk.brush(gpu, sk.text(), d.card_rim)?, &solid(gpu, card)?)?;
            }
            if f == Family::Corpo && c.left > l.px(d.rule_room) {
                unsafe { dc.FillRectangle(&rect(c.left - l.px(d.rule_x), c.top + l.px(d.rule_y), 1.0, c.bottom - c.top - l.px(d.rule_y) * 2.0), &line) };
            }
            let th = self.at(i, d.thumb);
            if chosen {
                card_selected(gpu, dc, sk, c, th, l)?;
            } else if hovered {
                card_hovered(gpu, dc, sk, c, th, l)?;
            }
            let row = self.at(i, d.icon);
            if f != Family::Netrunner
                && let Some(a) = self.arts.get(i)
            {
                a.draw_at(dc, (row.left + row.right) / 2.0, (row.top + row.bottom) / 2.0, row.right - row.left, &text);
            }
            let n = (f != Family::Netrunner) as usize;
            let title = self.at(i, [d.title_x[n], d.icon[1], d.cell.0 - d.title_room[n], d.icon[3]]);
            t.draw(dc, title.left, (title.top + title.bottom - t.h) / 2.0, &text);
            unsafe { dc.FillRectangle(&th, &back) };
            if let Some(a) = self.arts.get(i) {
                a.draw(dc, (th.left + th.right) / 2.0, (th.top + th.bottom) / 2.0, &text);
            }
            if hovered || chosen {
                let b = self.close_box(i);
                let on = self.hover == Some((i, true));
                match &self.close_text {
                    Some(x) => x.draw(dc, (b.left + b.right - x.w) / 2.0, (b.top + b.bottom - x.h) / 2.0, &sk.brush(gpu, if on { sk.danger() } else { sk.dim() }, 1.0)?),
                    None => {
                        if on {
                            let danger = sk.brush(gpu, sk.danger(), 1.0)?;
                            match f {
                                Family::Corpo => plate(gpu, dc, b, l.px(d.cross_cut), &danger, &danger)?,
                                _ => round(gpu, dc, b, (b.bottom - b.top) / 2.0, &danger, &danger)?,
                            }
                        }
                        let s = l.px(d.cross);
                        draw_svg(dc, &self.close, (b.left + b.right - s) / 2.0, (b.top + b.bottom - s) / 2.0);
                    }
                }
            }
        }
        if let Some(a) = self.anchor {
            // Netrunner's mark is a line across the whole foot
            let (len, th) = match (f, sk.look.col(d.mark)) {
                (Family::Netrunner, _) => (1.0, foot),
                (_, (len, th)) => (l.px(len), l.px(th)),
            };
            let mark = pointer_rect((self.side, a), w, h, len, th);
            if f == Family::Holo { round(gpu, dc, mark, l.px(d.mark_cut), &sk.brush(gpu, sk.accent2(), 1.0)?, &sk.brush(gpu, sk.accent2(), 1.0)?)? } else { sk.pointer(gpu, dc, mark)? }
        }
        Ok(())
    }

    fn paint_ribbon(&self, gpu: &Gpu, dc: &Dc) -> Result<()> {
        let (l, sk, d) = (self.look, &self.sk, &self.d);
        sk.frame(gpu, dc, rect(0.0, 0.0, self.w, self.h), l.scale)?;
        let (text, dim, back) = (sk.brush(gpu, sk.text(), 1.0)?, sk.brush(gpu, sk.dim(), 1.0)?, sk.brush(gpu, sk.text(), d.back_alpha)?);
        let sel = self.selected.unwrap_or(0);
        for (i, t) in self.titles.iter().enumerate() {
            let th = self.ribbon_thumb(i);
            unsafe { dc.FillRectangle(&th, &back) };
            if let Some(a) = self.arts.get(i) {
                a.draw(dc, (th.left + th.right) / 2.0, (th.top + th.bottom) / 2.0, &text);
                let ic = self.at(i, [0.0, d.ribbon_thumb + d.ribbon_icon_gap, d.ribbon_icon, d.ribbon_icon]);
                a.draw_at(dc, (ic.left + ic.right) / 2.0, (ic.top + ic.bottom) / 2.0, ic.right - ic.left, &text);
            }
            let row = self.at(i, [d.ribbon_x, d.ribbon_thumb + d.ribbon_row_gap, d.ribbon.0 - d.ribbon_x, d.ribbon_row]);
            t.draw(dc, row.left, (row.top + row.bottom - t.h) / 2.0, if i == sel { &text } else { &dim });
        }
        // the target lock glides from card to card
        let s = self.shown();
        let (a, b) = (s.floor() as usize, (s.ceil() as usize).min(self.cells.len() - 1));
        let lock = |i: usize| self.at(i, [-d.lock_out, -d.lock_out, d.ribbon.0 + d.lock_out * 2.0, d.ribbon_thumb + d.lock_out * 2.0]);
        brackets(dc, between(lock(a), lock(b), s - s.floor()), l.px(d.lock_arm), l.px(2.0).round().max(2.0), &sk.brush(gpu, sk.accent(), 1.0)?);
        Ok(())
    }

    fn paint_list(&self, gpu: &Gpu, dc: &Dc) -> Result<()> {
        let (l, sk, d) = (self.look, &self.sk, &self.d);
        sk.frame(gpu, dc, rect(0.0, 0.0, self.w, self.h), l.scale)?;
        let text = sk.brush(gpu, sk.text(), 1.0)?;
        let first = self.first_row();
        for (j, &row) in self.cells.iter().enumerate() {
            let i = first + j;
            let Some(t) = self.titles.get(i) else { break };
            let chosen = self.selected == Some(i);
            if chosen {
                sk.chosen(gpu, dc, row, l.scale)?;
            }
            let ic = l.px(d.list_icon);
            if let Some(a) = self.arts.get(i) {
                a.draw_at(dc, row.left + l.px(d.list_icon_x) + ic / 2.0, (row.top + row.bottom) / 2.0, ic, &text);
            }
            // on the chosen row's accent veil, accent ink would not read
            t.draw(dc, row.left + l.px(d.list_text_x), (row.top + row.bottom - t.h) / 2.0, &text);
        }
        let p = self.preview();
        unsafe {
            dc.FillRectangle(&p, &sk.brush(gpu, sk.text(), d.back_alpha)?);
            dc.DrawRectangle(&rect(p.left - 0.5, p.top - 0.5, p.right - p.left + 1.0, p.bottom - p.top + 1.0), &sk.brush(gpu, sk.accent(), 1.0)?, 1.0, None);
        }
        if let Some(a) = self.selected.and_then(|i| self.arts.get(i)) {
            a.draw(dc, (p.left + p.right) / 2.0, (p.top + p.bottom) / 2.0, &text);
        }
        Ok(())
    }
}

/// The card the keys stand on, `th` its picture's slot: Corpo's raised lacquer with an accent mark and outline,
/// Netrunner's lit brackets, Neon's tube around the picture, Holo's rim in accent2.
fn card_selected(gpu: &Gpu, dc: &Dc, sk: &skin::Skin, c: D2D_RECT_F, th: D2D_RECT_F, l: Look) -> Result<()> {
    let (accent, d) = (sk.brush(gpu, sk.accent(), 1.0)?, sk.look.peek());
    match sk.family() {
        Family::Corpo => {
            let fill = sk.brush(gpu, sk.tint(d.chosen_tint), 1.0)?;
            sk.shape(gpu, dc, c, Cut::Tile, l.scale, &fill, &fill)?;
            let [x, y, w] = d.chosen_mark;
            unsafe { dc.FillRectangle(&rect(c.left + l.px(x), c.bottom - l.px(y), l.px(w), l.px(2.0)), &accent) };
            outline(dc, th, &accent, 1.0);
        }
        Family::Netrunner => {
            unsafe { dc.FillRectangle(&c, &sk.brush(gpu, sk.accent(), d.chosen_veil)?) };
            brackets(dc, c, l.px(d.bracket), 1.0, &accent);
            outline(dc, th, &accent, 1.0);
        }
        Family::NeonStreet => {
            stroke_round(gpu, dc, c, l.px(d.neon_cut), &sk.brush(gpu, sk.accent2(), 1.0)?, l.px(sk.look.get(Tok::Rule)))?;
            tube(gpu, dc, sk, th, l)?;
        }
        Family::Holo => stroke_round(gpu, dc, c, l.px(d.card_cut), &sk.brush(gpu, sk.accent2(), d.holo_rim)?, l.px(d.holo_w))?,
    }
    Ok(())
}

/// The card under the pointer: a lighter version of the chosen one.
fn card_hovered(gpu: &Gpu, dc: &Dc, sk: &skin::Skin, c: D2D_RECT_F, th: D2D_RECT_F, l: Look) -> Result<()> {
    let d = sk.look.peek();
    match sk.family() {
        Family::Corpo => {
            let fill = sk.brush(gpu, sk.tint(d.hover_tint), 1.0)?;
            sk.shape(gpu, dc, c, Cut::Tile, l.scale, &fill, &fill)?;
            outline(dc, th, &sk.brush(gpu, sk.accent(), 1.0)?, 1.0);
        }
        Family::Netrunner => {
            brackets(dc, c, l.px(d.bracket), 1.0, &sk.brush(gpu, sk.accent(), d.hover_bracket)?);
            outline(dc, th, &sk.brush(gpu, sk.accent(), 1.0)?, 1.0);
        }
        Family::NeonStreet => tube(gpu, dc, sk, th, l)?,
        Family::Holo => stroke_round(gpu, dc, c, l.px(d.card_cut), &sk.brush(gpu, sk.accent2(), d.holo_hover)?, 1.0)?,
    }
    Ok(())
}

fn outline(dc: &Dc, r: D2D_RECT_F, b: &ID2D1Brush, w: f32) {
    unsafe { dc.DrawRectangle(&rect(r.left - w / 2.0, r.top - w / 2.0, r.right - r.left + w, r.bottom - r.top + w), b, w, None) };
}

/// Neon's lit ring around a picture.
fn tube(gpu: &Gpu, dc: &Dc, sk: &skin::Skin, r: D2D_RECT_F, l: Look) -> Result<()> {
    let d = sk.look.peek();
    let k = l.px(d.ring_cut);
    stroke_round(gpu, dc, r, k, &sk.brush(gpu, sk.accent(), d.glow_alpha)?, l.px(d.glow_w))?;
    stroke_round(gpu, dc, r, k, &sk.brush(gpu, sk.accent(), 1.0)?, l.px(sk.look.get(Tok::Rule)))

}

#[cfg(test)]
mod tests {
    use super::*;

    fn dims() -> DockDims {
        winrust_common::theme::Setup::default().look(None).dock()
    }

    #[test]
    fn a_moved_tile_s_neighbours_glide_from_where_they_were() {
        for (from, to) in [(1, 4), (4, 1), (0, 5), (5, 0), (2, 3), (3, 2)] {
            let mut apps: Vec<usize> = (0..6).collect();
            let t = apps.remove(from);
            apps.insert(to, t);
            for (k, &app) in apps.iter().enumerate() {
                let origin = if from.min(to) <= k && k <= from.max(to) { came_from(k, from, to) } else { k };
                assert_eq!(origin, app, "{from} -> {to}: place {k}");
            }
        }
    }

    #[test]
    fn every_alt_tab_move_glides_its_own_way() {
        let runs: Vec<Vec<f32>> = theme::Slot::AltMove.variants().iter().map(|v| (1..10).map(|i| glided(v, i as f32 / 10.0, 4.0)).collect()).collect();
        for (i, a) in runs.iter().enumerate() {
            assert!(runs[i + 1..].iter().all(|b| b != a), "{a:?}");
        }
    }

    #[test]
    fn the_tiles_of_a_revealed_dock_end_at_their_place() {
        let o = theme::Setup::default().look(None).opening();
        let at = |p: f32, way: Way, far: f32| revealed(&o, p, (0, 12), way, |_| far);
        let (back, forward, rises) = (Way::Slides { forward: false }, Way::Slides { forward: true }, Way::Rises { from: 0.0 });
        for way in [back, forward, rises] {
            let (x, y, a) = at(9.0, way, 6.0);
            assert!(x.abs() < 1e-3 && y.abs() < 1e-3 && a == 1.0);
        }
        assert!(at(0.1, back, 0.0).0 > 0.0 && at(0.1, forward, 0.0).0 < 0.0, "the tiles trail behind the plate");
        assert!(at(0.56, back, 0.0).0 < 0.0, "then go past their place as it brakes");
        assert!(at(0.6, rises, 0.0).1 < at(0.6, rises, 6.0).1, "the wave starts from the pointer");
        assert_eq!(at(o.locked, rises, 0.0).2, 0.0, "no tile shows before the plate locks");
    }

    #[test]
    fn a_pressed_tile_dips_and_a_call_blinks_then_stays() {
        let d = dims();
        for v in ["dip", "dip96", "tighten", "pop", "squash", ""] {
            let (w, h, drop) = press_scale(0.0, v, &d);
            assert!((w - 1.0).abs() < 1e-6 && (h - 1.0).abs() < 1e-6 && drop == 0.0, "{v} ends at rest");
        }
        assert_eq!(press_scale(1.0, "dip96", &d), (1.0 - d.dip96, 1.0 - d.dip96, d.drop));
        assert_eq!(press_scale(0.3, "tighten", &d).0, press_scale(0.5, "tighten", &d).0, "in two steps");
        let runs: Vec<Vec<(f32, f32, f32)>> = theme::Slot::DockPress.variants().iter().map(|v| (1..10).map(|i| press_scale(i as f32 / 10.0, v, &d)).collect()).collect();
        for (i, a) in runs.iter().enumerate() {
            assert!(runs[i + 1..].iter().all(|b| b != a), "{a:?}");
        }
        let ms = Duration::from_millis;
        assert!(attention_lit(ms(0), &d) && !attention_lit(ms(300), &d) && attention_lit(ms(600), &d));
        assert!(attention_lit(marks::BLINK, &d) && attention_lit(marks::BLINK + ms(300), &d));
        assert_eq!((tube_lap(0.0, &d), tube_lap(1600.0 * 0.12, &d), tube_lap(1500.0, &d)), (0.3, 1.0, 1.0));
    }

    #[test]
    fn magnification_peaks_under_the_pointer_and_keeps_the_row_centred() {
        let d = dims();
        assert!((magnified(0.0, 1.0, &d) - d.magnify).abs() < 1e-6);
        assert!((magnified(55.0, 1.0, &d) - 1.11).abs() < 1e-3, "the next tile about 1.1");
        assert_eq!(magnified(110.0, 1.0, &d), 1.0);
        assert_eq!(magnified(-300.0, 2.0, &d), 1.0);
        assert!((magnified(110.0, 2.0, &d) - 1.11).abs() < 1e-3, "the reach follows the scale");
        let extra = [1.0, 2.0, 4.0, 2.0, 1.0];
        let s: Vec<f32> = (0..5).map(|i| shift(5, i, |j| extra[j])).collect();
        assert_eq!(s, vec![-4.5, -3.0, 0.0, 3.0, 4.5]);
        for i in 0..4 {
            let room = s[i + 1] - s[i];
            assert!((room - (extra[i] + extra[i + 1]) / 2.0).abs() < 1e-6, "neighbours never overlap");
        }
        assert_eq!(shift(3, 1, |_| 0.0), 0.0);
    }

    #[test]
    fn a_tile_tilts_toward_the_pointer() {
        let d = dims();
        assert_eq!(tilt_of(0.5, 0.5, d.tilt), (0.0, 0.0));
        assert_eq!(tilt_of(1.0, 0.5, d.tilt), (0.0, d.tilt));
        assert_eq!(tilt_of(0.5, 0.0, d.tilt), (d.tilt, 0.0));
        assert_eq!(tilt_of(-3.0, 9.0, d.tilt), (-d.tilt, -d.tilt), "held to the tile");
        let m = tilted(0.0, 0.0, 30.0, 40.0, d.lean);
        assert!((m.M11 - 1.0).abs() < 1e-6 && m.M12.abs() < 1e-6 && m.M21.abs() < 1e-6 && (m.M22 - 1.0).abs() < 1e-6 && m.M31.abs() < 1e-4 && m.M32.abs() < 1e-4);
        let m = tilted(d.tilt, d.tilt, 30.0, 40.0, d.lean);
        let (x, y) = (30.0 * m.M11 + 40.0 * m.M21 + m.M31, 30.0 * m.M12 + 40.0 * m.M22 + m.M32);
        assert!((x - 30.0).abs() < 1e-3 && (y - 40.0).abs() < 1e-3, "the middle stays put");
        assert!(m.M12 > 0.0 && m.M11 < 1.0, "the side under the pointer goes down, narrower");
    }

    #[test]
    fn a_dock_turns_to_its_side_with_its_icons_upright() {
        let h = 50.0;
        for side in [Side::Bottom, Side::Top, Side::Left, Side::Right] {
            let m = turn(side, h);
            let at = |u: f32, v: f32| (u * m.M11 + v * m.M21 + m.M31, u * m.M12 + v * m.M22 + m.M32);
            let edge = at(10.0, h);
            let on_edge = match side {
                Side::Bottom => edge.1 == h,
                Side::Top => edge.1 == 0.0,
                Side::Left => edge.0 == 0.0,
                Side::Right => edge.0 == h,
            };
            assert!(on_edge, "{side:?}: the plate's bottom on the screen's edge");
            let back = Matrix3x2 { M11: m.M11, M12: m.M21, M21: m.M12, M22: m.M22, M31: 0.0, M32: 0.0 };
            let one = back * Matrix3x2 { M31: 0.0, M32: 0.0, ..m };
            assert_eq!((one.M11, one.M12, one.M21, one.M22), (1.0, 0.0, 0.0, 1.0), "{side:?}: icons upright");
        }
    }

    #[test]
    fn the_carousel_and_the_fan_shrink_and_fade_away_from_the_choice() {
        let d = winrust_common::theme::Setup::default().look(None).peek();
        for layout in [Layout::Carousel, Layout::Fan] {
            let (mid, _) = spun(&d, layout, 0.0, 500.0, 0.0, 1.0).unwrap();
            assert!(((mid.left + mid.right) / 2.0 - 500.0).abs() < 1e-3, "{layout:?}: the choice in the middle");
            let (right, ra) = spun(&d, layout, 1.0, 500.0, 0.0, 1.0).unwrap();
            let (left, la) = spun(&d, layout, -1.0, 500.0, 0.0, 1.0).unwrap();
            assert!(right.left > mid.left && left.right < mid.right && ra < 1.0 && (ra - la).abs() < 1e-6, "{layout:?}");
            assert!((right.right - right.left) < (mid.right - mid.left), "{layout:?}");
            assert!(spun(&d, layout, 4.0, 500.0, 0.0, 1.0).is_none(), "{layout:?}");
        }
        let (a, _) = spun(&d, Layout::Carousel, 0.0, 0.0, 0.0, 1.0).unwrap();
        let (b, _) = spun(&d, Layout::Carousel, 1.0, 0.0, 0.0, 1.0).unwrap();
        assert!(b.left >= a.right, "the carousel's cards do not overlap: their pictures have no order");
    }
}
