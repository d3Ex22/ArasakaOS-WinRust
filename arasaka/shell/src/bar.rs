//! The bottom bar of each screen: the dock in the middle and the status bar on the right, each in its own window cut to
//! its shape so the screen around them stays clickable.
use crate::{config, icons, skin, status::Status};
use windows::Win32::Foundation::RECT;
use winrust_common::{style::Side, theme::{self, Cut, DockDims, Element, Family, Layout, SecondBar, Tok}};
use arasaka_ui::*;
use arasaka_ui::Instant;
use std::cell::RefCell;
use windows::{
    Win32::Graphics::Direct2D::*,
    core::{Interface, Result},
};
use windows_numerics::Matrix3x2;

// The palette of every surface: the WinRust style chosen in its settings, each one an Arasaka look. A new style
// starts the shell again, so nothing drawn keeps the old one.
pub mod pal {
    fn style_hex(f: fn(&winrust_common::style::Pal) -> u32) -> u32 {
        let [r, g, b, _] = f(winrust_common::style::pal()).to_le_bytes();
        u32::from_le_bytes([b, g, r, 0])
    }
    pub fn red() -> u32 { style_hex(|p| p.accent) }
    pub fn ink() -> u32 { style_hex(|p| p.text) }
}
/// What a style changes besides colours: how deep the corners are cut.
pub struct Shape {
    pub cut: f32,
}

pub fn shape() -> Shape {
    use winrust_common::style::Style::*;
    match winrust_common::style::style() {
        Terminal | Win98 => Shape { cut: 0.0 },
        Dock => Shape { cut: 1.8 },
        Tiling => Shape { cut: 0.5 },
        _ => Shape { cut: 1.0 },
    }
}

pub const FONT: &str = "Chakra Petch";
pub const BODY: &str = "Segoe UI";
/// The dock comes up this long into the shell's start, over a scene; its tiles rise one after the other from then on,
/// each over a deploy, the last one in when the whole sequence ends.
fn dock_after_ms() -> f32 {
    theme::of(Element::Dock).get(Tok::Scene)
}
static ENTRANCE: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

/// The entrance starts now: the tiles rise one after the other in a cascade, the other starts have them in place.
pub fn enter() {
    *ENTRANCE.lock().unwrap_or_else(|e| e.into_inner()) = (crate::anim::boot_play().0 == "cascade").then(Instant::now);
}

/// When tile `k` starts rising: in a cascade that ends with the sequence, the tiles past it rising together.
fn rise_at(k: usize) -> f32 {
    let l = theme::of(Element::Dock);
    let last = ((l.get(Tok::Sequence) - dock_after_ms() - l.get(Tok::Deploy)) / l.get(Tok::Cascade)) as usize;
    dock_after_ms() + l.get(Tok::Cascade) * k.min(last) as f32
}

/// How far tile `k` has risen, 0 to 1.
pub(crate) fn risen(k: usize) -> f32 {
    let since = *ENTRANCE.lock().unwrap_or_else(|e| e.into_inner());
    since.map_or(1.0, |t| ((t.elapsed().as_secs_f32() * 1000.0 - rise_at(k)) / theme::of(Element::Dock).get(Tok::Deploy)).clamp(0.0, 1.0))
}

/// The last wake from idle: the dock's tiles strike on like neon tubes, one after the other, on the wake's length.
static WOKE: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

pub fn wake() {
    *WOKE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
}

pub(crate) fn woke_ms() -> Option<f32> {
    WOKE.lock().ok().and_then(|w| *w).map(|t| t.elapsed().as_secs_f32() * 1000.0)
}

/// When tile `k`, at `at` on the screens, strikes on in a wake and for how long, in ms; the latest it could when `at`
/// is not said.
pub(crate) fn wake_slot(k: usize, at: Option<(f32, f32)>) -> (f32, f32) {
    let (s, l) = (crate::anim::wake_scale(), theme::of(Element::Dock));
    let d = l.dock();
    crate::anim::tile_wake(k, (d.wake_delay * s + l.get(Tok::Cascade) * k as f32, d.wake_ms * s), at)
}

/// Tile `k`'s opacity in the wake, at `at` on the screens.
pub(crate) fn woken(k: usize, at: (f32, f32)) -> f32 {
    let Some(t) = woke_ms() else { return 1.0 };
    let (delay, ms) = wake_slot(k, Some(at));
    crate::anim::strike(t, delay, ms).max(crate::anim::floor(&crate::anim::Part::Tray))
}

/// The entrance and the wake are over on every dock: each paint stops working them out.
pub fn settled() {
    *ENTRANCE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *WOKE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Sizes in pixels for one screen.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    pub scale: f32,
    pub icon: f32,
    pub pad: f32,
    pub lift: f32,
    /// The desktop widgets' distance from the screen's edges, and their distance from each other and from the bars.
    pub edge: f32,
    pub gap: f32,
    /// How far the dock or the status bar, the deeper, reaches from the side they run along.
    pub bars: f32,
    /// The bar's own distance from the side it is placed against.
    pub side: f32,
    /// The pictures inside the dock's tiles, and the bar's text, against their usual size.
    pub art: f32,
    pub font: f32,
    /// The bar's size class against the normal one: its cells, icons and texts all follow it.
    pub size: f32,
    pub skin: Skin,
    /// The screen edge the bars run along.
    pub bar_side: Side,
    /// On a screen other than the main one; `compact`: its status bar shows the clock and the status icons only.
    pub second: bool,
    pub compact: bool,
    /// The dock's derived sizes, durations and opacities.
    pub dims: DockDims,
}

/// How the dock or the status bar is drawn.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Skin {
    /// A floating chamfered plate.
    Plate,
    /// A square band resting on the screen's bottom edge.
    Strip,
    /// No plate: the tiles over a thin red line.
    Line,
    /// Each tile a plate of its own.
    Tiles,
}

impl Skin {
    fn of(i: f32) -> Self {
        [Skin::Plate, Skin::Strip, Skin::Line, Skin::Tiles][i as usize]
    }
}

/// The widgets' `edge` and `gap` at `scale`, and how far the deeper of the two bars reaches from its side.
fn spacing(scale: f32) -> (f32, f32, f32) {
    let halo = crate::rail::HALO;
    let reach = |e: Element, h: f32, [skin, lift]: [Tok; 2]| {
        let t = theme::of(e);
        (h + if Skin::of(t.get(skin)) == Skin::Strip { 0.0 } else { t.get(lift) }) * scale
    };
    let dock = theme::of(Element::Dock);
    let depth = reach(Element::Dock, dock.get(Tok::DockTile) + 2.0 * dock.get(Tok::DockPad), [Tok::DockSkin, Tok::DockLift])
        .max(reach(Element::StatusBar, theme::of(Element::StatusBar).get(Tok::BarHeight), [Tok::BarSkin, Tok::BarLift]));
    let w = theme::WIDGET_SPACING * scale;
    ((w * config::widget_factor("edgeDistance")).max(halo), (w * config::widget_factor("gap")).max(2.0 * halo), depth)
}

impl Look {
    /// The dock's look at `scale`, from its tokens.
    pub fn new(scale: f32) -> Self {
        let t = theme::of(Element::Dock);
        Self::sized(&t, scale, t.get(Tok::DockTile), t.get(Tok::DockPad), [Tok::DockSkin, Tok::DockLift, Tok::DockSide])
    }

    /// The status bar's look: its cells as the dock's at the family's default, all of them scaled to its height.
    pub fn tray(scale: f32) -> Self {
        let t = theme::of(Element::StatusBar);
        let (tile, pad) = (theme::def(Tok::DockTile), theme::def(Tok::DockPad));
        let k = t.get(Tok::BarHeight) / (tile + 2.0 * pad);
        Self::sized(&t, scale, tile * k, pad * k, [Tok::BarSkin, Tok::BarLift, Tok::BarSide])
    }

    /// A bar with tiles `tile` DIP square, `pad` around them; its skin and distances from the screen's edges are those
    /// tokens of `t`. A strip rests on the bottom. The bar's texts follow its tiles against the default ones.
    fn sized(t: &theme::Look, scale: f32, tile: f32, pad: f32, [skin, lift, side]: [Tok; 3]) -> Self {
        let skin = Skin::of(t.get(skin));
        let lift = if skin == Skin::Strip { 0.0 } else { t.get(lift) * scale };
        let (edge, gap, bars) = spacing(scale);
        let dock = theme::of(Element::Dock);
        let size = tile / theme::def(Tok::DockTile);
        Self { scale, icon: tile * scale, pad: pad * scale, lift, edge, gap, bars, side: t.get(side) * scale, art: dock.get(Tok::DockIcon), font: t.get(Tok::TypeScale), size, skin, bar_side: theme::layout().bar, second: false, compact: false, dims: dock.dock() }
    }

    /// The look on a screen: away from the main one, its status bar is compact when the layout asks it.
    pub fn on(self, primary: bool) -> Self {
        Self { second: !primary, compact: !primary && winrust_common::theme::layout().second_bar == SecondBar::Compact, ..self }
    }

    /// The same look with the widgets' spacing read again.
    pub fn respaced(self) -> Self {
        let (edge, gap, bars) = spacing(self.scale);
        Self { edge, gap, bars, ..self }
    }

    /// The gap between the two bars on one side.
    pub fn bars_gap(&self) -> f32 {
        self.px(theme::of(Element::Dock).get(Tok::BarsGap))
    }
    pub fn px(&self, css: f32) -> f32 {
        theme::px(css, self.scale)
    }
    /// Height of the dock and of the status bar.
    pub fn bar_h(&self) -> f32 {
        self.icon + self.pad * 2.0
    }

    /// Where the widgets along the bottom stand from it: over the bars there, else at the layout's margin.
    pub fn above_bars(&self) -> f32 {
        if self.bar_side == Side::Bottom { self.bars + self.gap } else { self.edge }
    }

    /// How far the desktop widgets keep from the screen's edge `s`: the layout's margin, past the bars on their side.
    pub fn inset(&self, s: Side) -> f32 {
        self.edge + if self.bar_side == s { self.bars + self.gap } else { 0.0 }
    }
}

/// A chamfered box: a 1-pixel `edge` with `fill` inside, the Arasaka cut on both.
pub fn plate(gpu: &Gpu, dc: &Dc, r: D2D_RECT_F, cut: f32, edge: &ID2D1Brush, fill: &ID2D1Brush) -> Result<()> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    // popups come in many sizes: the cache starts again rather than grow
    let p = PLATES.with(|all| kept(all, 64, [w, h, cut].map(f32::to_bits), || {
        Boxed::new(gpu, gpu.chamfer(rect(0.0, 0.0, w, h), cut)?.cast()?, gpu.chamfer(rect(1.0, 1.0, w - 2.0, h - 2.0), cut - 0.7)?.cast()?)
    }))?;
    p.fill(dc, r.left, r.top, edge, fill);
    Ok(())
}

/// What `cache` keeps for `key`, made by `make` the first time; past `most` it starts again rather than grow.
pub fn kept<K: PartialEq, V: Clone>(cache: &RefCell<Vec<(K, V)>>, most: usize, key: K, make: impl FnOnce() -> Result<V>) -> Result<V> {
    if let Some(v) = cache.borrow().iter().find(|x| x.0 == key).map(|x| x.1.clone()) {
        return Ok(v);
    }
    let v = make()?;
    let mut all = cache.borrow_mut();
    if all.len() >= most {
        all.clear();
    }
    all.push((key, v.clone()));
    Ok(v)
}

thread_local! {
    /// Brushes by colour and plates by size, made once: a paint makes none it made before.
    static BRUSHES: RefCell<Vec<([u32; 4], ID2D1Brush)>> = const { RefCell::new(Vec::new()) };
    static PLATES: RefCell<Vec<([u32; 3], Boxed)>> = const { RefCell::new(Vec::new()) };
}

/// Lets go of what is kept on the graphics device.
pub fn forget() {
    BRUSHES.take();
    PLATES.take();
}

/// A solid brush of colour `c`, shared: never recoloured.
pub fn solid(gpu: &Gpu, c: D2D1_COLOR_F) -> Result<ID2D1Brush> {
    BRUSHES.with(|all| kept(all, 256, [c.r, c.g, c.b, c.a].map(f32::to_bits), || gpu.brush(c)))
}

pub fn draw_svg(dc: &Dc, doc: &ID2D1SvgDocument, x: f32, y: f32) {
    draw_svg_at(dc, doc, x, y, 1.0);
}

/// `draw_svg` at `k` times its size.
pub fn draw_svg_at(dc: &Dc, doc: &ID2D1SvgDocument, x: f32, y: f32, k: f32) {
    turned(dc, Matrix3x2::scale(k, k) * Matrix3x2::translation(x, y), || unsafe { dc.DrawSvgDocument(doc) });
}

/// The picture of an app tile.
#[derive(Clone)]
pub enum Art {
    Svg(ID2D1SvgDocument, f32),
    Bitmap(ID2D1Bitmap1, f32),
    Letters(Text),
}

impl Art {
    /// The wire-frame icon of a base app in `ink` (0xRRGGBB), else Windows' icon of `target`, else the first two
    /// letters of `name`.
    pub fn new(gpu: &Gpu, look: Look, process: &str, target: &str, name: &str, ink: u32) -> Result<Self> {
        let (ic, d) = (look.icon * look.art, look.dims);
        if let Some(svg) = icons::app_art(process, &crate::skin::Skin::svg(ink), d.art_line) {
            return Ok(Art::Svg(gpu.svg(&svg, ic * d.art_svg)?, ic * d.art_svg));
        }
        match icons::shell_icon(gpu, target, d.art_icon as i32) {
            Ok(b) => Ok(Art::Bitmap(b, ic * d.art_bitmap)),
            Err(_) => Ok(Art::Letters(gpu.text(&name.chars().take(2).collect::<String>().to_uppercase(), FONT, ic * d.art_letters, DWRITE_FONT_WEIGHT_NORMAL, ic * d.art_letters * d.art_track)?)),
        }
    }

    /// Draws the picture centred on (cx, cy).
    pub fn draw(&self, dc: &Dc, cx: f32, cy: f32, ink: &ID2D1Brush) {
        match self {
            Art::Svg(doc, sz) => draw_svg(dc, doc, cx - sz / 2.0, cy - sz / 2.0),
            Art::Bitmap(b, sz) => unsafe {
                dc.DrawBitmap(b, Some(&rect(cx - sz / 2.0, cy - sz / 2.0, *sz, *sz)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            },
            Art::Letters(t) => t.draw(dc, cx - t.w / 2.0, cy - t.h / 2.0, ink),
        }
    }

    /// Draws the picture centred on (cx, cy), `size` pixels across.
    pub fn draw_at(&self, dc: &Dc, cx: f32, cy: f32, size: f32, ink: &ID2D1Brush) {
        let natural = match self {
            Art::Svg(_, s) | Art::Bitmap(_, s) => *s,
            Art::Letters(t) => t.w.max(t.h),
        };
        let k = size / natural.max(1.0);
        turned(dc, Matrix3x2::scale_around(k, k, v(cx, cy)), || self.draw(dc, cx, cy, ink));
    }
}

/// A box made once at the origin, drawn anywhere: its outline, its inside 1 px in, and the edge between them alone, so
/// that a see-through fill does not show the edge's brush under it.
#[derive(Clone)]
pub struct Boxed {
    pub outer: ID2D1Geometry,
    inner: ID2D1Geometry,
    ring: ID2D1Geometry,
}

impl Boxed {
    pub fn new(gpu: &Gpu, outer: ID2D1Geometry, inner: ID2D1Geometry) -> Result<Self> {
        let ring = unsafe { gpu.factory.CreateGeometryGroup(windows::Win32::Graphics::Direct2D::Common::D2D1_FILL_MODE_ALTERNATE, &[Some(outer.clone()), Some(inner.clone())])?.cast()? };
        Ok(Self { outer, inner, ring })
    }

    /// A 1-pixel `edge` with `fill` inside, at (`x`, `y`).
    pub fn fill(&self, dc: &Dc, x: f32, y: f32, edge: &ID2D1Brush, fill: &ID2D1Brush) {
        moved(dc, x, y, edge, fill, || unsafe {
            if edge == fill {
                dc.FillGeometry(&self.outer, fill, None);
            } else {
                dc.FillGeometry(&self.ring, edge, None);
                dc.FillGeometry(&self.inner, fill, None);
            }
        });
    }
}

/// Runs `draw` moved to (`x`, `y`) with `edge` and `fill` kept where they stand on the surface: the glass copy and the
/// gradients are set for the surface, not for the shape.
pub fn moved(dc: &Dc, x: f32, y: f32, edge: &ID2D1Brush, fill: &ID2D1Brush, draw: impl FnOnce()) {
    let shift = |b: &ID2D1Brush| unsafe {
        let mut t = Matrix3x2::default();
        b.GetTransform(&mut t);
        b.SetTransform(&(t * Matrix3x2::translation(-x, -y)));
        t
    };
    // a brush given twice, as edge and fill, moves once
    let (was, was_fill) = (shift(edge), (edge != fill).then(|| shift(fill)));
    turned(dc, Matrix3x2::translation(x, y), draw);
    unsafe {
        edge.SetTransform(&was);
        if let Some(t) = was_fill {
            fill.SetTransform(&t);
        }
    }
}

/// The status bar's buttons, left to right.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TrayAction {
    Hidden,
    Network,
    Bluetooth,
    Volume,
    Keyboard,
    Lang,
    Clock,
}

pub struct Tray {
    look: Look,
    skin: skin::Skin,
    actions: Vec<TrayAction>,
    /// Where each button starts and ends along the bar, in `actions` order: the icons, then the layout and the clock.
    spans: Vec<(f32, f32)>,
    /// Where the line between the buttons and the clock is, along the bar.
    rule: f32,
    pub hover: Option<usize>,
    /// The button held down, drawn pressed until the button comes up.
    pub pressed: Option<usize>,
    glyphs: Vec<ID2D1SvgDocument>,
    lang: Option<Text>,
    time: Text,
    date: Text,
    /// The dock plate's edge and fill: made with it, not per paint.
    edge: ID2D1Brush,
    fill: ID2D1Brush,
    pub w: f32,
    pub h: f32,
}

/// The rows of the time and of the date under it.
fn clock_rows(l: Look, d: &theme::StatusDims) -> (f32, f32) {
    let z = |v: f32| l.px(v) * l.size;
    (z(d.time * d.row) * l.font, z(d.date * d.row) * l.font)
}

impl Tray {
    /// Network, Bluetooth and sound draw dim while off; the sound is crossed out when muted. Down a side of the screen
    /// it is a column with the date under the time; a compact one shows the status icons and the clock only.
    pub fn new(gpu: &Gpu, look: Look, screen: RECT, st: Status, lang: &str, time: &str, date: &str) -> Result<Self> {
        let (lang_text, time_text, date_text) = (lang, time, date);
        let k = crate::glass::bare_on(skin::Skin::of(if look.second { Element::SecondBar } else { Element::StatusBar }), screen);
        let d = k.look.status();
        let z = |v: f32| look.px(v) * look.size;
        let s = z(d.glyph);
        let (on, off) = (skin::Skin::svg(k.text()), skin::Skin::svg(k.dim()));
        let sound = format!("{}{}", icons::SPEAKER, if st.mute { icons::MUTED } else { icons::WAVES });
        let mut buttons = Vec::new();
        if !look.compact {
            buttons.push((icons::HIDDEN.to_string(), true, TrayAction::Hidden));
        }
        buttons.extend([(icons::NETWORK.to_string(), st.net, TrayAction::Network), (icons::BLUETOOTH.to_string(), st.bt, TrayAction::Bluetooth), (sound, !st.mute, TrayAction::Volume)]);
        if !look.compact && config::bar_opt("keyboard") != 0 {
            buttons.push((icons::KEYBOARD.to_string(), true, TrayAction::Keyboard));
        }
        let glyphs = buttons.iter().map(|(p, lit, _)| gpu.svg(&icons::line_art(p, if *lit { &on } else { &off }, d.glyph_line), s)).collect::<Result<Vec<_>>>()?;
        let mut actions: Vec<TrayAction> = buttons.into_iter().map(|b| b.2).collect();
        let (f, size) = (look.font, look.size);
        let lang = (!look.compact).then(|| k.head(gpu, lang, d.lang * size * f, look.scale)).transpose()?;
        let vertical = vertical(look.bar_side);
        // down a side the column is one icon wide: the date drops its year, and what is still too wide is set smaller,
        // a gap clear of the cell's edge
        let gap = z(d.gap);
        let room = look.icon - gap * 2.0;
        let fit = |s: &str, px: f32, track: f32, heavy: bool| -> Result<Text> {
            let t = k.figures(gpu, s, px, look.scale, track, heavy)?;
            if !vertical || t.w <= room { Ok(t) } else { k.figures(gpu, s, px * room / t.w, look.scale, track, heavy) }
        };
        let time = fit(time, d.time * size * f, d.time_track, true)?;
        let date = fit(if vertical { date.rsplit_once(['/', '.', '-']).map_or(date, |d| d.0) } else { date }, d.date * size * f, d.date_track, false)?;
        // across the bar, the time over the date keeps within its height: large text is set smaller there
        let tall = time.h + date.h;
        if !vertical && tall > look.bar_h() + 1.0 {
            return Self::new(gpu, Look { font: f * look.bar_h() / tall, ..look }, screen, st, lang_text, time_text, date_text);
        }
        let lang_len = lang.as_ref().map_or(0.0, |t| if vertical { t.h } else { t.w } + z(d.lang_room));
        let clock_len = if vertical { time.h + date.h + z(d.clock_end) } else { z(d.clock_room) + time.w.max(date.w) };
        let mut at = look.pad + z(d.lead);
        let mut spans: Vec<(f32, f32)> = glyphs.iter().map(|_| ((at, at + look.icon), at += look.icon + gap).0).collect();
        if lang.is_some() {
            spans.push((at, at + lang_len));
            at += lang_len + gap;
            actions.push(TrayAction::Lang);
        }
        let rule = at + z(d.rule_gap);
        at += z(d.rule_after);
        spans.push((at, at + clock_len));
        actions.push(TrayAction::Clock);
        let (long, thick) = (at + clock_len + look.pad + if vertical { 0.0 } else { (look.icon - s) / 2.0 }, look.bar_h());
        let (w, h) = if vertical { (thick, long) } else { (long, thick) };
        let (fill, edge) = k.plate_brushes(gpu, rect(0.0, 0.0, w, h), vertical, k.bar_alpha())?;
        Ok(Self { look, skin: k, actions, spans, rule, hover: None, pressed: None, glyphs, lang, time, date, edge, fill, w, h })
    }

    fn vertical(&self) -> bool {
        vertical(self.look.bar_side)
    }

    /// Button `i`'s cell.
    fn cell(&self, i: usize) -> D2D_RECT_F {
        let ((a, b), l) = (self.spans[i], self.look);
        if self.vertical() { rect(l.pad, a, l.icon, b - a) } else { rect(a, l.pad, b - a, l.icon) }
    }

    /// The button under a point of the status bar window.
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        let (along, across) = if self.vertical() { (y, x) } else { (x, y) };
        let top = self.look.pad;
        (across >= top && across < top + self.look.icon).then(|| self.spans.iter().position(|&(l, r)| along >= l && along < r)).flatten()
    }

    /// The middle of button `slot`, along the bar.
    pub fn center(&self, slot: usize) -> f32 {
        self.spans.get(slot).map_or(if self.vertical() { self.h } else { self.w } / 2.0, |&(l, r)| (l + r) / 2.0)
    }

    pub fn action(&self, slot: usize) -> TrayAction {
        self.actions[slot]
    }

    /// The button at `slot` opens a panel beside the bar.
    pub fn opens_panel(&self, slot: usize) -> bool {
        matches!(self.actions.get(slot), Some(TrayAction::Network | TrayAction::Bluetooth | TrayAction::Volume | TrayAction::Lang | TrayAction::Clock))
    }

    pub fn slot(&self, action: TrayAction) -> usize {
        self.actions.iter().position(|&a| a == action).unwrap_or(0)
    }

    /// Runs `draw` for button `i`, a little smaller while it is held down, as the dock's tiles.
    fn pressing(&self, dc: &Dc, i: usize, draw: impl FnOnce()) {
        if self.pressed != Some(i) || i >= self.spans.len() {
            return draw();
        }
        let (c, k) = (self.cell(i), crate::dock::held());
        turned(dc, Matrix3x2::scale_around(k, k, v((c.left + c.right) / 2.0, (c.top + c.bottom) / 2.0)), draw);
    }

    /// `at`: where the window stands on the screens, for the glass under it.
    pub fn paint(&self, gpu: &Gpu, dc: &Dc, at: (f32, f32)) -> Result<()> {
        let (l, k) = (self.look, &self.skin);
        let d = k.look.status();
        let all = rect(0.0, 0.0, self.w, self.h);
        if matches!(l.skin, Skin::Plate | Skin::Strip)
            && let Some((wall, tint)) = crate::glass::brushes(gpu, k, all, &Matrix3x2::identity(), at)?
        {
            k.base(gpu, dc, all, l.scale, l.skin, &wall, &wall)?;
            k.base(gpu, dc, all, l.scale, l.skin, &tint, &tint)?;
        }
        k.base(gpu, dc, all, l.scale, l.skin, &self.edge, &self.fill)?;
        let tiles = l.skin == Skin::Tiles;
        if tiles {
            let rim = k.brush(gpu, k.accent(), d.rim_alpha)?;
            for i in 0..self.spans.len() {
                k.shape(gpu, dc, self.cell(i), Cut::Tile, l.scale, &rim, &self.fill)?;
            }
        } else if l.skin == Skin::Plate && k.family() == Family::NeonStreet {
            // the dock's unlit tubes, one around each button
            let fill = if k.look.light { k.brush(gpu, k.surface(), winrust_common::theme::PLATE)? } else { k.brush(gpu, 0, d.tube_fill)? };
            let tube = k.brush(gpu, k.accent2(), l.dims.rest_alpha)?;
            for i in 0..self.spans.len() {
                let c = self.cell(i);
                let r = k.corner(Cut::Tile, c.bottom - c.top, l.scale);
                skin::round(gpu, dc, c, r, &fill, &fill)?;
                skin::stroke_round(gpu, dc, c, r, &tube, l.px(l.dims.tube_w))?;
            }
        }
        let (ink, dim, line)
 = (k.brush(gpu, k.text(), 1.0)?, k.brush(gpu, k.dim(), 1.0)?, k.brush(gpu, k.text(), d.rule_alpha)?);
        let z = |v: f32| l.px(v) * l.size;
        let (s, mid) = (z(d.glyph), l.bar_h() / 2.0);
        if let Some(i) = self.pressed.or(self.hover) {
            let held = self.pressed == Some(i);
            let (edge, fill) = (k.brush(gpu, k.accent(), 1.0)?, k.brush(gpu, k.tint(if held { d.held_tint } else { d.hot_tint }), d.hot_alpha)?);
            let mut drawn = Ok(());
            self.pressing(dc, i, || drawn = k.shape(gpu, dc, self.cell(i), Cut::Tile, l.scale, &edge, &fill));
            drawn?;
        }
        for (i, doc) in self.glyphs.iter().enumerate() {
            let c = self.cell(i);
            self.pressing(dc, i, || draw_svg(dc, doc, (c.left + c.right - s) / 2.0, (c.top + c.bottom - s) / 2.0));
        }
        let mut k_at = self.glyphs.len();
        if let Some(t) = &self.lang {
            let c = self.cell(k_at);
            let x = if self.vertical() { (c.left + c.right - t.w) / 2.0 } else { c.left + z(d.lead) };
            self.pressing(dc, k_at, || t.draw(dc, x, (c.top + c.bottom - t.h) / 2.0, &ink));
            k_at += 1;
        }
        if !tiles {
            let hair = l.px(k.look.get(Tok::Hair)).max(1.0);
            let r = if self.vertical() { rect(mid - z(d.rule_half), self.rule, z(2.0 * d.rule_half), hair) } else { rect(self.rule, mid - z(d.rule_half), hair, z(2.0 * d.rule_half)) };
            unsafe { dc.FillRectangle(&r, &line) };
        }
        let c = self.cell(k_at);
        let (th, dh) = clock_rows(l, &d);
        let top = (c.top + c.bottom - th - dh) / 2.0;
        let (tx, dx) = if self.vertical() {
            ((c.left + c.right - self.time.w) / 2.0, (c.left + c.right - self.date.w) / 2.0)
        } else {
            // as far from the end as the first glyph's ink is from the start: centred in its cell, inside its own box
            let right = self.w - l.pad - z(d.lead) - (l.icon - z(d.glyph)) / 2.0 - z(d.gap);
            (right - self.time.w, right - self.date.w)
        };
        self.pressing(dc, k_at, || {
            self.time.draw(dc, tx, top + (th - self.time.h) / 2.0, &ink);
            self.date.draw(dc, dx, top + th + (dh - self.date.h) / 2.0, &dim);
        });
        // a bar away from the main screen says so with a small mark at its start
        if l.second {
            let (a, b) = (l.pad + z(2.0), z(d.second));

            let r = if self.vertical() { rect(mid - b / 2.0, a, b, z(2.0)) } else { rect(a, mid - b / 2.0, z(2.0), b) };
            k.pointer(gpu, dc, r)?;
        }
        Ok(())
    }
}

/// Where the dock and the status bar sit along the bottom of a screen.
#[derive(Clone, Copy, Debug)]
pub struct Places {
    /// 0 centred, 1 left, 2 right.
    pub dock: u8,
    pub tray_left: bool,
    /// On one side, the dock takes the corner and the status bar comes after it.
    pub dock_out: bool,
}

impl Places {
    pub fn read() -> Self {
        let t = theme::of(Element::Dock);
        Self { dock: t.get(Tok::DockPlace) as u8, tray_left: t.get(Tok::BarPlace) == 1.0, dock_out: t.get(Tok::BarsOrder) == 1.0 }
    }


    /// Start alone in the left corner and the rest centred, which needs that corner free.
    pub fn split(&self) -> bool {
        self.dock == 0 && !self.tray_left && winrust_common::style::start_left() && !vertical(winrust_common::theme::layout().bar)
    }

    /// The left edges of the dock, `dw` wide and `de` in from the screen's side, and of the status bar, `tw` wide and
    /// `te` in, on a screen from `l` to `r`. Two bars on one side sit `gap` apart, the outer one at its own distance; a
    /// centred dock gives way to the status bar.
    pub fn xs(&self, l: i32, r: i32, (de, te): (i32, i32), gap: i32, dw: i32, tw: i32) -> (i32, i32) {
        let tray_side = if self.tray_left { 1 } else { 2 };
        if self.dock == tray_side {
            let (first, second, edge) = if self.dock_out { (dw, tw, de) } else { (tw, dw, te) };
            let (outer, inner) = if self.tray_left { (l + edge, l + edge + first + gap) } else { (r - edge - first, r - edge - first - gap - second) };
            return if self.dock_out { (outer, inner) } else { (inner, outer) };
        }
        let tx = if self.tray_left { l + te } else { r - te - tw };
        let dx = match self.dock {
            1 => l + de,
            2 => r - de - dw,
            _ if self.tray_left => ((l + r - dw) / 2).max(tx + tw + gap),
            _ => ((l + r - dw) / 2).min(tx - gap - dw),
        };
        (dx, tx)
    }
}

/// Whether a screen gets a dock and a status bar: the main one both; the others a status bar unless the layout turns it
/// off, and a dock when it asks for one on every screen.
pub fn bars_on(primary: bool, layout: &Layout) -> (bool, bool) {
    (primary || layout.dock_every_screen, primary || layout.second_bar != SecondBar::Off)
}

/// The bars run down the screen on its left or right edge.
pub fn vertical(side: Side) -> bool {
    matches!(side, Side::Left | Side::Right)
}

/// The length of a window `w` x `h` along the edge `side`.
pub fn along(side: Side, w: i32, h: i32) -> i32 {
    if vertical(side) { h } else { w }
}

/// Where `r` starts and ends along the edge `side`.
pub fn ends(side: Side, r: RECT) -> (i32, i32) {
    if vertical(side) { (r.top, r.bottom) } else { (r.left, r.right) }
}

/// The top left of a bar `w` x `h` that starts `at` along the edge `side` of `screen`, `lift` away from that edge.
pub fn bar_at(side: Side, screen: RECT, at: i32, lift: i32, w: i32, h: i32) -> (i32, i32) {
    match side {
        Side::Bottom => (at, screen.bottom - lift - h),
        Side::Top => (at, screen.top + lift),
        Side::Left => (screen.left + lift, at),
        Side::Right => (screen.right - lift - w, at),
    }
}

/// One pixel from a bar toward its edge of the screen.
pub fn toward(side: Side) -> (f32, f32) {
    match side {
        Side::Bottom => (0.0, 1.0),
        Side::Top => (0.0, -1.0),
        Side::Left => (-1.0, 0.0),
        Side::Right => (1.0, 0.0),
    }
}

/// The strip `depth` deep against the edge `side` of `screen`, as long as the bar's window `r` along it: a bar's line,
/// whatever the height of a horizontal bar's window. A shown vertical bar whose window stands out further (its labels)
/// reaches the window's far side, so a popup never opens under it.
pub fn band(side: Side, s: RECT, depth: i32, r: RECT) -> RECT {
    let out = depth > 0;
    match side {
        Side::Bottom => RECT { left: r.left, right: r.right, top: s.bottom - depth, bottom: s.bottom },
        Side::Top => RECT { left: r.left, right: r.right, top: s.top, bottom: s.top + depth },
        Side::Left => RECT { top: r.top, bottom: r.bottom, left: s.left, right: if out { (s.left + depth).max(r.right) } else { s.left } },
        Side::Right => RECT { top: r.top, bottom: r.bottom, left: if out { (s.right - depth).min(r.left) } else { s.right }, right: s.right },
    }
}

/// The pointer at (`x`, `y`) rests against the edge `side` of `screen`.
pub fn at_edge(side: Side, s: RECT, x: i32, y: i32) -> bool {
    edge_gap(side, s, x, y) == Some(0)
}

/// How many pixels the pointer still has to go to the edge of `at_edge`; `None` on another screen.
pub fn edge_gap(side: Side, s: RECT, x: i32, y: i32) -> Option<i32> {
    let gap = match side {
        Side::Bottom => s.bottom - 2 - y,
        Side::Top => y - s.top - 1,
        Side::Left => x - s.left - 1,
        Side::Right => s.right - 2 - x,
    };
    crate::apps::holds(&s, x, y).then_some(gap.max(0))
}

/// The pointer keeps the `bars` of `screen`: it is on one, between two of them or them and their edge, or within `margin`.
pub fn near_bars(side: Side, screen: RECT, bars: impl Iterator<Item = RECT>, margin: i32, x: i32, y: i32) -> bool {
    let all = bars.reduce(|a, b| RECT { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) });
    let Some(r) = all.filter(|_| crate::apps::holds(&screen, x, y)) else { return false };
    let (across, along) = if vertical(side) { (y >= r.top - margin && y < r.bottom + margin, x) } else { (x >= r.left - margin && x < r.right + margin, y) };
    across && match side {
        Side::Bottom => along >= r.top - margin,
        Side::Top => along < r.bottom + margin,
        Side::Left => along < r.right + margin,
        Side::Right => along >= r.left - margin,
    }
}

/// Where along a bar a popup sits: centred on a point, or flush with the bar's start or end.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum At {
    Center(i32),
    Start,
    End,
}

/// A popup against a bar, in screen pixels: on the screen's side of `bar`, `gap` away from it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Anchor {
    pub side: Side,
    pub bar: RECT,
    pub screen: RECT,
    pub gap: i32,
    pub at: At,
}

impl Anchor {
    /// Above a point, as a menu at the pointer.
    pub fn point(x: i32, y: i32, screen: RECT) -> Self {
        Self { side: Side::Bottom, bar: RECT { left: x, top: y, right: x, bottom: y }, screen, gap: 0, at: At::Center(x) }
    }

    /// The top left of a popup `w` x `h`, at least `margin` inside the screen.
    pub fn place(&self, w: i32, h: i32, margin: i32) -> (i32, i32) {
        let (s, b) = (self.screen, self.bar);
        let ((lo, hi), (b0, b1), len) = (ends(self.side, s), ends(self.side, b), along(self.side, w, h));
        let a = match self.at {
            At::Center(c) => c - len / 2,
            At::Start => b0,
            At::End => b1 - len,
        };
        let a = a.clamp(lo + margin, (hi - margin - len).max(lo + margin));
        match self.side {
            Side::Bottom => (a, (b.top - self.gap - h).max(s.top + margin)),
            Side::Top => (a, (b.bottom + self.gap).min(s.bottom - margin - h)),
            Side::Left => ((b.right + self.gap).min(s.right - margin - w), a),
            Side::Right => ((b.left - self.gap - w).max(s.left + margin), a),
        }
    }

    /// Where the menu standing at `old` goes when rows make it `w` x `h`, those it had staying where they are: the new
    /// ones above them, or under them (false) where the screen leaves no room above.
    pub fn grown(old: RECT, (w, h): (i32, i32), screen: RECT, margin: i32) -> ((i32, i32), bool) {
        let x = old.left.min(screen.right - margin - w).max(screen.left + margin);
        let (up, top) = (old.bottom - h, screen.top + margin);
        let above = up >= top || old.top + h > screen.bottom - margin;
        ((x, if above { up.max(top) } else { old.top }), above)
    }

    /// The point along the bar the popup belongs to.
    fn aim(&self) -> i32 {
        let (b0, b1) = ends(self.side, self.bar);
        match self.at {
            At::Center(c) => c,
            At::Start => b0,
            At::End => b1,
        }
    }

    /// How a popup placed at (`x`, `y`), `w` x `h`, unfolds: from its edge on the bar's side, or nearest the pointer
    /// that opened it, out of the point nearest what did.
    pub fn unfold(&self, (x, y): (i32, i32), (w, h): (i32, i32)) -> Unfold {
        let b = self.bar;
        let side = if (b.left, b.top) == (b.right, b.bottom) {
            let far = [(Side::Bottom, y + h - b.top), (Side::Top, b.top - y), (Side::Left, b.left - x), (Side::Right, x + w - b.left)];
            far.into_iter().min_by_key(|f| f.1.abs()).map_or(self.side, |f| f.0)
        } else {
            self.side
        };
        let along = if vertical(side) == vertical(self.side) { self.aim() } else { b.top };
        let from = if vertical(side) { (along - y).clamp(0, h) } else { (along - x).clamp(0, w) } as f32;
        match side {
            Side::Bottom => Unfold::Up { from },
            Side::Top => Unfold::Down { from },
            Side::Left => Unfold::Right { from },
            Side::Right => Unfold::Left { from },
        }
    }

    /// Where the popup's mark goes: its edge that faces the bar, and the place along that edge.
    pub fn pointer(&self, x: i32, y: i32) -> (Side, f32) {
        (self.side, (self.aim() - if vertical(self.side) { y } else { x }) as f32)
    }
}

/// The mark of a popup `w` x `h` on its edge `side`, `len` long and `th` thick, centred `at` along that edge and kept
/// off its corners.
pub fn pointer_rect((side, at): (Side, f32), w: f32, h: f32, len: f32, th: f32) -> D2D_RECT_F {
    let room = if vertical(side) { h } else { w };
    let a = at.clamp(len, (room - len).max(len)) - len / 2.0;
    match side {
        Side::Bottom => rect(a, h - th, len, th),
        Side::Top => rect(a, 0.0, len, th),
        Side::Left => rect(0.0, a, th, len),
        Side::Right => rect(w - th, a, th, len),
    }
}

/// A right-click menu: a title in the accent, then one row per choice; `warn` rows are for what cannot be undone.
pub struct Menu {
    look: Look,
    d: theme::MenuDims,
    pub skin: skin::Skin,
    title: Text,
    rows: Vec<(Text, bool)>,
    /// Rows shown greyed, which take no click: an action that cannot be done, its reason in the label.
    pub off: Vec<bool>,
    pub hover: Option<usize>,
    pub w: f32,
    pub h: f32,
    /// Where its window stands on the screens, for the glass under it.
    pub at: (f32, f32),
}

impl Menu {
    pub fn new(gpu: &Gpu, look: Look, title: &str, rows: &[(&str, bool)]) -> Result<Self> {
        let (l, k) = (look, skin::Skin::of(Element::Menus));
        let d = k.look.menu();
        // a long window title ends in an ellipsis rather than stretch the menu across the screen
        let most = l.px(d.width_max - d.text_x * 2.0);
        let fit = |mut t: Text| t.fit(gpu, most, 1).map(|_| t);
        let title = fit(k.head(gpu, title, d.title, l.scale)?)?;
        let rows = rows.iter().map(|&(s, warn)| Ok((fit(k.body(gpu, s, d.row, l.scale)?)?, warn))).collect::<Result<Vec<_>>>()?;
        let inner = rows.iter().map(|r| r.0.w).fold(title.w, f32::max) + l.px(d.room);
        let mut m = Self { look, d, skin: k, title, rows, off: Vec::new(), hover: None, w: (inner + l.px(2.0 * d.inset)).max(l.px(d.width_min)), h: 0.0, at: (0.0, 0.0) };
        m.h = m.top() + m.rows.len() as f32 * (m.row_h() + l.px(d.row_gap)) - l.px(d.row_gap) + l.px(d.inset);
        Ok(m)
    }

    /// How many rows of its kind a menu `h` tall holds.
    pub fn holds(&self, h: f32) -> usize {
        let gap = self.look.px(self.d.row_gap);
        ((h - self.top() - self.look.px(self.d.inset) + gap) / (self.row_h() + gap)).max(0.0) as usize
    }

    fn row_h(&self) -> f32 {
        self.rows.first().map_or(0.0, |r| r.0.h) + self.look.px(self.d.row_pad)
    }

    fn top(&self) -> f32 {
        self.look.px(self.d.title_y + self.d.title_gap) + self.title.h
    }

    fn row(&self, i: usize) -> D2D_RECT_F {
        let (l, d) = (self.look, self.d);
        rect(l.px(d.inset), self.top() + i as f32 * (self.row_h() + l.px(d.row_gap)), self.w - l.px(2.0 * d.inset), self.row_h())
    }

    /// The title and each row, with its place in the order they come in as the menu opens.
    pub fn rows(&self) -> Vec<(usize, D2D_RECT_F)> {
        let (l, d) = (self.look, self.d);
        let title = (0, rect(l.px(d.inset), l.px(d.title_y), self.w - l.px(2.0 * d.inset), self.title.h));
        std::iter::once(title).chain((0..self.rows.len()).map(|i| (i + 1, self.row(i)))).collect()
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        let (l, d) = (self.look, self.d);
        if x < l.px(d.inset) || x >= self.w - l.px(d.inset) || y < self.top() {
            return None;
        }
        let i = ((y - self.top()) / (self.row_h() + l.px(d.row_gap))) as usize;
        (i < self.rows.len() && !self.off.get(i).is_some_and(|&o| o)).then_some(i)
    }

    pub fn paint(&self, gpu: &Gpu, dc: &Dc) -> Result<()> {
        let (l, k) = (self.look, &self.skin);
        k.glass_frame(gpu, dc, rect(0.0, 0.0, self.w, self.h), l.scale, self.at)?;
        let d = self.d;
        self.title.draw(dc, l.px(d.text_x), l.px(d.title_y), &k.brush(gpu, k.ink(), 1.0)?);
        let (ink, warn, dim) = (k.brush(gpu, k.text(), 1.0)?, k.brush(gpu, winrust_common::style::mix(k.danger(), k.text(), d.warn_mix), 1.0)?, k.brush(gpu, k.dim(), 1.0)?);
        for (i, (t, w)) in self.rows.iter().enumerate() {
            let ink = if self.off.get(i).is_some_and(|&o| o) { &dim } else { &ink };
            let r = self.row(i);
            if self.hover == Some(i) {
                k.chosen(gpu, dc, r, l.scale)?;
            }
            t.draw(dc, l.px(d.text_x), r.top + (r.bottom - r.top - t.h) / 2.0, if *w { &warn } else { ink });
        }
        Ok(())
    }
}

/// The volume level shown beside the sound button for the volume keys and the wheel, in place of Windows' flyout; or
/// one line of news beside another button (a USB drive ejected, a notification).
/// What stands left of a note: a check mark, a warning sign, or an app's icon, `start::ICON_PX` square (a bell
/// without one).
pub enum Sign<'a> {
    Done,
    Warn,
    App(Option<&'a [u8]>),
}

enum Mark {
    Svg(ID2D1SvgDocument),
    Picture(ID2D1Bitmap1),
}

pub struct Osd {
    look: Look,
    d: theme::NoteDims,
    pub skin: skin::Skin,
    mark: Mark,
    number: Text,
    level: u32,
    mute: bool,
    /// A notification's app, above its text.
    app: Option<Text>,
    note: Option<Text>,
    /// The edge that faces the bar and where along it the small mark points: the button it belongs to.
    pub point: (Side, f32),
    pub w: f32,
    pub h: f32,
    /// Where its window stands on the screens, for the glass under it.
    pub at: (f32, f32),
}

impl Osd {
    pub fn new(gpu: &Gpu, look: Look, level: u32, mute: bool) -> Result<Self> {
        let (l, k) = (look, skin::Skin::of(Element::Osd));
        let d = k.look.note();
        let paths = format!("{}{}", icons::SPEAKER, if mute { icons::MUTED } else { icons::WAVES });
        let glyph = gpu.svg(&icons::line_art(&paths, &skin::Skin::svg(if mute { k.dim() } else { k.text() }), d.glyph_line), l.px(d.glyph))?;
        let number = k.figures(gpu, &level.to_string(), d.number, l.scale, 0.0, false)?;
        Ok(Self { look, d, skin: k, mark: Mark::Svg(glyph), number, level, mute, app: None, note: None, point: (Side::Bottom, l.px(d.width / 2.0)), w: l.px(d.width), h: l.px(d.height), at: (0.0, 0.0) })
    }

    /// A line of news: an ejected drive, or a notification with its app's name above its text, two lines at most.
    pub fn note(gpu: &Gpu, look: Look, sign: Sign, app: &str, text: &str) -> Result<Self> {
        let (l, k) = (look, skin::Skin::of(Element::Toasts));
        let d = k.look.note();
        let svg = |path: &str, colour: u32| gpu.svg(&icons::line_art(path, &skin::Skin::svg(colour), d.glyph_line), l.px(d.glyph)).map(Mark::Svg);
        let px = crate::start::ICON_PX as u32;
        let mark = match sign {
            Sign::Done => svg(r#"<path d="M5 12.5l4.5 4.5L19 7.5"/>"#, k.text())?,
            Sign::Warn => svg(r#"<path d="M12 5v9M12 18v1"/>"#, k.accent())?,
            Sign::App(Some(p)) => Mark::Picture(gpu.bitmap(px, px, p)?),
            Sign::App(None) => svg(icons::BELL, k.dim())?,
        };
        let mut app = (!app.is_empty()).then(|| k.head(gpu, app, d.app, l.scale)).transpose()?;
        let mut note = k.body(gpu, text, d.text, l.scale)?;
        note.fit(gpu, l.px(d.text_w), 2)?;
        if let Some(a) = app.as_mut() {
            a.fit(gpu, l.px(d.text_w), 1)?;
        }
        let head = app.as_ref().map_or(0.0, |a| a.h + l.px(d.head_gap));
        let w = l.px(d.lead + d.glyph + d.glyph_gap + d.end) + note.w.max(app.as_ref().map_or(0.0, |a| a.w));
        let h = (head + note.h + l.px(2.0 * d.pad)).max(l.px(d.height));
        let number = k.figures(gpu, "", d.number, l.scale, 0.0, false)?;
        Ok(Self { look, d, skin: k, mark, number, level: 0, mute: false, app, note: Some(note), point: (Side::Bottom, w / 2.0), w, h, at: (0.0, 0.0) })
    }

    pub fn paint(&self, gpu: &Gpu, dc: &Dc) -> Result<()> {
        let (l, k, d) = (self.look, &self.skin, self.d);
        let mid = self.h / 2.0;
        k.glass_frame(gpu, dc, rect(0.0, 0.0, self.w, self.h), l.scale, self.at)?;
        let (lead, g) = (l.px(d.lead), l.px(d.glyph));
        match &self.mark {
            Mark::Svg(doc) => draw_svg(dc, doc, lead, mid - g / 2.0),
            Mark::Picture(b) => unsafe { dc.DrawBitmap(b, Some(&rect(lead, mid - g / 2.0, g, g)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) },
        }
        k.pointer(gpu, dc, pointer_rect(self.point, self.w, self.h, l.px(d.pointer), l.px(2.0)))?;
        let x0 = l.px(d.lead + d.glyph + d.glyph_gap);
        if let Some(t) = &self.note {
            let head = self.app.as_ref().map_or(0.0, |a| a.h + l.px(d.head_gap));
            let top = mid - (head + t.h) / 2.0;
            if let Some(a) = &self.app {
                a.draw(dc, x0, top, &k.brush(gpu, k.dim(), 1.0)?);
            }
            t.draw(dc, x0, top + head, &k.brush(gpu, k.text(), 1.0)?);
            return Ok(());
        }
        let lit = k.brush(gpu, if self.mute { k.dim() } else { k.accent() }, 1.0)?;
        let (rest, ink) = (k.brush(gpu, k.text(), d.rest_alpha)?, k.brush(gpu, if self.mute { k.dim() } else { k.text() }, 1.0)?);
        // the gauge ends as far from the number as it starts from the speaker
        let x1 = self.w - l.px(d.end + d.glyph_gap) - self.number.w;
        let on = self.level as f32 / crate::status::FULL as f32;
        match k.family() {
            // a smooth rounded track: the round families
            Family::NeonStreet | Family::Holo => {
                let t = l.px(d.track);
                let track = rect(x0, mid - t / 2.0, x1 - x0, t);
                k.shape(gpu, dc, track, Cut::Control, l.scale, &rest, &rest)?;
                if on > 0.0 {
                    k.shape(gpu, dc, rect(x0, mid - t / 2.0, ((x1 - x0) * on).max(t), t), Cut::Control, l.scale, &lit, &lit)?;
                }
            }
            // segments, a mono's thinner and closer
            _ => {
                let [seg, pitch, tall] = d.seg.map(|v| l.px(v));
                let mut x = x0;
                while x + seg <= x1 {
                    let lit_here = (x + seg / 2.0 - x0) / (x1 - x0) < on;
                    unsafe { dc.FillRectangle(&rect(x, mid - tall / 2.0, seg, tall), if lit_here { &lit } else { &rest }) };
                    x += pitch;
                }
            }
        }
        self.number.draw(dc, self.w - l.px(d.end) - self.number.w,
 mid - self.number.h / 2.0, &ink);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_popup_band_clears_a_vertical_dock_wider_than_its_bar() {
        let s = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let dock = RECT { left: 10, top: 300, right: 130, bottom: 800 };
        assert_eq!(band(Side::Left, s, 70, dock).right, 130);
        assert_eq!(band(Side::Right, s, 70, RECT { left: 1790, right: 1910, ..dock }).left, 1790);
        assert_eq!(band(Side::Left, s, 0, dock).right, 0);
        assert_eq!(band(Side::Bottom, s, 70, RECT { left: 600, top: 900, right: 1300, bottom: 1070 }).top, 1010);
    }

    #[test]
    fn a_growing_menu_keeps_its_rows_in_place() {
        let s = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let at = |left, top| RECT { left, top, right: left + 200, bottom: top + 180 };
        assert_eq!(Anchor::grown(at(600, 700), (240, 400), s, 8), ((600, 480), true));
        assert_eq!(Anchor::grown(at(600, 20), (240, 400), s, 8), ((600, 20), false), "no room above");
        assert_eq!(Anchor::grown(at(1712, 700), (240, 400), s, 8).0, (1672, 480), "kept inside the screen");
        assert_eq!(Anchor::grown(at(600, 700), (240, 1064), s, 8), ((600, 8), true), "as tall as the screen");
    }

    #[test]
    fn a_bar_is_as_far_from_the_bottom_as_from_the_side() {
        for lift in [0, 5, 10, 26, 52] {
            for (dock, tray_left) in [(2, false), (1, true), (0, false), (0, true)] {
                let (dx, tx) = Places { dock, tray_left, dock_out: true }.xs(-1280, 1280, (lift, lift), 8, 500, 260);
                let from_side = if tray_left { dx.min(tx) + 1280 } else { 1280 - (dx + 500).max(tx + 260) };
                assert_eq!(from_side, lift, "{lift} {dock} {tray_left}");
            }
        }
    }

    #[test]
    fn bars_never_overlap() {
        for dock in 0..3 {
            for tray_left in [false, true] {
                for dock_out in [false, true] {
                    for dw in [300, 900, 1400] {
                        let (dx, tx) = Places { dock, tray_left, dock_out }.xs(0, 1920, (20, 0), 8, dw, 260);
                        assert!(dx + dw + 8 <= tx || tx + 260 + 8 <= dx, "{dock} {tray_left} {dock_out} {dw}: {dx} {tx}");
                        assert!(tx >= 0 && tx + 260 <= 1920);
                    }
                }
            }
        }
    }

    #[test]
    fn a_bar_sits_against_its_edge_on_every_side() {
        let s = RECT { left: 100, top: 50, right: 2020, bottom: 1130 };
        assert_eq!(bar_at(Side::Bottom, s, 300, 10, 500, 54), (300, 1130 - 10 - 54));
        assert_eq!(bar_at(Side::Top, s, 300, 10, 500, 54), (300, 60));
        assert_eq!(bar_at(Side::Left, s, 300, 10, 54, 500), (110, 300));
        assert_eq!(bar_at(Side::Right, s, 300, 10, 54, 500), (2020 - 10 - 54, 300));
        assert_eq!((ends(Side::Left, s), ends(Side::Top, s), along(Side::Right, 54, 500), along(Side::Top, 500, 54)), ((50, 1130), (100, 2020), 500, 500));
        for side in [Side::Bottom, Side::Top, Side::Left, Side::Right] {
            // a status bar alone on its edge, 20 in from the end: as far from the end as from the edge
            let p = Places { dock: 0, tray_left: false, dock_out: true };
            let (lo, hi) = ends(side, s);
            let (w, h) = if vertical(side) { (54, 300) } else { (300, 54) };
            let (x, y) = bar_at(side, s, p.xs(lo, hi, (20, 20), 8, 0, along(side, w, h)).1, 20, w, h);
            let gaps = [x - s.left, s.right - x - w, y - s.top, s.bottom - y - h];
            assert_eq!(gaps.iter().filter(|&&g| g == 20).count(), 2, "{side:?} {gaps:?}");
            let r = RECT { left: x, top: y, right: x + w, bottom: y + h };
            let (dx, dy) = toward(side);
            let edge = (x + w / 2 + dx as i32 * 500, y + h / 2 + dy as i32 * 500);
            let edge = (edge.0.clamp(s.left, s.right - 1), edge.1.clamp(s.top, s.bottom - 1));
            assert!(edge_gap(side, s, (s.left + s.right) / 2, (s.top + s.bottom) / 2).is_some_and(|g| g > 0) && edge_gap(side, s, s.right + 1, s.top).is_none());
            assert!(at_edge(side, s, edge.0, edge.1) && near_bars(side, s, [r].into_iter(), 0, edge.0, edge.1), "{side:?}");
            assert!(!at_edge(side, s, (s.left + s.right) / 2, (s.top + s.bottom) / 2) && !near_bars(side, s, [r].into_iter(), 0, x - dx as i32 * 300 - 300 * dy.abs() as i32, y - dy as i32 * 300), "{side:?}");
        }
    }

    #[test]
    fn the_pointer_keeps_the_bars_from_around_and_between_them() {
        let s = RECT { left: 1920, top: 0, right: 4480, bottom: 1440 };
        for (side, scale) in [Side::Bottom, Side::Top, Side::Left, Side::Right].into_iter().flat_map(|side| [(side, 1.0), (side, 1.5)]) {
            let margin = theme::px(theme::of(Element::Dock).dock().near, scale) as i32;
            let (lo, hi) = ends(side, s);
            let bar = |from: i32, to: i32| {
                let (w, h) = if vertical(side) { (54, to - from) } else { (to - from, 54) };
                let (x, y) = bar_at(side, s, from, 10, w, h);
                RECT { left: x, top: y, right: x + w, bottom: y + h }
            };
            let (dock, tray) = (bar(lo + 500, lo + 900), bar(hi - 300, hi - 20));
            // `deep` pixels in from the edge, `at` along it
            let keeps = |bars: &[RECT], at: i32, deep: i32| {
                let (x, y) = bar_at(side, s, at, deep, 1, 1);
                near_bars(side, s, bars.iter().copied(), margin, x, y)
            };
            let both = [dock, tray];
            assert!(keeps(&both, lo + 700, 30) && keeps(&both, lo + 700, 0), "{side:?} {scale}: on it, and between it and the edge");
            assert!(keeps(&both, lo + 700, 63 + margin) && !keeps(&both, lo + 700, 64 + margin), "{side:?} {scale}: around it, to the pixel");
            assert!(keeps(&both, lo + 500 - margin, 30) && !keeps(&both, lo + 499 - margin, 30), "{side:?} {scale}: past its end");
            assert!(keeps(&both, hi - 400, 30) && !keeps(&[dock], hi - 400, 30), "{side:?} {scale}: between the dock and the status bar");
            let (x, y) = bar_at(side, s, lo + 700, 30, 1, 1);
            assert!(!near_bars(side, RECT { left: 0, right: 1920, ..s }, both.into_iter(), margin, x, y), "{side:?} {scale}: another screen's bars");
            assert!(!keeps(&[], lo + 700, 30), "no bar");
        }
    }

    #[test]
    fn popups_open_beside_their_bar_inside_the_screen() {
        let s = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let at = |side, bar, at| Anchor { side, bar, screen: s, gap: 10, at }.place(300, 200, 8);
        let bottom = RECT { left: 1500, top: 1020, right: 1900, bottom: 1070 };
        assert_eq!(at(Side::Bottom, bottom, At::End), (1600, 810));
        assert_eq!(at(Side::Bottom, bottom, At::Center(1890)), (1920 - 8 - 300, 810), "kept inside the screen");
        assert_eq!(at(Side::Top, RECT { top: 10, bottom: 60, ..bottom }, At::Start), (1500, 70));
        let left = RECT { left: 10, top: 700, right: 60, bottom: 1070 };
        assert_eq!(at(Side::Left, left, At::End), (70, 870));
        assert_eq!(at(Side::Right, RECT { left: 1860, right: 1910, ..left }, At::Center(800)), (1550, 700));
        let a = Anchor { side: Side::Left, bar: left, screen: s, gap: 10, at: At::Center(800) };
        assert_eq!(a.pointer(70, 700), (Side::Left, 100.0));
        assert_eq!(pointer_rect((Side::Left, 100.0), 300.0, 200.0, 24.0, 2.0), rect(0.0, 88.0, 2.0, 24.0));
        assert_eq!(pointer_rect((Side::Bottom, 0.0), 300.0, 200.0, 24.0, 2.0).left, 12.0, "off the corner");
    }

    #[test]
    fn other_screens_get_what_the_layout_asks() {
        let mut l = Layout::default();
        assert_eq!((bars_on(true, &l), bars_on(false, &l)), ((true, true), (false, true)));
        l.second_bar = SecondBar::Off;
        assert_eq!(bars_on(false, &l), (false, false));
        l.dock_every_screen = true;
        assert_eq!((bars_on(false, &l), bars_on(true, &l)), ((true, false), (true, true)));
    }

    #[test]
    fn bars_on_one_side_take_the_corner_in_order() {
        let p = |dock, tray_left, dock_out| Places { dock, tray_left, dock_out }.xs(100, 2020, (20, 40), 8, 500, 260);
        assert_eq!(p(2, false, false), (2020 - 40 - 260 - 8 - 500, 2020 - 40 - 260));
        assert_eq!(p(2, false, true), (2020 - 20 - 500, 2020 - 20 - 500 - 8 - 260));
        assert_eq!(p(1, true, true), (120, 120 + 500 + 8));
        assert_eq!(p(1, true, false), (140 + 260 + 8, 140));
        assert_eq!(p(0, false, false), ((100 + 2020 - 500) / 2, 2020 - 40 - 260));
        assert_eq!(p(1, false, false), (120, 2020 - 40 - 260));
    }
}
