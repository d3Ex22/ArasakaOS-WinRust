//! The Start menu window: a search box that takes the typing at once, a home of the dock's pins and the most launched
//! apps, the app list with its Start menu folders, and the power buttons. The list and its ranking come from `start`;
//! launching and the buttons are handled here.
use crate::{
    apps,
    bar::{Anchor, At, Look, draw_svg},
    config::{self, Pin},
    flyout, icons,
    lang::{self, Tr},
    skin::Skin,
    start::{self, Item, Kind, Usage},
};
use arasaka_ui::*;
use winrust_common::{style::Side, theme::{self, Cut, Element, Slot, StartDims, Tok}};
use arasaka_ui::Instant;
use std::{
    collections::HashMap,
    sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}},
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, RECT, WPARAM},
        Graphics::{
            Direct2D::{D2D1_ANTIALIAS_MODE_ALIASED, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC},
            Gdi::{CreateRectRgn, SetWindowRgn},
        },
        System::Com::{CoFreeUnusedLibrariesEx, CoUninitialize},
        UI::{
            Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_DOWN, VK_END, VK_HOME, VK_NEXT, VK_PRIOR, VK_UP},
            WindowsAndMessaging::{GetForegroundWindow, GetWindowRect, HWND_TOPMOST, PostMessageW, SW_HIDE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowPos, ShowWindow},
        },
    },
    core::Result,
};

pub const T_SCROLL: usize = 26;
/// The list is read again when the menu opens, at most this often.
const STALE: Duration = Duration::from_secs(60);

static READ: Mutex<Option<Vec<Item>>> = Mutex::new(None);
static READING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Line {
    Letter(char),
    Head(Head),
    Item(usize),
}

/// The sections of a search, as Windows' Start orders them, and of the home.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Head {
    Best,
    Apps,
    Settings,
    Most,
}

const HEADS: &[(Head, Tr)] = &[(Head::Best, lang::BEST_MATCH), (Head::Apps, lang::APPS), (Head::Settings, lang::SETTINGS), (Head::Most, lang::MOST_USED)];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Foot {
    Settings,
    Lock,
    Sleep,
    Power,
}

const FEET: &[(Foot, Tr, &str)] = &[
    (Foot::Settings, lang::ARASAKA_SETTINGS, icons::GEAR),
    (Foot::Lock, lang::LOCK, icons::LOCK),
    (Foot::Sleep, lang::SLEEP, icons::MOON),
    (Foot::Power, lang::POWER, icons::POWER),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Line(usize),
    Pin(usize),
    Nav,
    Foot(Foot),
}

/// What depends on the screen's scale and the list size only.
struct Fixed {
    look: Look,
    skin: Skin,
    d: StartDims,
    w: f32,
    /// Where the content starts from the left: the pad, or past the accent's tab.
    lead: f32,
    h: f32,
    title: Text,
    search_title: Text,
    count: Text,
    placeholder: Text,
    none: Text,
    tag: Text,
    pinned: Text,
    all_apps: Text,
    home: Text,
    heads: Vec<(Head, Text)>,
    search: ID2D1SvgDocument,
    gear: ID2D1SvgDocument,
    folder: ID2D1SvgDocument,
    closed: ID2D1SvgDocument,
    opened: ID2D1SvgDocument,
    feet: Vec<(Foot, ID2D1SvgDocument, Text)>,
    /// The Japanese accent of the header, and its layout.
    script: Option<(crate::script::Mark, &'static str)>,
}

impl Fixed {
    /// The room the accent set above the title takes.
    fn lift(&self) -> f32 {
        match &self.script {
            Some((m, "stacked")) => m.h + self.skin.look.px(Tok::Space1, self.look.scale),
            _ => 0.0,
        }
    }
}

/// A pin of the dock on the home, with the Start item it launches when there is one.
struct HomePin {
    pin: Pin,
    item: Option<usize>,
    name: Option<Text>,
    letter: Option<Text>,
}

pub struct Start {
    pub win: HWND,
    surface: Surface,
    pub items: Vec<Item>,
    usage: Usage,
    read_at: Option<Instant>,
    pub shown: bool,
    /// Opened by the dock's Search button: no A to Z list, no power buttons.
    pub search_only: bool,
    /// The dock's wide search field takes the typing: this window shows the results only.
    pub pill: bool,
    /// The home shows with nothing typed, the A to Z list otherwise.
    home: bool,
    pins: Vec<HomePin>,
    /// The height of the home's grid of pins, above its rows; 0 elsewhere.
    grid_h: f32,
    /// Where the panel starts in the window: a search panel sits at the bottom, as tall as its results.
    panel_top: f32,
    fixed: Option<Fixed>,
    query: String,
    query_text: Option<Text>,
    /// How many results the search found, and the header's count of them.
    results: Option<(usize, Text)>,
    open: String,
    lines: Vec<Line>,
    tops: Vec<f32>,
    sel: Option<usize>,
    /// Where the list is scrolled to, and where it shows while it glides there.
    scroll: f32,
    view_y: f32,
    glide_at: Option<Instant>,
    hover: Option<Hit>,
    names: HashMap<usize, Text>,
    letters: HashMap<char, Text>,
    pictures: HashMap<usize, Option<ID2D1Bitmap1>>,
    /// The Power button was clicked: the look, the left and right edges and the bottom (screen pixels) of the Power
    /// panel the shell opens in place of Start.
    pub power: Option<(Look, Anchor)>,
    /// Where the window stands, and whether it drops from a bar at the top: its panel's top then stays at `at.1`.
    at: (i32, i32),
    drops: bool,
    /// The window in front before Start took the focus.
    prev: HWND,
}

/// The rows of the list: with nothing typed, apps and folders A to Z under their letter, the open folder's apps under
/// its row; with a search, the best match, then the other apps, then the Settings pages.
pub fn lines_of(items: &[Item], query: &str, open: &str, usage: &Usage) -> Vec<Line> {
    if !query.trim().is_empty() {
        let hits = start::search(items, query, usage);
        let Some((&best, rest)) = hits.split_first() else { return Vec::new() };
        let mut out = vec![Line::Head(Head::Best), Line::Item(best)];
        for (head, setting) in [(Head::Apps, false), (Head::Settings, true)] {
            let part: Vec<Line> = rest.iter().filter(|&&i| (items[i].kind == Kind::Setting) == setting).map(|&i| Line::Item(i)).collect();
            if !part.is_empty() {
                out.push(Line::Head(head));
                out.extend(part);
            }
        }
        return out;
    }
    let mut out = Vec::new();
    let mut letter = None;
    for i in start::listing(items, open) {
        if !in_open_folder(&items[i], open) {
            let c = start::fold(&items[i].name).chars().next().filter(|c| c.is_alphabetic()).map_or('#', |c| c.to_ascii_uppercase());
            if letter != Some(c) {
                letter = Some(c);
                out.push(Line::Letter(c));
            }
        }
        out.push(Line::Item(i));
    }
    out
}

/// The home's rows under its pins: the most launched apps under their head.
fn home_lines(items: &[Item], usage: &Usage, most: usize) -> Vec<Line> {
    let most = start::most_used(items, usage, most);
    if most.is_empty() {
        return Vec::new();
    }
    std::iter::once(Line::Head(Head::Most)).chain(most.into_iter().map(Line::Item)).collect()
}

fn in_open_folder(it: &Item, open: &str) -> bool {
    !open.is_empty() && it.kind == Kind::App && start::group_of(&it.target) == Some(open)
}

/// The Start item a dock pin stands for: the same target, else the same name.
fn item_of(items: &[Item], p: &Pin) -> Option<usize> {
    items
        .iter()
        .position(|it| it.kind == Kind::App && it.target.eq_ignore_ascii_case(&p.target))
        .or_else(|| items.iter().position(|it| it.kind == Kind::App && it.name.eq_ignore_ascii_case(&p.name)))
}

/// The cell of pin `i` in the home's grid of `cols` columns at the top of `list`, `h` high per row.
fn pin_cell(list: D2D_RECT_F, top: f32, h: f32, cols: usize, i: usize) -> D2D_RECT_F {
    let w = (list.right - list.left) / cols as f32;
    rect(list.left + w * (i % cols) as f32, top + h * (i / cols) as f32, w, h)
}

impl Start {
    pub fn new(gpu: &Gpu, win: HWND) -> Result<Self> {
        Ok(Self {
            win,
            surface: gpu.surface(win, 1, 1)?,
            items: Vec::new(),
            usage: Usage::load(),
            read_at: None,
            shown: false,
            search_only: false,
            pill: false,
            home: true,
            pins: Vec::new(),
            grid_h: 0.0,
            panel_top: 0.0,
            fixed: None,
            query: String::new(),
            query_text: None,
            results: None,
            open: String::new(),
            lines: Vec::new(),
            tops: Vec::new(),
            sel: None,
            scroll: 0.0,
            view_y: 0.0,
            glide_at: None,
            hover: None,
            names: HashMap::new(),
            letters: HashMap::new(),
            pictures: HashMap::new(),
            power: None,
            at: (0, 0),
            drops: false,
            prev: HWND::default(),
        })
    }

    /// Reads the list on a thread of its own when it is missing or old; `msg` comes to `notify` once it is ready.
    pub fn read_soon(&mut self, notify: HWND, msg: u32) {
        if self.read_at.is_some_and(|t| t.elapsed() < STALE) || READING.swap(true, Relaxed) {
            return;
        }
        self.read_at = Some(Instant::now());
        let notify = notify.0 as isize;
        std::thread::spawn(move || {
            let items = start::read();
            // read's COM, closed before the UI thread unloads the shell handlers it pulled in
            unsafe { CoUninitialize() };
            *READ.lock().unwrap() = Some(items);
            READING.store(false, Relaxed);
            unsafe {
                let _ = PostMessageW(Some(HWND(notify as *mut _)), msg, WPARAM(0), LPARAM(0));
            }
        });
    }

    /// Leaves the list for the panel made after this one, and says when it was read.
    pub fn leave(self) -> Option<Instant> {
        READ.lock().unwrap().get_or_insert(self.items);
        self.read_at
    }

    /// Takes the list a panel before this one left, read at `read_at`.
    pub fn resume(&mut self, gpu: &Gpu, read_at: Option<Instant>) -> Result<()> {
        self.read_at = read_at;
        self.take_read(gpu)
    }

    /// Takes the list a `read_soon` thread made.
    pub fn take_read(&mut self, gpu: &Gpu) -> Result<()> {
        let Some(items) = READ.lock().unwrap().take() else { return Ok(()) };
        unsafe { CoFreeUnusedLibrariesEx(0, None) };
        self.items = items;
        self.names.clear();
        self.pictures.clear();
        let look = self.fixed.as_ref().map(|f| (f.look, f.h));
        self.fixed = None;
        if let Some((look, h)) = look {
            self.fixed = Some(self.fixed_for(gpu, look, h)?);
        }
        self.pin_items();
        if self.shown {
            self.relist();
            self.paint(gpu)?;
        }
        Ok(())
    }

    fn fixed_for(&self, gpu: &Gpu, look: Look, h: f32) -> Result<Fixed> {
        let px = |v: f32| v * look.scale;
        let k = Skin::of(Element::Start);
        let script = crate::script::mark(gpu, crate::script::Place::Start, look.scale, |layout| match layout {
            "stacked" => ("label", "plate", false, false),
            "tab" => ("body", "plate", true, false),
            "watermark" => ("hero", "veil", true, false),
            _ => ("body", "plate", false, false),
        })?;
        let d = k.look.start();
        // a tab takes a column of its own down the left: the content moves right
        let lead = match &script {
            Some((m, "tab")) => px(d.pad).max(m.w + 2.0 * k.look.px(Tok::Space6, look.scale)),
            _ => px(d.pad),
        };
        let label = |s: &str, size: f32| k.head(gpu, s, size, look.scale);
        let glyph = |paths: &str, colour: u32, size: f32| gpu.svg(&icons::art(paths, &Skin::svg(colour), d.glyph_line), px(size));
        let apps = self.items.iter().filter(|i| i.kind == Kind::App).count();
        let w = px(if self.search_only { d.search_width } else { d.width });
        // the typed text's size is the user's: a long prompt is cut short inside the field rather than run past it
        let mut placeholder = k.body(gpu, lang::tr(lang::SEARCH_BOX), d.query, look.scale)?;
        placeholder.fit(gpu, w - lead - px(d.text_x + 2.0 * d.pad), 1)?;
        Ok(Fixed {
            look,
            skin: k,
            d,
            w,
            lead,
            h,
            title: label(&lang::fill(lang::START_TITLE, k.look.palette.name), d.title)?,
            search_title: label(&lang::fill(lang::SEARCH_TITLE, k.look.palette.name), d.title)?,
            count: label(&lang::fill(lang::APP_COUNT, apps), d.label)?,
            placeholder,
            none: k.body(gpu, lang::tr(lang::NO_RESULTS), d.query, look.scale)?,
            tag: label(lang::tr(lang::SETTING_TAG), d.tag)?,
            pinned: label(lang::tr(lang::PINNED), d.label)?,
            all_apps: label(lang::tr(lang::ALL_APPS), d.label)?,
            home: label(lang::tr(lang::HOME), d.label)?,
            heads: HEADS.iter().map(|&(h, s)| Ok((h, label(lang::tr(s), d.label)?))).collect::<Result<_>>()?,
            search: glyph(icons::SEARCH, k.dim(), d.search)?,
            gear: glyph(icons::GEAR, k.dim(), d.gear)?,
            folder: glyph(icons::FOLDER, k.accent(), d.folder)?,
            closed: glyph(icons::CHEVRON_RIGHT, k.dim(), d.chevron)?,
            opened: glyph(icons::CHEVRON_DOWN, k.accent(), d.chevron)?,
            feet: FEET.iter().map(|&(f, name, paths)| Ok((f, glyph(paths, k.text(), d.foot_glyph)?, label(lang::tr(name), d.label)?))).collect::<Result<_>>()?,
            script,
        })
    }

    /// Start's sizes, before its first layout too.
    fn d(&self) -> StartDims {
        self.fixed.as_ref().map_or_else(|| theme::of(Element::Start).start(), |f| f.d)
    }

    pub fn query(&self) -> Option<&str> {
        self.shown.then_some(self.query.as_str())
    }

    fn px(&self, v: f32) -> f32 {
        self.fixed.as_ref().map_or(v, |f| v * f.look.scale)
    }

    fn search_rect(&self) -> D2D_RECT_F {
        let (f, d) = (self.fixed.as_ref().unwrap(), self.d());
        rect(f.lead, self.panel_top + self.px(d.pad) + f.lift() + f.title.h + self.px(d.gap), f.w - f.lead - self.px(d.pad), self.px(d.field))
    }

    /// The top of the power buttons; the bottom of the window when they are not shown.
    fn foot_top(&self) -> f32 {
        let d = self.d();
        self.fixed.as_ref().unwrap().h - if self.search_only { self.px(d.foot_gap) } else { self.px(d.foot_room + d.foot) }
    }

    /// The home and A to Z button shows with nothing typed in the full menu.
    fn nav_shown(&self) -> bool {
        !self.search_only && self.query.is_empty()
    }

    fn nav_rect(&self) -> D2D_RECT_F {
        let f = self.fixed.as_ref().unwrap();
        let t = if self.home { &f.all_apps } else { &f.home };
        let d = self.d();
        let w = t.w + self.px(d.nav_room);
        rect(f.w - self.px(d.pad) - w, self.foot_top() - self.px(d.gap + d.nav), w, self.px(d.nav))
    }

    fn list_rect(&self) -> D2D_RECT_F {
        let (s, d) = (self.search_rect(), self.d());
        let top = if self.pill { s.top } else { s.bottom + self.px(d.gap) };
        let bottom = if self.nav_shown() { self.nav_rect().top - self.px(d.margin) } else { self.foot_top() - self.px(d.gap) };
        D2D_RECT_F { left: s.left, top, right: s.right, bottom }
    }

    fn foot_rect(&self, f: Foot) -> D2D_RECT_F {
        let (fx, d) = (self.fixed.as_ref().unwrap(), self.d());
        let (top, size, gap) = (self.foot_top(), self.px(d.foot), self.px(d.foot_gap));
        if f == Foot::Settings {
            let label = &fx.feet[0].2;
            return rect(fx.lead, top, size + label.w + self.px(d.foot_room), size);
        }
        let k = fx.feet.iter().rposition(|e| e.0 == f).unwrap_or(0);
        let from_right = (fx.feet.len() - 1 - k) as f32;
        rect(fx.w - self.px(d.pad) - size - from_right * (size + gap), top, size, size)
    }

    fn line_h(&self, l: Line) -> f32 {
        let d = self.d();
        self.px(if matches!(l, Line::Item(_)) { d.row } else { d.letter })
    }

    fn at_home(&self) -> bool {
        self.home && !self.search_only && self.query.trim().is_empty()
    }

    /// The dock's pins with the Start items they launch, read again as the menu opens.
    fn pin_items(&mut self) {
        let items = &self.items;
        for p in &mut self.pins {
            p.item = item_of(items, &p.pin);
        }
    }

    fn relist(&mut self) {
        let (home, d) = (self.at_home(), self.d());
        self.lines = match (home, self.search_only && self.query.is_empty()) {
            (_, true) => Vec::new(),
            (true, _) => home_lines(&self.items, &self.usage, d.most),
            (false, _) => lines_of(&self.items, &self.query, &self.open, &self.usage),
        };
        let rows = self.pins.len().min(d.pin_cols * d.pin_rows).div_ceil(d.pin_cols);
        self.grid_h = if home && rows > 0 { self.px(d.letter) + rows as f32 * self.px(d.pin_h) + self.px(d.margin) } else { 0.0 };
        let mut y = self.grid_h;
        self.tops = self.lines.iter().map(|&l| (y, y += self.line_h(l)).0).collect();
        self.sel = self.lines.iter().position(|l| matches!(l, Line::Item(_)));
        (self.scroll, self.view_y) = (0.0, 0.0);
        self.hover = None;
        self.fit();
    }

    /// The panel's blocks as they come in when it opens `way`, each with its turn: the search, the apps and the list in a
    /// wave from where it opens, the side button, the foot.
    fn blocks(&self, area: D2D_RECT_F, way: arasaka_ui::Unfold) -> Vec<(usize, D2D_RECT_F)> {
        use arasaka_ui::Unfold::*;
        let (f, d) = (self.fixed.as_ref().unwrap(), self.d());
        let (s, list, foot) = (self.search_rect(), self.list_rect(), self.foot_top());
        let (px, py) = match way {
            Up { from } => (from, area.bottom),
            Down { from } => (from, area.top),
            Right { from } => (area.left, from),
            Left { from } => (area.right, from),
        };
        let within = |r: D2D_RECT_F| D2D_RECT_F { left: r.left.max(area.left), top: r.top.max(list.top), right: r.right.min(area.right), bottom: r.bottom.min(list.bottom) };
        let mut wave: Vec<D2D_RECT_F> = Vec::new();
        if self.grid_h > 0.0 {
            let top = list.top - self.view_y + self.px(d.letter);
            wave.push(within(D2D_RECT_F { top: list.top, bottom: top, ..list }));
            wave.extend((0..self.pins.len().min(d.pin_cols * d.pin_rows)).map(|i| within(pin_cell(list, top, self.px(d.pin_h), d.pin_cols, i))));
        }
        wave.extend(self.lines.iter().zip(&self.tops).map(|(&l, &y)| within(rect(list.left, list.top + y - self.view_y, list.right - list.left, self.line_h(l)))));
        wave.retain(|r| r.bottom > r.top);
        let far = |r: &D2D_RECT_F| ((r.left + r.right) / 2.0 - px).hypot((r.top + r.bottom) / 2.0 - py);
        wave.sort_by(|a, b| far(a).total_cmp(&far(b)));
        let head = D2D_RECT_F { bottom: if self.pill { list.top } else { s.bottom }, ..area };
        // the column left of the list, when the header has one
        let lead = D2D_RECT_F { top: head.bottom, right: list.left, bottom: foot, ..area };
        let under = D2D_RECT_F { left: f.lead.min(area.right), top: list.bottom, bottom: foot, ..area };
        let all = std::iter::once(head).chain(wave).chain([lead, under, D2D_RECT_F { top: foot, ..area }]);
        all.filter(|r| r.right > r.left && r.bottom > r.top).enumerate().collect()
    }

    /// A search panel takes the height of its rows, or of its hint; the window outside it lets clicks through.
    fn fit(&mut self) {
        let Some(f) = self.fixed.as_ref() else { return };
        let d = f.d;
        let list_top = self.px(d.pad) + f.lift() + f.title.h + self.px(d.gap) + if self.pill { 0.0 } else { self.px(d.field + d.gap) };
        let h = if self.search_only {
            let rows = if !self.lines.is_empty() {
                self.total()
            } else if self.hint(f).is_some() {
                self.px(d.row)
            } else {
                -self.px(d.gap)
            };
            (list_top + rows + self.px(d.pad)).min(f.h)
        } else if self.at_home() || !self.query.trim().is_empty() {
            // the home and a search take the height of their rows, over the switch to the list and the foot
            (list_top + self.total() + self.px(d.margin + d.nav + d.gap + d.foot_room + d.foot)).min(f.h)
        } else {
            f.h
        };
        if f.h - h != self.panel_top {
            self.panel_top = f.h - h;
            self.clip_window();
            if self.drops && self.shown {
                unsafe {
                    let _ = SetWindowPos(self.win, None, self.at.0, self.at.1 - self.panel_top.round() as i32, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
        }
    }

    fn clip_window(&self) {
        let Some(f) = self.fixed.as_ref() else { return };
        unsafe {
            let rgn = CreateRectRgn(0, self.panel_top.floor() as i32, f.w.ceil() as i32, f.h.ceil() as i32);
            SetWindowRgn(self.win, Some(rgn), true);
        }
    }

    /// The line an empty list shows: the prompt while the dock's field is empty, or that nothing matches.
    fn hint<'a>(&self, f: &'a Fixed) -> Option<&'a Text> {
        match (self.lines.is_empty(), self.query.is_empty()) {
            (false, _) => None,
            (true, false) => Some(&f.none),
            (true, true) => self.pill.then_some(&f.placeholder),
        }
    }

    fn total(&self) -> f32 {
        self.lines.last().map_or(self.grid_h, |&l| self.tops[self.tops.len() - 1] + self.line_h(l))
    }

    fn scroll_by(&mut self, dy: f32) {
        let r = self.list_rect();
        self.scroll = (self.scroll + dy).clamp(0.0, (self.total() - (r.bottom - r.top)).max(0.0));
    }

    fn keep_in_view(&mut self) {
        let Some(s) = self.sel else { return };
        let r = self.list_rect();
        let view = r.bottom - r.top;
        // the letter above the first row of a section scrolls into view with it
        let top = if s > 0 && !matches!(self.lines[s - 1], Line::Item(_)) { self.tops[s - 1] } else { self.tops[s] };
        let bottom = self.tops[s] + self.line_h(self.lines[s]);
        if top < self.scroll {
            self.scroll = top;
        } else if bottom > self.scroll + view {
            self.scroll = bottom - view;
        }
    }

    /// Moves the selection by `by` item rows, letters skipped.
    fn step(&mut self, by: i32) {
        let rows: Vec<usize> = (0..self.lines.len()).filter(|&i| matches!(self.lines[i], Line::Item(_))).collect();
        if rows.is_empty() {
            return;
        }
        let at = self.sel.and_then(|s| rows.iter().position(|&r| r == s)).unwrap_or(0) as i32;
        self.sel = Some(rows[(at + by).clamp(0, rows.len() as i32 - 1) as usize]);
        self.keep_in_view();
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let f = self.fixed.as_ref()?;
        let inside = |r: D2D_RECT_F| inside(&r, x, y);
        if let Some(f) = f.feet.iter().map(|e| e.0).filter(|_| !self.search_only).find(|&f| inside(self.foot_rect(f))) {
            return Some(Hit::Foot(f));
        }
        if self.nav_shown() && inside(self.nav_rect()) {
            return Some(Hit::Nav);
        }
        let r = self.list_rect();
        if !inside(r) {
            return None;
        }
        let at = y - r.top + self.view_y;
        if at < self.grid_h {
            let d = self.d();
            let top = r.top - self.view_y + self.px(d.letter);
            return (0..self.pins.len().min(d.pin_cols * d.pin_rows)).find(|&i| inside(pin_cell(r, top, self.px(d.pin_h), d.pin_cols, i))).map(Hit::Pin);
        }
        let i = self.tops.partition_point(|&t| t <= at).checked_sub(1)?;
        matches!(self.lines.get(i), Some(Line::Item(_))).then_some(Hit::Line(i))
    }

    /// The item under a point, for its right-click menu.
    pub fn item_at(&self, x: f32, y: f32) -> Option<usize> {
        match self.hit(x, y) {
            Some(Hit::Line(i)) => match self.lines[i] {
                Line::Item(k) if self.items[k].kind != Kind::Group => Some(k),
                _ => None,
            },
            Some(Hit::Pin(i)) => self.pins[i].item,
            _ => None,
        }
    }

    /// Opens beside the dock as `anchor` says.
    pub fn open(&mut self, gpu: &Gpu, look: Look, anchor: Anchor) -> Result<()> {
        let (s, b, gap) = (anchor.screen, anchor.bar, anchor.gap);
        let room = match anchor.side {
            Side::Bottom => b.top - gap - s.top,
            Side::Top => s.bottom - b.bottom - gap,
            Side::Left | Side::Right => s.bottom - s.top,
        };
        let d = theme::of(Element::Start).start();
        let h = (if self.search_only { d.search_height } else { d.height } * look.scale).min(room as f32 - d.margin * look.scale * 2.0);
        let width = if self.search_only { d.search_width } else { d.width } * look.scale;
        if self.fixed.as_ref().is_none_or(|f| f.look.scale != look.scale || f.h != h || f.w != width) {
            self.names.clear();
            self.letters.clear();
            self.pictures.clear();
            self.query_text = None;
            self.results = None;
            self.fixed = Some(self.fixed_for(gpu, look, h)?);
        }
        if !self.search_only {
            self.home = true;
            self.pins = config::pins().into_iter().take(d.pin_cols * d.pin_rows).map(|pin| HomePin { pin, item: None, name: None, letter: None }).collect();
            self.pin_items();
        }
        let (w, hi) = (width.ceil() as i32, h.ceil() as i32);
        let (x, y) = anchor.place(w, hi, (d.margin * look.scale) as i32);
        (self.at, self.drops) = ((x, y), anchor.side == Side::Top);
        self.relist();
        self.clip_window();
        gpu.resize(&mut self.surface, w as u32, hi as u32)?;
        self.paint(gpu)?;
        let top = self.panel_top;
        let frame = rect(0.0, top, width, h - top);
        let k = self.fixed.as_ref().unwrap().skin;
        let area = k.inside(frame, look.scale);
        let y = if self.drops { y - top.round() as i32 } else { y };
        let way = anchor.unfold((x, y), (w, hi));
        k.open(gpu, &self.surface, frame, way, &self.blocks(area, way), |dc| k.glass_frame(gpu, dc, frame, look.scale, (x as f32, y as f32)), Slot::StartOpen, look.scale)?;
        unsafe { SetWindowPos(self.win, Some(HWND_TOPMOST), x, y, w, hi, SWP_SHOWWINDOW)? };
        self.prev = unsafe { GetForegroundWindow() };
        crate::take_keyboard(self.win);
        self.shown = true;
        Ok(())
    }

    pub fn close(&mut self, gpu: &Gpu) {
        if !self.shown {
            return;
        }
        self.shown = false;
        self.query.clear();
        self.query_text = None;
        self.open.clear();
        self.names.clear();
        self.pictures.clear();
        for p in &mut self.pins {
            (p.name, p.letter) = (None, None);
        }
        let had = unsafe { GetForegroundWindow() } == self.win;
        unsafe {
            let _ = ShowWindow(self.win, SW_HIDE);
        }
        if had {
            apps::give_back(self.prev);
        }
        let _ = gpu.release(&mut self.surface);
        if self.glide_at.take().is_some() {
            crate::pace::end(self.win, T_SCROLL);
        }
    }

    /// The pointer over a row selects it, as the C# theme's Start did: one mark for the keyboard and the mouse.
    pub fn hover(&mut self, gpu: &Gpu, at: Option<(f32, f32)>) -> Result<()> {
        let h = at.and_then(|(x, y)| self.hit(x, y));
        let sel = match h {
            Some(Hit::Line(i)) => Some(i),
            _ => self.sel,
        };
        if h != self.hover || sel != self.sel {
            (self.hover, self.sel) = (h, sel);
            self.paint(gpu)?;
        }
        Ok(())
    }

    pub fn wheel(&mut self, gpu: &Gpu, notches: f32) -> Result<()> {
        self.scroll_by(-notches * self.px(self.d().row) * 2.0);
        self.paint(gpu)
    }

    pub fn click(&mut self, gpu: &Gpu, x: f32, y: f32) -> Result<()> {
        match self.hit(x, y) {
            Some(Hit::Line(i)) => {
                self.sel = Some(i);
                self.run_selected(gpu)
            }
            Some(Hit::Pin(i)) => match self.pins[i].item {
                Some(k) => self.run(gpu, k),
                None => {
                    apps::start(&self.pins[i].pin);
                    self.close(gpu);
                    Ok(())
                }
            },
            Some(Hit::Nav) => {
                self.home = !self.home;
                self.relist();
                self.paint(gpu)
            }
            Some(Hit::Foot(f)) => self.foot(gpu, f),
            None => Ok(()),
        }
    }

    pub fn key(&mut self, gpu: &Gpu, vk: VIRTUAL_KEY) -> Result<()> {
        let page = ((self.list_rect().bottom - self.list_rect().top) / self.px(self.d().row)) as i32;
        match vk {
            VK_DOWN => self.step(1),
            VK_UP => self.step(-1),
            VK_NEXT => self.step(page),
            VK_PRIOR => self.step(-page),
            VK_HOME if self.query.is_empty() => self.step(-(self.lines.len() as i32)),
            VK_END if self.query.is_empty() => self.step(self.lines.len() as i32),
            _ => return Ok(()),
        }
        self.paint(gpu)
    }

    /// Typing goes to the search; Enter runs the selected row; Escape clears the search, then goes home, then closes.
    pub fn char(&mut self, gpu: &Gpu, c: u32) -> Result<()> {
        match char::from_u32(c) {
            Some('\r') => return self.run_selected(gpu),
            Some('\x1b') if self.query.is_empty() && (self.home || self.search_only) => return Ok(self.close(gpu)),
            Some('\x1b') if self.query.is_empty() => self.home = true,
            Some('\x1b') => self.query.clear(),
            Some('\x08') => drop(self.query.pop()),
            // Ctrl+Backspace: the last word
            Some('\x7f') => {
                let t = self.query.trim_end().len();
                self.query.truncate(self.query[..t].rfind(' ').map_or(0, |i| i + 1));
            }
            Some(ch) if !ch.is_control() => self.query.push(ch),
            _ => return Ok(()),
        }
        self.query_text = None;
        self.relist();
        self.paint(gpu)
    }

    fn run_selected(&mut self, gpu: &Gpu) -> Result<()> {
        match self.sel.map(|s| self.lines[s]) {
            Some(Line::Item(k)) => self.run(gpu, k),
            _ => Ok(()),
        }
    }

    /// Starts item `k` and closes the menu; a folder row opens or closes instead.
    pub fn run(&mut self, gpu: &Gpu, k: usize) -> Result<()> {
        let it = &self.items[k];
        match it.kind {
            Kind::Group => {
                self.open = if self.open == it.target { String::new() } else { it.target.clone() };
                // a name's room depends on whether its folder is open
                self.names.clear();
                let row = self.sel;
                self.relist();
                self.sel = row.filter(|&r| r < self.lines.len());
                self.keep_in_view();
                return self.paint(gpu);
            }
            Kind::App if it.target.starts_with(r"shell:AppsFolder\") => apps::launch(&it.target),
            _ => match it.target.strip_prefix("task:") {
                Some(path) => start::run_task(path.to_string()),
                None => apps::open(&it.target),
            },
        }
        let name = it.name.clone();
        self.usage.bump(&name);
        self.close(gpu);
        Ok(())
    }

    fn foot(&mut self, gpu: &Gpu, f: Foot) -> Result<()> {
        if f == Foot::Power {
            let (b, look) = (self.foot_rect(Foot::Power), self.fixed.as_ref().unwrap().look);
            let mut r = RECT::default();
            unsafe { GetWindowRect(self.win, &mut r)? };
            // the Power panel takes Start's place: over its bottom, or its top when it drops from the top
            let edge = if self.drops { r.top + self.panel_top.round() as i32 } else { r.bottom };
            let bar = RECT { left: r.left, top: edge, right: r.left + b.right.ceil() as i32, bottom: edge };
            let screen = RECT { left: i32::MIN / 2, top: i32::MIN / 2, right: i32::MAX / 2, bottom: i32::MAX / 2 };
            self.power = Some((look, Anchor { side: if self.drops { Side::Top } else { Side::Bottom }, bar, screen, gap: 0, at: At::End }));
        }
        self.close(gpu);
        match f {
            Foot::Settings => apps::arasaka_settings(),
            Foot::Lock => flyout::Power::Lock.run(),
            Foot::Sleep => flyout::Power::Sleep.run(),
            Foot::Power => {}
        }
        Ok(())
    }

    /// Room for the name of item `k` on its row: past its picture and its folder indent, short of its tag or chevron.
    fn name_room(&self, f: &Fixed, k: usize) -> f32 {
        let (it, d) = (&self.items[k], f.d);
        let indent = if in_open_folder(it, &self.open) && self.query.is_empty() { self.px(d.indent) } else { 0.0 };
        let end = match it.kind {
            Kind::Setting => f.tag.w + self.px(d.tag_room),
            Kind::Group => self.px(d.chevron_room),
            Kind::App => self.px(d.tag_room / 2.0),
        };
        let r = self.list_rect();
        r.right - r.left - indent - self.px(d.name_x) - end
    }

    /// Lays out the texts and pictures of the rows in view, so painting needs no GPU work of its own.
    fn prepare(&mut self, gpu: &Gpu) -> Result<()> {
        let r = self.list_rect();
        let scale = self.px(1.0);
        let px = |v: f32| v * scale;
        let (sk, d) = (self.fixed.as_ref().unwrap().skin, self.d());
        let label = |s: &str, size: f32| sk.head(gpu, s, size, scale);
        if self.query_text.is_none() && !self.query.is_empty() {
            self.query_text = Some(sk.body(gpu, &self.query, d.query, scale)?);
        }
        let found = self.lines.iter().filter(|l| matches!(l, Line::Item(_))).count();
        if !self.query.is_empty() && self.results.as_ref().is_none_or(|r| r.0 != found) {
            let words = if found == 1 { lang::tr(lang::ONE_RESULT).to_string() } else { lang::fill(lang::RESULTS, found) };
            self.results = Some((found, label(&words, d.label)?));
        }
        let cell_w = (r.right - r.left) / d.pin_cols as f32;
        for i in 0..self.pins.len() {
            if self.pins[i].name.is_none() {
                let mut t = sk.body(gpu, &self.pins[i].pin.name, d.pin_name, scale)?;
                t.fit(gpu, cell_w - px(d.inset), 1)?;
                self.pins[i].name = Some(t);
            }
            match self.pins[i].item {
                Some(k) if !self.pictures.contains_key(&k) => {
                    let b = self.items[k].icon.as_ref().and_then(|p| gpu.bitmap(start::ICON_PX as u32, start::ICON_PX as u32, p).ok());
                    self.pictures.insert(k, b);
                }
                None if self.pins[i].letter.is_none() => {
                    let c = self.pins[i].pin.name.chars().next().unwrap_or('?').to_uppercase().to_string();
                    self.pins[i].letter = Some(sk.figures(gpu, &c, d.initial, scale, 0.0, true)?);
                }
                _ => {}
            }
        }
        for i in 0..self.lines.len() {
            let top = self.tops[i] - self.view_y;
            if top + self.line_h(self.lines[i]) < 0.0 || top > r.bottom - r.top {
                continue;
            }
            match self.lines[i] {
                Line::Letter(c) => {
                    if !self.letters.contains_key(&c) {
                        let t = sk.head(gpu, &c.to_string(), d.letter_text, scale)?;
                        self.letters.insert(c, t);
                    }
                }
                Line::Head(_) => {}
                Line::Item(k) => {
                    if !self.names.contains_key(&k) {
                        let mut t = sk.body(gpu, &self.items[k].name, d.item, scale)?;
                        t.fit(gpu, self.name_room(self.fixed.as_ref().unwrap(), k), 1)?;
                        self.names.insert(k, t);
                    }
                    if !self.pictures.contains_key(&k) {
                        let b = self.items[k].icon.as_ref().and_then(|p| gpu.bitmap(start::ICON_PX as u32, start::ICON_PX as u32, p).ok());
                        self.pictures.insert(k, b);
                    }
                }
            }
        }
        Ok(())
    }

    /// The list glides to where it is scrolled, on the compositor's beat.
    fn follow(&mut self) {
        if self.view_y == self.scroll || self.glide_at.is_some() {
            return;
        }
        if !crate::config::animation("menu") {
            self.view_y = self.scroll;
            return;
        }
        self.glide_at = Some(Instant::now());
        crate::pace::every(self.win, T_SCROLL, crate::pace::FRAME_MS);
    }

    /// One frame of the list's glide.
    pub fn glide(&mut self, gpu: &Gpu) -> Result<()> {
        let Some(at) = self.glide_at else { return Ok(()) };
        let k = 1.0 - (-at.elapsed().as_secs_f32() * 1000.0 / self.d().glide_ms).exp();
        self.glide_at = Some(Instant::now());
        self.view_y += (self.scroll - self.view_y) * k;
        if (self.scroll - self.view_y).abs() < 0.5 {
            self.view_y = self.scroll;
            self.glide_at = None;
            crate::pace::end(self.win, T_SCROLL);
        }
        self.paint(gpu)
    }

    pub fn paint(&mut self, gpu: &Gpu) -> Result<()> {
        if self.fixed.is_none() {
            return Ok(());
        }
        self.follow();
        self.prepare(gpu)?;
        gpu.frame(&self.surface, |dc| self.draw(gpu, dc))
    }

    /// The menu as shown, as raw BGRA, for `--snapshot`: the home with nothing typed, else the search.
    pub fn snapshot(&mut self, gpu: &Gpu, look: Look, query: &str) -> Result<(u32, u32, Vec<u8>)> {
        self.items = start::read();
        let d = theme::of(Element::Start).start();
        self.fixed = Some(self.fixed_for(gpu, look, d.height * look.scale)?);
        self.pins = config::pins().into_iter().take(d.pin_cols * d.pin_rows).map(|pin| HomePin { pin, item: None, name: None, letter: None }).collect();
        self.pin_items();
        self.query = query.to_string();
        self.relist();
        self.step(1);
        self.prepare(gpu)?;
        let (w, h) = (self.px(d.width).ceil() as u32, (d.height * look.scale).ceil() as u32);
        if crate::bench::on() {
            (self.at, self.drops) = (crate::bench::popup_at(w as f32, h as f32), false);
        }
        Ok((w, h, gpu.snapshot(w, h, |dc| self.draw(gpu, dc))?))
    }

    fn draw(&self, gpu: &Gpu, dc: &Dc) -> Result<()> {
        let f = self.fixed.as_ref().unwrap();
        let (px, d) = (|v: f32| v * f.look.scale, f.d);
        let k = &f.skin;
        let (red, ink, dim) = (k.brush(gpu, k.accent(), 1.0)?, k.brush(gpu, k.text(), 1.0)?, k.brush(gpu, k.dim(), 1.0)?);
        let (sel_fill, hover_fill, field) = (k.brush(gpu, k.accent(), d.sel_alpha)?, k.brush(gpu, k.text(), d.hover_alpha)?, k.brush(gpu, k.field(), 1.0)?);
        let top = self.panel_top;
        let y = self.at.1 - if self.drops { top.round() as i32 } else { 0 };
        k.glass_frame(gpu, dc, rect(0.0, top, f.w, f.h - top), f.look.scale, (self.at.0 as f32, y as f32))?;
        let title = if self.search_only { &f.search_title } else { &f.title };
        let head = top + px(d.pad) + f.lift();
        title.draw(dc, f.lead, head, &k.brush(gpu, k.ink(), 1.0)?);
        let count = match &self.results {
            Some((_, t)) if !self.query.is_empty() => Some(t),
            _ if self.search_only => None,
            _ => Some(&f.count),
        };
        if let Some((m, layout)) = &f.script {
            let space = |t: Tok| k.look.px(t, f.look.scale);
            let hair = k.look.tokens.hair(f.look.scale);
            match *layout {
                "stacked" => m.draw(dc, f.lead, top + px(d.pad), 1.0, 1.0),
                // its column, a rule in the accent between it and the content
                "tab" => unsafe {
                    let (inset, y) = (space(Tok::Space6), top + space(Tok::Space6));
                    m.draw(dc, space(Tok::Space5), y, 1.0, 1.0);
                    dc.FillRectangle(&rect(m.w + inset + space(Tok::Space2), y, hair, f.h - y - inset), &k.brush(gpu, k.accent(), d.rule_alpha)?);
                },
                // the whole column beside the list, between the search field and the buttons under it, set smaller
                // when the list is shorter than it
                "watermark" => {
                    let list = self.list_rect();
                    let (x, y) = (f.w - m.w - space(Tok::Space4), list.top);
                    let fit = ((list.bottom - y) / m.h).min(1.0);
                    turned(dc, windows_numerics::Matrix3x2::scale_around(fit, fit, v(f.w - space(Tok::Space4), y)), || m.draw(dc, x, y, 1.0, 1.0));
                }
                // after the title past a rule; it gives way to the count rather than run into it
                _ => {
                    let x = f.lead + title.w + space(Tok::Space4);
                    let room = f.w - px(d.pad) - count.map_or(0.0, |c| c.w + space(Tok::Space3));
                    if x + hair + space(Tok::Space4) + m.w <= room {
                        let y = head + title.h - m.h;
                        unsafe { dc.FillRectangle(&rect(x, y, hair, m.h), &k.brush(gpu, k.look.roles.line, 1.0)?) };
                        m.draw(dc, x + hair + space(Tok::Space4), y, 1.0, 1.0);
                    }
                }
            }
        }
        if let Some(c) = count {
            c.draw(dc, f.w - px(d.pad) - c.w, head + title.h - c.h, &dim);
        }

        if !self.pill {
            let s = self.search_rect();
            let edge = k.brush(gpu, k.accent(), d.edge_alpha[!self.query.is_empty() as usize])?;
            k.shape(gpu, dc, s, Cut::Tile, f.look.scale, &edge, &field)?;
            let mid = (s.top + s.bottom) / 2.0;
            draw_svg(dc, &f.search, s.left + px(d.search_x), mid - px(d.search) / 2.0);
            let tx = s.left + px(d.text_x);
            let caret = |x: f32| rect(x, mid - px(d.caret_half), px(d.caret_w), px(2.0 * d.caret_half));
            match &self.query_text {
                Some(t) => {
                    t.draw(dc, tx, mid - t.h / 2.0, &ink);
                    unsafe { dc.FillRectangle(&caret(tx + t.w + px(d.caret_gap)), &red) };
                }
                None => {
                    f.placeholder.draw(dc, tx, mid - f.placeholder.h / 2.0, &dim);
                    unsafe { dc.FillRectangle(&caret(tx - px(d.caret_lead)), &red) };
                }
            }
        }

        let r = self.list_rect();
        if let Some(t) = self.hint(f) {
            t.draw(dc, r.left + px(d.inset), r.top + (px(d.row) - t.h) / 2.0, &dim);
        }
        unsafe { dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED) };
        if self.grid_h > 0.0 {
            let y = r.top - self.view_y;
            f.pinned.draw(dc, r.left + px(d.inset), y + px(d.letter) - f.pinned.h - px(d.head_gap), &dim);
            for (i, p) in self.pins.iter().enumerate().take(d.pin_cols * d.pin_rows) {
                let c = pin_cell(r, y + px(d.letter), px(d.pin_h), d.pin_cols, i);
                home_pin(gpu, dc, f.look, k, c, p, p.item.and_then(|k| self.pictures.get(&k).cloned().flatten()).as_ref(), self.hover == Some(Hit::Pin(i)), (&hover_fill, &ink, &dim, &field))?;
            }
        }
        for (i, &line) in self.lines.iter().enumerate() {
            let y = r.top + self.tops[i] - self.view_y;
            let h = self.line_h(line);
            if y + h < r.top || y > r.bottom {
                continue;
            }
            match line {
                Line::Letter(c) => {
                    if let Some(t) = self.letters.get(&c) {
                        t.draw(dc, r.left + px(d.inset), y + h - t.h - px(d.letter_gap), &red);
                    }
                }
                Line::Head(hd) => {
                    if let Some((_, t)) = f.heads.iter().find(|e| e.0 == hd) {
                        t.draw(dc, r.left + px(d.inset), y + h - t.h - px(d.head_gap), &dim);
                    }
                }
                Line::Item(k) => {
                    let it = &self.items[k];
                    let row = rect(r.left, y, r.right - r.left, h);
                    if self.sel == Some(i) {
                        f.skin.chosen(gpu, dc, row, f.look.scale)?;
                    }
                    let x = r.left + if in_open_folder(it, &self.open) && self.query.is_empty() { px(d.indent) } else { 0.0 };
                    let cy = y + h / 2.0;
                    // a glyph in the middle of the picture's place
                    let centred = |g: f32| (x + px(d.inset + (d.picture - g) / 2.0), cy - px(g) / 2.0);
                    match self.pictures.get(&k) {
                        Some(Some(b)) => unsafe {
                            let (x, y) = centred(d.picture);
                            dc.DrawBitmap(b, Some(&rect(x, y, px(d.picture), px(d.picture))), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                        },
                        _ if it.kind == Kind::Setting => {
                            let (x, y) = centred(d.gear);
                            draw_svg(dc, &f.gear, x, y)
                        }
                        _ if it.kind == Kind::Group => {
                            let (x, y) = centred(d.folder);
                            draw_svg(dc, &f.folder, x, y)
                        }
                        _ => {}
                    }
                    match it.kind {
                        Kind::Setting => f.tag.draw(dc, r.right - px(d.tag_room / 2.0) - f.tag.w, cy - f.tag.h / 2.0, &dim),
                        Kind::Group => draw_svg(dc, if self.open == it.target { &f.opened } else { &f.closed }, r.right - px(d.chevron_x), cy - px(d.chevron) / 2.0),
                        Kind::App => {}
                    }
                    if let Some(t) = self.names.get(&k) {
                        t.draw(dc, x + px(d.name_x), cy - t.h / 2.0, &ink);
                    }
                }
            }
        }
        unsafe { dc.PopAxisAlignedClip() };
        let view = r.bottom - r.top;
        if self.total() > view {
            let bar_h = (view * view / self.total()).max(px(d.scrollbar_min));
            let bar_y = r.top + (view - bar_h) * self.view_y / (self.total() - view);
            unsafe { dc.FillRectangle(&rect(f.w - px(d.pad) / 2.0 - px(1.0), bar_y, px(2.0), bar_h), &k.brush(gpu, k.accent(), d.bar_alpha)?) };
        }

        if self.nav_shown() {
            let b = self.nav_rect();
            let hot = self.hover == Some(Hit::Nav);
            let t = if self.home { &f.all_apps } else { &f.home };
            k.shape(gpu, dc, b, Cut::Control, f.look.scale, &if hot { red.clone() } else { k.brush(gpu, k.text(), d.nav_alpha)? }, if hot { &sel_fill } else { &field })?;
            t.draw(dc, b.left + (b.right - b.left - t.w) / 2.0, (b.top + b.bottom - t.h) / 2.0, &ink);
        }

        if self.search_only {
            return Ok(());
        }
        let top = self.foot_top();
        unsafe { dc.FillRectangle(&rect(f.lead, top - px(d.margin), f.w - f.lead - px(d.pad), px(1.0)), &k.brush(gpu, k.accent(), d.rule_alpha)?) };
        let mut label_of = None;
        for (foot, glyph, label) in &f.feet {
            let b = self.foot_rect(*foot);
            if self.hover == Some(Hit::Foot(*foot)) {
                k.shape(gpu, dc, b, Cut::Control, f.look.scale, &sel_fill, &sel_fill)?;
                if *foot != Foot::Settings {
                    label_of = Some(label);
                }
            }
            let size = px(d.foot_glyph);
            draw_svg(dc, glyph, b.left + (px(d.foot) - size) / 2.0, (b.top + b.bottom - size) / 2.0);
            if *foot == Foot::Settings {
                label.draw(dc, b.left + px(d.foot), (b.top + b.bottom - label.h) / 2.0, &ink);
            }
        }
        if let Some(t) = label_of {
            let left = self.foot_rect(Foot::Settings).right;
            let right = self.foot_rect(Foot::Lock).left;
            t.draw(dc, (left + right - t.w) / 2.0, top + (px(d.foot) - t.h) / 2.0, &dim);
        }
        Ok(())
    }
}

/// A pin of the home: its icon, or its initial on a plate, over its name; a veil under the pointer.
#[allow(clippy::too_many_arguments)]
fn home_pin(gpu: &Gpu, dc: &Dc, look: Look, k: &Skin, c: D2D_RECT_F, p: &HomePin, picture: Option<&ID2D1Bitmap1>, hot: bool, (veil, ink, dim, field): (&ID2D1Brush, &ID2D1Brush, &ID2D1Brush, &ID2D1Brush)) -> Result<()> {
    let (px, d) = (|v: f32| look.px(v), k.look.start());
    let cx = (c.left + c.right) / 2.0;
    if hot {
        k.shape(gpu, dc, rect(c.left + px(2.0), c.top + px(2.0), c.right - c.left - px(2.0) * 2.0, c.bottom - c.top - px(2.0) * 2.0), Cut::Tile, look.scale, veil, veil)?;
    }
    let icon = rect(cx - px(d.pin_icon) / 2.0, c.top + px(d.pin_top), px(d.pin_icon), px(d.pin_icon));
    match (picture, &p.letter) {
        (Some(b), _) => unsafe { dc.DrawBitmap(b, Some(&icon), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) },
        (None, Some(t)) => {
            k.shape(gpu, dc, icon, Cut::Control, look.scale, dim, field)?;
            t.draw(dc, cx - t.w / 2.0, (icon.top + icon.bottom - t.h) / 2.0, ink);
        }
        (None, None) => {}
    }
    if let Some(t) = &p.name {
        t.draw(dc, cx - t.w / 2.0, icon.bottom + px(d.pin_gap), ink);
    }
    Ok(())
}

impl crate::live::Restyle for Start {
    /// Start is laid out again the next time it opens; an open one closes.
    fn restyle(&mut self, gpu: &Gpu, _: &crate::live::Todo) -> Result<()> {
        self.close(gpu);
        self.fixed = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: &str = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\";

    fn item(name: &str, target: &str, kind: Kind) -> Item {
        Item { name: name.into(), target: target.into(), kind, icon: None, keys: Vec::new() }
    }

    #[test]
    fn letters_head_sections_but_not_open_folder_apps() {
        let items = [
            item("Excel", &format!(r"{P}Office\Excel.lnk"), Kind::App),
            item("Écran", "ms-settings:display", Kind::Setting),
            item("Office", "Office", Kind::Group),
            item("Outlook", &format!(r"{P}Outlook.lnk"), Kind::App),
            item("7-Zip", &format!(r"{P}7z.lnk"), Kind::App),
        ];
        let usage = Usage::load();
        use Line::*;
        assert_eq!(lines_of(&items, "", "", &usage), [Letter('O'), Item(2), Item(3), Letter('#'), Item(4)]);
        assert_eq!(lines_of(&items, "", "Office", &usage), [Letter('O'), Item(2), Item(0), Item(3), Letter('#'), Item(4)]);
        assert_eq!(lines_of(&items, "ecr", "", &usage), [Head(super::Head::Best), Item(1)]);
        assert_eq!(lines_of(&items, "e", "", &usage), [Head(super::Head::Best), Item(0), Head(super::Head::Settings), Item(1)]);
    }

    #[test]
    fn pins_find_their_item_by_target_then_name() {
        let items = [item("Steam", r"C:\Steam\steam.exe", Kind::App), item("Discord", r"C:\x\Discord.lnk", Kind::App), item("Son", "ms-settings:sound", Kind::Setting)];
        let pin = |name: &str, target: &str| Pin { name: name.into(), target: target.into(), process: String::new() };
        assert_eq!(item_of(&items, &pin("Valve", r"c:\steam\STEAM.exe")), Some(0));
        assert_eq!(item_of(&items, &pin("discord", r"D:\other.exe")), Some(1));
        assert_eq!(item_of(&items, &pin("Son", "ms-settings:sound")), None);
    }

    #[test]
    fn pin_cells_fill_rows_of_six() {
        let list = rect(0.0, 0.0, 600.0, 400.0);
        let c = pin_cell(list, 30.0, 78.0, 6, 7);
        assert_eq!((c.left, c.top, c.right, c.bottom), (100.0, 108.0, 200.0, 186.0));
        assert!(inside(&pin_cell(list, 30.0, 78.0, 6, 0), 50.0, 40.0));
        assert!(!inside(&pin_cell(list, 30.0, 78.0, 6, 0), 150.0, 40.0));

    }
}
