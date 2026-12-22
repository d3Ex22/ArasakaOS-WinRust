//! The desktop widgets of the main screen, as the previous theme drew them: the gauges in the top right corner and
//! the action buttons in the bottom left one (next wallpaper, then the shortcuts of `%LOCALAPPDATA%\ArasakaOS-Data\Actions`).
use crate::{
    anim::{self, Pose},
    bar::Look,
    config, icons, lang,
    skin::Skin,
    stats::{Gauge, Reading},
};
use arasaka_ui::{D2D_RECT_F, Dc, Fill, Gpu, ID2D1Bitmap1, ID2D1Brush, Instant, Slides, Strip, Surface, Text, rect, rgba, union, v};
use std::{
    cell::RefCell,
    collections::HashMap,
    fmt::Write,
    hash::{Hash, Hasher},
    path::PathBuf,
};
use windows::{
    Win32::Graphics::{
        Direct2D::{
            Common::{D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN},
            D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_CAP_STYLE_ROUND, D2D1_ELLIPSE,
            D2D1_INTERPOLATION_MODE_LINEAR, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_ROUNDED_RECT,
            D2D1_STROKE_STYLE_PROPERTIES1, D2D1_SWEEP_DIRECTION_CLOCKWISE, ID2D1Bitmap, ID2D1StrokeStyle1,
        },
        DirectWrite::DWRITE_FONT_WEIGHT,
    },
    core::Result,
};
use winrust_common::{
    actions, groups,
    style::Side,
    theme::{self, Corner, Cut, Element, Family, Tok},
};

/// `look` at the size the settings give widget `e`.
pub fn sized(look: Look, e: Element) -> Look {
    Look { scale: look.scale * theme::of(e).get(Tok::WidgetScale), ..look }
}

/// The action buttons' height, `l` the desktop's look.
pub fn acts_h(l: Look) -> f32 {
    sized(l, Element::Actions).px(theme::of(Element::Actions).actions().height)
}

/// What the action buttons take of the corner `c`, their gap included, when they stand there; 0 otherwise.
pub fn acts_in(l: Look, c: Corner) -> f32 {
    if config::widget("actions") && theme::layout().actions == c { acts_h(l) + l.gap * theme::of(Element::Actions).actions().below } else { 0.0 }
}

/// How a family draws a bar: its segments, its height against the gauges' track, and its glow. The widget setting
/// `gaugeStyle` (segments, line) wins over the family: segments are the family's own, or the previous theme's where
/// the family draws a line.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bar {
    pub seg: (f32, f32),
    pub h: f32,
    pub glow: Option<(f32, [f32; 3])>,
}

pub fn bar_of(l: &theme::Look) -> Bar {
    let d = l.gauges();
    // one segment as long as the column: a continuous bar
    let line = (d.width, 0.0);
    let seg = if config::widget_style("gaugeStyle", "line") {
        line
    } else if config::widget_style("gaugeStyle", "segments") {
        d.seg.unwrap_or(d.segments)
    } else {
        d.seg.unwrap_or(line)
    };
    Bar { seg, h: d.bar_h, glow: d.glow.then_some((d.glow_alpha, d.glow_out)) }
}

/// The desktop's elements.
pub const DESK: [Element; 5] = [Element::Clock, Element::Gauges, Element::Rail, Element::Player, Element::Actions];

/// The desktop's looks as last read: what the brushes and pictures made from them are kept against.
pub fn desk_key() -> u64 {
    DESK.iter().fold(crate::glass::wall_key(), |k, &e| k.rotate_left(13) ^ theme::paint_key(e) ^ theme::shape_key(e).rotate_left(29))
}

/// A font from a family's face: family, size, weight and letter spacing.
pub fn font(face: theme::Face, px: f32, track: f32) -> Font {
    (face.family, px, DWRITE_FONT_WEIGHT(face.weight as i32), px * track)
}

/// Brushes kept from one paint to the next, made again when the desktop's look changes.
pub struct Kept<T>(RefCell<Option<(u64, T)>>);

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Self(RefCell::new(None))
    }
}

impl<T> Kept<T> {
    pub fn get(&self, make: impl FnOnce() -> Result<T>) -> Result<std::cell::Ref<'_, T>> {
        let now = desk_key();
        if self.0.borrow().as_ref().is_none_or(|k| k.0 != now) {
            let made = make()?;
            *self.0.borrow_mut() = Some((now, made));
        }
        Ok(std::cell::Ref::map(self.0.borrow(), |k| &k.as_ref().expect("made above").1))
    }
}

pub enum Do {
    NextWall,
    Open(PathBuf),
    /// An app dragged off the rail: pinned when it was dropped on the dock.
    Pin(PathBuf),
    /// The rail's empty "#" group: a group to create, its entry for `arrange::act`.
    NewGroup(String),
}

pub struct Act {
    label: String,
    icon: Option<&'static str>,
    /// The icon the settings chose for it, in place of `icon`.
    own: Option<ID2D1Bitmap1>,
    /// Shutting down asks for a second click.
    pub power: bool,
    pub action: Do,
}

fn icon_of(label: &str) -> (Option<&'static str>, bool) {
    match label.to_lowercase().as_str() {
        "veille" | "sleep" => (Some(icons::MOON), false),
        "éteindre" | "arrêter" | "shut down" => (Some(icons::POWER), true),
        "redémarrer" | "restart" => (Some(icons::RESTART), true),
        _ => (None, false),
    }
}

/// The size of an action button's icon: the wallpaper's is larger.
fn icon_px(l: Look, a: &Act) -> f32 {
    let d = theme::of(Element::Actions).actions();
    l.px(if matches!(a.action, Do::NextWall) { d.wall_icon } else { d.icon })
}

/// The shortcuts of `Actions` in their order, the wallpaper button among them, with the icons the settings chose. A
/// shortcut to shutdown.exe asks for a second click whatever its label.
fn actions(gpu: &Gpu, l: Look) -> Vec<Act> {
    let chosen = groups::icons(&groups::apps());
    let (all, wallpaper) = actions::with_wallpaper(&actions::folder(), lang::tr(lang::WALLPAPER));
    let mut out = Vec::new();
    for p in all {
        let label = actions::label(&p);
        let mut act = if wallpaper.as_ref() == Some(&p) {
            Act { label, icon: Some(icons::WALLPAPER), own: None, power: false, action: Do::NextWall }
        } else {
            let (icon, power) = icon_of(&label);
            let power = power || crate::apps::link_target(&p.to_string_lossy()).is_some_and(|t| t.to_ascii_lowercase().ends_with("shutdown.exe"));
            Act { label, icon, own: None, power, action: Do::Open(p) }
        };
        act.own = groups::icon_of(&chosen, &groups::action_key(&act.label)).and_then(|c| icons::own(gpu, c, icon_px(l, &act)));
        out.push(act);
    }
    out
}

pub struct Widgets {
    look: Look,
    gd: theme::GaugeDims,
    w: f32,
    h: f32,
    /// Where the action buttons start: after the dock when it sits on the left.
    pub left: f32,
    pub acts: Vec<Act>,
    act_rects: Vec<D2D_RECT_F>,
    act_texts: Vec<Option<Text>>,
    act_icons: Vec<Option<ID2D1Bitmap1>>,
    pub hover: Option<usize>,
    /// The shutdown button waits for its second click.
    pub armed: bool,
    /// Every button names its action, next to its icon.
    labels: bool,
    /// The buttons in the bottom right corner, over the status bar, rather than beside the dock.
    pub acts_right: bool,
    acts_top: bool,
    /// Where top-corner buttons start: below the clock when it shares their corner.
    pub acts_head: f32,
    /// The gauges in the top left corner, and where they start: below the clock when it shares their corner.
    pub gauges_left: bool,
    pub top: f32,
    pub reading: Option<Reading>,
    /// The reading the gauges come from, since when and over how many ms, while they fill.
    pub from: Option<(Reading, Instant, f32)>,
    /// The hovered button's sweep, 0 to 1.
    pub sweep: f32,
    /// The gauges' words and brushes, kept between paints.
    words: RefCell<HashMap<u64, Word>>,
    pens: RefCell<Option<Pens>>,
    /// The buttons' brushes: edge, fill, hovered edge and fill, armed fill, danger, ink, a name on a lit face.
    act_pens: Kept<[ID2D1Brush; 8]>,
    /// The reading drawn while the gauges glide, and a figure being written, their room kept between frames.
    mixed: RefCell<Reading>,
    figure: RefCell<String>,
    /// The network's peak and its label, written again only when it changes.
    peak: RefCell<(u64, String)>,
    /// Each gauge's place, as last drawn: the glitch picks among them.
    pub gauge_rects: RefCell<Vec<D2D_RECT_F>>,
    /// The height of the gauges' card as last drawn, 0 before the first paint.
    card: std::cell::Cell<f32>,
    /// The compositor moves the bars and rolls the figures: the paints leave them out and list them in `movers`.
    pub given: std::cell::Cell<bool>,
    movers: RefCell<Movers>,
    /// How far the fill stood at the last paint.
    stood: std::cell::Cell<Stand>,
}

/// How far a fill stands, what leads it and its halo.
type Stand = (f32, Option<(f32, f32)>, f32);

/// What moves while the gauges fill, as last laid out.
#[derive(Clone, Default, PartialEq)]
pub struct Movers {
    bars: Vec<Mover>,
    figures: Vec<Figure>,
}

/// A bar's place when full, its way, up or across, and how full it is at both ends of the fill, in percent.
#[derive(Clone, Copy, PartialEq)]
struct Mover {
    at: D2D_RECT_F,
    up: bool,
    from: f32,
    to: f32,
}

impl Mover {
    /// Where the bar ends at `share` of its fill.
    fn end(&self, share: f32) -> f32 {
        let full = lit(self.from + (self.to - self.from) * share);
        if self.up { self.at.bottom - (self.at.bottom - self.at.top) * full } else { self.at.left + (self.at.right - self.at.left) * full }
    }

    /// The whole pixels its end goes through in all its fill.
    fn zone(&self) -> D2D_RECT_F {
        let (a, b) = (self.end(0.0), self.end(anim::fill_reach()));
        let (lo, hi) = (a.min(b).floor(), a.max(b).floor() + 1.0);
        let r = D2D_RECT_F { left: self.at.left.floor(), top: self.at.top.floor(), right: self.at.right.ceil(), bottom: self.at.bottom.ceil() };
        if self.up { D2D_RECT_F { top: lo, bottom: hi, ..r } } else { D2D_RECT_F { left: lo, right: hi, ..r } }
    }
}

/// A figure rolling: what it reads at both ends of the fill, its right edge and its top.
#[derive(Clone, PartialEq)]
struct Figure {
    from: String,
    to: String,
    right: f32,
    y: f32,
}

/// The pictures of every bar empty and lit, kept from one fill to the next while the bars stand where they did, and
/// the rolling figures'.
pub struct Sheets {
    look: u64,
    bars: Vec<D2D_RECT_F>,
    empty: Surface,
    lit: Surface,
    figures: Surface,
}

/// A full bar, in percent.
const FULL: f32 = 100.0;
/// The compositor runs a curve and rolls a figure in steps of this, shorter than most screens' frame.
const PIECE_MS: f32 = 4.0;

/// The share of a bar `pct` lights.
fn lit(pct: f32) -> f32 {
    pct.clamp(0.0, FULL) / FULL
}

/// Writes in `out` the figure `to` rolling up from `from`: its number between both, as many decimals as `to` has,
/// its unit kept. A figure that is not a number, or changes unit, shows as it is.
fn roll(out: &mut String, from: &str, to: &str, k: f32) {
    let ((na, ua), (nb, ub)) = (split(from), split(to));
    out.clear();
    match (number(na), number(nb)) {
        (Some(a), Some(b)) if ua == ub && k < 1.0 => {
            let decimals = nb.find(['.', ',']).map_or(0, |i| nb.len() - i - 1);
            let _ = write!(out, "{:.*}", decimals, a + (b - a) * k);
            if nb.contains(',')
                && let Some(i) = out.find('.')
            {
                out.replace_range(i..=i, ",");
            }
            out.push_str(ub);
        }
        _ => out.push_str(to),
    }
}

/// A figure's number and its unit.
fn split(s: &str) -> (&str, &str) {
    s.split_at(s.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).unwrap_or(s.len()))
}

/// A figure written with a decimal point or comma.
fn number(s: &str) -> Option<f32> {
    let mut buf = [0u8; 24];
    let b = s.as_bytes();
    if b.is_empty() || b.len() > buf.len() {
        return None;
    }
    for (o, &c) in buf.iter_mut().zip(b) {
        *o = if c == b',' { b'.' } else { c };
    }
    std::str::from_utf8(&buf[..b.len()]).ok()?.parse().ok()
}

/// Makes `out` the reading `to` with its bars and figures `k` of the way from `from`, in the room `out` already has.
fn mix_into(out: &mut Reading, from: &Reading, to: &Reading, k: f32) {
    let m = |a: f32, b: f32| a + (b - a) * k;
    let g = |o: &mut Gauge, a: &Gauge, b: &Gauge| {
        o.pct = m(a.pct, b.pct);
        o.text.clone_from(&b.text);
        roll(&mut o.value, &a.value, &b.value, k);
    };
    g(&mut out.cpu, &from.cpu, &to.cpu);
    g(&mut out.ram, &from.ram, &to.ram);
    g(&mut out.net, &from.net, &to.net);
    match (&from.gpu, &to.gpu) {
        (Some(a), Some(b)) => g(out.gpu.get_or_insert_with(Gauge::default), a, b),
        _ => out.gpu.clone_from(&to.gpu),
    }
    out.cores.clone_from(&to.cores);
    for (c, a) in out.cores.iter_mut().zip(&from.cores) {
        *c = m(*a, *c);
    }
    out.net_hist.clone_from(&to.net_hist);
    out.disks.truncate(to.disks.len());
    for (i, d) in to.disks.iter().enumerate() {
        match out.disks.get_mut(i) {
            Some(o) => {
                o.label.clone_from(&d.label);
                o.text.clone_from(&d.text);
                o.pct = m(from.disks.get(i).map_or(d.pct, |a| a.pct), d.pct);
            }
            None => out.disks.push(crate::stats::Disk { pct: m(from.disks.get(i).map_or(d.pct, |a| a.pct), d.pct), ..d.clone() }),
        }
    }
}

/// Where the gauges stand on their way to `to`.
fn drawn(to: &Reading, from: &Option<(Reading, Instant, f32)>) -> Reading {
    let mut r = to.clone();
    if let Some((from, at, ms)) = from {
        mix_into(&mut r, from, to, anim::fill(*at, *ms));
    }
    r
}

/// Some bar of `to` stands a pixel or more from where it is in `from`, at `px_per_pct` pixels per percent.
fn bars_move(from: &Reading, to: &Reading, px_per_pct: f32) -> bool {
    let gauges = [(&from.cpu, &to.cpu), (&from.ram, &to.ram), (&from.net, &to.net)].into_iter().chain(from.gpu.as_ref().zip(to.gpu.as_ref())).map(|(a, b)| (a.pct, b.pct));
    let cores = from.cores.iter().copied().zip(to.cores.iter().copied());
    let disks = from.disks.iter().zip(&to.disks).map(|(a, b)| (a.pct, b.pct));
    gauges.chain(cores).chain(disks).any(|(a, b)| (b - a).abs() * px_per_pct >= 1.0)
}

impl Widgets {
    pub fn new(gpu: &Gpu, look: Look, w: f32, h: f32) -> Result<Self> {
        let mut me = Self { look, gd: theme::of(Element::Gauges).gauges(), w, h, left: look.inset(Side::Left), acts: Vec::new(), act_rects: Vec::new(), act_texts: Vec::new(), act_icons: Vec::new(), hover: None, armed: false, labels: config::widget_style("actionStyle", "labels"), acts_right: matches!(theme::layout().actions, Corner::TopRight | Corner::BottomRight), acts_top: matches!(theme::layout().actions, Corner::TopLeft | Corner::TopRight), acts_head: 0.0, gauges_left: matches!(theme::layout().gauges, Corner::TopLeft | Corner::BottomLeft), top: 0.0, reading: None, from: None, sweep: 0.0, words: RefCell::default(), pens: RefCell::new(None), act_pens: Kept::default(), mixed: RefCell::default(), figure: RefCell::default(), peak: RefCell::default(), gauge_rects: RefCell::new(Vec::new()), card: std::cell::Cell::new(0.0), given: std::cell::Cell::new(false), movers: RefCell::default(), stood: Default::default() };
        me.relist(gpu)?;
        Ok(me)
    }

    /// Reads the quick actions again, after the settings changed them.
    pub fn relist(&mut self, gpu: &Gpu) -> Result<()> {
        self.acts = if config::widget("actions") { actions(gpu, sized(self.look, Element::Actions)) } else { Vec::new() };
        (self.hover, self.armed) = (None, false);
        self.lay_acts(gpu)
    }

    /// Places the buttons at the height of the dock, or right-aligned over the status bar: icon buttons square, the
    /// others as wide as their name; an armed shutdown button spells out the confirmation.
    pub fn lay_acts(&mut self, gpu: &Gpu) -> Result<()> {
        let (bl, skin) = (self.look, Skin::of(Element::Actions));
        let (l, t, d) = (sized(bl, Element::Actions), skin.look.tokens, skin.look.actions());
        let (bh, step) = (acts_h(bl), l.px(d.step) * config::widget_factor("actionsGap"));
        // bottom left, they stand at the dock's height, beside it
        let by_dock = !self.acts_right && !self.acts_top && l.bar_side == Side::Bottom;
        let y = if self.acts_top { self.acts_head.max(l.inset(Side::Top)) } else if by_dock { (self.h - bl.lift - (bl.bar_h() + bh) / 2.0).min(self.h - bh - bl.edge) } else { self.h - l.above_bars() - bh };
        let mut x = if by_dock { self.left } else { l.inset(Side::Left) };
        (self.act_rects, self.act_texts, self.act_icons) = (Vec::new(), Vec::new(), Vec::new());
        for a in &self.acts {
            let armed = a.power && self.armed;
            let label = if armed { Some(lang::tr(lang::CONFIRM_SHORT).to_uppercase()) } else if (a.icon.is_none() && a.own.is_none()) || self.labels { Some(a.label.to_uppercase()) } else { None };
            // Netrunner types its actions as commands
            let label = label.map(|s| if skin.family() == Family::Netrunner { format!("{} {s}", if armed { "!" } else { "$" }) } else { s });
            let (face, size) = (t.head, l.px(d.text));
            let text = label.map(|s| gpu.text(&s, face.family, size, DWRITE_FONT_WEIGHT(face.weight as i32), size * t.scale.title.track.max(d.text_track))).transpose()?;
            let px = icon_px(l, a);
            let w = match (&text, !armed && (a.own.is_some() || a.icon.is_some())) {
                (Some(t), true) => t.w + l.px(d.room_icon) + px,
                (Some(t), false) => t.w + l.px(d.room),
                (None, _) => bh,
            };
            self.act_rects.push(rect(x, y, w, bh));
            self.act_texts.push(text);
            x += w + step;
        }
        if self.acts_right {
            let dx = self.w - l.inset(Side::Right) - (x - step);
            for r in &mut self.act_rects {
                (r.left, r.right) = (r.left + dx, r.right + dx);
            }
        }
        // the icons take the ink that reads on the wallpaper where the buttons stand
        let ink = Skin::svg(skin.on_desk(self.acts_area()).text());
        for a in &self.acts {
            let icon = if a.power && self.armed { None } else if let Some(own) = &a.own { Some(own.clone()) } else { a.icon.map(|i| icons::picture(gpu, &icons::art(i, &ink, d.stroke), icon_px(l, a))).transpose()? };
            self.act_icons.push(icon);
        }
        Ok(())
    }

    pub fn look(&self) -> Look {
        self.look
    }

    /// The gauges' look, at their size.
    fn gl(&self) -> Look {
        sized(self.look, Element::Gauges)
    }

    /// The bottom of the buttons and their gap when they stand in a top corner on the gauges' side, else 0.
    pub fn acts_under(&self) -> f32 {
        let same = self.acts_right != self.gauges_left;
        match self.act_rects.first() {
            Some(r) if self.acts_top && same => r.bottom + self.look.gap,
            _ => 0.0,
        }
    }

    /// The area the buttons take, for a partial redraw.
    pub fn acts_area(&self) -> D2D_RECT_F {
        let (l, d) = (self.look, theme::of(Element::Actions).actions());
        let seed = rect(if self.acts_right { self.w - l.inset(Side::Right) } else { l.inset(Side::Left) }, self.act_rects.first().map_or(self.h, |r| r.top), 0.0, 0.0);
        let r = self.act_rects.iter().fold(seed, |a, r| union(a, *r));
        // room for the confirmation, wider than the icon it replaces, and for the outer half of the buttons' borders
        let al = sized(l, Element::Actions);
        let (m, grow) = (al.px(d.margin), al.px(d.grow));
        let (left, right) = if self.acts_right { (r.left - grow, r.right + m) } else { (r.left - m, r.right + grow) };
        D2D_RECT_F { left, top: r.top - m, right, bottom: r.bottom + m }
    }

    pub fn act_rects(&self) -> &[D2D_RECT_F] {
        &self.act_rects
    }

    /// A new reading: with the gauge animation and `glide`, the bars move to it until the next one, from where they
    /// are drawn now.
    pub fn read(&mut self, r: Reading, glide: bool) {
        // a refill outlasts a reading: it goes on to the new one
        if self.from.as_ref().is_some_and(|f| f.2 > crate::stats::period() as f32 && !anim::filled(f.1, f.2)) {
            self.reading = Some(r);
            return;
        }
        let old = self.shown();
        // a glide no bar would show is frames for nothing: the new reading is drawn once
        let px_per_pct = self.gl().px(self.gd.width) / 100.0;
        self.from = old.filter(|o| glide && config::animation("gauge") && bars_move(o, &r, px_per_pct)).map(|o| (o, Instant::now(), crate::stats::period() as f32));
        self.reading = Some(r);
    }

    /// The bars empty, then filling to the last reading; false when there is none.
    pub fn refill(&mut self) -> bool {
        let Some(mut empty) = self.reading.clone() else { return false };
        for g in [Some(&mut empty.cpu), empty.gpu.as_mut(), Some(&mut empty.ram)].into_iter().flatten() {
            g.pct = 0.0;
        }
        empty.cores.fill(0.0);
        empty.disks.iter_mut().for_each(|d| d.pct = 0.0);
        self.from = Some((empty, Instant::now(), crate::stats::period() as f32 + 1000.0));
        true
    }

    fn stands(&self) -> Stand {
        self.from.as_ref().map_or((1.0, None, 0.0), |(_, at, ms)| (anim::fill(*at, *ms), anim::gauge_lead(*at, *ms), anim::gauge_flash(*at, *ms)))
    }

    /// The fill stands where the last paint showed it: a step not over yet.
    pub fn still(&self) -> bool {
        self.stands() == self.stood.get()
    }

    /// The compositor can run the fill under way: flat bars and figures on a line, with no light of their own.
    pub fn runs(&self) -> bool {
        let (Some(r), Some((_, at, ms))) = (&self.reading, &self.from) else { return false };
        let skin = Skin::of(Element::Gauges);
        let flat = match skin.family() {
            Family::Corpo => true,
            // its cores light up in place
            Family::Netrunner => !config::widget("cores") || r.cores.is_empty(),
            Family::NeonStreet | Family::Holo => false,
        };
        flat && config::widget("gauges") && bar_of(&skin.look).glow.is_none() && anim::fill_keys(*at, *ms, PIECE_MS).is_some()
    }

    /// What the last paint left to the compositor.
    pub fn movers(&self) -> Movers {
        self.movers.borrow().clone()
    }

    /// Hands the compositor what the last paint left out: the bars on their way and the figures rolling. Comes with the
    /// moments a figure takes more or less room: the detail beside it moves, for a paint to show.
    pub fn run(&self, gpu: &Gpu, top: &Surface, sheets: &mut Option<Sheets>) -> Result<Option<(Slides, Vec<Instant>)>> {
        let Some(keys) = self.from.as_ref().and_then(|(_, at, ms)| anim::fill_keys(*at, *ms, PIECE_MS)) else { return Ok(None) };
        let (movers, pens) = (self.movers.borrow(), self.pens.borrow());
        let Some(p) = pens.as_ref() else { return Ok(None) };
        let bars: Vec<D2D_RECT_F> = movers.bars.iter().map(|b| b.at).collect();
        let all = bars.iter().copied().reduce(union).unwrap_or_default();
        let (x0, y0) = (all.left.floor(), all.top.floor());
        let moved = |r: D2D_RECT_F| D2D_RECT_F { left: r.left - x0, top: r.top - y0, right: r.right - x0, bottom: r.bottom - y0 };
        if sheets.as_ref().is_none_or(|s| s.look != p.key || s.bars != bars) {
            let sheet = |pct: f32| -> Result<Surface> {
                let s = gpu.sheet((all.right.ceil() - x0) as u32, (all.bottom.ceil() - y0) as u32)?;
                gpu.frame_sheet(&s, |dc| {
                    for b in &movers.bars {
                        self.bar(dc, p, moved(b.at), b.up, pct);
                    }
                    Ok(())
                })?;
                Ok(s)
            };
            let figures = sheets.take().map_or_else(|| gpu.sheet(1, 1), |s| Ok(s.figures))?;
            *sheets = Some(Sheets { look: p.key, bars, empty: sheet(0.0)?, lit: sheet(FULL)?, figures });
        }
        let Some(sheets) = sheets else { return Ok(None) };
        let fills = movers.bars.iter().filter(|b| b.from != b.to).map(|b| {
            let full = moved(b.at);
            let whole = if b.up { (full.top, full.bottom) } else { (full.left, full.right) };
            Fill { empty: &sheets.empty, lit: &sheets.lit, at: moved(b.zone()), up: b.up, whole, keys: keys.iter().map(|k| (k.0, b.end(k.1) - if b.up { y0 } else { x0 })).collect() }
        });
        let fills: Vec<Fill> = fills.collect();
        let (strips, turns) = self.roll_sheet(gpu, p, &movers.figures, &keys, &mut sheets.figures)?;
        let now = Instant::now();
        Ok(Some((gpu.fills(top, (x0, y0), &fills, &sheets.figures, &strips)?, turns.into_iter().map(|t| now + std::time::Duration::from_secs_f32(t)).collect())))
    }

    /// Draws every text `figures` roll through on `sheet`, each in a cell, and says when each shows in its place; with
    /// the moments, in seconds, one takes other room than the one before.
    fn roll_sheet(&self, gpu: &Gpu, p: &Pens, figures: &[Figure], keys: &[(f32, f32)], sheet: &mut Surface) -> Result<(Vec<Strip>, Vec<f32>)> {
        let mut said = String::new();
        let mut fresh = Vec::new();
        // per figure, its place; per text, from when, the word and where it stands in that place
        let (mut places, mut texts, mut turns) = (Vec::new(), Vec::new(), Vec::new());
        let (mut cw, mut ch) = (1.0f32, 1.0f32);
        for f in figures {
            let first = texts.len();
            let mut last = String::new();
            for k in keys.windows(2) {
                let ((t0, a), (t1, b)) = (k[0], k[1]);
                let steps = ((t1 - t0) * 1000.0 / PIECE_MS).ceil().max(1.0);
                for share in (0..steps as u32).map(|i| i as f32 / steps) {
                    roll(&mut said, &f.from, &f.to, a + (b - a) * share);
                    if said != last {
                        last.clone_from(&said);
                        if !self.words.borrow().contains_key(&word_key(&said, p.value)) {
                            fresh.push(word_key(&said, p.value));
                        }
                        texts.push((t0 + (t1 - t0) * share, self.word(gpu, &said, p.value)?));
                    }
                }
            }
            let room = |t: &(f32, Said)| t.1.w.max(self.gl().px(self.gd.figure_min));
            turns.extend(texts[first..].windows(2).filter(|w| room(&w[0]) != room(&w[1])).map(|w| w[1].0));
            let widest = texts[first..].iter().map(|t| t.1.w).fold(0.0, f32::max);
            let at = ((f.right - widest).floor() - p.pad, f.y.floor() - p.pad);
            (cw, ch) = (cw.max((f.right - at.0 + p.pad).ceil()), ch.max((f.y - at.1 + p.pad).ceil() + texts[first..].iter().map(|t| t.1.h).fold(0.0, f32::max).ceil()));
            places.push((f, at, first..texts.len()));
        }
        // a block: DirectComposition takes memory for at least 1024 rows as wide as what is drawn, however few are
        let across = (texts.len() as f32).sqrt().ceil().max(1.0);
        let cell = |i: usize| ((i as f32 % across) * cw, (i as f32 / across).floor() * ch);
        let (w, h) = ((across.min(texts.len() as f32) * cw) as u32, ((texts.len() as f32 / across).ceil() * ch) as u32);
        if w > sheet.w || h > sheet.h {
            *sheet = gpu.sheet(w.max(sheet.w), h.max(sheet.h))?;
        }
        if !texts.is_empty() {
            gpu.frame_sheet(sheet, |dc| {
                for (f, at, own) in &places {
                    for i in own.clone() {
                        let (c, word) = (cell(i), texts[i].1);
                        self.put(dc, p, word, c.0 + f.right - word.w - at.0, c.1 + f.y - at.1, INK)?;
                    }
                }
                Ok(())
            })?;
        }
        // the texts rolled through go with this fill: the next one rolls through others
        fresh.iter().for_each(|k| drop(self.words.borrow_mut().remove(k)));
        let strip = |(_, at, own): (&Figure, (f32, f32), std::ops::Range<usize>)| Strip {
            at: D2D_RECT_F { left: at.0, top: at.1, right: at.0 + cw, bottom: at.1 + ch },
            keys: own.map(|i| (texts[i].0 * 1000.0, at.0 - cell(i).0, at.1 - cell(i).1)).collect(),
            alpha: 1.0,
        };
        Ok((places.into_iter().map(strip).collect(), turns))
    }

    /// The reading as the gauges show it now.
    fn shown(&self) -> Option<Reading> {
        Some(drawn(self.reading.as_ref()?, &self.from))
    }

    pub fn act_at(&self, x: f32, y: f32) -> Option<usize> {
        self.act_rects.iter().position(|r| arasaka_ui::inside(r, x, y))
    }

    /// The buttons as their family draws them: Corpo's bare labels underlined in the accent, Netrunner's wired boxes,
    /// Neon's capsules lit on hover, Holo's glass capsules.
    pub fn paint_acts(&self, gpu: &Gpu, dc: &Dc) -> Result<()> {
        let (l, skin) = (sized(self.look, Element::Actions), Skin::of(Element::Actions).on_desk(self.acts_area()));
        let (family, d) = (skin.family(), skin.look.actions());
        let pens = self.act_pens.get(|| {
            let b = |c: u32, a: f32| gpu.brush(rgba(c, a));
            let bg = crate::skin::hex(skin.look.roles.bg);
            let (edge, hot_edge, fill, hot_fill) = match family {
                Family::Corpo => (skin.text(), skin.accent(), bg, bg),
                Family::Netrunner => (skin.accent2(), skin.accent2(), bg, skin.accent2()),
                Family::NeonStreet => (skin.text(), skin.accent(), bg, skin.accent()),
                Family::Holo => (skin.text(), skin.accent(), skin.surface(), skin.accent()),
            };
            Ok([b(edge, d.edge_alpha)?, b(fill, d.fill_alpha)?, b(hot_edge, 1.0)?, b(hot_fill, d.hot_alpha)?, b(skin.danger(), d.armed_alpha)?, b(skin.danger(), 1.0)?, b(skin.text(), 1.0)?, b(bg, 1.0)?])
        })?;
        let [edge, fill, hot_edge, hot_fill, armed_fill, danger, ink, on_lit] = &*pens;
        // a lit wire or tube fills the whole face: its name takes the background's colour
        let lit_face = matches!(family, Family::Netrunner | Family::NeonStreet);
        let cut = skin.corner(Cut::Control, self.act_rects.first().map_or(l.px(d.height), |r| r.bottom - r.top), l.scale);
        for (i, r) in self.act_rects.iter().enumerate() {
            let armed = self.armed && self.acts[i].power;
            let hot = self.hover == Some(i) || armed;
            if family == Family::Corpo {
                let grow = if armed { 1.0 } else if hot { self.sweep.max(d.underline) } else { 0.0 };
                if grow > 0.0 {
                    let line = rect(r.left, r.bottom - l.px(1.0), (r.right - r.left) * grow, l.px(1.0).max(1.0));
                    unsafe { dc.FillRectangle(&line, if armed { danger } else { hot_edge }) };
                }
            } else {
                crate::glass::desk(gpu, dc, &skin, *r, Cut::Control, l.scale)?;
                let (e, f) = if armed { (danger, armed_fill) } else if hot { (hot_edge, hot_fill) } else { (edge, fill) };
                skin.shape(gpu, dc, *r, Cut::Control, l.scale, e, f)?;
            }
            if self.hover == Some(i) {
                anim::sweep(gpu, dc, Element::Actions, *r, cut, self.sweep)?;
            }
            let px = icon_px(l, &self.acts[i]);
            let text = &self.act_texts[i];
            if let Some(s) = &self.act_icons[i] {
                // with its name, the icon leads; alone, it sits in the middle
                let x = if text.is_some() { r.left + l.px(d.lead) } else { (r.left + r.right - px) / 2.0 };
                unsafe { dc.DrawBitmap(s, Some(&rect(x, (r.top + r.bottom - px) / 2.0, px, px)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None) };
            }
            if let Some(t) = text {
                let x = r.left + l.px(d.lead) + if self.act_icons[i].is_some() { px + l.px(d.icon_gap) } else { 0.0 };
                t.draw(dc, x, r.top + (r.bottom - r.top - t.h) / 2.0, if armed && lit_face { on_lit } else if armed { danger } else if hot && lit_face { on_lit } else { ink });
            }
        }
        Ok(())
    }

    /// The area of the gauges, for the redraw at each reading: up to the screen's edges on their side.
    pub fn gauges_area(&self) -> D2D_RECT_F {
        let (l, d) = (self.gl(), self.gd);
        let w = self.side_inset() + l.px(d.width) + l.px(d.reach);
        // a card taller than its usual room (many cores or disks) is still all inside: a repaint that clears it draws it
        let tall = (self.top.max(l.inset(Side::Top)) + self.card.get() + l.px(d.card) - self.top).max(self.h * d.reach_down);
        rect(if self.gauges_left { 0.0 } else { self.w - w }, self.top, w, tall)
    }

    /// The bottom of what stands at the top of the screen on the right or the left: the gauges' card once drawn, the
    /// action buttons; 0 when nothing does.
    pub fn top_bottom(&self, right: bool) -> f32 {
        let c = self.card.get();
        let gauges = if self.gauges_left == right || c <= 0.0 || !config::widget("gauges") { 0.0 } else { self.top.max(self.look.inset(Side::Top)) + c };
        let acts = match self.act_rects.first() {
            Some(r) if self.acts_top && self.acts_right == right => r.bottom,
            _ => 0.0,
        };
        gauges.max(acts)
    }

    /// The gauges' card as last drawn.
    pub fn card_rect(&self) -> D2D_RECT_F {
        let l = self.gl();
        let m = l.px(self.gd.card);
        rect(self.gauges_x() - m, self.top.max(l.inset(Side::Top)), l.px(self.gd.width) + 2.0 * m, self.card.get())
    }

    /// The gauges' distance from the screen's edge on their side.
    fn side_inset(&self) -> f32 {
        self.look.inset(if self.gauges_left { Side::Left } else { Side::Right })
    }

    /// Where the gauges' column starts, inside their card kept `inset` from the screen's edge on their side.
    fn gauges_x(&self) -> f32 {
        let l = self.gl();
        let m = l.px(self.gd.card);
        if self.gauges_left { self.side_inset() + m } else { self.w - self.side_inset() - m - l.px(self.gd.width) }
    }

    /// The gauges on the dock's plate, as their family draws it. `stage`: how gauge `i`, its top at the height given,
    /// shows while the entrance or the wake plays, from the top down.
    pub fn paint_gauges(&self, gpu: &Gpu, dc: &Dc, stage: &dyn Fn(usize, f32) -> Option<Pose>) -> Result<()> {
        let Some(to) = &self.reading else { return Ok(()) };
        let mut mixed = self.mixed.borrow_mut();
        let r: &Reading = match &self.from {
            Some((from, at, ms)) => {
                mix_into(&mut mixed, from, to, anim::fill(*at, *ms));
                &mixed
            }
            None => to,
        };
        self.gauge_rects.borrow_mut().clear();
        *self.movers.borrow_mut() = Movers::default();
        self.stood.set(self.stands());
        let (l, skin) = (self.gl(), Skin::of(Element::Gauges).on_card(if self.card.get() > 0.0 { self.card_rect() } else { self.gauges_area() }));
        let p = self.pens(gpu, &skin)?;
        let p = &*p;
        if !config::widget("gauges") {
            self.words.borrow_mut().clear();
            return Ok(());
        }
        let x = self.gauges_x();
        let top = self.top.max(l.inset(Side::Top));
        let m = l.px(self.gd.card);
        if self.card.get() <= 0.0 {
            unsafe { dc.PushAxisAlignedClip(&D2D_RECT_F::default(), D2D1_ANTIALIAS_MODE_ALIASED) };
            let bottom = self.items(gpu, dc, p, r, x, top + m, &|_, _| None);
            unsafe { dc.PopAxisAlignedClip() };
            self.card.set(bottom? - top + m);
            self.gauge_rects.borrow_mut().clear();
            *self.movers.borrow_mut() = Movers::default();
        }
        let card = self.card_rect();
        self.staged(dc, stage(0, top), top, &|dc| {
            skin.desk_frame(gpu, dc, card, l.scale)?;
            Ok(top)
        })?;
        let bottom = self.items(gpu, dc, p, r, x, top + m, stage)?;
        self.card.set(bottom - top + m);
        // after the paint: what it showed is kept
        self.words.borrow_mut().retain(|_, w| w.used.elapsed() < WORD_LIFE);
        Ok(())
    }

    /// The gauges from `y` down; returns the bottom of the last.
    #[allow(clippy::too_many_arguments)]
    fn items(&self, gpu: &Gpu, dc: &Dc, p: &Pens, r: &Reading, x: f32, y: f32, stage: &dyn Fn(usize, f32) -> Option<Pose>) -> Result<f32> {
        let (l, d, on) = (self.gl(), self.gd, config::widget);
        let gap = l.px(d.gap);
        let (mut y, mut bottom, mut i) = (y, y, 0);
        let mut next = |y: f32, draw: &dyn Fn(&Dc) -> Result<f32>| {
            let pose = stage(i, y);
            i += 1;
            let b = self.staged(dc, pose, y, draw)?;
            bottom = b;
            Ok::<f32, windows::core::Error>(b + gap)
        };
        if matches!(p.family, Family::NeonStreet | Family::Holo) {
            let cols = [on("cpu").then_some(("CPU", &r.cpu)), r.gpu.as_ref().filter(|_| on("gpu")).map(|g| ("GPU", g)), on("ram").then_some(("RAM", &r.ram))];
            if cols.iter().any(Option::is_some) {
                y = next(y, &|dc| self.columns(gpu, dc, p, x, y, &cols))?;
            }
            if on("cpu") && on("cores") && !r.cores.is_empty() {
                y = next(y, &|dc| self.cores(dc, p, x, y, &r.cores))?;
            }
        } else {
            if on("cpu") {
                y = next(y, &|dc| {
                    let y = self.gauge(gpu, dc, p, x, y, "CPU", &r.cpu)?;
                    Ok(if on("cores") && !r.cores.is_empty() { self.cores(dc, p, x, y + l.px(d.cores_top), &r.cores)? } else { y })
                })?;
            }
            if let Some(g) = r.gpu.as_ref().filter(|_| on("gpu")) {
                y = next(y, &|dc| self.gauge(gpu, dc, p, x, y, "GPU", g))?;
            }
            if on("ram") {
                y = next(y, &|dc| self.gauge(gpu, dc, p, x, y, "RAM", &r.ram))?;
            }
        }
        if on("net") {
            y = next(y, &|dc| self.net(gpu, dc, p, x, y, &r.net, &r.net_hist))?;
        }
        if on("disks") && !r.disks.is_empty() {
            next(y, &|dc| self.disks(gpu, dc, p, x, y, r))?;
        }
        Ok(bottom)
    }

    /// Neon's tubes or Holo's rings side by side, the figure on or in each, the name and detail under it.
    fn columns(&self, gpu: &Gpu, dc: &Dc, p: &Pens, x: f32, y: f32, cols: &[Option<(&str, &Gauge)>; 3]) -> Result<f32> {
        let (l, d) = (self.gl(), self.gd);
        let cw = l.px(d.width) / cols.iter().flatten().count().max(1) as f32;
        // a ring has no room for what leads a bar: it glows instead while it fills by steps, and a tube does both
        let lead = self.from.as_ref().and_then(|(_, at, ms)| anim::gauge_lead(*at, *ms));
        let flash = self.from.as_ref().map_or(0.0, |(_, at, ms)| lead.map_or(anim::gauge_flash(*at, *ms), |lead| lead.1));
        unsafe { p.halo.SetOpacity(d.halo_alpha.max(d.flash_alpha * flash)) };
        let mut bottom = y;
        for (k, (name, g)) in cols.iter().flatten().enumerate() {
            let (cx, pct) = (x + cw * (k as f32 + 0.5), g.pct.clamp(0.0, 100.0) / 100.0);
            let (value, label) = (self.word(gpu, &g.value, p.big)?, self.word(gpu, name, p.label)?);
            let detail = self.fit(gpu, &g.text, p.small, cw - l.px(d.detail_room))?;
            let mut cy = y;
            if p.family == Family::NeonStreet {
                self.put(dc, p, value, cx - value.w / 2.0, cy, INK)?;
                cy += value.h + l.px(d.tube_gap);
                let (tw, th) = (l.px(d.tube.0), l.px(d.tube.1));
                let tube = rect(cx - tw / 2.0, cy, tw, th);
                let round = |r: D2D_RECT_F| D2D1_ROUNDED_RECT { rect: r, radiusX: (r.right - r.left) / 2.0, radiusY: (r.right - r.left) / 2.0 };
                let lit = th * pct;
                unsafe {
                    dc.FillRoundedRectangle(&round(tube), &p.empty);
                    if lit > 0.0 {
                        let halo = l.px(d.tube_halo) * (1.0 + flash);
                        dc.PushAxisAlignedClip(&D2D_RECT_F { top: tube.bottom - lit - halo, bottom: tube.bottom + halo, left: tube.left - halo, right: tube.right + halo }, D2D1_ANTIALIAS_MODE_ALIASED);
                        dc.FillRoundedRectangle(&round(D2D_RECT_F { left: tube.left - halo, top: tube.top - halo, right: tube.right + halo, bottom: tube.bottom + halo }), &p.halo);
                        dc.PopAxisAlignedClip();
                        if let Some((share, light)) = lead {
                            self.lead(dc, p, rect(tube.left, tube.bottom - lit, tw, lit.min(th * share)), (l.px(d.lead), 0.0), light);
                        }
                        dc.PushAxisAlignedClip(&D2D_RECT_F { top: tube.bottom - lit, ..tube }, D2D1_ANTIALIAS_MODE_ALIASED);
                        dc.FillRoundedRectangle(&round(tube), &p.red);
                        dc.PopAxisAlignedClip();
                    }
                    dc.DrawRoundedRectangle(&round(tube), &p.halo, l.px(d.tube_edge), None);
                }
                cy += th + l.px(d.column_gap);
            } else {
                let (rr, th) = (l.px(d.ring), l.px(d.ring_w));
                let c = v(cx, cy + rr + th);
                unsafe {
                    if flash > 0.0 {
                        dc.DrawEllipse(&D2D1_ELLIPSE { point: c, radiusX: rr, radiusY: rr }, &p.halo, th * 2.0, None);
                    }
                    dc.DrawEllipse(&D2D1_ELLIPSE { point: c, radiusX: rr, radiusY: rr }, &p.empty, th, None);
                    if pct >= 0.999 {
                        dc.DrawEllipse(&D2D1_ELLIPSE { point: c, radiusX: rr, radiusY: rr }, &p.red, th, None);
                    } else if pct > 0.0 {
                        dc.DrawGeometry(&arc(gpu, c, rr, pct)?, &p.red, th, &p.caps);
                    }
                }
                // a long figure steps down to a smaller size until it fits inside the ring
                let room = 2.0 * (rr - th) - l.px(d.ring_room);
                let mut fit = value;
                for f in [p.value, p.body] {
                    if fit.w <= room {
                        break;
                    }
                    fit = self.word(gpu, &g.value, f)?;
                }
                self.put(dc, p, fit, cx - fit.w / 2.0, c.Y - fit.h / 2.0, INK)?;
                cy += 2.0 * (rr + th) + l.px(d.column_gap);
            }
            self.put(dc, p, label, cx - label.w / 2.0, cy, ACC2)?;
            cy += label.h + l.px(d.name_gap);
            self.put(dc, p, detail, cx - detail.w / 2.0, cy, DIM)?;
            cy += detail.h;
            self.gauge_rects.borrow_mut().push(rect(cx - cw / 2.0, y, cw, cy - y));
            bottom = bottom.max(cy);
        }
        unsafe { p.halo.SetOpacity(d.halo_alpha) };
        Ok(bottom)
    }

    /// Draws a gauge as `pose` shows it, `draw` telling where the next one starts. One not in sight yet is laid out
    /// all the same, clipped away, so the next keeps its place.
    fn staged(&self, dc: &Dc, pose: Option<Pose>, y: f32, draw: &dyn Fn(&Dc) -> Result<f32>) -> Result<f32> {
        match pose {
            None => draw(dc),
            Some(p) if p.alpha <= 0.0 || p.reveal <= 0.0 => {
                unsafe { dc.PushAxisAlignedClip(&D2D_RECT_F::default(), D2D1_ANTIALIAS_MODE_ALIASED) };
                let next = draw(dc);
                unsafe { dc.PopAxisAlignedClip() };
                next
            }
            Some(p) => {
                let mut next = Ok(y);
                anim::posed(dc, self.gauges_area(), p, self.look.scale, |dc| {
                    next = draw(dc);
                    Ok(())
                })?;
                next
            }
        }
    }

    /// The disks under a thin line, their names in a column as wide as the longest; returns the bottom of the last.
    fn disks(&self, gpu: &Gpu, dc: &Dc, p: &Pens, x: f32, y: f32, r: &Reading) -> Result<f32> {
        let (l, d) = (self.gl(), self.gd);
        let mut y = self.head(dc, p, x, y);
        let mut names = 0.0f32;
        for disk in &r.disks {
            names = names.max(self.word(gpu, &disk.label, p.body)?.w);
        }
        for (i, disk) in r.disks.iter().enumerate() {
            if i > 0 {
                y += l.px(d.disk_gap);
            }
            let name = self.word(gpu, &disk.label, p.body)?;
            let size = self.word(gpu, &disk.text, p.body)?;
            self.put(dc, p, name, x, y, DIM)?;
            self.put(dc, p, size, x + l.px(d.width) - size.w, y, INK)?;
            let tx = x + names + l.px(d.disk_room);
            let h = l.px(d.disk_track) * p.bar.h;
            let at = rect(tx, y + (name.h - h) / 2.0, x + l.px(d.width) - size.w - l.px(d.disk_room) - tx, h);
            self.filling(dc, p, at, false, disk.pct, &|r| r.disks.get(i).map(|d| d.pct));
            y += name.h;
        }
        Ok(y)
    }

    /// The gauges' brushes and fonts from their family, made again only when the desktop's look changes; the pictures
    /// of their words go with them.
    fn pens(&self, gpu: &Gpu, skin: &Skin) -> Result<std::cell::Ref<'_, Pens>> {
        // the dim follows the wallpaper under the card
        let key = desk_key() ^ u64::from(skin.look.roles.dim);
        if self.pens.borrow().as_ref().is_none_or(|p| p.key != key) {
            let (l, d, t, family) = (self.gl(), self.gd, skin.look.tokens, skin.family());
            let px = l.px(1.0);
            let (ink, dim, accent2) = (skin.text(), skin.dim(), skin.accent2());
            let lit = if matches!(family, Family::Netrunner | Family::Holo) { accent2 } else { skin.accent() };
            let b = |c: u32, a: f32| gpu.brush(rgba(c, a));
            // the accent word reads at 4.5:1 like any text
            let inks = [b(ink, 1.0)?, b(ink, d.soft_alpha)?, b(dim, 1.0)?, b(crate::skin::hex(winrust_common::theme::legible(skin.look.roles.accent2, &skin.look.roles)), 1.0)?];
            let caps = unsafe { gpu.factory.CreateStrokeStyle(&D2D1_STROKE_STYLE_PROPERTIES1 { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, ..Default::default() }, None)? };
            *self.pens.borrow_mut() = Some(Pens {
                key,
                family,
                bar: bar_of(&skin.look),
                inks,
                red: b(lit, 1.0)?,
                line: b(ink, d.line_alpha)?,
                empty: b(ink, d.empty_alpha)?,
                up: b(ink, d.up_alpha)?,
                halo: b(skin.accent(), d.halo_alpha)?,
                // a card holds the words: the hard shadow they need on a bare wallpaper is only a hint on it
                shade: b(0, d.shade_alpha)?,
                caps,
                label: font(t.head, l.px(d.label), t.scale.label.track),
                value: font(t.figures, l.px(d.value), d.value_track),
                big: font(t.figures, l.px(d.big), 0.0),
                body: font(t.body, l.px(d.body), 0.0),
                small: font(t.body, l.px(d.small), 0.0),
                peak: font(t.body, l.px(d.peak), 0.0),
                px,
                pad: (px * d.word_pad).ceil(),
            });
            self.words.borrow_mut().clear();
        }
        Ok(std::cell::Ref::map(self.pens.borrow(), |p| p.as_ref().unwrap()))
    }

    /// Word `s` in `font`, laid out at the first paint that asks for it and kept while the next ones do.
    fn word(&self, gpu: &Gpu, s: &str, font: Font) -> Result<Said> {
        let key = word_key(s, font);
        let mut words = self.words.borrow_mut();
        if !words.get(&key).is_some_and(|k| k.s == s) {
            let text = gpu.text(s, font.0, font.1, font.2, font.3)?;
            words.insert(key, Word { s: s.to_string(), text, shots: Vec::new(), used: Instant::now() });
        }
        let w = words.get_mut(&key).unwrap();
        w.used = Instant::now();
        Ok(Said { key, w: w.text.w, h: w.text.h })
    }

    /// A word over its hard shadow a pixel below, so it reads on bright pictures. The three passes are drawn once into a
    /// picture of the word, laid again whole-pixel aligned while the word stays at the same fraction of a pixel: the
    /// same pixels for a fraction of the cost.
    fn put(&self, dc: &Dc, p: &Pens, said: Said, x: f32, y: f32, ink: usize) -> Result<()> {
        let mut words = self.words.borrow_mut();
        let Some(w) = words.get_mut(&said.key) else { return Ok(()) };
        let brush = &p.inks[ink];
        let passes = [(0.0, p.px, &p.shade), (p.px * 0.5, p.px, &p.shade), (0.0, 0.0, brush)];
        // a figure rolling through a glide lasts a frame: drawn as it is rather than pictured for nothing
        if w.text.garbled() || (self.from.is_some() && w.shots.is_empty()) {
            for (dx, dy, b) in passes {
                w.text.draw(dc, x + dx, y + dy, b);
            }
            return Ok(());
        }
        // on whole pixels a word has one picture per ink, however many places it shows at, as a core's figure does
        let (x, y) = (x.round(), y.round());
        let (bx, by) = (x - p.pad, y - p.pad);
        let (fx, fy) = (x - bx, y - by);
        let i = match w.shots.iter().position(|s| s.ink == ink && s.at == (fx, fy)) {
            Some(i) => i,
            None => {
                let size = ((fx + w.text.w + p.pad).ceil(), (fy + w.text.h + p.pad).ceil());
                let pic = w.text.picture(dc, size.0 as u32, size.1 as u32, fx, fy, &passes)?;
                if w.shots.len() == 4 {
                    w.shots.remove(0);
                }
                w.shots.push(Shot { ink, at: (fx, fy), size, pic });
                w.shots.len() - 1
            }
        };
        let s = &w.shots[i];
        unsafe { dc.DrawBitmap(&s.pic, Some(&rect(bx, by, s.size.0, s.size.1)), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None) };
        w.text.note(dc, x, y);
        Ok(())
    }

    /// Corpo's hairline between the rows of its card; returns where the row starts.
    fn head(&self, dc: &Dc, p: &Pens, x: f32, y: f32) -> f32 {
        let (l, d) = (self.gl(), self.gd);
        if p.family != Family::Corpo {
            return y + l.px(d.row_top);
        }
        unsafe { dc.FillRectangle(&rect(x, y, l.px(d.width), p.px.round().max(1.0)), &p.line) };
        y + l.px(d.rule_gap)
    }

    /// The step just lit of a gauge, over `r` and `out` past it on each side.
    fn lead(&self, dc: &Dc, p: &Pens, r: D2D_RECT_F, (across, along): (f32, f32), light: f32) {
        unsafe {
            let rest = p.red.GetOpacity();
            p.red.SetOpacity(light);
            dc.FillRectangle(&D2D_RECT_F { left: r.left - across, top: r.top - along, right: r.right + across, bottom: r.bottom + along }, &p.red);
            p.red.SetOpacity(rest);
        }
    }

    /// Name, detail and figure on one line, the bar under them; returns the bottom of the bar.
    fn gauge(&self, gpu: &Gpu, dc: &Dc, p: &Pens, x: f32, y: f32, name: &str, g: &Gauge) -> Result<f32> {
        let (l, d) = (self.gl(), self.gd);
        let ty = self.line(gpu, dc, p, x, y, name, g)?;
        let h = l.px(d.track) * p.bar.h;
        if let Some((_, at, ms)) = &self.from {
            let (full, lit, out) = (l.px(d.width), l.px(d.width) * g.pct.clamp(0.0, 100.0) / 100.0, l.px(d.lead));
            if let Some((share, light)) = anim::gauge_lead(*at, *ms) {
                let w = lit.min(full * share);
                self.lead(dc, p, rect(x + lit - w, ty, w, h), (0.0, out), light);
            }
            let flash = anim::gauge_flash(*at, *ms);
            if flash > 0.0 {
                unsafe {
                    p.halo.SetOpacity(d.flash_alpha * flash);
                    dc.FillRectangle(&rect(x - out, ty - out * 2.0, lit + out * 2.0, h + out * 2.0 * 2.0), &p.halo);
                    p.halo.SetOpacity(d.halo_alpha);
                }
            }
        }
        self.filling(dc, p, rect(x, ty, l.px(d.width), h), false, g.pct, &|r| gauge_of(r, name).map(|g| g.pct));
        self.gauge_rects.borrow_mut().push(D2D_RECT_F { left: x, top: y, right: x + l.px(d.width), bottom: ty + h });
        Ok(ty + h)
    }

    /// The network: its line, then a bar per second of the last minute, download in red and upload in ink over it,
    /// scaled to the minute's peak, which is written at the end.
    fn net(&self, gpu: &Gpu, dc: &Dc, p: &Pens, x: f32, y: f32, g: &Gauge, hist: &[(f32, f32)]) -> Result<f32> {
        let (l, d) = (self.gl(), self.gd);
        let top = self.line(gpu, dc, p, x, y, "NET", g)?;
        let peak = hist.iter().fold(1024.0f32, |m, &(d, u)| m.max(d).max(u));
        let label = {
            let mut said = self.peak.borrow_mut();
            if said.0 != peak as u64 || said.1.is_empty() {
                *said = (peak as u64, format!("{} {}", lang::tr(lang::PEAK), lang::rate(peak as u64)));
            }
            self.word(gpu, &said.1, p.peak)?
        };
        let (h, w) = (l.px(d.chart), l.px(d.width) - label.w - l.px(d.chart_room));
        let step = w / crate::stats::NET_SECONDS as f32;
        let bottom = top + h;
        unsafe { dc.FillRectangle(&rect(x, bottom, w, l.px(1.0)), &p.empty) };
        // the newest second at the right edge, like a chart that scrolls
        let start = x + w - step * hist.len() as f32;
        for (i, &(d, u)) in hist.iter().enumerate() {
            let bx = start + i as f32 * step;
            let bar = |v: f32| (v / peak * h).max(if v > 0.0 { l.px(1.0) } else { 0.0 });
            unsafe {
                dc.FillRectangle(&D2D_RECT_F { left: bx, top: bottom - bar(d), right: bx + step - l.px(1.0), bottom }, &p.red);
                dc.FillRectangle(&D2D_RECT_F { left: bx, top: bottom - bar(u), right: bx + step - l.px(1.0), bottom }, &p.up);
            }
        }
        self.put(dc, p, label, x + l.px(d.width) - label.w, bottom - label.h, DIM)?;
        self.gauge_rects.borrow_mut().push(D2D_RECT_F { left: x, top: y, right: x + l.px(d.width), bottom: bottom + l.px(1.0) });
        Ok(bottom + l.px(1.0))
    }

    /// The rule, then name, detail and figure on one line; returns where the bar under them goes. Netrunner writes
    /// the name as a prompt.
    fn line(&self, gpu: &Gpu, dc: &Dc, p: &Pens, x: f32, y: f32, name: &str, g: &Gauge) -> Result<f32> {
        let (l, d) = (self.gl(), self.gd);
        let y = self.head(dc, p, x, y);
        let label = self.word(gpu, &self.figure(format_args!("{}{name}", if p.family == Family::Netrunner { "> " } else { "" })), p.label)?;
        let value = self.word(gpu, &g.value, p.value)?;
        let rolls = self.rolls(name);
        let right = x + l.px(d.width);
        let bottom = y + value.h;
        // the three texts share a baseline, near the bottom of the figure
        let sit = |t: Said| bottom - t.h - (value.h - t.h) * d.baseline;
        self.put(dc, p, label, x, sit(label), if p.family == Family::Netrunner { ACC2 } else { SOFT })?;
        match rolls {
            Some((from, to)) => self.movers.borrow_mut().figures.push(Figure { from, to, right, y }),
            None => self.put(dc, p, value, right - value.w, y, INK)?,
        }
        let room = (right - value.w.max(l.px(d.figure_min)) - l.px(d.text_gap), x + label.w + l.px(d.text_gap));
        let text = self.fit(gpu, &g.text, p.body, room.0 - room.1)?;
        self.put(dc, p, text, (room.0 - text.w).max(room.1), sit(text), DIM)?;
        Ok(bottom + l.px(d.row_bottom))
    }

    /// `s` in `room`: its " · " parts dropped from the first, the least telling, then the last one cut short.
    fn fit(&self, gpu: &Gpu, s: &str, font: Font, room: f32) -> Result<Said> {
        let whole = self.word(gpu, s, font)?;
        if whole.w <= room {
            return Ok(whole);
        }
        let mut rest = s;
        while let Some((_, tail)) = rest.split_once(" · ") {
            rest = tail;
            let t = self.word(gpu, rest, font)?;
            if t.w <= room {
                return Ok(t);
            }
        }
        let chars: Vec<char> = rest.chars().collect();
        let mut last = whole;
        for n in (0..chars.len()).rev() {
            last = self.word(gpu, &format!("{}…", chars[..n].iter().collect::<String>().trim_end()), font)?;
            if last.w <= room {
                break;
            }
        }
        Ok(last)
    }

    /// `args` written in a buffer kept between paints: a figure looked up without a string of its own.
    fn figure(&self, args: std::fmt::Arguments) -> std::cell::Ref<'_, str> {
        {
            let mut f = self.figure.borrow_mut();
            f.clear();
            let _ = f.write_fmt(args);
        }
        std::cell::Ref::map(self.figure.borrow(), String::as_str)
    }

    /// The cores' load: Netrunner's heatmap, a cell per core lit by its load, or a row of thin vertical bars.
    fn cores(&self, dc: &Dc, p: &Pens, x: f32, y: f32, cores: &[f32]) -> Result<f32> {
        let (l, d) = (self.gl(), self.gd);
        let (w, gap) = (l.px(d.width), l.px(d.cores_gap));
        if p.family == Family::Netrunner {
            let (cell, step) = (l.px(d.cell), l.px(d.cell_step));
            let per_row = ((w + l.px(2.0)) / step).floor().max(1.0) as usize;
            unsafe {
                for (i, c) in cores.iter().enumerate() {
                    let (cx, cy) = (x + (i % per_row) as f32 * step, y + (i / per_row) as f32 * step);
                    p.red.SetOpacity(d.cell_alpha + (1.0 - d.cell_alpha) * c.clamp(0.0, 100.0) / 100.0);
                    dc.FillRectangle(&rect(cx, cy, cell, cell), &p.red);
                }
                p.red.SetOpacity(1.0);
            }
            return Ok(y + cores.len().div_ceil(per_row) as f32 * step - (step - cell));
        }
        let (bw, h) = ((w - gap * (cores.len() - 1) as f32) / cores.len() as f32, l.px(d.cores_h));
        for (i, c) in cores.iter().enumerate() {
            self.filling(dc, p, rect(x + i as f32 * (bw + gap), y, bw, h), true, *c, &|r| r.cores.get(i).copied());
        }
        Ok(y + h)
    }

    /// The bar `at`, lit to `pct`: across as its family draws it, or a plain one going `up`.
    fn bar(&self, dc: &Dc, p: &Pens, at: D2D_RECT_F, up: bool, pct: f32) {
        let (w, h) = (at.right - at.left, at.bottom - at.top);
        if !up {
            return track(dc, at.left, at.top, w, h, pct, self.gl(), &p.empty, &p.red, p.bar);
        }
        let lit = h * lit(pct);
        unsafe {
            dc.FillRectangle(&rect(at.left, at.top, w, h - lit), &p.empty);
            dc.FillRectangle(&rect(at.left, at.top + h - lit, w, lit), &p.red);
        }
    }

    /// A bar that may be on its way, `of` reading how full it is: left out where the compositor moves its end.
    fn filling(&self, dc: &Dc, p: &Pens, at: D2D_RECT_F, up: bool, pct: f32, of: &dyn Fn(&Reading) -> Option<f32>) {
        let Some((from, to)) = self.from.as_ref().filter(|_| self.given.get()).zip(self.reading.as_ref()) else { return self.bar(dc, p, at, up, pct) };
        let to = of(to).unwrap_or(pct);
        let m = Mover { at, up, from: of(&from.0).unwrap_or(to), to };
        self.movers.borrow_mut().bars.push(m);
        if m.from == m.to {
            return self.bar(dc, p, at, up, pct);
        }
        let (z, whole) = (m.zone(), rect(0.0, 0.0, self.w, self.h));
        let sides = if up { [D2D_RECT_F { bottom: z.top, ..whole }, D2D_RECT_F { top: z.bottom, ..whole }] } else { [D2D_RECT_F { right: z.left, ..whole }, D2D_RECT_F { left: z.right, ..whole }] };
        for side in sides {
            unsafe { dc.PushAxisAlignedClip(&side, D2D1_ANTIALIAS_MODE_ALIASED) };
            self.bar(dc, p, at, up, pct);
            unsafe { dc.PopAxisAlignedClip() };
        }
    }

    /// The figure of gauge `name` at both ends of the fill, when it rolls on the compositor.
    fn rolls(&self, name: &str) -> Option<(String, String)> {
        let (from, to) = self.from.as_ref().map(|f| &f.0).filter(|_| self.given.get()).zip(self.reading.as_ref())?;
        let (a, b) = (&gauge_of(from, name)?.value, &gauge_of(to, name)?.value);
        (a != b).then(|| (a.clone(), b.clone()))
    }
}

fn word_key(s: &str, font: Font) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    (s, font.0, font.1.to_bits(), font.2.0, font.3.to_bits()).hash(&mut h);
    h.finish()
}

/// The gauge written `name` on its line.
fn gauge_of<'a>(r: &'a Reading, name: &str) -> Option<&'a Gauge> {
    match name {
        "CPU" => Some(&r.cpu),
        "GPU" => r.gpu.as_ref(),
        "RAM" => Some(&r.ram),
        _ => Some(&r.net),
    }
}

/// The arc of a ring around `c`, `r` wide, from the top clockwise over `share` of the turn.
fn arc(gpu: &Gpu, c: windows_numerics::Vector2, r: f32, share: f32) -> Result<windows::Win32::Graphics::Direct2D::ID2D1PathGeometry1> {
    let a = share * std::f32::consts::TAU;
    unsafe {
        let path = gpu.factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.BeginFigure(v(c.X, c.Y - r), D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: v(c.X + r * a.sin(), c.Y - r * a.cos()),
            size: windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F { width: r, height: r },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: if share > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        Ok(path)
    }
}

/// A font: family, size, weight and letter spacing.
pub type Font = (&'static str, f32, DWRITE_FONT_WEIGHT, f32);

/// The inks of the gauges' words, in `Pens::inks`.
const INK: usize = 0;
const SOFT: usize = 1;
const DIM: usize = 2;
const ACC2: usize = 3;

struct Pens {
    /// The desktop's look they were made from.
    key: u64,
    family: Family,
    bar: Bar,
    inks: [ID2D1Brush; 4],
    /// What a bar lights in.
    red: ID2D1Brush,
    line: ID2D1Brush,
    empty: ID2D1Brush,
    up: ID2D1Brush,
    halo: ID2D1Brush,
    shade: ID2D1Brush,
    caps: ID2D1StrokeStyle1,
    label: Font,
    value: Font,
    big: Font,
    body: Font,
    small: Font,
    peak: Font,
    px: f32,
    /// Whole pixels around a word's picture, for the shadow and the glyphs that reach out of their box.
    pad: f32,
}

/// How long a word no paint asked for is kept: a figure that changes is laid out and drawn once, then laid as it was.
/// Figures that come back within a few readings are most of them: 4 s halves the words made against 1 s, for a third
/// more kept.
const WORD_LIFE: std::time::Duration = std::time::Duration::from_secs(4);

struct Word {
    s: String,
    text: Text,
    shots: Vec<Shot>,
    /// When a paint last asked for it.
    used: Instant,
}

/// A picture of a word in one ink, the word at `at` in it, `size` pixels.
struct Shot {
    ink: usize,
    at: (f32, f32),
    size: (f32, f32),
    pic: ID2D1Bitmap,
}

/// A word asked for in this paint: where it is kept, and its size.
#[derive(Clone, Copy)]
struct Said {
    key: u64,
    w: f32,
    h: f32,
}

/// A bar in the family's style `bar`, lit up to `pct`: segments, or one line when they are as long as the bar.
#[allow(clippy::too_many_arguments)]
pub fn track(dc: &Dc, x: f32, y: f32, w: f32, h: f32, pct: f32, l: Look, empty: &ID2D1Brush, full: &ID2D1Brush, bar: Bar) {
    let (seg, step) = (l.px(bar.seg.0), l.px(bar.seg.0 + bar.seg.1));
    let lit = x + w * pct.clamp(0.0, 100.0) / 100.0;
    if let Some((alpha, [side, up, down])) = bar.glow.filter(|_| lit > x) {
        unsafe {
            let o = full.GetOpacity();
            full.SetOpacity(o * alpha);
            dc.FillRectangle(&D2D_RECT_F { left: x - h * side, top: y - h * up, right: lit + h * side, bottom: y + h * down }, full);
            full.SetOpacity(o);
        }
    }
    let mut sx = x;
    while sx < x + w {
        let end = (sx + seg).min(x + w);
        // one fill per segment, two only where the lit end falls: the gauges draw on every frame of their glide
        unsafe {
            if end > lit {
                dc.FillRectangle(&D2D_RECT_F { left: sx.max(lit), top: y, right: end, bottom: y + h }, empty);
            }
            if sx < lit {
                dc.FillRectangle(&D2D_RECT_F { left: sx, top: y, right: end.min(lit), bottom: y + h }, full);
            }
        }
        sx += step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_roll_with_their_unit_and_decimals() {
        let rolled = |from: &str, to: &str, k: f32| {
            let mut out = String::from("stale");
            roll(&mut out, from, to, k);
            out
        };
        assert_eq!(rolled("10%", "30%", 0.5), "20%");
        assert_eq!(rolled("1.0 GB", "2.0 GB", 0.3), "1.3 GB");
        assert_eq!(rolled("1,5 Go", "2,5 Go", 0.5), "2,0 Go");
        assert_eq!(rolled("10%", "3 GB", 0.5), "3 GB");
        assert_eq!(rolled("—", "30%", 0.5), "30%");
        assert_eq!(rolled("10%", "30%", 1.0), "30%");
    }

    #[test]
    fn a_glide_reuses_the_reading_it_draws() {
        let disk = |pct: f32| crate::stats::Disk { label: "C:".into(), pct, text: "1 / 2 TB".into() };
        let at = |cpu: f32, d: Vec<crate::stats::Disk>| Reading { cpu: Gauge { pct: cpu, value: format!("{cpu}%"), ..Default::default() }, disks: d, ..Default::default() };
        let mut out = Reading::default();
        mix_into(&mut out, &at(10.0, vec![disk(20.0)]), &at(30.0, vec![disk(40.0), disk(60.0)]), 0.5);
        assert_eq!((out.cpu.pct, out.cpu.value.as_str(), out.disks.len(), out.disks[0].pct, out.disks[1].pct), (20.0, "20%", 2, 30.0, 60.0));
        mix_into(&mut out, &at(10.0, vec![]), &at(10.0, vec![disk(0.0)]), 0.5);
        assert_eq!(out.disks.len(), 1);
    }

    #[test]
    fn a_glide_needs_a_bar_to_move_a_pixel() {
        let at = |cpu: f32, core: f32| Reading { cpu: Gauge { pct: cpu, ..Default::default() }, cores: vec![core], ..Default::default() };
        assert!(!bars_move(&at(10.0, 50.0), &at(10.1, 50.1), 4.2));
        assert!(bars_move(&at(10.0, 50.0), &at(10.3, 50.0), 4.2));
        assert!(bars_move(&at(10.0, 50.0), &at(10.0, 49.0), 4.2));
    }

    #[test]
    fn a_glide_lasts_the_reading_period_and_retargets_without_a_jump() {
        let at = |cpu: f32| Reading { cpu: Gauge { pct: cpu, ..Default::default() }, ..Default::default() };
        let ago = |ms: u64| Instant::now() - std::time::Duration::from_millis(ms);
        // how far a fill is halfway depends on the gauge slot's variant: anim's tests check each
        let half = drawn(&at(100.0), &Some((at(0.0), ago(250), 500.0))).cpu.pct;
        assert!((0.0..=110.0).contains(&half), "{half}");
        assert_eq!(drawn(&at(100.0), &Some((at(0.0), ago(500), 500.0))).cpu.pct, 100.0);
        let next = drawn(&at(20.0), &Some((at(half), Instant::now(), 500.0))).cpu.pct;
        assert!((next - half).abs() < 0.5, "{half} -> {next}");
    }

    #[test]
    fn power_actions_ask_twice() {
        assert_eq!(icon_of("Éteindre"), (Some(icons::POWER), true));
        assert_eq!(icon_of("Redémarrer"), (Some(icons::RESTART), true));
        assert_eq!(icon_of("Game Modding"), (None, false));
    }
}
