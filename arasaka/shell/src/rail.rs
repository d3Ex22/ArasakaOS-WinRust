//! The rail of app groups on the left of the main screen, in its family's look and layout (`slot`), and the menu of
//! the group under the pointer beside it.
//! A button or an app dragged with the left button moves: groups along the rail, apps within their menu, into another
//! group, or off the rail onto the dock.
use crate::{
    bar::{FONT, Look, plate},
    groups::{self, Group, ICON, OTHER},
    lang,
    skin::{Skin, hex},
    widgets::Kept,
};
use arasaka_ui::{D2D_RECT_F, DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_NORMAL, Dc, Gpu, ID2D1Bitmap1, ID2D1Brush, Instant, Lap, Slide, Text, inside, motion, rect, rgba, union, v};
use std::{
    collections::HashMap,
    path::PathBuf,
    time::Duration,
};
use windows::{
    Win32::{
        Graphics::Direct2D::{D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1, ID2D1SolidColorBrush},
        UI::WindowsAndMessaging::{IDC_SIZEALL, LoadCursorW, SetCursor},
    },
    core::Result,
};
use windows_numerics::Matrix3x2;
use winrust_common::{style::{Side, rgb}, theme::{self, Cut, Element, Family, RailDims}};

fn label(g: &Group) -> String {
    if adds(g) { format!("+ {}", lang::tr(lang::NEW_GROUP)).to_uppercase() } else { g.name.to_uppercase() }
}

/// The "#" group with no app left in it: its button creates a group.
pub fn adds(g: &Group) -> bool {
    g.name == OTHER && g.items.is_empty()
}

/// What the left button holds down: a group's button, or an app of the open menu, by its group and place.
#[derive(Clone, Copy)]
enum Held {
    Group(usize),
    App(usize, usize),
}

struct Press {
    held: Held,
    at: (f32, f32),
    /// The pointer's place on what it holds, which follows it at that place.
    grab: (f32, f32),
    moved: bool,
    /// Where it lands: among the groups, or in the open menu.
    to: usize,
    /// The pointer's last place.
    last: (f32, f32),
}

/// What the end of a press did.
pub enum Release {
    /// It did not move: a click.
    Click,
    /// A drop on the rail or its menu, done.
    Done,
    /// An app dropped off the rail, maybe onto the dock.
    Off(PathBuf),
}

fn shift<T>(v: &mut Vec<T>, from: usize, to: usize) {
    let x = v.remove(from);
    v.insert(to, x);
}

/// The place of entry `i` once the one at `from` moves to `to`: those between make way.
fn landed(i: usize, from: usize, to: usize) -> usize {
    match i {
        _ if i == from => to,
        _ if from < to && i > from && i <= to => i - 1,
        _ if to < from && i >= to && i < from => i + 1,
        _ => i,
    }
}

/// The colour of an entry without an icon, from its name, as the previous theme picked it: hsl(h, s, l), taken
/// darker or lighter until `ink` (0xRRGGBB) reads on it, under the hover's veil of opacity `veil` too.
fn hue(name: &str, (s, l): (f32, f32), step: f32, ink: u32, veil: f32) -> u32 {
    let h = name.encode_utf16().fold(0u32, |h, c| (h * 31 + c as u32) % 360) as f32;
    let away = if theme::contrast(hex(ink), 0) > theme::contrast(hex(ink), rgb(255, 255, 255)) { -step } else { step };
    let mut l = l;
    loop {
        let c = hsl(h, s, l);
        let worst = theme::contrast(hex(ink), winrust_common::style::mix(hex(c), hex(ink), veil));
        if worst >= theme::LEGIBLE.0 || !(0.0..=1.0).contains(&(l + away)) {
            return c;
        }
        l += away;
    }
}

fn hsl(h: f32, s: f32, l: f32) -> u32 {
    let c = (1.0 - (2.0 * l - 1.0_f32).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let (r, g, b) = match (h / 60.0) as u32 { 0 => (c, x, 0.0), 1 => (x, c, 0.0), 2 => (0.0, c, x), 3 => (0.0, x, c), 4 => (x, 0.0, c), _ => (c, 0.0, x) };
    let k = |v: f32| ((v + l - c / 2.0) * 255.0).round() as u32;
    (k(r) << 16) | (k(g) << 8) | k(b)
}

struct Button {
    name: Text,
    count: Text,
    /// How much longer the name is than its room, when it scrolls.
    over: f32,
    /// A scrolling name drawn once: each step moves the picture, at fractions of a pixel, instead of laying text.
    strip: Option<ID2D1Bitmap1>,
    /// The icon the settings chose for the group.
    icon: Option<ID2D1Bitmap1>,
}

/// `name` in `ink` on a picture of its own, a pixel of room around it.
pub fn strip(gpu: &Gpu, name: &Text, ink: u32) -> Result<ID2D1Bitmap1> {
    let (w, h) = (name.w.ceil() as u32 + 2, name.h.ceil() as u32 + 2);
    gpu.offscreen(w, h, |dc| {
        name.draw(dc, 1.0, 1.0, &gpu.brush(rgba(ink, 1.0))?);
        Ok(())
    })
}

/// The rail's brushes, kept between paints.
struct Pens {
    edge: ID2D1Brush,
    fill: ID2D1Brush,
    hot_edge: ID2D1Brush,
    hot_fill: ID2D1Brush,
    dim: ID2D1Brush,
    ink: ID2D1Brush,
    /// `ink`'s colour, 0xRRGGBB.
    ink_rgb: u32,
    /// The rule under each entry of the menu, and its names.
    rule: ID2D1Brush,
    names: ID2D1Brush,
    white: ID2D1Brush,
    /// Set to the colour of an entry without an icon.
    hue: ID2D1SolidColorBrush,
}

/// `b` at opacity `a`: the kept brushes are shared, each use sets its own.
pub fn at(b: &ID2D1Brush, a: f32) -> &ID2D1Brush {
    unsafe { b.SetOpacity(a) };
    b
}

/// What a name too long for its button does, as theme.json's `railNames` sets it.
#[derive(Clone, Copy, PartialEq)]
enum Names {
    /// The buttons widen, up to a point; past it, the name is cut.
    Widen,
    Truncate,
    /// It scrolls on and comes again.
    Loop,
    /// It scrolls to its end, rests, and starts again.
    Bounce,
}

fn names() -> Names {
    let is = |s: &str| crate::config::widget_style("railNames", s);
    let scrolls = crate::config::animation("marquee");
    if is("loop") && scrolls {
        Names::Loop
    } else if is("bounce") && scrolls {
        Names::Bounce
    } else if is("truncate") || is("loop") || is("bounce") {
        Names::Truncate
    } else {
        Names::Widen
    }
}

/// The menu of the open group, laid out.
struct Menu {
    group: usize,
    at: D2D_RECT_F,
    head: Text,
    count: Text,
    names: Vec<Text>,
    /// Each entry's icon, in video memory only while its menu shows.
    icons: Vec<Option<ID2D1Bitmap1>>,
    /// The first letter of each entry that has no icon.
    initials: Vec<Option<Text>>,
    /// The places of the grid.
    cells: Vec<D2D_RECT_F>,
    /// Each entry's top-left corner sliding from and to, while a drag makes way.
    moves: Vec<((f32, f32), (f32, f32))>,
}

pub struct Rail {
    look: Look,
    d: RailDims,
    family: Family,
    ends: Ends,
    /// The bottom of the widgets over the rail on its side, 0 when none.
    pub below: f32,
    /// The top of the widgets under the rail on its side, if any: the list stops over them.
    pub floor: Option<f32>,
    /// The near edge of the widgets across the screen, if any: an open menu stops short of it.
    pub across: Option<f32>,
    /// The screen's size, and whether the rail stands on its right side.
    pub w: f32,
    pub h: f32,
    pub right: bool,
    groups: Vec<Group>,
    /// The side of the groups' icons, in pixels.
    px: i32,
    /// The icons the settings chose for entries.
    chosen: HashMap<PathBuf, ID2D1Bitmap1>,
    buttons: Vec<Button>,
    /// The buttons' width, in the previous theme's pixels.
    btn_w: f32,
    names: Names,
    /// Since when the long names scroll.
    since: Instant,
    focus: usize,
    menu: Option<Menu>,
    /// Opened by a click: stays when the pointer leaves.
    pinned: bool,
    hover: Option<usize>,
    /// The opened button's sweep, 0 to 1.
    pub sweep: f32,
    /// The sweep shows on every button: the settings window plays it.
    pub swept: bool,
    /// Where the carousel turns from toward `focus`, and since when.
    glide: Option<(f32, Instant)>,
    /// The group to open, or `None` to close, once the pointer stayed long enough.
    wait: Option<(Option<usize>, Instant)>,
    press: Option<Press>,
    /// The group an app is dragged over.
    target: Option<usize>,
    /// Each button's place in the carousel sliding from and to, while a drag makes way, and since when.
    spots: Vec<(f32, f32)>,
    slide_at: Option<Instant>,
    /// The way a drag near an end turns the carousel, and when it next does.
    edge: Option<(isize, Instant)>,
    /// The buttons' brushes, inked for the wallpaper, and the open menu's, on its plate.
    pens: Kept<Pens>,
    menu_pens: Kept<Pens>,
}

/// Where the button `d` places from the focused one sits: its offset from the focus line, its scale, opacity and
/// inset. In Corpo a straight list, in Netrunner a tighter indexed one, Neon's plates step aside as they go, Holo's bend
/// away on an arc.
fn slot(f: Family, d: isize, r: &RailDims) -> (f32, f32, f32, f32) {
    let a = d.unsigned_abs() as f32;
    match f {
        Family::Corpo | Family::Netrunner => {
            let (k, fade, least) = r.list;
            (d as f32 * r.step * k, 1.0, (1.0 - a * fade).max(least), 0.0)
        }
        Family::NeonStreet => {
            let (far, next, past, inset) = r.aside;
            (d as f32 * r.step, if a > 1.0 { far } else { 1.0 }, if a > 2.0 { past } else if a > 1.0 { next } else { 1.0 }, a * inset)
        }
        Family::Holo => {
            let (each, most, radius, shrink, fade, inset) = r.arc;
            let ang = (d as f32 * each).clamp(-most, most);
            (ang.sin() * radius, 1.0 - (1.0 - ang.cos()) * shrink, (1.0 - a * fade).max(0.0), (1.0 - ang.cos()) * inset)
        }
    }
}

/// How the buttons go toward the rail's ends, the widget setting `railEnds`: smaller and fainter, fainter only, all
/// alike, or bent away on an arc.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Ends {
    Shrink,
    Fade,
    Flat,
    Arc,
}

fn ends() -> Ends {
    let is = |s: &str| crate::config::widget_style("railEnds", s);
    if is("fade") {
        Ends::Fade
    } else if is("none") {
        Ends::Flat
    } else if is("arc") {
        Ends::Arc
    } else {
        Ends::Shrink
    }
}

/// The family's `slot` as the `ends` setting turns it.
fn spot(f: Family, ends: Ends, d: isize, r: &RailDims) -> (f32, f32, f32, f32) {
    let (dy, s, _, dx) = slot(if ends == Ends::Arc { Family::Holo } else { f }, d, r);
    let faded = slot(f, d, r).2;
    let (least, each) = r.shrink;
    match ends {
        Ends::Shrink => (dy, s.min((1.0 - d.unsigned_abs() as f32 * each).max(least)), faded, dx),
        Ends::Fade => (dy, 1.0, faded, dx),
        Ends::Flat => (dy, 1.0, if faded > 0.0 { 1.0 } else { 0.0 }, dx),
        Ends::Arc => (dy, s, faded, dx),
    }
}

/// `spot` between places, while the carousel turns.
fn place(f: Family, ends: Ends, d: f32, r: &RailDims) -> (f32, f32, f32, f32) {
    let (a, b, k) = (spot(f, ends, d.floor() as isize, r), spot(f, ends, d.ceil() as isize, r), d - d.floor());
    let mix = |x: f32, y: f32| x + (y - x) * k;
    (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2), mix(a.3, b.3))
}

/// Seconds a bounced name that travels for `travel` s still rests, `t` s into its scrolling: 0 while it moves. It
/// rests `rest` s at each end.
fn resting(t: f32, travel: f32, rest: f32) -> f32 {
    let p = t % (travel + 2.0 * rest);
    if p < rest {
        rest - p
    } else if p < rest + travel {
        0.0
    } else {
        // up to the lap's end, where the name is back at its start
        travel + 2.0 * rest - p
    }
}

/// How far a name `over` px too long has scrolled left `t` s in, at `speed` px/s; a looped one comes again every
/// `len` px.
fn scroll_at(names: Names, over: f32, len: f32, (speed, rest): (f32, f32), t: f32) -> f32 {
    match names {
        Names::Loop => (t * speed) % len,
        Names::Bounce => {
            let travel = (over / speed).max(1.0);
            let k = ((t % (travel + 2.0 * rest) - rest) / travel).clamp(0.0, 1.0);
            over * k * k * (3.0 - k * 2.0)
        }
        _ => 0.0,
    }
}

/// `scroll_at` as the compositor's offset: the same move, to the left.
fn lap(names: Names, over: f32, len: f32, (speed, rest): (f32, f32)) -> Lap {
    match names {
        Names::Loop => Lap { pieces: vec![(0.0, [0.0, -speed, 0.0, 0.0])], period: len / speed },
        Names::Bounce => bounce(over, speed, rest),
        _ => Lap { pieces: vec![(0.0, [0.0; 4])], period: 1.0 },
    }
}

/// A text `over` px too long for its room scrolling to its end at `speed` px/s, resting `rest` s at each end, as the
/// compositor runs it.
pub fn bounce(over: f32, speed: f32, rest: f32) -> Lap {
    let travel = (over / speed).max(1.0);
    // a smoothstep's cubic: 3k² - 2k³ of the way
    let ease = [0.0, 0.0, -3.0 * over / (travel * travel), 2.0 * over / (travel * travel * travel)];
    Lap { pieces: vec![(0.0, [0.0; 4]), (rest, ease), (rest + travel, [-over, 0.0, 0.0, 0.0])], period: travel + 2.0 * rest }
}

/// The focus keeps three groups in full view.
fn clamp_focus(f: isize, n: usize) -> usize {
    let last = (n as isize - 2).max(0);
    f.clamp(1.min(last), last) as usize
}

/// `r` with room for its edge's antialiasing.
pub fn grown(r: D2D_RECT_F) -> D2D_RECT_F {
    let m = HALO;
    D2D_RECT_F { left: r.left - m, top: r.top - m, right: r.right + m, bottom: r.bottom + m }
}

/// How far a widget's antialiased edge reaches past its box: the least room between widgets, bars and screen edges.
pub const HALO: f32 = 2.0;

/// The rail's look at its size: the compact style draws all of it smaller.
fn styled(look: Look, d: &RailDims) -> Look {
    let look = crate::widgets::sized(look, Element::Rail);
    if crate::config::widget_style("railStyle", "compact") { Look { scale: look.scale * d.compact, ..look } } else { look }
}

/// `r` on the rail's side: on the right, mirrored across the screen.
fn sided(r: D2D_RECT_F, right: bool, w: f32) -> D2D_RECT_F {
    if right { D2D_RECT_F { left: w - r.right, right: w - r.left, ..r } } else { r }
}

impl Rail {
    /// `w`, `h`: the screen.
    pub fn new(gpu: &Gpu, look: Look, w: f32, h: f32, groups: Vec<Group>, px: i32) -> Result<Self> {
        let d = theme::of(Element::Rail).rail();
        let l = styled(look, &d);
        let names = names();
        let mut texts = Vec::new();
        let head = theme::of(Element::Rail).tokens.head;
        let apps = groups::apps();
        let chosen = groups::icons(&apps);
        let own = |key: String, px: f32| groups::icon_of(&chosen, &key).and_then(|c| crate::icons::own(gpu, c, px));
        for g in &groups {
            let count = { let f = theme::of(Element::Rail).tokens.figures; gpu.text(&if adds(g) { String::new() } else { g.items.len().to_string() }, f.family, l.px(d.count), DWRITE_FONT_WEIGHT(f.weight as i32), 0.0)? };
            texts.push((gpu.text(&label(g), head.family, l.px(d.name), DWRITE_FONT_WEIGHT(head.weight as i32), l.px(d.name_track))?, count));
        }
        let entry_icons = groups.iter().flat_map(|g| &g.items).filter_map(|it| Some((it.path.clone(), own(groups::item_key(&apps, &it.path), px as f32)?))).collect();
        let group_icons: Vec<_> = groups.iter().map(|g| own(groups::group_key(&g.dir.file_name().unwrap_or_default().to_string_lossy()), l.px(d.icon))).collect();
        let lead = |icon: &Option<ID2D1Bitmap1>| if icon.is_some() { l.px(d.icon + d.icon_gap) } else { 0.0 };
        // the icon, the name, a gap and the count between the button's paddings
        let needed = texts.iter().zip(&group_icons).map(|((n, c), i)| (lead(i) + n.w + c.w) / l.scale + d.room).fold(d.width, f32::max);
        let btn_w = if names == Names::Widen { needed.min(d.width_max) } else { d.width };
        let mut buttons = Vec::new();
        for ((g, (mut name, count)), icon) in groups.iter().zip(texts).zip(group_icons) {
            let room = l.px(btn_w - d.room) - count.w - lead(&icon);
            let mut over = 0.0;
            if name.w > room && matches!(names, Names::Loop | Names::Bounce) {
                over = name.w - room;
            } else if name.w > room {
                // a long name gives up some of its letter spacing before it is cut
                let label = label(g);
                let tighter = (l.px(d.name_track) - (name.w - room) / label.chars().count() as f32).max(l.px(0.5));
                name = gpu.text(&label, head.family, l.px(d.name), DWRITE_FONT_WEIGHT(head.weight as i32), tighter)?;
                name.fit(gpu, room, 1)?;
            }
            buttons.push(Button { name, count, over, strip: None, icon });
        }
        let focus = clamp_focus(1, groups.len());
        let spots = (0..groups.len()).map(|i| (i as f32, i as f32)).collect();
        let mut rail = Self { look: l, d, family: Skin::of(Element::Rail).family(), ends: ends(), below: 0.0, floor: None, across: None, w, h, right: theme::layout().rail == theme::Edge::Right, groups, px, chosen: entry_icons, buttons, btn_w, names, since: Instant::now(), focus, menu: None, pinned: false, hover: None, swept: false, sweep: 0.0, glide: None, wait: None, press: None, target: None, spots, slide_at: None, edge: None, pens: Kept::default(), menu_pens: Kept::default() };
        rail.reink(gpu)?;
        Ok(rail)
    }

    /// The rail's skin, inked for the wallpaper under its buttons.
    fn skin(&self) -> Skin {
        Skin::of(Element::Rail).on_desk(sided(rect(self.margin(), 0.0, self.look.px(self.btn_w), self.h), self.right, self.w))
    }

    /// Writes the scrolling names again in the ink the wallpaper under them asks for.
    pub fn reink(&mut self, gpu: &Gpu) -> Result<()> {
        let ink = self.skin().text();
        for b in &mut self.buttons {
            b.strip = (b.over > 0.0).then(|| strip(gpu, &b.name, ink)).transpose()?;
        }
        Ok(())
    }

    /// The rail read again stays turned where the one before was.
    pub fn keep_focus(&mut self, focus: usize) {
        self.focus = clamp_focus(focus as isize, self.groups.len());
    }

    /// The rail read again takes the place of `old`: turned to the same group, with the same group's menu open.
    pub fn follow(&mut self, gpu: &Gpu, old: &Rail) -> Result<()> {
        (self.below, self.floor, self.across) = (old.below, old.floor, old.across);
        self.keep_focus(old.focus);
        let Some(was) = old.opened().map(|g| &old.groups[g]) else { return Ok(()) };
        if let Some(g) = self.groups.iter().position(|g| (&g.dir, &g.name) == (&was.dir, &was.name)) {
            self.open(gpu, g)?;
            self.pinned = old.pinned;
            self.sweep = old.sweep;
            self.wait = old.wait.filter(|w| w.0.is_none());
        }
        Ok(())
    }

    pub fn focus(&self) -> usize {
        self.focus
    }

    /// What the rail was built from.
    pub fn into_groups(self) -> (Vec<Group>, i32) {
        (self.groups, self.px)
    }

    /// Where the carousel shows now, in groups: `focus` once it stopped turning.
    fn pos(&self) -> f32 {
        self.glide.map_or(self.focus as f32, |(from, at)| from + (self.focus as f32 - from) * motion::ease(motion::ARRIVE, crate::anim::progress(at, self.d.glide_ms)))
    }

    /// The carousel turns to `focus`.
    fn turn(&mut self, focus: usize) {
        if focus != self.focus && crate::config::animation("menu") {
            self.glide = Some((self.pos(), Instant::now()));
        }
        self.focus = focus;
    }

    pub fn turning(&self) -> bool {
        self.glide.is_some()
    }

    /// One step of the carousel's turn: what to draw again, and whether it still turns.
    pub fn glide_step(&mut self) -> Option<(D2D_RECT_F, bool)> {
        let (_, at) = self.glide?;
        let part = self.area();
        if crate::anim::progress(at, self.d.glide_ms) >= 1.0 {
            self.glide = None;
        }
        Some((part, self.glide.is_some()))
    }

    /// The button of group `i` at full size, with the scale and opacity it is drawn at; `None` once faded out.
    fn button(&self, i: usize) -> Option<(D2D_RECT_F, f32, f32)> {
        self.button_from(i, self.pos())
    }

    /// The button of group `i` with the carousel at `pos`.
    fn button_from(&self, i: usize, pos: f32) -> Option<(D2D_RECT_F, f32, f32)> {
        let l = self.look;
        let (dy, s, a, dx) = place(self.family, self.ends, self.spot(i) - pos, &self.d);
        if a <= 0.0 {
            return None;
        }
        let cy = self.head() + self.line() + l.px(self.d.height / 2.0 + dy);
        if cy + l.px(self.d.height) / 2.0 > self.bottom() {
            return None;
        }
        Some((sided(rect(self.margin() + l.px(dx), cy - l.px(self.d.height) / 2.0, l.px(self.btn_w), l.px(self.d.height)), self.right, self.w), s, a))
    }

    /// The middle of the button's outer side, which it scales from.
    fn anchor(&self, r: D2D_RECT_F) -> f32 {
        if self.right { r.right } else { r.left }
    }

    /// The button as it shows, scaled from its outer middle.
    fn shown(&self, i: usize) -> Option<D2D_RECT_F> {
        self.shown_from(i, self.pos())
    }

    fn shown_from(&self, i: usize, pos: f32) -> Option<D2D_RECT_F> {
        self.button_from(i, pos).map(|(r, s, _)| {
            let (cy, ax) = ((r.top + r.bottom) / 2.0, self.anchor(r));
            D2D_RECT_F { left: ax - (ax - r.left) * s, right: ax + (r.right - ax) * s, top: cy - (cy - r.top) * s, bottom: cy + (r.bottom - cy) * s }
        })
    }

    /// The buttons from the farthest from the focus line to the nearest, the order they are drawn in.
    fn far_to_near(&self) -> impl DoubleEndedIterator<Item = usize> {
        let n = self.groups.len();
        let k = (self.pos().round().max(0.0) as usize).min(n.saturating_sub(1));
        (0..k).chain((k..n).rev())
    }

    /// The group held by a drag, which follows the pointer instead of standing on the rail.
    fn held_group(&self) -> Option<usize> {
        match self.press {
            Some(Press { held: Held::Group(g), moved: true, .. }) => Some(g),
            _ => None,
        }
    }

    fn button_at(&self, x: f32, y: f32) -> Option<usize> {
        // the focused buttons are drawn last, on top
        self.far_to_near().rev().filter(|&i| Some(i) != self.held_group()).find(|&i| self.shown(i).is_some_and(|r| inside(&r, x, y)))
    }

    fn slide_k(&self) -> f32 {
        self.slide_at.map_or(1.0, |at| motion::ease(motion::ARRIVE, crate::anim::progress(at, self.d.slide_ms)))
    }

    /// Where button `i` stands in the carousel, in places: `i` unless a drag makes way.
    fn spot(&self, i: usize) -> f32 {
        let (a, b) = self.spots[i];
        a + (b - a) * self.slide_k()
    }

    /// Entry `i` of the menu as it shows: in its cell unless a drag makes way.
    fn cell(&self, m: &Menu, i: usize) -> D2D_RECT_F {
        let (a, b) = m.moves[i];
        let k = self.slide_k();
        let c = m.cells[i];
        rect(a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k, c.right - c.left, c.bottom - c.top)
    }

    /// The buttons or the entries slide toward the places a drag held over `to` leaves them.
    fn make_way(&mut self, from: usize, to: usize, groups: bool) {
        let k = self.slide_k();
        if groups {
            for (i, s) in self.spots.iter_mut().enumerate() {
                *s = (s.0 + (s.1 - s.0) * k, landed(i, from, to) as f32);
            }
        } else if let Some(m) = &mut self.menu {
            for (i, mv) in m.moves.iter_mut().enumerate() {
                let c = m.cells[landed(i, from, to)];
                *mv = ((mv.0.0 + (mv.1.0 - mv.0.0) * k, mv.0.1 + (mv.1.1 - mv.0.1) * k), (c.left, c.top));
            }
        }
        self.slide_at = Some(Instant::now());
    }

    /// Everything back in its own place at once.
    fn settle_places(&mut self) {
        for (i, s) in self.spots.iter_mut().enumerate() {
            *s = (i as f32, i as f32);
        }
        if let Some(m) = &mut self.menu {
            for (mv, c) in m.moves.iter_mut().zip(&m.cells) {
                *mv = ((c.left, c.top), (c.left, c.top));
            }
        }
        self.slide_at = None;
    }

    /// Buttons or entries making way slide.
    pub fn sliding(&self) -> bool {
        self.slide_at.is_some()
    }

    /// One step of the slide: true while it goes on.
    pub fn slide_step(&mut self) -> bool {
        if self.slide_at.is_some_and(|at| crate::anim::progress(at, self.d.slide_ms) >= 1.0) {
            self.slide_at = None;
        }
        self.slide_at.is_some()
    }

    fn rail_area(&self, pos: f32) -> D2D_RECT_F {
        (0..self.groups.len()).filter_map(|i| self.shown_from(i, pos)).fold(sided(rect(self.margin(), self.head() + self.line(), 0.0, 0.0), self.right, self.w), union)
    }

    /// What a redraw of the buttons must cover, the whole turn while the carousel turns.
    pub fn area(&self) -> D2D_RECT_F {
        let now = self.rail_area(self.focus as f32);
        grown(self.glide.map_or(now, |(from, _)| union(now, self.rail_area(from))))
    }

    /// No button has room to show: the widgets around take the whole side.
    pub fn empty(&self) -> bool {
        (0..self.groups.len()).all(|i| self.shown(i).is_none())
    }

    /// The open menu, which shows on a layer of its own.
    pub fn menu_area(&self) -> Option<D2D_RECT_F> {
        self.menu.as_ref().map(|m| grown(m.at))
    }

    /// The middle of the button whose menu is open, down the screen.
    pub fn menu_aim(&self) -> Option<f32> {
        self.shown_from(self.opened()?, self.focus as f32).map(|b| (b.top + b.bottom) / 2.0)
    }

    /// The open menu's frame, its rows (the heading, then each entry) with their places in the order they come in, and its
    /// scale.
    pub fn menu_rows(&self) -> Option<(D2D_RECT_F, Vec<(usize, D2D_RECT_F)>, f32)> {
        let m = self.menu.as_ref()?;
        let (l, r) = (self.look, m.at);
        let (x, y) = (r.left + l.px(self.d.menu_pad.1), r.top + l.px(self.d.menu_pad.0));
        let head = (0, rect(x, y, r.right - l.px(self.d.menu_pad.1) - x, m.head.h));
        let rows = std::iter::once(head).chain((0..m.names.len()).map(|i| (i, self.cell(m, i)))).collect();
        Some((r, rows, l.scale))
    }

    fn open(&mut self, gpu: &Gpu, g: usize) -> Result<()> {
        let l = self.look;
        let Some(btn) = self.shown_from(g, self.focus as f32).filter(|_| !adds(&self.groups[g])) else { return Ok(()) };
        let group = &self.groups[g];
        let t = theme::of(Element::Rail).tokens;
        let (hw, bw) = (DWRITE_FONT_WEIGHT(t.head.weight as i32), DWRITE_FONT_WEIGHT(t.body.weight as i32));
        let d = self.d;
        let mut head = gpu.text(&label(group), t.head.family, l.px(d.head), hw, l.px(d.head_track))?;
        let count = gpu.text(&lang::fill(lang::ENTRIES, group.items.len()), t.head.family, l.px(d.entries), hw, l.px(d.entries_track))?;
        let names = group.items.iter().map(|it| gpu.text(&it.name, t.body.family, l.px(d.entry), bw, 0.0)).collect::<Result<Vec<_>>>()?;
        let side = self.px as u32;
        let icons: Vec<_> = group.items.iter().map(|it| self.chosen.get(&it.path).cloned().or_else(|| gpu.bitmap(side, side, it.pixels.as_ref()?).ok())).collect();
        let initials = group.items.iter().zip(&icons).map(|(it, icon)| {
            let first = it.name.chars().next().map(|c| c.to_uppercase().to_string());
            first.filter(|_| icon.is_none()).map(|c| gpu.text(&c, FONT, l.px(d.initial), DWRITE_FONT_WEIGHT_NORMAL, 0.0)).transpose()
        }).collect::<Result<Vec<_>>>()?;
        // an app dragged in from another group gets a place more, which the others make way for
        let incoming = matches!(self.press, Some(Press { held: Held::App(src, _), moved: true, .. }) if src != g);
        let slots = names.len() + usize::from(incoming);
        let n = slots.max(1);
        let cell_w = l.px(ICON + d.item_room) + names.iter().fold(0.0f32, |a, t| a.max(t.w));
        let cell_h = l.px(ICON + 2.0 * self.d.item_pad);
        let head_h = head.h.max(count.h) + l.px(d.head_gap);
        // as many rows as the room between what stands over and under the rail holds, more columns past that
        let floor = self.bottom();
        let room = floor - self.head() - l.px(self.d.menu_pad.0 + self.d.menu_pad.2) - head_h;

        let rows_max = ((l.px(self.d.grid_max).min(room) + l.px(self.d.row_gap)) / (cell_h + l.px(self.d.row_gap))).floor().max(1.0) as usize;
        let fit = ((l.px(self.d.menu_max - self.d.menu_pad.1 * 2.0) + l.px(self.d.col_gap)) / (cell_w + l.px(self.d.col_gap))).floor().max(1.0) as usize;
        let reach = l.px(self.btn_w) + l.px(d.menu_gap).max(2.0 * HALO);
        // the columns the room up to the widgets across holds: more rows rather than a menu under them
        let span = self.across.map_or(f32::MAX, |x| if self.right { self.w - self.margin() - reach - x } else { x - self.margin() - reach } - l.px(d.menu_gap));
        let across = ((span - l.px(self.d.menu_pad.1 * 2.0) + l.px(self.d.col_gap)) / (cell_w + l.px(self.d.col_gap))).floor().max(1.0) as usize;
        let cols = fit.max(n.div_ceil(rows_max)).min(n).min(across);
        let rows = n.div_ceil(cols);
        let w = l.px(self.d.menu_pad.1 * 2.0) + cols as f32 * cell_w + (cols - 1) as f32 * l.px(self.d.col_gap);
        // the title takes the room the columns leave up to the widgets across, set smaller when it needs more
        let title_room = span.max(w) - count.w - l.px(self.d.menu_pad.1 * 2.0 + self.d.head_room);
        if head.w > title_room {
            let k = title_room / head.w;
            head = gpu.text(&label(group), t.head.family, l.px(d.head) * k, hw, l.px(d.head_track) * k)?;
        }
        let w = w.max(head.w + count.w + l.px(self.d.menu_pad.1 * 2.0 + self.d.head_room));
        let h = l.px(self.d.menu_pad.0 + self.d.menu_pad.2) + head_h + rows as f32 * cell_h + (rows - 1) as f32 * l.px(self.d.row_gap);
        let left = if self.right { self.w - self.margin() - reach - w } else { self.margin() + reach };
        // never over what stands above the rail on its side
        let top = btn.top.min(floor - h).max(self.head());
        let at = rect(left, top, w, h);
        let cells = (0..slots)
            .map(|i| rect(left + l.px(self.d.menu_pad.1) + (i % cols) as f32 * (cell_w + l.px(self.d.col_gap)), top + l.px(self.d.menu_pad.0) + head_h + (i / cols) as f32 * (cell_h + l.px(self.d.row_gap)), cell_w, cell_h))
            .collect::<Vec<D2D_RECT_F>>();
        let moves = cells[..names.len()].iter().map(|c| ((c.left, c.top), (c.left, c.top))).collect();
        self.menu = Some(Menu { group: g, at, head, count, names, icons, initials, cells, moves });
        self.hover = None;
        // a held app lands where it was taken in its own menu, at the end of another one
        if let Some(p) = &mut self.press
            && let Held::App(src, from) = p.held
        {
            p.to = if src == g { from } else { slots - 1 };
        }
        Ok(())
    }

    /// Where the rail's list ends: over what stands under it on its side, and over the bars and the screen's edge.
    fn bottom(&self) -> f32 {
        (self.h - self.look.above_bars()).min(self.floor.unwrap_or(f32::MAX))
    }

    /// Where the rail's list starts: below what stands over it on its side, the gauges' card.
    fn head(&self) -> f32 {
        (self.look.px(self.d.top) * self.fit()).max(self.below)
    }

    /// The focus line under the head.
    fn line(&self) -> f32 {
        self.look.px(self.d.line) * self.fit()
    }

    /// How much of the screen height `top` and `line` were set for this one has: a large scale keeps rows for the
    /// list.
    fn fit(&self) -> f32 {
        (self.h / self.look.px(self.d.screen)).min(1.0)
    }

    /// The rail's distance from the screen's edge on its side.
    fn margin(&self) -> f32 {
        self.look.inset(if self.right { Side::Right } else { Side::Left })
    }

    /// The rail on a screen of `look`, `w` by `h`; at another scale its names and icons are made again, else its
    /// scrolling names alone: the palette or the wallpaper under them may be another.
    pub fn resize(mut self, gpu: &Gpu, look: Look, w: f32, h: f32) -> Result<Self> {
        self.d = theme::of(Element::Rail).rail();
        if styled(look, &self.d).scale != self.look.scale {
            let focus = self.focus;
            let (groups, px) = self.into_groups();
            let mut rail = Self::new(gpu, look, w, h, groups, px)?;
            rail.keep_focus(focus);
            return Ok(rail);
        }
        (self.look, self.w, self.h, self.ends) = (styled(look, &self.d), w, h, ends());
        self.close();
        self.reink(gpu)?;
        Ok(self)
    }

    /// The group whose menu was pinned open by a click.
    pub fn pinned_group(&self) -> Option<usize> {
        self.opened().filter(|_| self.pinned)
    }

    /// Opens group `g`'s menu pinned, as a click on its button does.
    pub fn pin(&mut self, gpu: &Gpu, g: usize) -> Result<()> {
        if g < self.groups.len() {
            self.open(gpu, g)?;
            self.pinned = true;
        }
        Ok(())
    }

    pub fn close(&mut self) {
        self.wait = None;
        self.menu = None;
        self.pinned = false;
        self.hover = None;
    }

    fn item_at(&self, x: f32, y: f32) -> Option<usize> {
        self.slot_at(x, y).filter(|&i| self.menu.as_ref().is_some_and(|m| i < m.names.len()))
    }

    /// The place of the menu's grid under a point, the one kept for an incoming app included.
    fn slot_at(&self, x: f32, y: f32) -> Option<usize> {
        self.menu.as_ref()?.cells.iter().position(|r| inside(r, x, y))
    }

    /// Over the menu, or between it and the rail on the way there.
    fn on_menu(&self, x: f32, y: f32) -> bool {
        self.menu.as_ref().is_some_and(|m| {
            let (from, to) = if self.right { (m.at.left, self.w - self.margin()) } else { (self.margin(), m.at.right) };
            x >= from && x < to && y >= m.at.top && y < m.at.bottom
        })
    }

    pub fn opened(&self) -> Option<usize> {
        self.menu.as_ref().map(|m| m.group)
    }

    /// The pointer moved, or left the screen (`None`). True when something changed.
    pub fn hover(&mut self, at: Option<(f32, f32)>) -> bool {
        let before = (self.opened(), self.hover);
        let button = at.and_then(|(x, y)| self.button_at(x, y));
        match (at, button) {
            (_, Some(g)) => {
                let due = Instant::now() + Duration::from_millis(self.d.open_ms as u64);
                self.wait = (self.opened() != Some(g)).then(|| self.wait.filter(|w| w.0 == Some(g)).unwrap_or((Some(g), due)));
                self.hover = None;
            }
            (Some((x, y)), None) if self.on_menu(x, y) => {
                self.wait = None;
                self.hover = self.item_at(x, y);
            }
            _ if self.pinned => {
                self.wait = None;
                self.hover = None;
            }
            _ => {
                let due = Instant::now() + Duration::from_millis(self.d.close_ms as u64);
                self.wait = self.menu.as_ref().map(|_| self.wait.filter(|w| w.0.is_none()).unwrap_or((None, due)));
                self.hover = None;
            }
        }
        (self.opened(), self.hover) != before
    }

    /// A menu waits to open or close.
    pub fn waiting(&self) -> bool {
        self.wait.is_some()
    }

    /// Opens or closes the menu once its wait is over; true when it did.
    pub fn settle(&mut self, gpu: &Gpu) -> Result<bool> {
        let Some((g, _)) = self.wait.filter(|w| Instant::now() >= w.1) else { return Ok(false) };
        self.wait = None;
        match g {
            Some(g) => {
                self.pinned = false;
                self.open(gpu, g)?;
            }
            None => self.close(),
        }
        Ok(true)
    }

    /// A left click: whether a redraw is due, and the target to open if it hit an app.
    pub fn click(&mut self, gpu: &Gpu, x: f32, y: f32) -> Result<(bool, Option<PathBuf>)> {
        self.wait = None;
        if let Some(i) = self.item_at(x, y) {
            let path = self.menu.as_ref().map(|m| self.groups[m.group].items[i].path.clone());
            self.close();
            return Ok((true, path));
        }
        if let Some(g) = self.button_at(x, y) {
            if self.opened() == Some(g) && self.pinned {
                self.close();
            } else {
                self.turn(clamp_focus(g as isize, self.groups.len()));
                self.open(gpu, g)?;
                self.pinned = true;
            }
            return Ok((true, None));
        }
        if self.on_menu(x, y) || self.menu.is_none() {
            return Ok((false, None));
        }
        self.close();
        Ok((true, None))
    }

    /// The focused group open with its first app under the pointer, for an offscreen check.
    pub fn preview(&mut self, gpu: &Gpu) -> Result<()> {
        self.open(gpu, self.focus)?;
        self.hover = Some(0);
        Ok(())
    }

    /// A button or an entry under a point.
    pub fn hot(&self, x: f32, y: f32) -> bool {
        self.button_at(x, y).is_some() || self.item_at(x, y).is_some()
    }

    /// The group whose button is under a point.
    pub fn group_at(&self, x: f32, y: f32) -> Option<&Group> {
        self.button_at(x, y).map(|g| &self.groups[g])
    }

    /// The left button went down: a group's button or an app may be dragged from here. True when one is held.
    pub fn press(&mut self, x: f32, y: f32) -> bool {
        let pad = self.look.px(self.d.ghost_pad);
        let held = match (self.menu.as_ref(), self.item_at(x, y)) {
            (Some(m), Some(i)) => Some((Held::App(m.group, i), (x - m.cells[i].left + pad, y - m.cells[i].top + pad), i)),
            _ => self.button_at(x, y).filter(|&g| self.groups[g].name != OTHER).and_then(|g| self.button(g).map(|(r, ..)| (Held::Group(g), (x - r.left, y - r.top), g))),
        };
        self.press = held.map(|(held, grab, to)| Press { held, at: (x, y), grab, moved: false, to, last: (x, y) });
        self.press.is_some()
    }

    pub fn pressed(&self) -> bool {
        self.press.is_some()
    }

    /// A press moved far enough to drag what it holds.
    pub fn dragging(&self) -> bool {
        self.press.as_ref().is_some_and(|p| p.moved)
    }

    /// The pointer moved with the button down. Once it went far enough, what it holds follows it (`paint_ghost`) and
    /// the groups, or the entries of its own menu, slide apart where it would land; another group under an app is
    /// marked as where it will go, and opens its menu as on a hover. True when something changed.
    pub fn drag(&mut self, x: f32, y: f32) -> bool {
        let Some(p) = &mut self.press else { return false };
        p.last = (x, y);
        let mut changed = false;
        if !p.moved {
            if (x - p.at.0).abs() + (y - p.at.1).abs() < self.d.drag {
                return false;
            }
            p.moved = true;
            changed = true;
            unsafe { SetCursor(LoadCursorW(None, IDC_SIZEALL).ok()) };
            if matches!(p.held, Held::Group(_)) {
                self.close();
            }
        }
        let Some((held, to)) = self.press.as_ref().map(|p| (p.held, p.to)) else { return changed };
        match held {
            Held::Group(from) => {
                let land = self.landing(y);
                if land != to {
                    self.set_to(land);
                    self.make_way(from, land, true);
                    changed = true;
                }
            }
            Held::App(src, from) => {
                changed |= self.hover(Some((x, y)));
                if let Some(m) = &self.menu {
                    // the gap shows where it lands; in another group, it comes as one entry more, last
                    let from = if m.group == src { from } else { m.names.len() };
                    changed |= self.hover.take().is_some();
                    if let Some(land) = self.slot_at(x, y).filter(|&k| k != to) {
                        self.set_to(land);
                        self.make_way(from, land, false);
                        changed = true;
                    }
                }
                let target = self.button_at(x, y).filter(|&g| g != src);
                changed |= target != self.target;
                self.target = target;
            }
        }
        self.edge_zone(x, y);
        changed
    }

    /// Over the rail and past the three groups in full view, a drag turns the carousel that way, after a short rest.
    fn edge_zone(&mut self, x: f32, y: f32) {
        let l = self.look;
        let column = self.rail_area(self.pos());
        let line = self.head() + self.line() + l.px(self.d.height / 2.0);
        let reach = l.px(self.d.step * self.d.reach);
        let over = x >= column.left && x < column.right;
        let dir = if over && y < line - reach {
            -1
        } else if over && y > line + reach {
            1
        } else {
            0
        };
        self.edge = match self.edge {
            _ if dir == 0 => None,
            Some((d, at)) if d == dir => Some((d, at)),
            _ => Some((dir, Instant::now() + Duration::from_millis(self.d.edge_ms as u64))),
        };
    }

    /// A drag near an end of the carousel.
    pub fn edging(&self) -> bool {
        self.edge.is_some()
    }

    /// One step of the turn a drag near an end makes: the time to the next step, and whether the rail changed. A
    /// held group lands again under the pointer as the carousel turns.
    pub fn edge_step(&mut self) -> Option<(u32, bool)> {
        let (dir, at) = self.edge?;
        let mut changed = false;
        if let Some(&Press { held: Held::Group(from), to, last, .. }) = self.press.as_ref() {
            let land = self.landing(last.1);
            if land != to {
                self.set_to(land);
                self.make_way(from, land, true);
                changed = true;
            }
        }
        let now = Instant::now();
        if now < at {
            let wait = (at - now).as_millis() as u32 + 1;
            return Some((if self.turning() { wait.min(16) } else { wait }, changed));
        }
        let focus = clamp_focus(self.focus as isize + dir, self.groups.len());
        if focus == self.focus {
            self.edge = None;
            return Some((16, changed));
        }
        self.turn(focus);
        // a menu the turn takes out of view closes, as with the wheel
        if self.opened().is_some_and(|g| self.button_from(g, self.focus as f32).is_none()) {
            self.close();
        }
        self.edge = Some((dir, now + Duration::from_millis(self.d.edge_ms as u64)));
        Some((16, true))
    }

    fn set_to(&mut self, to: usize) {
        if let Some(p) = &mut self.press {
            p.to = to;
        }
    }

    /// The place among the groups nearest the pointer's height; "#" stays last.
    fn landing(&self, y: f32) -> usize {
        let (l, pos) = (self.look, self.pos());
        let last = self.groups.len().saturating_sub(1 + usize::from(self.groups.last().is_some_and(|g| g.name == OTHER)));
        let off = |k: usize| (self.head() + self.line() + l.px(self.d.height / 2.0 + place(self.family, self.ends, k as f32 - pos, &self.d).0) - y).abs();
        (0..=last).min_by(|&a, &b| off(a).total_cmp(&off(b))).unwrap_or(0)
    }

    /// The left button came up: a press that moved drops what it held, and the order or the move is saved. `None`
    /// when nothing was held any more: the rail was read again meanwhile.
    pub fn release(&mut self, x: f32, y: f32) -> Option<Release> {
        self.edge = None;
        let target = self.target.take();
        let p = self.press.take()?;
        if !p.moved {
            return Some(Release::Click);
        }
        let apps = groups::apps();
        let mut off = None;
        let saved = match p.held {
            Held::Group(from) => {
                shift(&mut self.groups, from, p.to);
                shift(&mut self.buttons, from, p.to);
                (from != p.to).then(|| groups::save_groups(&apps, &self.groups))
            }
            Held::App(src, from) => {
                let path = self.groups[src].items[from].path.clone();
                let into = match self.menu.as_ref().filter(|m| m.group != src && self.on_menu(x, y)) {
                    Some(m) => Some((m.group, p.to)),
                    None => target.map(|g| (g, usize::MAX)),
                };
                match into {
                    Some((g, at)) => Some(groups::move_into(&apps, &path, &self.groups[g].dir, &self.groups[g].items, at)),
                    None if self.opened() == Some(src) && self.on_menu(x, y) => {
                        let to = p.to;
                        if let Some(m) = &mut self.menu {
                            shift(&mut m.names, from, to);
                            shift(&mut m.icons, from, to);
                            shift(&mut m.initials, from, to);
                        }
                        shift(&mut self.groups[src].items, from, to);
                        (from != to).then(|| groups::save_items(&apps, &self.groups[src]))
                    }
                    None => {
                        if !self.on_menu(x, y) && self.button_at(x, y).is_none() {
                            off = Some(path);
                        }
                        None
                    }
                }
            }
        };
        self.settle_places();
        match saved {
            Some(Ok(())) => groups::reload(),
            Some(Err(_)) => crate::arrange::refuse(),
            None => {}
        }
        Some(off.map_or(Release::Done, Release::Off))
    }

    /// The press ended without its button coming up: everything goes back in place.
    pub fn lost(&mut self) {
        self.edge = None;
        self.target = None;
        self.press = None;
        self.settle_places();
    }

    /// The button drawn lit: the open group's and the one an app is dragged over.
    fn lit(&self, i: usize) -> bool {
        self.opened() == Some(i) || self.target == Some(i)
    }

    /// The size of what follows the pointer in a drag, and the pointer's place on it.
    pub fn ghost(&self) -> Option<((f32, f32), (f32, f32))> {
        let p = self.press.as_ref().filter(|p| p.moved)?;
        let l = self.look;
        let size = match p.held {
            Held::Group(_) => (l.px(self.btn_w), l.px(self.d.height)),
            Held::App(src, i) => {
                let c = self.menu.as_ref().filter(|m| m.group == src)?.cells[i];
                (c.right - c.left + 2.0 * l.px(self.d.ghost_pad), c.bottom - c.top + 2.0 * l.px(self.d.ghost_pad))
            }
        };
        Some((size, p.grab))
    }

    /// What a drag holds, at the top left of its own surface: the button lit, or the app on a small panel.
    pub fn paint_ghost(&self, gpu: &Gpu, dc: &Dc) -> Result<()> {
        let (Some(p), Some(((w, h), _))) = (self.press.as_ref(), self.ghost()) else { return Ok(()) };
        let l = self.look;
        match p.held {
            Held::Group(g) => {
                let skin = self.skin();
                self.paint_face(gpu, dc, (&skin, &*pens(gpu, &self.pens, skin)?), g, rect(0.0, 0.0, w, h), self.d.ghost_alpha, true, false)
            }
            Held::App(_, i) => {
                let Some(m) = &self.menu else { return Ok(()) };
                Skin::of(Element::Rail).frame(gpu, dc, rect(0.0, 0.0, w, h), l.scale)?;
                let c = m.cells[i];
                self.paint_cell(gpu, dc, &*self.menu_pens(gpu)?, m, i, rect(l.px(self.d.ghost_pad), l.px(self.d.ghost_pad), c.right - c.left, c.bottom - c.top), true)
            }
        }
    }

    /// Names scroll on buttons in view.
    pub fn scrolling(&self) -> bool {
        self.buttons.iter().enumerate().any(|(i, b)| b.over > 0.0 && self.shown(i).is_some())
    }

    /// The buttons whose name scrolls, to draw again for the next step.
    pub fn scroll_area(&self) -> Option<D2D_RECT_F> {
        self.buttons.iter().enumerate().filter(|(_, b)| b.over > 0.0).filter_map(|(i, _)| self.shown(i)).map(grown).reduce(union)
    }

    /// Seconds the long names have been scrolling; the bench shoots them at a fixed point of their way.
    fn scroll_s(&self) -> f32 {
        if crate::bench::on() { crate::bench::SCROLLED_S } else { self.since.elapsed().as_secs_f32() }
    }

    /// How far a scrolling name has moved left now.
    fn scrolled(&self, b: &Button) -> f32 {
        let l = self.look;
        scroll_at(self.names, b.over, b.name.w + l.px(self.d.loop_gap), (l.px(self.d.scroll), self.d.rest), self.scroll_s())
    }

    /// The buttons stand in their places: nothing turns, slides or follows the pointer. The focus they stand at.
    pub fn still(&self) -> Option<usize> {
        (self.glide.is_none() && self.slide_at.is_none() && self.held_group().is_none()).then_some(self.focus)
    }

    /// The names scrolling on buttons in view, for the compositor to run while the rail stands still: as `paint`
    /// draws them, from where they are now.
    pub fn slides(&self) -> Vec<Slide<'_>> {
        let l = self.look;
        let (t, speed) = (self.scroll_s(), l.px(self.d.scroll));
        let shown = self.buttons.iter().enumerate().filter_map(|(i, b)| Some((b, b.strip.as_ref()?, self.button(i)?)));
        shown
            .map(|(b, strip, (r, s, a))| {
                let at = Matrix3x2::scale_around(s, s, v(self.anchor(r), (r.top + r.bottom) / 2.0));
                let (n, h) = (self.name_box(b, r), unsafe { strip.GetSize() }.height);
                let px = |x: f32, y: f32| ((x * at.M11 + at.M31).round(), (y * at.M22 + at.M32).round());
                let ((left, top), (right, bottom)) = (px(n.left, n.top), px(n.right, n.bottom));
                let (x, y, len) = (n.left - 1.0, (r.top + r.bottom - h) / 2.0, b.name.w + l.px(self.d.loop_gap));
                let copies = if self.names == Names::Loop { vec![(x, y), (x + len, y)] } else { vec![(x, y)] };
                Slide { picture: strip, alpha: a, clip: D2D_RECT_F { left, top, right, bottom }, at, copies, lap: lap(self.names, b.over, len, (speed, self.d.rest)), phase: t }
            })
            .collect()
    }

    /// Milliseconds until a name in view next moves: a frame while one moves, the rest of the pause while every
    /// bounced name rests at an end.
    pub fn scroll_wait(&self) -> u32 {
        if self.names != Names::Bounce {
            return 16;
        }
        let (t, speed) = (self.scroll_s(), self.look.px(self.d.scroll));
        let shown = self.buttons.iter().enumerate().filter(|(i, b)| b.over > 0.0 && self.shown(*i).is_some());
        let rest = shown.map(|(_, b)| resting(t, (b.over / speed).max(1.0), self.d.rest)).fold(f32::MAX, f32::min);
        ((rest * 1000.0) as u32).max(16)
    }

    /// The app under a right click.
    pub fn app_at(&self, x: f32, y: f32) -> Option<(String, PathBuf)> {
        let i = self.item_at(x, y)?;
        let it = &self.groups[self.menu.as_ref()?.group].items[i];
        Some((it.name.clone(), it.path.clone()))
    }

    /// The wheel over the rail turns the carousel. True when it moved.
    pub fn wheel(&mut self, gpu: &Gpu, x: f32, y: f32, down: bool) -> Result<bool> {
        if !inside(&self.area(), x, y) {
            return Ok(false);
        }
        let focus = clamp_focus(self.focus as isize + if down { 1 } else { -1 }, self.groups.len());
        if focus == self.focus {
            return Ok(false);
        }
        self.turn(focus);
        match self.opened() {
            Some(g) if self.button(g).is_some() => self.open(gpu, g)?,
            _ => self.close(),
        }
        Ok(true)
    }

    /// `show`: the entrance or the wake playing; the buttons come in from the focused one outwards.
    /// `within`: the part drawn again, buttons outside it are left as they are. `aside`: the scrolling names are on
    /// the compositor.
    pub fn paint(&self, gpu: &Gpu, dc: &Dc, show: Option<crate::anim::Show>, within: Option<D2D_RECT_F>, aside: bool) -> Result<()> {
        let l = self.look;
        let pos = self.pos();
        let mut at = Matrix3x2::default();
        unsafe { dc.GetTransform(&mut at) };
        let skin = self.skin();
        let p = pens(gpu, &self.pens, skin)?;
        for i in self.far_to_near().filter(|&i| Some(i) != self.held_group()) {
            let Some((r, s, a)) = self.button_from(i, pos) else { continue };
            if show.is_none() && within.is_some_and(|w| self.shown_from(i, pos).is_none_or(|b| { let b = grown(b); b.right <= w.left || b.left >= w.right || b.bottom <= w.top || b.top >= w.bottom })) {
                continue;
            }
            let pose = show.map(|s| s.pose(&crate::anim::Part::Button(i.abs_diff(self.focus)), ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)));
            if pose.is_some_and(|p| p.alpha <= 0.0 || p.reveal <= 0.0) {
                continue;
            }
            let a = a * pose.map_or(1.0, |p| p.alpha);
            let side = if self.right { -1.0 } else { 1.0 };
            let moved = Matrix3x2::translation(side * pose.map_or(0.0, |p| p.dx * l.scale), 0.0) * at;
            // revealed from the screen's edge inwards
            let (reveal, slack) = (l.px(self.d.reveal), l.px(self.d.reveal_slack));
            let open = (r.right - r.left + reveal) * pose.map_or(1.0, |p| p.reveal);
            let shown = if self.right { D2D_RECT_F { left: r.right + slack - open, ..r } } else { D2D_RECT_F { right: r.left - slack + open, ..r } };
            unsafe {
                dc.SetTransform(&(Matrix3x2::scale_around(s, s, v(self.anchor(r), (r.top + r.bottom) / 2.0)) * moved));
                dc.PushAxisAlignedClip(&D2D_RECT_F { top: r.top - slack, bottom: r.bottom + slack, ..shown }, D2D1_ANTIALIAS_MODE_ALIASED);
            }
            self.paint_face(gpu, dc, (&skin, &p), i, r, a, self.lit(i), aside)?;
            unsafe {
                dc.PopAxisAlignedClip();
                dc.SetTransform(&at);
            }
        }
        Ok(())
    }

    /// Where button `b`'s name shows when the button stands in `r`.
    fn name_box(&self, b: &Button, r: D2D_RECT_F) -> D2D_RECT_F {
        let (l, d) = (self.look, self.d);
        let pad = l.px(d.pad);
        let icon = if b.icon.is_some() { l.px(d.icon + d.icon_gap) } else { 0.0 };
        D2D_RECT_F { left: r.left + pad + icon, top: r.top, right: r.right - pad - b.count.w - l.px(d.count_gap), bottom: r.bottom }
    }

    /// The open menu's brushes.
    fn menu_pens(&self, gpu: &Gpu) -> Result<std::cell::Ref<'_, Pens>> {
        pens(gpu, &self.menu_pens, Skin::of(Element::Rail))
    }

    /// Button `i` in `r`, in the rail's skin and brushes: its plate, count and name, at opacity `a`. `aside`: a
    /// scrolling name is left to the compositor (`slides`).
    #[allow(clippy::too_many_arguments)]
    fn paint_face(&self, gpu: &Gpu, dc: &Dc, (skin, p): (&Skin, &Pens), i: usize, r: D2D_RECT_F, a: f32, hot: bool, aside: bool) -> Result<()> {
        let l = self.look;
        let (edge, fill) = if hot { (&p.hot_edge, &p.hot_fill) } else { (&p.edge, &p.fill) };
        if a >= 1.0 {
            crate::glass::desk(gpu, dc, skin, r, Cut::Tile, l.scale)?;
        }
        skin.shape(gpu, dc, r, Cut::Tile, l.scale, at(edge, a), at(fill, a))?;
        if hot && self.family == Family::Corpo {
            unsafe { dc.FillRectangle(&rect(r.left, r.top, skin.look.tokens.rule(l.scale).max(2.0), r.bottom - r.top), at(&p.hot_edge, a)) };
        }
        if self.swept || self.opened() == Some(i) {
            crate::anim::sweep(gpu, dc, Element::Rail, r, skin.corner(Cut::Tile, r.bottom - r.top, l.scale), self.sweep)?;
        }
        let b = &self.buttons[i];
        let (pad, mid) = (l.px(self.d.pad), (r.top + r.bottom) / 2.0);
        b.count.draw(dc, r.right - pad - b.count.w, mid - b.count.h / 2.0, at(&p.dim, a));
        if let Some(icon) = &b.icon {
            let s = l.px(self.d.icon);
            unsafe { dc.DrawBitmap(icon, Some(&rect(r.left + pad, mid - s / 2.0, s, s)), a, D2D1_INTERPOLATION_MODE_LINEAR, None, None) };
        }
        let name = self.name_box(b, r);
        unsafe { dc.PushAxisAlignedClip(&name, D2D1_ANTIALIAS_MODE_ALIASED) };
        match &b.strip {
            Some(_) if aside => {}
            Some(strip) => {
                let scrolled = self.scrolled(b);
                let x = name.left - scrolled - 1.0;
                let size = unsafe { strip.GetSize() };
                let at = |x: f32| rect(x, mid - size.height / 2.0, size.width, size.height);
                // standing still, the name fades where the button cuts it instead of slicing a letter
                let k = (l.px(self.d.name_fade) / (name.right - name.left).max(1.0)).min(0.5);
                let start = if scrolled > 0.0 { 0.0 } else { 1.0 };
                let fade = gpu.gradient(name.left, 0.0, name.right, 0.0, &[(0.0, rgba(0, start)), (k, rgba(0, 1.0)), (1.0 - k, rgba(0, 1.0)), (1.0, rgba(0, 0.0))])?;
                let params = D2D1_LAYER_PARAMETERS1 { contentBounds: name, opacityBrush: std::mem::ManuallyDrop::new(Some(fade)), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: Matrix3x2::identity(), opacity: 1.0, layerOptions: D2D1_LAYER_OPTIONS1_NONE, ..Default::default() };
                unsafe {
                    dc.PushLayer(&params, None);
                    dc.DrawBitmap(strip, Some(&at(x)), a, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                    if self.names == Names::Loop {
                        dc.DrawBitmap(strip, Some(&at(x + b.name.w + l.px(self.d.loop_gap))), a, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                    }
                    dc.PopLayer();
                }
                drop(std::mem::ManuallyDrop::into_inner(params.opacityBrush));
            }
            None => b.name.draw(dc, name.left, mid - b.name.h / 2.0, at(&p.ink, a)),
        }
        unsafe { dc.PopAxisAlignedClip() };
        Ok(())
    }

    /// The open menu, if any; an app a drag holds leaves its place empty.
    pub fn paint_menu(&self, gpu: &Gpu, dc: &Dc) -> Result<()> {
        let Some(m) = &self.menu else { return Ok(()) };
        let l = self.look;
        let r = m.at;
        let skin = Skin::of(Element::Rail);
        skin.desk_frame(gpu, dc, r, l.scale)?;
        let (x, y) = (r.left + l.px(self.d.menu_pad.1), r.top + l.px(self.d.menu_pad.0));
        let p = self.menu_pens(gpu)?;
        m.head.draw(dc, x, y, at(&p.ink, 1.0));
        // a heading as wide as the menu leaves no room for the count beside it
        let cx = r.right - l.px(self.d.menu_pad.1) - m.count.w;
        if cx >= x + m.head.w + l.px(self.d.count_gap) {
            m.count.draw(dc, cx, y + (m.head.h - m.count.h) / 2.0, at(&p.dim, 1.0));
        }
        let held = match self.press {
            Some(Press { held: Held::App(g, i), moved: true, .. }) if g == m.group => Some(i),
            _ => None,
        };
        for i in (0..m.names.len()).filter(|&i| Some(i) != held) {
            self.paint_cell(gpu, dc, &p, m, i, self.cell(m, i), self.hover == Some(i))?;
        }
        Ok(())
    }

    /// Entry `i` of the menu in `c`: its icon, or its initial on a colour, and its name.
    #[allow(clippy::too_many_arguments)]
    fn paint_cell(&self, gpu: &Gpu, dc: &Dc, p: &Pens, m: &Menu, i: usize, c: D2D_RECT_F, hot: bool) -> Result<()> {
        let l = self.look;
        let px = l.px(ICON);
        let (ix, iy) = (c.left, c.top + l.px(self.d.item_pad));
        unsafe {
            dc.FillRectangle(&rect(c.left, c.bottom - l.px(1.0), c.right - c.left, l.px(1.0)), &p.rule);
            if let Some(b) = &m.icons[i] {
                dc.DrawBitmap(b, Some(&rect(ix, iy, px, px)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
            }
            if let Some(t) = &m.initials[i] {
                p.hue.SetColor(&rgba(hue(&self.groups[m.group].items[i].name, self.d.hue, self.d.hue_step, p.ink_rgb, theme::of(Element::Rail).hover()), 1.0));
                plate(gpu, dc, rect(ix, iy, px, px), l.px(self.d.plate_cut), &p.hue, &p.hue)?;
                t.draw(dc, ix + (px - t.w) / 2.0, iy + (px - t.h) / 2.0, at(&p.ink, 1.0));
            }
        }
        if hot {
            Skin::of(Element::Rail).hovered(gpu, dc, rect(c.left - l.px(self.d.hover_out), c.top, c.right - c.left + l.px(self.d.hover_out) * 2.0, c.bottom - c.top), l.scale)?;
        }
        let t = &m.names[i];
        t.draw(dc, ix + px + l.px(self.d.item_gap), (c.top + c.bottom - t.h) / 2.0 - l.px(0.5), if hot { &p.white } else { &p.names });
        Ok(())
    }
}

/// The rail's brushes in skin `s`, kept in `kept`.
fn pens<'a>(gpu: &Gpu, kept: &'a Kept<Pens>, s: Skin) -> Result<std::cell::Ref<'a, Pens>> {
    kept.get(|| {
        let b = |hex: u32, a: f32| gpu.brush(rgba(hex, a));
        let bg = crate::skin::hex(s.look.roles.bg);
        let d = s.look.rail();
        let (edge, fill, hot_edge, hot_fill) = match s.family() {
            Family::Corpo => (s.text(), bg, s.accent(), s.accent()),
            Family::Netrunner => (s.accent2(), bg, s.accent2(), s.accent2()),
            Family::NeonStreet => (s.text(), bg, s.accent(), s.accent()),
            Family::Holo => (s.text(), s.surface(), s.accent2(), s.accent()),
        };
        Ok(Pens {
            edge: b(edge, d.edge_alpha)?,
            fill: b(fill, d.fill_alpha)?,
            hot_edge: b(hot_edge, d.hot_edge_alpha)?,
            hot_fill: b(hot_fill, d.hot_fill_alpha)?,
            dim: b(s.dim(), 1.0)?,
            ink: b(s.text(), 1.0)?,
            ink_rgb: s.text(),
            rule: b(s.text(), d.rule_alpha)?,
            names: b(s.text(), d.names_alpha)?,
            white: b(s.text(), 1.0)?,
            hue: unsafe { gpu.dc.CreateSolidColorBrush(&rgba(0, 1.0), None)? },
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_initial_reads_on_its_colour() {
        for name in ["Ferme Verticale", "Steam", "Notes", "Zed", "Éditeur"] {
            for ink in [0xE9E5DC, 0x101418] {
                let d = dims(Family::Corpo);
                let c = hue(name, d.hue, d.hue_step, ink, 0.0);
                assert!(theme::contrast(hex(ink), hex(c)) >= theme::LEGIBLE.0, "{name} {ink:06X} on {c:06X}");
            }
        }
    }

    fn dims(f: Family) -> RailDims {
        let mut s = theme::Setup::default();
        s.family = f;
        s.look(None).rail()
    }

    #[test]
    fn each_family_lays_the_rail_out_from_the_focus() {
        for f in [Family::Corpo, Family::Netrunner, Family::NeonStreet, Family::Holo] {
            let r = &dims(f);
            let slot = |f, d| slot(f, d, r);
            assert_eq!(slot(f, 0), (0.0, 1.0, 1.0, 0.0), "{f:?}");
            assert_eq!(place(f, Ends::Fade, 2.0, r), spot(f, Ends::Fade, 2, r));
            let (half, one) = (place(f, Ends::Fade, -0.5, r).0, slot(f, -1).0);
            assert!(half < 0.0 && half > one, "{f:?}");
            assert!((1..8).filter(|&d| slot(f, d).2 > 0.0).all(|d| slot(f, d).0 > slot(f, d - 1).0 && slot(f, d).2 <= slot(f, d - 1).2), "{f:?}");
        }
        for f in [Family::Corpo, Family::Netrunner, Family::NeonStreet, Family::Holo] {
            let r = &dims(f);
            let at = |e: Ends, d: isize| spot(f, e, d, r);
            assert!(at(Ends::Shrink, 2).1 < at(Ends::Shrink, 1).1 && at(Ends::Shrink, 1).1 < 1.0, "{f:?} shrinks toward the ends");
            assert!(at(Ends::Shrink, 2).2 < 1.0 && at(Ends::Fade, 2).1 == 1.0, "{f:?}");
            assert_eq!((at(Ends::Flat, 2).1, at(Ends::Flat, 2).2), (1.0, 1.0));
            assert!(at(Ends::Arc, 3).3 > 0.0, "{f:?} bends away");
        }
        assert_eq!(clamp_focus(0, 10), 1);
        assert_eq!(clamp_focus(9, 10), 8);
        assert_eq!(clamp_focus(5, 1), 0);
        assert_eq!(clamp_focus(1, 2), 0);
        assert_eq!(clamp_focus(-1, 0), 0);
    }

    #[test]
    fn a_bounced_name_sleeps_through_its_rests() {
        let rest = 1.6;
        assert_eq!(resting(0.5, 2.0, rest), rest - 0.5);
        assert_eq!(resting(rest + 1.0, 2.0, rest), 0.0);
        assert!((resting(rest + 2.5, 2.0, rest) - (rest - 0.5)).abs() < 1e-5);
    }

    #[test]
    fn the_compositor_scrolls_names_as_the_rail_draws_them() {
        for (names, over, len) in [(Names::Loop, 70.0, 180.0), (Names::Bounce, 70.0, 180.0), (Names::Bounce, 12.0, 90.0)] {
            let lap = lap(names, over, len, (40.0, 1.6));
            for i in 0..2000 {
                let t = i as f32 * 0.013;
                let (cpu, gpu) = (scroll_at(names, over, len, (40.0, 1.6), t), -lap.at(t));
                // a loop's wrap may fall on either side of the same instant
                let gap = (cpu - gpu).abs();
                assert!(gap < 1e-2 || (names == Names::Loop && (gap - len).abs() < 1e-2), "{t}: {cpu} vs {gpu}");
            }
        }
    }

    #[test]
    fn a_rail_made_again_from_its_groups_keeps_the_icons() {
        let gpu = Gpu::new(None, crate::bar::pal::red(), crate::bar::shape().cut).unwrap();
        let item = groups::Item { name: "one".into(), path: PathBuf::from("one"), pixels: Some(vec![255; 30 * 30 * 4].into()) };
        let mut list = vec![Group { name: "A".into(), dir: PathBuf::from("A"), items: vec![item], hidden: Vec::new() }];
        for _ in 0..2 {
            let mut rail = Rail::new(&gpu, look(1.0), 2560.0, 1440.0, list, 30).unwrap();
            rail.pin(&gpu, 0).unwrap();
            let m = rail.menu.as_ref().unwrap();
            assert!(m.icons[0].is_some() && m.initials[0].is_none());
            list = rail.into_groups().0;
        }
    }

    fn look(scale: f32) -> Look {
        Look { scale, icon: 40.0, pad: 8.0, lift: 10.0, edge: 20.0, gap: 20.0, bars: 66.0, side: 10.0, art: 1.0, font: 1.0, size: 1.0, skin: crate::bar::Skin::Plate, bar_side: Side::Bottom, second: false, compact: false, dims: theme::Setup::default().look(None).dock() }
    }

    #[test]
    fn a_rail_laid_out_again_writes_its_scrolling_names_again() {
        let gpu = Gpu::new(None, crate::bar::pal::red(), crate::bar::shape().cut).unwrap();
        let list = vec![Group { name: "A".into(), dir: PathBuf::from("A"), items: Vec::new(), hidden: Vec::new() }];
        let mut rail = Rail::new(&gpu, look(1.0), 2560.0, 1440.0, list, 30).unwrap();
        // a name too long for its button, written in an ink that is no longer the one asked for
        let old = strip(&gpu, &rail.buttons[0].name, 0x123456).unwrap();
        (rail.buttons[0].over, rail.buttons[0].strip) = (10.0, Some(old.clone()));
        let rail = rail.resize(&gpu, look(1.0), 1920.0, 1080.0).unwrap();
        assert!(rail.buttons[0].strip.as_ref().is_some_and(|s| *s != old));
    }

    #[test]
    fn the_open_group_stays_open_when_its_entries_change() {
        let gpu = Gpu::new(None, crate::bar::pal::red(), crate::bar::shape().cut).unwrap();
        let item = |n: &str| groups::Item { name: n.into(), path: PathBuf::from(n), pixels: None };
        let group = |n: &str, items: &[&str]| Group { name: n.into(), dir: PathBuf::from(n), items: items.iter().map(|i| item(i)).collect(), hidden: Vec::new() };
        let rail = |list| Rail::new(&gpu, look(1.0), 2560.0, 1440.0, list, 30).unwrap();
        let mut old = rail(vec![group("A", &["one", "two"]), group("B", &["three"])]);
        old.pin(&gpu, 1).unwrap();
        let mut new = rail(vec![group("Z", &[]), group("A", &["one"]), group("B", &["three", "two"])]);
        new.follow(&gpu, &old).unwrap();
        assert_eq!((new.pinned_group(), new.menu.as_ref().unwrap().names.len()), (Some(2), 2));
        let mut gone = rail(vec![group("A", &["one"])]);
        gone.follow(&gpu, &old).unwrap();
        assert_eq!(gone.opened(), None, "its group was deleted");
    }

    #[test]
    fn a_dragged_entry_lands_and_the_ones_between_make_way() {
        let after = |from, to| (0..5).map(|i| landed(i, from, to)).collect::<Vec<_>>();
        assert_eq!(after(1, 3), [0, 3, 1, 2, 4]);
        assert_eq!(after(3, 1), [0, 2, 3, 1, 4]);
        assert_eq!(after(2, 2), [0, 1, 2, 3, 4]);
        let mut v = vec!['a', 'b', 'c', 'd', 'e'];
        shift(&mut v, 1, 3);
        assert_eq!(v, ['a', 'c', 'd', 'b', 'e']);
    }
}
