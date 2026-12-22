//! The desktop: per screen, a window under every other one. Its own surface holds the picture, drawn once per
//! picture; layers over it hold the wallpaper effects, the widgets and the now-playing block, so a gauge or a hover
//! redraws only its own part and the compositor runs the fades and the wipe. The windows are owned by Windows'
//! desktop window, so "Show desktop" leaves them in place.
use crate::{
    anim::{self, Glitch, Rates},
    bar::{pal, Look},
    boot::{Act, Item},
    doze::{Bed, Doze},
    skin::Skin,
    widgets::Font,
    fx::{self, Fx},
    groups, lang,
    media::{self, Now, Player},
    rail::{Rail, Release},
    script::{Mark, Place},
    stats::Reading,
    wall::{self, Dice},
    widgets::{Do, Kept, Movers, Sheets, Widgets},
    wipe,
};
use arasaka_ui::{D2D_RECT_F, Dc, Gpu, ID2D1Bitmap1, ID2D1Image, Ink, Instant, Piece, Pose, Seen, Slides, Surface, Text, clipped, motion, overlaps, rect, rgba, union, v};
use winrust_common::{style::Side, theme::{self, ClockDims, Corner, DeskDims, Element, Family, Tok}};
use std::{
    sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::{
            Direct2D::{Common::D2D1_COMPOSITE_MODE_SOURCE_OVER, *},
            DirectWrite::DWRITE_FONT_WEIGHT,
            Gdi::{BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, GetDC, ReleaseDC, SetDIBitsToDevice},
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{ReleaseCapture, SetCapture},
            WindowsAndMessaging::*,
        },
    },
    core::{Interface, Result, w},
};

/// The desktop's derived values.
fn dims() -> DeskDims {
    theme::global().desk()
}
/// How dim the idle makes the widgets.
const DIM: f32 = anim::IDLE_DIM;

/// How the shade over the pictures leaves on the wake `variant`: to this many screens away if it moves, its level in
/// shares of the time, and whether each level is held until the next one.
fn shading(variant: &str) -> (Option<(f32, f32)>, theme::Keys, bool) {
    let d = dims();
    match variant {
        "scan" => (Some((0.0, 1.0)), d.shade_still, true),
        "strike" => (None, d.wake_strike, true),
        "depth" => (None, d.wake_depth, false),
        _ => (None, d.wake_ramp, false),
    }
}

/// The shade `full` over a surface `w` by `h` leaving district by district, as a power grid comes back: each in two whole
/// steps, `lit` on the last, those near the middle first.
fn districts((w, h): (f32, f32), full: f32, lit: &Ink) -> Vec<Piece> {
    let d = dims().grid;
    let (cols, rows) = (d.cells.0 as f32, d.cells.1 as f32);
    let (wide, tall) = (w / cols, h / rows);
    let mut all = Vec::new();
    let mut frames = Vec::new();
    for i in 0..d.cells.0 * d.cells.1 {
        let (col, row) = ((i % d.cells.0) as f32, (i / d.cells.0) as f32);
        let band = rect(col * wide, row * tall, wide, tall);
        let far = ((col + 0.5) / cols - 0.5).hypot((row + 0.5) / rows - 0.5) * std::f32::consts::SQRT_2;
        let late = far * (1.0 - d.uneven) + theme::uneven(i, 0, 0) * d.uneven;
        let at = ((late * (d.beats - 2.0)).floor() + 1.0) / d.beats;
        let end = at + 1.0 / d.beats;
        let still = |ink: Option<Ink>, poses: Vec<Pose>| Piece { ink, band, about: (band.left, band.top), crop: false, curve: None, poses };
        all.push(still(None, vec![Pose::new(0.0, full), Pose::new(at, full * d.half), Pose::new(end, 0.0)]));
        frames.push(Piece { curve: Some(motion::ARRIVE), ..still(Some(lit.clone()), vec![Pose::new(0.0, 0.0), Pose::new(at, 0.0), Pose::new(at, 1.0), Pose::new((end + 1.0 / d.beats).min(1.0), 0.0)]) });
    }
    all.extend(frames);
    all
}

/// The shade `full` leaving as the wave out of `origin` reaches each district, in shares of a screen `w` by `h` and of
/// the wake's time: each clears smoothly under its lit frame, and a ring rides the wave's front.
fn ripple((w, h): (f32, f32), origin: (f32, f32), full: f32, (frame, ring): (&Ink, &Ink)) -> Vec<Piece> {
    let (d, spread) = (dims(), theme::global().effects().wave.0);
    let (cols, rows) = (d.grid.cells.0 as f32, d.grid.cells.1 as f32);
    let far = |(x, y): (f32, f32)| ((x - origin.0) * w).hypot((y - origin.1) * h);
    let reach = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(far).into_iter().fold(1.0, f32::max);
    let (mut all, mut frames) = (Vec::new(), Vec::new());
    for i in 0..d.grid.cells.0 * d.grid.cells.1 {
        let (col, row) = ((i % d.grid.cells.0) as f32, (i / d.grid.cells.0) as f32);
        let band = rect(col / cols, row / rows, 1.0 / cols, 1.0 / rows);
        let at = spread * far(((col + 0.5) / cols, (row + 0.5) / rows)) / reach;
        let end = (at + d.wave_clear).min(1.0);
        let still = |ink: Option<Ink>, poses: Vec<Pose>| Piece { ink, band, about: (band.left, band.top), crop: false, curve: Some(motion::ARRIVE), poses };
        all.push(still(None, vec![Pose::new(0.0, full), Pose::new(at, full), Pose::new(end, 0.0)]));
        frames.push(still(Some(frame.clone()), vec![Pose::new(0.0, 0.0), Pose::new(at, 0.0), Pose::new(at + d.wave_clear / 2.0 / 2.0, 1.0), Pose::new(end, 0.0)]));
    }
    all.extend(frames);
    // the ring's picture is a circle in a square: as large as the screen's reach, its middle on the wave's start
    let (rw, rh) = (2.0 * reach / w, 2.0 * reach / h);
    let band = rect(origin.0 - rw / 2.0, origin.1 - rh / 2.0, rw, rh);
    let poses = d.ring_keys.iter().map(|&(t, a)| Pose::new(t * spread, a).size(t, t)).collect();
    all.push(Piece { ink: Some(ring.clone()), band, about: origin, crop: false, curve: Some(theme::EVEN), poses });
    all
}

/// Posted by the wallpaper thread once the cuts are ready.
pub const WM_WALL: u32 = WM_APP + 12;
pub const T_WALL: usize = 13;
/// Disarms the shutdown button when its second click does not come.
pub const T_ARM: usize = 14;
/// Posted by the thread that reads the app groups.
pub const WM_GROUPS: u32 = WM_APP + 13;
/// Posted by the thread that watches the media session.
pub const WM_MEDIA: u32 = WM_APP + 14;
/// The end of a wipe, and the next frame of the wallpaper effects.
pub const T_WIPE: usize = 17;
pub const T_FX: usize = 18;
/// The widgets' motions, and the glitch draw every 250 ms.
pub const T_MOTION: usize = 20;
pub const T_GLITCH: usize = 21;
/// Now and then a picture flickers like a failing neon tube.
pub const T_NEON: usize = 23;
pub const T_SURGE: usize = 28;

struct Screen {
    hwnd: HWND,
    surface: Surface,
    rect: RECT,
    main: bool,
    look: Look,
    /// The picture, held only while it is drawn: the surface keeps it after that.
    wall: Option<ID2D1Bitmap1>,
    pictured: bool,
    kinds: fx::Kinds,
    /// The next picture's effects, waiting for the wipe to show it: neither picture gets the other's.
    next_kinds: Option<fx::Kinds>,
    /// The effects' half-size layer while they play.
    fx: Option<(Surface, Fx)>,
    /// The next picture, during a wipe, and its lights alone, which show before it as it fades in.
    wipe: Option<Surface>,
    lights: Option<Surface>,
    /// A black layer over the picture, for its flickers; made the first time one plays.
    veil: Option<Surface>,
    /// What the idle's rain draws on, in the veil's place, until the wake has taken it away.
    cover: Option<Surface>,
    shades: [ID2D1Brush; 3],
}

impl Screen {
    /// The next picture's layers go.
    fn drop_wipe(&mut self, gpu: &Gpu) -> Result<()> {
        [self.wipe.take(), self.lights.take()].into_iter().flatten().try_for_each(|l| gpu.drop_layer(&self.surface, l))
    }
}

pub struct Desk {
    screens: Vec<Screen>,
    /// The screen that shows the clock and the widgets, and its two layers: the widgets, and the now-playing block
    /// apart so it stays bright through the idle while it plays.
    host: usize,
    top: Option<Surface>,
    deck: Option<Surface>,
    /// The minute the clock shows.
    shown: String,
    clock: Option<Clock>,
    widgets: Option<Widgets>,
    /// Where the action buttons start, from the left of the widgets' screen; 0 at the usual place.
    acts_left: f32,
    rail: Option<Rail>,
    /// The rail holds the mouse while a button or an app may be dragged.
    held: bool,
    /// The window that carries what a drag holds under the pointer, made at the first drag, and whether it shows.
    ghost: Option<(HWND, Surface)>,
    ghost_on: bool,
    player: Option<Player>,
    /// The player's long title or artist, run by the compositor while the pointer rests on it.
    player_slides: Option<Slides>,
    raised: bool,
    /// Smart idle: the widgets dim.
    dim: bool,
    /// Screens a window takes, where no effect plays.
    busy: Vec<RECT>,
    /// A game runs, on any screen.
    calm: bool,
    /// The change of picture running.
    wiping: Option<wipe::Run>,
    /// The next pictures come over black: the same ones would change into themselves.
    blank: bool,
    sprites: (ID2D1Bitmap1, ID2D1Bitmap1),
    /// The sweeps entering the hovered action button and the opened rail button.
    act_sweep: Option<Instant>,
    rail_sweep: Option<Instant>,
    /// The glitches playing: one at a time, or every element at once in a surge.
    glitch: Vec<Glitch>,
    /// The entrance of the widgets, and of the rail's buttons, which may come later: the app groups load on a thread.
    intro: Option<Instant>,
    rail_intro: Option<Instant>,
    /// The wake from idle playing.
    woke: Option<Instant>,
    /// The idle staged as a scene, until the wake.
    doze: Option<Doze>,
    /// The Japanese accent played over the desktop.
    scene: Option<Scene>,
    /// The picture's strips a start-up throws aside, run by the compositor.
    strips: Option<Slides>,
    /// Where the docks (`true`) and the status bars stand on the widgets' screen as it starts.
    bars: Vec<(bool, D2D_RECT_F)>,
    /// The menu pinned open when idle closed it: it opens again on the wake.
    resume: Option<usize>,
    /// The rail's scrolling names, run by the compositor while the rail stands still, and the focus it stands at.
    marquee: Option<(Slides, usize)>,
    /// The gauges' fill, run by the compositor while nothing else plays on them, and the pictures it shows.
    glide: Option<Glide>,
    sheets: Option<Sheets>,
    /// The rail's menu, over the widgets, and the group and place it shows.
    menu: Option<Surface>,
    menu_shown: Option<(usize, D2D_RECT_F)>,
    /// The new minute's digits rolling: since when, the time shown before, and the new one to settle on.
    scramble: Option<(Instant, String)>,
    /// Texts with a few letters turned into signs for a moment.
    garbles: Vec<Garble>,
    /// The logo flashing in place of the time: since when, and the logo drawn at the clock's size.
    logo_at: Option<Instant>,
    logo: Option<ID2D1Bitmap1>,
    rates: Rates,
    /// What the next `T_GLITCH` starts.
    due: anim::Due,
    dice: Dice,
    /// To be drawn again once the screen shows: asked for behind an app that hides it.
    stale: bool,
}

/// A fill of the gauges on the compositor: since when it fills, what it moves, and the moments left a paint shows.
struct Glide {
    shown: Slides,
    at: Instant,
    movers: Movers,
    turns: Vec<Instant>,
}

/// A text glitching: on the widgets or on the rail's menu, the letters it turns, the signs still to show and when
/// the next one comes; at zero the text comes back.
struct Garble {
    text: Seen,
    on_menu: bool,
    spots: Vec<usize>,
    steps: usize,
    next: Instant,
}

impl Garble {
    /// What a redraw must cover: the signs may be wider than the letters they stand for.
    fn area(&self) -> D2D_RECT_F {
        let a = self.text.at;
        let g = crate::rail::grown(a);
        D2D_RECT_F { right: a.right + (a.right - a.left) * 0.5 + dims().garble_reach, ..g }
    }
}

/// Set while "Show desktop" shows the desktop: the windows are then topmost, under the bars.
static RAISED: AtomicBool = AtomicBool::new(false);

/// The screen for the widgets: the main one, or while a fullscreen app takes it the nearest free screen, the one on
/// the right on a tie. `screens`: rect, main, taken by a fullscreen app.
fn pick_host(screens: &[(RECT, bool, bool)]) -> usize {
    let main = screens.iter().position(|s| s.1).unwrap_or(0);
    let Some(&(m, _, full)) = screens.get(main) else { return 0 };
    if !full {
        return main;
    }
    let mid = |r: RECT| (r.left + r.right) / 2;
    screens.iter().enumerate().filter(|(_, s)| !s.2).min_by_key(|(_, s)| ((mid(s.0) - mid(m)).abs(), -mid(s.0))).map_or(main, |(i, _)| i)
}

/// Keeps the desktop windows under every other window and never minimized.
extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR if crate::hand(hwnd, lp) => return LRESULT(1),
        WM_MOUSEMOVE | crate::WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP | WM_MOUSEWHEEL | WM_CAPTURECHANGED => crate::desk_input(hwnd, msg, wp, lp),
        WM_SYSCOMMAND if wp.0 & 0xFFF0 == SC_MINIMIZE as usize => return LRESULT(0),
        WM_WINDOWPOSCHANGING if !RAISED.load(Relaxed) => {
            let p = unsafe { &mut *(lp.0 as *mut WINDOWPOS) };
            p.hwndInsertAfter = HWND_BOTTOM;
            p.flags &= !SWP_NOZORDER;
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// A desktop window over the whole of `r`, owned by Windows' desktop window.
fn desk_window(r: RECT, style: WINDOW_EX_STYLE) -> Result<HWND> {
    let owner = HWND(OWNER.load(Relaxed) as *mut _);
    unsafe {
        CreateWindowExW(
            style | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("ArasakaDesk"), w!("ArasakaOS Desktop"), WS_POPUP,
            r.left, r.top, r.right - r.left, r.bottom - r.top, Some(owner).filter(|o| !o.is_invalid()), None, Some(GetModuleHandleW(None)?.into()), None,
        )
    }
}

/// Shows a desktop window under every other one.
pub fn to_bottom(hwnd: HWND) {
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

fn draw_wall(dc: &Dc, s: &Screen) -> Result<()> {
    let (w, h) = (s.surface.w as f32, s.surface.h as f32);
    unsafe {
        dc.Clear(Some(&rgba(0, 1.0)));
        if let Some(b) = &s.wall {
            dc.DrawBitmap(b, Some(&rect(0.0, 0.0, w, h)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        }
        for b in &s.shades {
            dc.FillRectangle(&rect(0.0, 0.0, w, h), b);
        }
    }
    Ok(())
}

/// The darker corners and sides over every picture, as the previous theme's: the widgets read on a bright one.
fn shades(gpu: &Gpu, w: f32, h: f32) -> Result<[ID2D1Brush; 3]> {
    let (clear, d) = (rgba(0, 0.0), dims());
    let ((ax, ay, aa), (bx, by, ba), (left, from, to, right)) = (d.corner, d.corner2, d.sides);
    Ok([
        gpu.radial(w, 0.0, w * ax, h * ay, &[(0.0, rgba(0, aa)), (1.0, clear)])?,
        gpu.radial(0.0, 0.0, w * bx, h * by, &[(0.0, rgba(0, ba)), (1.0, clear)])?,
        gpu.gradient(0.0, 0.0, w, 0.0, &[(0.0, rgba(0, left)), (from, clear), (to, clear), (1.0, rgba(0, right))])?,
    ])
}

/// The drag's ghost: never in the way of the pointer, never active.
extern "system" fn ghost_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn ghost_window() -> Result<HWND> {
    unsafe {
        let inst = GetModuleHandleW(None)?;
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(ghost_proc), hInstance: inst.into(), lpszClassName: w!("ArasakaGhost"), ..Default::default() });
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            w!("ArasakaGhost"), w!(""), WS_POPUP,
            0, 0, 1, 1, None, None, Some(inst.into()), None,
        )
    }
}

/// The Progman the desktop windows belong to, and die with: none when Explorer is about to be ended.
static OWNER: AtomicIsize = AtomicIsize::new(0);

/// What a desk let go of leaves for the one made after it.
pub struct Left {
    reading: Option<Reading>,
    media: Option<Now>,
    groups: Option<(Vec<groups::Group>, i32)>,
    focus: usize,
}

/// The desktop windows went with the Explorer that owned them: the shell starts again, its windows unowned.
pub fn orphaned() -> bool {
    let o = OWNER.load(Relaxed);
    o != 0 && !unsafe { IsWindow(Some(HWND(o as *mut _))) }.as_bool()
}

impl Desk {
    /// `screens`: rect, main screen, look; from left to right.
    pub fn new(gpu: &Gpu, screens: &[(RECT, bool, Look)]) -> Result<Self> {
        unsafe {
            let inst = GetModuleHandleW(None)?;
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: w!("ArasakaDesk"), hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() });
            let progman = FindWindowW(w!("Progman"), None).ok().filter(|_| !winrust_common::settings::replaces_explorer());
            OWNER.store(progman.map_or(0, |h| h.0 as isize), Relaxed);
            let mut out = Vec::new();
            for &(r, main, look) in screens {
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                let hwnd = desk_window(r, WS_EX_NOREDIRECTIONBITMAP)?;
                let shades = shades(gpu, w as f32, h as f32)?;
                out.push(Screen { hwnd, surface: gpu.surface(hwnd, w as u32, h as u32)?, rect: r, main, look, wall: None, pictured: false, kinds: fx::Kinds::default(), next_kinds: None, fx: None, wipe: None, lights: None, veil: None, cover: None, shades });
            }
            let host = out.iter().position(|s| s.main).unwrap_or(0);
            let widgets = out.get(host).map(|s| Widgets::new(gpu, s.look, s.surface.w as f32, s.surface.h as f32)).transpose()?;
            let d = dims();
            let sprites = (fx::sprite(gpu, winrust_common::style::mix(d.glare, crate::bar::pal::ink(), d.dust_ink))?, fx::sprite(gpu, winrust_common::style::mix(crate::bar::pal::red(), d.glare, d.ember_white))?);
            let mut me = Self { screens: out, host, top: None, deck: None, shown: String::new(), clock: None, widgets, acts_left: 0.0, rail: None, held: false, ghost: None, ghost_on: false, player: None, player_slides: None, raised: false, dim: false, busy: Vec::new(), calm: false, wiping: None, blank: false, sprites, act_sweep: None, rail_sweep: None, glitch: Vec::new(), intro: None, rail_intro: None, woke: None, doze: None, scene: None, strips: None, bars: Vec::new(), resume: None, menu: None, menu_shown: None, marquee: None, glide: None, sheets: None, scramble: None, garbles: Vec::new(), logo_at: None, logo: None, rates: Rates::new(), due: anim::Due::default(), dice: Dice::new(), stale: false };
            me.make_layers(gpu)?;
            Ok(me)
        }
    }

    fn make_layers(&mut self, gpu: &Gpu) -> Result<()> {
        let Some(s) = self.screens.get(self.host) else { return Ok(()) };
        crate::glass::desk_on(s.rect);
        let menu = gpu.layer(&s.surface, s.surface.w, s.surface.h, true, None)?;
        let top = gpu.layer(&s.surface, s.surface.w, s.surface.h, true, Some(&menu))?;
        // the text glitch picks its words on these
        menu.noted.set(true);
        top.noted.set(true);
        self.deck = Some(gpu.layer(&s.surface, s.surface.w, s.surface.h, true, Some(&top))?);
        (self.top, self.menu, self.menu_shown) = (Some(top), Some(menu), None);
        Ok(())
    }

    pub fn show(&self) {
        for s in &self.screens {
            to_bottom(s.hwnd);
        }
    }

    /// Plays the accent `place` shows over the widgets' screen for `ms`; `boot`: with the wordmark.
    fn play(&mut self, gpu: &Gpu, place: Place, boot: bool, ms: f32) -> Result<()> {
        self.drop_strips(gpu)?;
        let Some(s) = self.screens.get(self.host) else { return Ok(()) };
        let old = self.scene.take().map(|s| s.area);
        self.scene = Scene::new(gpu, place, boot, s.surface.w as f32, s.surface.h as f32, s.look.scale, ms)?;
        if let Some(a) = old {
            self.repaint(gpu, a)?;
        }
        Ok(())
    }

    /// The picture's torn strips go: at the end of their scene, or with it.
    fn drop_strips(&mut self, gpu: &Gpu) -> Result<()> {
        drop_on(gpu, self.screens.get(self.host).map(|s| &s.surface), self.strips.take())
    }

    /// The session unlocked: the accent of the lock screen leaves.
    pub fn unlocked(&mut self, gpu: &Gpu) -> Result<()> {
        let l = theme::of(Element::Clock);
        self.play(gpu, Place::Lock, false, l.ms(Tok::Deploy) + l.ms(Tok::Lift))
    }

    /// The first show: the desktop comes out of the dark the way its slot picks, the widgets with it. `bars`: where the
    /// docks (`true`) and the status bars stand on the screens.
    pub fn boot(&mut self, gpu: &Gpu, bars: &[(bool, RECT)]) -> Result<()> {
        if !crate::config::animation("boot") {
            return Ok(());
        }
        let (variant, ms) = anim::boot_play();
        for (_, s) in self.screens.iter().enumerate().filter(|(i, _)| *i != self.host) {
            anim::uncover(gpu, &s.surface, |c| c.wall)?;
        }
        if let (Some(d), Some(s), "cascade") = (&self.deck, self.screens.get(self.host), variant) {
            let ((delay, took), k) = (anim::intro_slot(&anim::Part::Player), ms / anim::intro_end());
            let side = if matches!(theme::layout().player, theme::Corner::TopLeft | theme::Corner::BottomLeft) { -1.0 } else { 1.0 };
            gpu.slide(d, side * s.look.px(dims().slide_in), 0.0, took * k, delay * k)?;
            gpu.fade(d, 0.0, 1.0, took * k, delay * k)?;
        } else if let Some(d) = self.deck.as_ref().filter(|_| theme::boot_cues(variant).is_some()) {
            anim::uncover(gpu, d, |c| c.parts.player)?;
        }
        self.intro = Some(Instant::now());
        self.rail_intro = self.rail.as_ref().and(self.intro);
        self.play(gpu, Place::Boot, true, ms)?;
        let Some(s) = self.screens.get(self.host) else { return Ok(()) };
        let here = |r: &RECT| r.left >= s.rect.left && r.right <= s.rect.right && r.top >= s.rect.top && r.bottom <= s.rect.bottom;
        self.bars = bars.iter().filter(|(_, r)| here(r)).map(|&(dock, r)| (dock, rect((r.left - s.rect.left) as f32, (r.top - s.rect.top) as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32))).collect();
        if let (Some(b), Some(deck)) = (self.scene.as_ref().and_then(|s| s.act.as_ref()).and_then(Act::bands), &self.deck) {
            // right over the picture: a change of picture and its effects play over them
            let under = s.fx.as_ref().map_or(deck, |f| &f.0);
            self.strips = Some(gpu.strips(&s.surface, under, &b.strips(ms))?);
        }
        Ok(())
    }

    /// How far the entrance started `at` is, on its own times whatever the speed picked; it plays with the picture's
    /// bands when they play late.
    fn intro_ms(at: Option<Instant>) -> Option<f32> {
        let (variant, ms) = anim::boot_play();
        let ((from, long), ms) = (theme::bands_run(variant), ms.max(1.0));
        at.map(|a| (ms_since(a) - from * ms) * anim::intro_end() / (ms * long))
    }

    /// Draws new pictures (`fresh`) or the ones on screen last time, in the background; `done` hears WM_WALL.
    /// `remember`: keeps the draw for the next start.
    pub fn load(&self, fresh: bool, remember: bool, done: HWND) {
        wall::load(self.screens.iter().map(|s| (s.rect, s.main)).collect(), fresh, remember, false, done, WM_WALL);
    }

    /// The pictures on screen once more, as pixels; `done` hears `msg`, and `stills` takes them.
    pub fn load_stills(&self, done: HWND, msg: u32) {
        wall::load(self.screens.iter().map(|s| (s.rect, s.main)).collect(), false, false, false, done, msg);
    }

    /// Each screen's picture, with the widgets on it, as a plain window under every other one, for while no graphics device
    /// draws the desktop.
    pub fn stills(&mut self, gpu: &Gpu, out: &mut Vec<HWND>) -> Result<()> {
        let Some((cuts, _)) = wall::READY.lock().unwrap().take() else { return Ok(()) };
        for (i, c) in cuts.into_iter().enumerate().take(self.screens.len()) {
            self.screens[i].wall = c.map(|c| gpu.bitmap(c.w, c.h, &c.pixels)).transpose()?;
            let s = &self.screens[i];
            let pixels = gpu.snapshot(s.surface.w, s.surface.h, |dc| {
                draw_wall(dc, s)?;
                if i != self.host {
                    return Ok(());
                }
                draw_widgets(gpu, dc, self.clock.as_ref().map(|c| (c, Face::Time)), &self.widgets, self.rail.as_ref().map(|r| (r, false)), (None, None, 1.0), None)?;
                self.player.as_ref().map_or(Ok(()), |p| p.paint(gpu, dc, false))
            });
            self.screens[i].wall = None;
            let (s, pixels) = (&self.screens[i], pixels?);
            let hwnd = desk_window(s.rect, WINDOW_EX_STYLE::default())?;
            out.push(hwnd);
            unsafe {
                to_bottom(hwnd);
                let dc = GetDC(Some(hwnd));
                let (w, h) = (s.surface.w as i32, s.surface.h as i32);
                let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: u32::BITS as u16, ..Default::default() }, ..Default::default() };
                SetDIBitsToDevice(dc, 0, 0, w as u32, h as u32, 0, 0, 0, h as u32, pixels.as_ptr().cast(), &info, DIB_RGB_COLORS);
                ReleaseDC(Some(hwnd), dc);
            }
        }
        Ok(())
    }

    /// The pictures on screen again, from black, through the transition; `done` hears WM_WALL.
    pub fn replay_wall(&mut self, done: HWND) {
        self.blank = true;
        self.load(false, false, done);
    }

    /// Blurs the pictures on screen for glass once an element takes it, or lets the copies go once none uses it.
    pub fn sync_glass(&self, done: HWND) {
        match (crate::glass::used(), crate::glass::made()) {
            (true, false) => wall::load(self.screens.iter().map(|s| (s.rect, s.main)).collect(), false, false, true, done, WM_WALL),
            (false, true) => crate::glass::drop_all(),
            _ => {}
        }
    }

    /// Reads the app groups in the background; `done` hears WM_GROUPS.
    pub fn load_groups(&self, done: HWND) {
        if let Some(s) = self.screens.get(self.host) {
            groups::load(s.look.px(groups::ICON).round() as i32, done, WM_GROUPS);
        }
    }

    /// Watches what plays; `done` hears WM_MEDIA.
    pub fn watch_media(&self, done: HWND) {
        if let Some(s) = self.screens.get(self.host) {
            media::watch(crate::widgets::sized(s.look, Element::Player).px(theme::of(Element::Player).player().cover).round() as i32, done, WM_MEDIA);
        }
    }

    /// A new read of the media session.
    pub fn media(&mut self, gpu: &Gpu) -> Result<()> {
        let Some(now) = media::READY.lock().unwrap().take() else { return Ok(()) };
        self.show_media(gpu, now)
    }

    fn show_media(&mut self, gpu: &Gpu, now: Option<Now>) -> Result<()> {
        self.drop_player_slides(gpu)?;
        let Some(s) = self.screens.get(self.host) else { return Ok(()) };
        let old = self.player.take();
        let before = old.as_ref().map(Player::area);
        let was_playing = old.as_ref().is_some_and(Player::playing);
        self.player = now.filter(|_| crate::config::widget("player")).map(|n| Player::new(gpu, s.look, s.surface.w as f32, s.surface.h as f32, n, old)).transpose()?;
        self.stack_player();
        let after = self.player.as_ref().map(Player::area);
        let playing = self.player.as_ref().is_some_and(Player::playing);
        if self.dim && playing != was_playing
            && let Some(d) = &self.deck
        {
            let (from, to) = if playing { (DIM, 1.0) } else { (1.0, DIM) };
            gpu.fade(d, from, to, theme::of(Element::Player).get(Tok::Deploy), 0.0)?;
        }
        self.sync_player(gpu)?;
        self.stack_rail(gpu)?;
        match (before, after) {
            (Some(a), Some(b)) => self.repaint_deck(gpu, union(a, b)),
            (Some(a), None) | (None, Some(a)) => self.repaint_deck(gpu, a),
            (None, None) => Ok(()),
        }
    }

    /// Moves the track position on, once a second while it plays.
    pub fn media_tick(&mut self, gpu: &Gpu) -> Result<()> {
        match &self.player {
            // a track without a length shows no time
            Some(p) if p.playing() && p.now.dur > 0.0 => {
                let part = p.area();
                self.repaint_deck(gpu, part)
            }
            _ => Ok(()),
        }
    }

    /// The groups are read: shows the rail. While the mouse holds one of its entries they wait for the button to come up.
    pub fn take_groups(&mut self, gpu: &Gpu) -> Result<()> {
        if self.rail.as_ref().is_some_and(Rail::pressed) {
            return Ok(());
        }
        let Some((list, px)) = groups::READY.lock().unwrap().take().filter(|_| crate::config::widget("rail")) else { return Ok(()) };
        let Some(s) = self.screens.get(self.host) else { return Ok(()) };
        let old = self.rail.as_ref().map(Rail::area);
        let mut rail = Rail::new(gpu, s.look, s.surface.w as f32, s.surface.h as f32, list, px)?;
        if let Some(old) = &self.rail {
            rail.follow(gpu, old)?;
        }
        let part = old.map_or(rail.area(), |o| union(o, rail.area()));
        // the first rail during the entrance comes in as it would have
        if old.is_none() && self.intro.is_some() {
            self.rail_intro = if theme::boot_cues(anim::boot_play().0).is_some() { self.intro } else { Some(Instant::now()) };
        }
        self.drop_marquee(gpu)?;
        self.rail = Some(rail);
        self.repaint(gpu, part)?;
        self.sync_marquee(gpu)?;
        self.paint_menu(gpu)
    }

    /// The cuts are ready: shows them, with a wipe when pictures were already on screen. True when a wipe started:
    /// `end_wipe` must follow once it is over. `animate` off (the snapshot) also keeps the pictures for a later draw.
    pub fn take(&mut self, gpu: &Gpu, animate: bool) -> Result<bool> {
        let Some((cuts, glass_only)) = wall::READY.lock().unwrap().take() else { return Ok(false) };
        // one upload for the glass and the screen
        let walls = cuts.iter().map(|c| c.as_ref().map(|c| gpu.bitmap(c.w, c.h, &c.pixels)).transpose()).collect::<Result<Vec<_>>>()?;
        crate::glass::set(gpu, self.screens.iter().zip(&cuts).zip(&walls).filter_map(|((s, c), b)| Some((s.rect, c.as_ref()?, b.as_ref()?))))?;
        if let Some(r) = &mut self.rail {
            r.reink(gpu)?;
        }
        if let Some(w) = &mut self.widgets {
            w.lay_acts(gpu)?;
        }
        if glass_only {
            return self.relayout(gpu).map(|_| false);
        }
        if self.wiping.take().is_some() {
            self.end_wipe(gpu)?;
        }
        let (mut wiping, mut glazes, blank) = (false, false, std::mem::take(&mut self.blank));
        let wipe = animate && crate::config::animation("wipe");
        let style = wipe::pick(crate::config::wipe_style(), &mut self.dice);
        for (i, (c, wall)) in cuts.into_iter().zip(walls).enumerate() {
            let (Some(c), Some(wall)) = (c, wall) else { continue };
            let Some(s) = self.screens.get_mut(i) else { break };
            let first = !std::mem::replace(&mut s.pictured, true);
            s.wall = Some(wall);
            let kinds = fx::kinds(&c.name);
            if first || !wipe || self.calm || self.busy.contains(&s.rect) {
                s.kinds = kinds;
                glazes |= i == self.host;
                // a wipe still running here would end on a surface drawn without its picture
                s.drop_wipe(gpu)?;
                let s = &self.screens[i];
                gpu.frame(&s.surface, |dc| draw_wall(dc, s))?;
                if animate {
                    self.screens[i].wall = None;
                }
                continue;
            }
            self.start_wipe(gpu, i, style)?;
            let s = &mut self.screens[i];
            if blank {
                gpu.frame(&s.surface, |dc| unsafe { Ok(dc.Clear(Some(&rgba(0, 1.0)))) })?;
            }
            (s.kinds, s.next_kinds) = (fx::Kinds::default(), Some(kinds));
            wiping = true;
        }
        if wiping {
            let fulls = self.screens.iter().map(|s| match &s.wipe {
                Some(_) if wipe::pictured(style) => gpu.offscreen(s.surface.w, s.surface.h, |dc| draw_wall(dc, s)).map(Some),
                _ => Ok(None),
            });
            let mut run = wipe::Run::new(gpu, style, fulls.collect::<Result<_>>()?, &mut self.dice)?;
            // the widgets' own screen has its picture already, or keeps the one it had
            run.glazed = self.screens.get(self.host).is_none_or(|s| s.wipe.is_none());
            self.wiping = Some(run);
        }
        self.sync_fx(gpu)?;
        if self.clock.is_none() {
            self.paint(gpu)?;
        } else if glazes {
            self.reglaze(gpu)?;
        }
        gpu.trim();
        Ok(wiping)
    }

    /// Draws the widgets again in the glass and the ink of the picture now behind them.
    fn reglaze(&mut self, gpu: &Gpu) -> Result<()> {
        self.stale = self.host_busy();
        if self.stale {
            return Ok(());
        }
        gpu.together(|| {
            // the names scrolling there hold the ink of the picture before
            self.drop_marquee(gpu)?;
            self.paint(gpu)?;
            self.sync_marquee(gpu)
        })
    }

    /// At `p` of the change, the new picture stands behind the widgets that show it through glass or take their ink from it.
    fn behind(&self, run: &wipe::Run, p: f32) -> bool {
        let Some(s) = self.screens.get(self.host) else { return false };
        let areas = self.clock.as_ref().map(Clock::area).into_iter().chain(self.rail.as_ref().map(Rail::area));
        let Some(a) = areas.reduce(union) else { return false };
        if run.style == "band" { self.band_at(s, p) >= a.right + a.bottom } else { run.behind(p, a.right, s.surface.w as f32) }
    }

    /// The next picture on a layer of its own: empty until the band or the cut reaches it, or whole and fading in.
    fn start_wipe(&mut self, gpu: &Gpu, i: usize, style: &str) -> Result<()> {
        // under the effects and the player: the picture changes behind everything on the desktop
        let under = self.screens[i].fx.as_ref().map(|f| &f.0).or(if i == self.host { self.deck.as_ref() } else { None });
        let s = &self.screens[i];
        let pic = gpu.layer(&s.surface, s.surface.w, s.surface.h, false, under)?;
        let mut lights = None;
        if style == "fade" {
            let (d, ms) = (theme::global().change(), wipe::ms(style));
            let first = gpu.layer(&s.surface, s.surface.w, s.surface.h, false, Some(&pic))?;
            gpu.fade(&first, 0.0, 1.0, ms * d.dark_from, 0.0)?;
            gpu.fade(&pic, 0.0, 1.0, ms * (1.0 - d.dark_from), ms * d.dark_from)?;
            gpu.frame(&pic, |dc| draw_wall(dc, s))?;
            let whole = gpu.offscreen(s.surface.w, s.surface.h, |dc| draw_wall(dc, s))?;
            let bright = wipe::lights(gpu, whole)?;
            gpu.frame(&first, |dc| unsafe {
                dc.Clear(Some(&rgba(0, 0.0)));
                Ok(dc.DrawImage(&bright, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER))
            })?;
            lights = Some(first);
        } else {
            gpu.frame(&pic, |dc| unsafe { Ok(dc.Clear(Some(&rgba(0, 0.0)))) })?;
        }
        let s = &mut self.screens[i];
        s.drop_wipe(gpu)?;
        (s.wipe, s.lights) = (Some(pic), lights);
        Ok(())
    }

    /// One frame of the wipe: the time to the next one, or `None` once it is over.
    pub fn wipe_tick(&mut self, gpu: &Gpu) -> Result<Option<u32>> {
        let Some(run) = self.wiping.as_mut() else { return Ok(None) };
        // a window, the idle, the lock or a game taking a screen ends the change at once
        let cut = self.dim || self.calm || self.screens.iter().any(|s| s.wipe.is_some() && self.busy.contains(&s.rect));
        let (style, p) = (run.style, if cut { 1.0 } else { run.advance() });
        let d = dims();
        let glazes = self.wiping.as_ref().is_some_and(|r| !r.glazed && (p >= 1.0 || self.behind(r, p)));
        self.wiping.iter_mut().for_each(|r| r.glazed |= glazes);
        if p < 1.0 {
            let next = match style {
                // the compositor runs the fade: the ticks only wait for its end
                "fade" => d.fade_ms,
                "glitch" => {
                    self.cut_frame(gpu, p)?;
                    d.cut_ms.0 + self.dice.below(d.cut_ms.1 as usize) as u32
                }
                "band" => {
                    self.band_frame(gpu, p)?;
                    d.frame_ms
                }
                _ => {
                    if let Some(run) = self.wiping.as_mut() {
                        run.frame(gpu, self.screens.iter().map(|s| s.wipe.as_ref()), p)?;
                    }
                    d.frame_ms
                }
            };
            if glazes {
                self.reglaze(gpu)?;
            }
            return Ok(Some(next));
        }
        self.wiping = None;
        self.end_wipe(gpu)?;
        if glazes {
            self.reglaze(gpu)?;
        }
        // the new picture's effects start once it covers the screen: the caller runs `fx_tick`
        self.sync_fx(gpu)?;
        Ok(None)
    }

    /// Where the band is on screen `s` at `p`: its leading edge runs along x + y = this, in the screen's own pixels.
    fn band_at(&self, s: &Screen, p: f32) -> f32 {
        let k = if p < 0.5 { 4.0 * p * p * p } else { 1.0 - (-2.0 * p + 2.0).powi(3) / 2.0 };
        let (x0, y0) = (self.screens.iter().map(|s| s.rect.left).min().unwrap_or(0), self.screens.iter().map(|s| s.rect.top).min().unwrap_or(0));
        let (x1, y1) = (self.screens.iter().map(|s| s.rect.right).max().unwrap_or(0), self.screens.iter().map(|s| s.rect.bottom).max().unwrap_or(0));
        let sc = s.surface.w as f32 / (s.rect.right - s.rect.left).max(1) as f32;
        (k * ((x1 - x0 + y1 - y0) as f32 + dims().band) - (s.rect.left - x0 + s.rect.top - y0) as f32) * sc
    }

    /// A red band at 45 degrees crosses all the screens as one picture, the new one revealed behind it.
    fn band_frame(&self, gpu: &Gpu, p: f32) -> Result<()> {
        let d = dims();
        for s in &self.screens {
            let Some(pic) = &s.wipe else { continue };
            let sc = s.surface.w as f32 / (s.rect.right - s.rect.left).max(1) as f32;
            let e = self.band_at(s, p);
            let (w, h, band) = (s.surface.w as f32, s.surface.h as f32, d.band * sc);
            gpu.frame(pic, |dc| {
                unsafe { dc.Clear(Some(&rgba(0, 0.0))) };
                if e <= 0.0 {
                    return Ok(());
                }
                let shown = gpu.polygon(&[v(0.0, 0.0), v(e, 0.0), v(e - h, h), v(0.0, h)])?;
                clipped(dc, &shown.cast()?, |dc| unsafe {
                    if let Some(b) = &s.wall {
                        dc.DrawBitmap(b, Some(&rect(0.0, 0.0, w, h)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                    }
                    for b in &s.shades {
                        dc.FillRectangle(&rect(0.0, 0.0, w, h), b);
                    }
                    Ok(())
                })?;
                let strip = gpu.polygon(&[v(e - band, 0.0), v(e, 0.0), v(e - h, h), v(e - band - h, h)])?;
                let (a, b) = ((e - band) / 2.0, e / 2.0);
                let ([s0, s1, s2], [a0, a1]) = (d.band_stops, d.band_alpha);
                let glow = gpu.gradient(a, a, b, b, &[(0.0, rgba(pal::red(), 0.0)), (s0, rgba(pal::red(), a0)), (s1, rgba(pal::red(), a1)), (s2, rgba(d.glare, 1.0))])?;
                unsafe { dc.FillGeometry(&strip, &glow, None) };
                // a thread before it, cuts after it
                for &(off, wide, light) in theme::global().change().slits {
                    let (x, wide) = (e + off * sc, wide * sc);
                    if let Some(run) = &self.wiping {
                        unsafe { dc.DrawLine(v(x + wide, -wide), v(x - h - wide, h + wide), run.red(light), wide * std::f32::consts::FRAC_1_SQRT_2, None) };
                    }
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    /// The glitch cut: the new picture flickers in over the old one, torn into strips thrown sideways with its red and
    /// its cyan apart, some kept thinner on the next frame, steadier as it goes.
    fn cut_frame(&mut self, gpu: &Gpu, p: f32) -> Result<()> {
        let Some(run) = &mut self.wiping else { return Ok(()) };
        let (dice, d, m) = (&mut self.dice, dims(), theme::global().change());
        let old = std::mem::take(&mut run.rips);
        for (i, s) in self.screens.iter().enumerate() {
            let Some(pic) = &s.wipe else { continue };
            let (w, h) = (s.surface.w as f32, s.surface.h as f32);
            let line = (h / d.cut_lines).max(1.0);
            let mut torn: Vec<wipe::Rip> = old.iter().filter(|r| r.screen == i && dice.unit() < m.kept.0).map(|r| wipe::Rip { h: r.h * m.kept.1, way: -r.way, ..*r }).collect();
            // whole frames, then fewer tears, as the cut goes
            let whole = dice.below(100) < (d.cut_whole + 100.0 * p) as usize;
            let tears = if p < m.spark { 1 + dice.below(2 + (d.cut_tears * (1.0 - p)) as usize) } else { 0 };
            for _ in 0..tears {
                let y = dice.below(h as usize) as f32 / h;
                let th = d.tear_h.0 + dice.below((d.tear_h.1 * 1000.0) as usize) as f32 / 1000.0;
                torn.push(wipe::Rip { screen: i, y, h: th, way: 2.0 * dice.unit() - 1.0 });
            }
            gpu.frame(pic, |dc| {
                if whole {
                    draw_wall(dc, s)?;
                } else {
                    unsafe { dc.Clear(Some(&rgba(0, 0.0))) };
                }
                for rip in &torn {
                    let dx = (rip.way * w * d.tear_shift * (1.0 - p)).round();
                    let split = (w * d.tear_split * (1.0 - p)).max(line).round();
                    run.strip(dc, i, ((rip.y * h).round(), (rip.h * h).round()), dx, split);
                }
                Ok(())
            })?;
            run.rips.extend(torn);
        }
        Ok(())
    }

    /// The wipe is over: the new picture goes into the screen's own surface and its layer goes.
    fn end_wipe(&mut self, gpu: &Gpu) -> Result<()> {
        for s in &mut self.screens {
            if s.wipe.is_none() {
                continue;
            }
            if let Some(k) = s.next_kinds.take() {
                s.kinds = k;
            }
            gpu.frame(&s.surface, |dc| draw_wall(dc, s))?;
            s.wall = None;
            s.drop_wipe(gpu)?;
        }
        gpu.trim();
        Ok(())
    }

    /// The screens a window takes: nothing is drawn under it. `calm`: a game runs, what only adorns stops on the others.
    pub fn set_busy(&mut self, gpu: &Gpu, busy: Vec<RECT>, calm: bool) -> Result<bool> {
        if busy == self.busy && calm == self.calm {
            return Ok(false);
        }
        (self.busy, self.calm) = (busy, calm);
        if self.stale && !self.host_busy() {
            self.redraw(gpu)?;
        }
        self.sync_marquee(gpu)?;
        self.sync_fx(gpu)
    }

    /// Starts or stops each screen's effects; true when some play, so the caller runs `fx_tick`.
    fn sync_fx(&mut self, gpu: &Gpu) -> Result<bool> {
        let on = crate::config::animation("fx");
        let mut any = false;
        for i in 0..self.screens.len() {
            let s = &self.screens[i];
            let play = on && s.kinds.any() && !self.still_on(&s.rect);
            match (&s.fx, play) {
                (Some((_, f)), true) if f.kinds == s.kinds => any = true,
                (None, false) => {}
                _ => {
                    let s = &mut self.screens[i];
                    if let Some((layer, _)) = s.fx.take() {
                        gpu.drop_layer(&s.surface, layer)?;
                    }
                    if play {
                        let (w, h) = (s.surface.w / 2, s.surface.h / 2);
                        let under = if i == self.host { self.deck.as_ref() } else { None };
                        let layer = gpu.layer(&s.surface, w, h, false, under)?;
                        gpu.stretch(&layer, 2.0, 0.0)?;
                        s.fx = Some((layer, Fx::new(s.kinds, w as f32, h as f32)));
                        any = true;
                    }
                }
            }
        }
        Ok(any)
    }

    /// One frame of the effects; the time to the next one in ms, or `None` when none plays.
    pub fn fx_tick(&mut self, gpu: &Gpu) -> Result<Option<u32>> {
        let mut next: Option<u32> = None;
        for s in &mut self.screens {
            let Some((layer, f)) = &mut s.fx else { continue };
            let was_resting = f.resting();
            let wait = f.step();
            if !(was_resting && f.resting()) {
                gpu.frame(layer, |dc| f.draw(gpu, dc, &self.sprites.0, &self.sprites.1))?;
            }
            next = Some(next.map_or(wait, |n: u32| n.min(wait)));
        }
        Ok(next)
    }

    /// Redraws once the minute changed; the new minute's digits roll into place. The caller runs `motion_tick` after.
    pub fn tick(&mut self, gpu: &Gpu) -> Result<()> {
        let t = crate::local_time();
        let Some(s) = self.screens.get(self.host) else { return Ok(()) };
        // nothing is drawn behind an app that hides the screen: the clock catches up on the first tick it shows
        if lang::time(&t) == self.shown || self.busy.contains(&s.rect) {
            return Ok(());
        }
        let old = self.shown.clone();
        let was = self.new_clock(gpu)?;
        // a clock that keeps its place is all that changes
        match was.filter(|&w| self.clock.as_ref().is_some_and(|c| c.area() == w)) {
            Some(part) => self.repaint(gpu, part)?,
            None => self.paint_around(gpu, was)?,
        }
        if self.intro.is_none() && !self.dim && !self.calm && crate::config::animation("glitch") && self.clock.is_some() {
            self.scramble = Some((Instant::now(), old));
        }
        Ok(())
    }

    /// Draws every widget, each in its own part of the layer.
    pub fn paint(&mut self, gpu: &Gpu) -> Result<()> {
        let was = self.new_clock(gpu)?;
        self.paint_around(gpu, was)
    }

    /// The clock built again for the time now; where the one before stood.
    fn new_clock(&mut self, gpu: &Gpu) -> Result<Option<D2D_RECT_F>> {
        let t = crate::local_time();
        let (shown, date) = (lang::time(&t), lang::long_date(&t).to_uppercase());
        let old = self.clock.as_ref().map(Clock::area);
        // the time counts as shown once its clock is built: a failed build is tried again on the next tick
        self.clock = self.screens.get(self.host).filter(|_| crate::config::widget("clock")).map(|s| Clock::new(gpu, s.look, s.surface.w as f32, s.surface.h as f32, &shown, &date)).transpose()?;
        (self.shown, self.scramble) = (shown, None);
        Ok(old)
    }

    /// Every widget drawn around the clock just built; `was`: where the one before stood, which a clock turned off
    /// leaves to clear.
    fn paint_around(&mut self, gpu: &Gpu, was: Option<D2D_RECT_F>) -> Result<()> {
        let mut parts: Vec<D2D_RECT_F> = self.clock.as_ref().map(Clock::area).into_iter().chain(was).reduce(union).into_iter().collect();
        if let Some(w) = &mut self.widgets {
            // from the top down in a corner: the clock, the action buttons, the gauges
            let acts_head = self.clock.as_ref().filter(|c| !c.low && theme::layout().actions == theme::layout().clock).map_or(0.0, |c| c.under() + 2.0 * c.look.gap);
            let before = w.acts_area();
            if w.acts_head != acts_head {
                w.acts_head = acts_head;
                w.lay_acts(gpu)?;
            }
            let clock = self.clock.as_ref().filter(|c| c.right != w.gauges_left && !c.low).map_or(0.0, |c| c.under() + 2.0 * c.look.gap);
            w.top = clock.max(w.acts_under());
            parts.extend([union(before, w.acts_area()), w.gauges_area()]);
        }
        parts.extend(self.rail.as_ref().map(Rail::area));
        for p in parts {
            self.repaint(gpu, p)?;
        }
        self.sync_glide(gpu, false)?;
        self.stack_rail(gpu)?;
        match self.player.as_ref().map(Player::area) {
            Some(a) => self.repaint_deck(gpu, a),
            None => Ok(()),
        }
    }

    /// Draws the whole widgets' layer again from scratch, after what may have left pixels nothing redraws: the clock set
    /// to another time, the screens coming back from sleep or the lock, a wake cut short.
    pub fn redraw(&mut self, gpu: &Gpu) -> Result<()> {
        self.stale = self.host_busy();
        if self.stale {
            return Ok(());
        }
        self.glitch.clear();
        self.paint_anew(gpu)
    }

    /// Draws the widgets' and the player's layers on new surfaces: drawing over all of the old ones to clear them would
    /// keep two whole screens of video memory.
    fn paint_anew(&mut self, gpu: &Gpu) -> Result<()> {
        gpu.together(|| {
            [&mut self.top, &mut self.deck].into_iter().flatten().try_for_each(|l| gpu.renew(l))?;
            self.paint(gpu)?;
            self.scene.as_ref().map_or(Ok(()), |s| self.repaint(gpu, s.area))
        })
    }

    /// Where the widgets' layer has something to show.
    fn widget_parts(&self) -> Vec<D2D_RECT_F> {
        let widgets = self.widgets.iter().flat_map(|w| [w.gauges_area(), w.acts_area()]);
        self.clock.as_ref().map(Clock::area).into_iter().chain(widgets).chain(self.rail.as_ref().map(Rail::area)).chain(self.scene.as_ref().map(|s| s.area)).collect()
    }

    /// The elements a staged start-up brings in, where they stand now and when they come.
    fn staged(&self) -> Vec<Item> {
        let Some(c) = self.scene.as_ref().and_then(|s| s.act.as_ref().and(s.dark.as_ref())).and_then(|d| theme::boot_cues(d.variant)) else { return Vec::new() };
        // a cascade ends with its last
        let several = |part: &dyn Fn(usize) -> anim::Part| {
            let ((from, _), (last, long)) = (crate::boot::cue(c, &part(0)), crate::boot::cue(c, &part(usize::MAX)));
            (from, last + long - from)
        };
        let at = |name, at, cue| Item { name, at, cue };
        let mut out: Vec<Item> = self.bars.iter().map(|&(dock, r)| if dock { at("dock.service", r, c.dock) } else { at("status-bar.service", r, c.parts.tray) }).collect();
        for (name, r) in self.placed() {
            let (name, cue) = match name {
                "clock" => ("clock.service", c.parts.clock),
                "gauges" => ("gauges.service", several(&anim::Part::Gauge)),
                "action" => ("actions.service", c.parts.acts),
                "player" => ("now-playing.service", c.parts.player),
                "rail" => ("app-rail.service", several(&anim::Part::Button)),
                _ => continue,
            };
            // the action buttons load as one
            match out.iter_mut().find(|i| i.name == name) {
                Some(i) => i.at = union(i.at, r),
                None => out.push(at(name, r, cue)),
            }
        }
        out
    }

    /// Draws again one part of the widgets' layer, through the glitch while one plays there.
    fn repaint(&self, gpu: &Gpu, part: D2D_RECT_F) -> Result<()> {
        let Some(top) = &self.top else { return Ok(()) };
        let scale = self.screens.get(self.host).map_or(1.0, |s| s.look.scale);
        let woke = self.woke.map(ms_since).map(anim::Show::Wake).or(self.doze.as_ref().map(|d| anim::Show::Doze(d.variant, d.share())));
        let shows = (Self::intro_ms(self.intro).map(anim::Show::Intro).or(woke), Self::intro_ms(self.rail_intro).map(anim::Show::Intro).or(woke), scale);
        let face = match self.logo_at.and_then(|at| anim::logo_on(ms_since(at))) {
            Some(true) => self.logo.as_ref().map_or(Face::Time, Face::Logo),
            _ => Face::Time,
        };
        let widgets = |dc: &Dc, within| draw_widgets(gpu, dc, self.clock.as_ref().map(|c| (c, face)), &self.widgets, self.rail.as_ref().map(|r| (r, self.marquee.is_some())), shows, Some(within));
        let items = self.staged();
        let scene = self.scene.as_ref().map(|s| (s, ms_since(s.at)));
        let draw = |dc: &Dc, within| {
            let scene = scene.filter(|(s, _)| overlaps(s.area, within));
            if let Some((s, t)) = scene {
                s.under(dc, t, &items);
            }
            widgets(dc, within)?;
            let Some((s, t)) = scene else { return Ok(()) };
            if let Some(b) = s.act.as_ref().and_then(Act::bands) {
                b.torn(dc, t / s.ms)?;
            }
            s.draw(gpu, dc, t, scale, &items)
        };
        match self.glitch.iter().find_map(|g| g.key().filter(|&k| k > 0 && overlaps(g.at, part)).map(|k| (g, k))) {
            Some((g, key)) => {
                let img = gpu.record(|dc| draw(dc, union(part, g.at)))?;
                let scale = self.screens.get(self.host).map_or(1.0, |s| s.look.scale);
                gpu.frame_in(top, union(part, g.at), |dc| g.draw(gpu, dc, &img, key, scale))
            }
            None => gpu.frame_in(top, part, |dc| draw(dc, part)),
        }
    }

    /// One step of the widgets' motions; the time to the next one in ms, or `None` when all are still.
    pub fn motion_tick(&mut self, gpu: &Gpu) -> Result<Option<u32>> {
        self.sync_marquee(gpu)?;
        let mut next: Option<u32> = None;
        let frame = dims().frame_ms;
        let mut wake = |ms: u32| next = Some(next.map_or(ms, |n: u32| n.min(ms)));
        // the glide's end is drawn too: its last frame may fall short of it, a whole step short in steps
        let (mut filled, mut moves) = (false, false);
        if let Some(w) = &mut self.widgets {
            if let Some(at) = self.act_sweep {
                w.sweep = anim::progress(at, theme::of(Element::Actions).get(Tok::Sweep));
                if w.sweep >= 1.0 {
                    self.act_sweep = None;
                } else {
                    wake(frame);
                }
            }
        }
        if let (Some(r), Some(at)) = (&mut self.rail, self.rail_sweep) {
            r.sweep = anim::progress(at, theme::of(Element::Rail).get(Tok::Sweep));
            if r.sweep >= 1.0 {
                self.rail_sweep = None;
            } else {
                wake(frame);
            }
        }
        let mut parts: Vec<D2D_RECT_F> = self.glitch.iter().map(|g| g.at).collect();
        for g in self.glitch.iter().filter(|g| g.key().is_some()) {
            wake(g.wait());
        }
        self.glitch.retain(|g| g.key().is_some());
        if let Some(w) = self.widgets.as_mut().filter(|w| w.from.as_ref().is_some_and(|f| anim::filled(f.1, f.2))) {
            w.from = None;
            filled = self.glide.is_none();
        }
        self.sync_glide(gpu, false)?;
        if let Some(g) = &mut self.glide {
            let now = Instant::now();
            let due = g.turns.iter().any(|t| *t <= now);
            g.turns.retain(|t| *t > now);
            let end = self.widgets.as_ref().and_then(|w| w.from.as_ref()).map_or(now, |f| f.1 + std::time::Duration::from_secs_f32(f.2 / 1000.0));
            let next = g.turns.iter().copied().fold(end, |a, b| if b < a { b } else { a });
            // a timer may come a frame late: the last one before it is waited for on the compositor's beat
            let left = next.saturating_duration_since(now).as_millis() as u32;
            wake(if left > 2 * frame { left - frame } else { frame });
            moves = due;
        } else if let Some(w) = self.widgets.as_ref().filter(|w| w.from.is_some()) {
            wake(frame);
            moves = !w.still();
        }
        if let (Some((at, old)), Some(c)) = (&self.scramble, &mut self.clock) {
            let t = anim::progress(*at, theme::of(Element::Clock).get(Tok::Deploy));
            let before = c.area();
            // the roll always lands on the time now shown, in the clock's face now
            c.time = c.digits(gpu, &if t >= 1.0 { self.shown.clone() } else { anim::scrambled(old, &self.shown, t, &mut self.dice) })?;
            parts.push(union(before, c.area()));
            if t >= 1.0 {
                self.scramble = None;
            } else {
                wake(frame * 2);
            }
        }
        // the entrance draws every frame until it ended, then once more as it stays
        if let Some(t) = Self::intro_ms(self.intro) {
            if t >= anim::intro_end() {
                self.intro = None;
            } else {
                wake(frame);
            }
            parts.extend(self.clock.as_ref().map(Clock::area));
            parts.extend(self.widgets.as_ref().into_iter().flat_map(|w| [w.gauges_area(), w.acts_area()]));
        }
        let mut menu_moved = false;
        // what moves on the rail is drawn again once a frame, in one part
        let mut rail_part: Option<D2D_RECT_F> = None;
        let mut on_rail = |p: D2D_RECT_F| rail_part = Some(rail_part.map_or(p, |q| union(p, q)));
        if let Some(r) = self.rail.as_mut().filter(|r| r.waiting()) {
            let (before, was) = (r.area(), r.opened());
            if r.settle(gpu)? {
                if r.opened().is_some() && r.opened() != was {
                    r.sweep = 0.0;
                    self.rail_sweep = Some(Instant::now());
                    wake(frame);
                }
                on_rail(union(before, r.area()));
                menu_moved = true;
            } else {
                wake(frame);
            }
        }
        if let Some((ms, moved)) = self.rail.as_mut().and_then(Rail::edge_step) {
            wake(ms);
            if let Some(r) = self.rail.as_ref().filter(|_| moved) {
                on_rail(r.area());
                menu_moved = true;
            }
        }
        if let Some(r) = self.rail.as_mut().filter(|r| r.sliding()) {
            if r.slide_step() {
                wake(frame);
            }
            on_rail(r.area());
            menu_moved = true;
        }
        if self.rail_scrolls() && self.marquee.is_none() {
            // on the compositor's beat: a coarser timer moves the names in uneven steps
            wake(self.rail.as_ref().map_or(frame, Rail::scroll_wait));
            if let Some(p) = self.rail.as_ref().and_then(Rail::scroll_area) {
                on_rail(p);
            }
        }
        if let Some((part, more)) = self.rail.as_mut().and_then(Rail::glide_step) {
            if more {
                wake(frame);
            }
            on_rail(part);
        }
        if let Some(t) = Self::intro_ms(self.rail_intro) {
            if t >= anim::intro_end() {
                self.rail_intro = None;
            } else {
                wake(frame);
            }
            parts.extend(self.rail.as_ref().map(Rail::area));
        }
        let mut dozing = None;
        if let Some(d) = self.doze.as_mut().filter(|d| d.playing()) {
            let now = d.share();
            dozing = Some((d.variant, std::mem::replace(&mut d.drawn, now), now));
            let done = now >= 1.0;
            d.frame(gpu, self.screens.iter().map(|s| s.cover.as_ref()), self.host)?;
            if done {
                self.end_doze(gpu)?;
            } else {
                wake(frame);
            }
        }
        let woke = self.woke.map(ms_since);
        if let Some(t) = woke {
            if t >= anim::wake_end().max(anim::wake_ms()) {
                self.woke = None;
                self.drop_covers(gpu)?;
            } else {
                wake(frame);
            }
        }
        // an idle scene takes the light of each in its turn: the others are left alone meanwhile
        let moved = |of: fn(usize) -> anim::Part| woke.is_some() || dozing.is_some_and(|(variant, was, now)| anim::dims(of, variant, was, now));
        parts.extend(self.clock.as_ref().filter(|_| moved(|_| anim::Part::Clock)).map(Clock::area));
        if let Some(w) = &self.widgets {
            parts.extend(moved(anim::Part::Gauge).then(|| w.gauges_area()));
            parts.extend(moved(|_| anim::Part::Acts).then(|| w.acts_area()));
        }
        parts.extend(self.rail.as_ref().filter(|_| moved(anim::Part::Button)).map(Rail::area));
        let mut renew = false;
        if let Some((area, done)) = self.scene.as_ref().map(|s| (s.area, ms_since(s.at) >= s.ms)) {
            if done {
                // the start-up's dark takes the whole screen: drawn over, the layer would keep all of it
                let started = self.scene.take().is_some_and(|s| s.dark.is_some());
                self.drop_strips(gpu)?;
                renew = true;
                if started {
                    gpu.trim();
                }
                parts.extend(self.widget_parts());
            } else {
                wake(frame);
                parts.push(area);
            }
        }
        if let Some(at) = self.logo_at {
            if anim::logo_on(ms_since(at)).is_none() {
                self.logo_at = None;
            } else {
                wake(frame);
            }
            parts.extend(self.clock.as_ref().map(Clock::area));
        }
        let now = Instant::now();
        let mut menu_parts = Vec::new();
        for g in self.garbles.iter_mut() {
            if now < g.next {
                wake((g.next - now).as_millis() as u32 + 1);
                continue;
            }
            if g.steps == 0 {
                gpu.ungarble(g.text.id);
            } else {
                gpu.garble(&g.text, &anim::signs(&g.spots, &mut self.dice))?;
                g.steps -= 1;
                let (from, spread) = dims().garble_ms;
                let ms = from + self.dice.below(spread as usize) as u32;
                g.next = now + std::time::Duration::from_millis(u64::from(ms));
                wake(ms);
            }
            if g.on_menu { menu_parts.push(g.area()) } else { parts.push(g.area()) }
        }
        self.garbles.retain(|g| g.steps > 0 || now < g.next);
        if let Some(w) = &self.widgets {
            parts.extend(self.act_sweep.map(|_| w.acts_area()));
            parts.extend((filled || moves).then(|| w.gauges_area()));
        }
        if let Some(r) = self.rail_sweep.and(self.rail.as_ref()) {
            on_rail(r.area());
        }
        parts.extend(rail_part);
        // a start-up draws all the layer: once a frame, not again for each of its parts
        if let Some(all) = self.scene.as_ref().filter(|s| s.dark.is_some()).map(|s| s.area) {
            parts = vec![all];
        }
        // the last frame of each motion, once it ended
        gpu.together(|| {
            if let Some(top) = self.top.as_mut().filter(|_| renew) {
                gpu.renew(top)?;
            }
            parts.into_iter().try_for_each(|p| self.repaint(gpu, p))
        })?;
        if menu_moved {
            self.paint_menu(gpu)?;
        } else if let (Some(layer), Some(r)) = (&self.menu, self.rail.as_ref().filter(|r| r.opened().is_some())) {
            for p in menu_parts {
                gpu.frame_in(layer, p, |dc| r.paint_menu(gpu, dc))?;
            }
        }
        Ok(next)
    }

    /// Draws what glitches next, and in how many ms.
    pub fn next_glitch(&mut self) -> u32 {
        let boost = self.clock.as_ref().map(|_| 0);
        let ticks;
        (ticks, self.due) = self.rates.ahead(self.glitchable().len(), boost, dims().text_chance, crate::config::glitch_intensity(), &mut self.dice);
        ticks * crate::GLITCH_MS
    }

    /// Starts what `next_glitch` drew; true when something does.
    pub fn glitch(&mut self, gpu: &Gpu) -> bool {
        let due = std::mem::take(&mut self.due);
        due.element.is_some_and(|i| self.glitch_element(gpu, i)) | (due.text && self.glitch_text(gpu))
    }

    /// Starts a glitch on element `i` of the widgets, unless one runs; most of them also turn a few letters of a text of
    /// the element. True when one starts.
    fn glitch_element(&mut self, gpu: &Gpu, i: usize) -> bool {
        let Some(s) = self.screens.get(self.host) else { return false };
        if self.dim || !self.glitch.is_empty() || self.intro.is_some() || self.still_on(&s.rect) || !crate::config::animation("glitch") {
            return false;
        }
        let scale = s.look.scale;
        let els = self.glitchable();
        if i >= els.len() {
            return false;
        }
        // the time, now and then, gives way to the logo instead
        let d = dims();
        if i == 0 && self.clock.is_some() && self.dice.below(10) < (10.0 * d.logo_chance) as usize {
            return self.flash_logo(gpu, 0);
        }
        self.glitch = vec![Glitch::new(els[i], scale, &mut self.dice)];
        if self.dice.below(4) < (4.0 * d.garble_chance) as usize {
            let mut inside: Vec<(Seen, bool)> = self.texts(gpu).into_iter().filter(|t| !t.1 && overlaps(t.0.at, els[i])).collect();
            if !inside.is_empty() {
                let (t, on_menu) = inside.swap_remove(self.dice.below(inside.len()));
                self.garble(t, on_menu);
            }
        }
        true
    }

    /// A few letters of a text on screen flicker through signs, as the previous theme did. True when they do.
    fn glitch_text(&mut self, gpu: &Gpu) -> bool {
        let Some(s) = self.screens.get(self.host) else { return false };
        if self.intro.is_some() || self.dim || self.still_on(&s.rect) || !crate::config::animation("glitch") {
            return false;
        }
        let mut texts = self.texts(gpu);
        if texts.is_empty() {
            return false;
        }
        let (t, on_menu) = texts.swap_remove(self.dice.below(texts.len()));
        self.garble(t, on_menu)
    }

    /// The texts a glitch may turn: on the widgets, and on the rail's menu while it is open.
    fn texts(&self, gpu: &Gpu) -> Vec<(Seen, bool)> {
        let open = self.rail.as_ref().is_some_and(|r| r.opened().is_some());
        let mut v: Vec<(Seen, bool)> = self.top.as_ref().map(|t| gpu.seen(t)).unwrap_or_default().into_iter().map(|t| (t, false)).collect();
        v.extend(self.menu.as_ref().filter(|_| open).map(|m| gpu.seen(m)).unwrap_or_default().into_iter().map(|t| (t, true)));
        v.retain(|(t, _)| anim::wordy(&t.src) && !self.garbles.iter().any(|g| g.text.id == t.id));
        v
    }

    /// Starts turning a few letters of `text`; true when it does.
    fn garble(&mut self, text: Seen, on_menu: bool) -> bool {
        let spots = anim::garble_spots(&text.src, &mut self.dice);
        if spots.is_empty() {
            return false;
        }
        let steps = 2 + self.dice.below(dims().garble_steps);
        self.garbles.push(Garble { text, on_menu, spots, steps, next: Instant::now() });
        true
    }

    /// The elements a glitch may take, the clock first.
    fn glitchable(&self) -> Vec<D2D_RECT_F> {
        let mut els: Vec<D2D_RECT_F> = self.clock.as_ref().map(Clock::area).into_iter().collect();
        if let Some(w) = &self.widgets {
            els.extend(w.act_rects());
            els.extend(w.gauge_rects.borrow().iter());
        }
        els.extend(self.rail.as_ref().map(Rail::area));
        els
    }

    /// A surge: every element glitches at once; true when it starts. The time to the next one comes back in ms, 60 to
    /// 150 s divided by the glitch intensity, as the previous theme spaced them.
    pub fn surge(&mut self, gpu: &Gpu) -> (bool, u32) {
        let d = dims();
        let next = ((d.surge_ms.0 + self.dice.below(d.surge_ms.1 as usize) as u32) as f32 / crate::config::glitch_intensity().max(0.1)) as u32;
        let Some(s) = self.screens.get(self.host) else { return (false, next) };
        if self.intro.is_some() || self.dim || self.still_on(&s.rect) || !crate::config::animation("glitch") {
            return (false, next);
        }
        let scale = s.look.scale;
        let els = self.glitchable();
        self.glitch = els.into_iter().map(|at| Glitch::new(at, scale, &mut self.dice)).collect();
        let mut texts = self.texts(gpu);
        for _ in 0..texts.len().min(d.surge_texts) {
            let (t, on_menu) = texts.swap_remove(self.dice.below(texts.len()));
            self.garble(t, on_menu);
        }
        if self.dice.below(10) < (10.0 * d.surge_logo) as usize {
            self.flash_logo(gpu, d.surge_logo_ms);
        }
        (!self.glitch.is_empty(), next)
    }

    /// The logo flashes in place of the time, after `delay` ms, while the clock tears; true when it starts.
    fn flash_logo(&mut self, gpu: &Gpu, delay: u64) -> bool {
        let (Some(s), Some(c), true) = (self.screens.get(self.host), &self.clock, crate::config::animation("logo")) else { return false };
        let (scale, at, w) = (s.look.scale, c.area(), c.logo_w);
        if self.logo.as_ref().is_none_or(|b| unsafe { b.GetSize() }.width != w.round()) {
            match logo(gpu, w) {
                Ok(b) => self.logo = Some(b),
                Err(_) => return false,
            }
        }
        self.logo_at = Some(Instant::now() + std::time::Duration::from_millis(delay));
        if !self.glitch.iter().any(|g| overlaps(g.at, at)) {
            self.glitch.push(Glitch::new(at, scale, &mut self.dice));
        }
        true
    }

    /// A start-up plays, or left something behind.
    pub fn starting(&self) -> bool {
        self.scene.is_some() || self.strips.is_some() || self.intro.is_some() || self.rail_intro.is_some()
    }

    /// Something moves: the caller runs `motion_tick`.
    pub fn moving(&self) -> bool {
        self.intro.is_some() || self.woke.is_some() || self.doze.as_ref().is_some_and(Doze::playing) || self.scene.is_some() || self.logo_at.is_some() || !self.garbles.is_empty() || self.scramble.is_some() || self.rail_intro.is_some() || self.rail.as_ref().is_some_and(|r| r.turning() || r.waiting() || r.sliding() || r.edging()) || self.act_sweep.is_some() || self.rail_sweep.is_some() || !self.glitch.is_empty() || self.widgets.as_ref().is_some_and(|w| w.from.is_some()) || (self.rail_scrolls() && self.marquee.is_none()) || self.marquee_due() != self.marquee.as_ref().map(|m| m.1)
    }

    /// Long names scroll on the rail while the desktop shows and is not dimmed.
    fn rail_scrolls(&self) -> bool {
        !self.dim && self.screens.get(self.host).is_some_and(|s| !self.still_on(&s.rect)) && self.rail.as_ref().is_some_and(Rail::scrolling)
    }

    /// The focus the rail stands still at while the compositor can run its long names: they scroll, and nothing
    /// moves, reveals or tears the buttons.
    fn marquee_due(&self) -> Option<usize> {
        let r = self.rail.as_ref().filter(|_| self.rail_scrolls() && self.rail_intro.is_none() && self.woke.is_none())?;
        r.still().filter(|_| !self.glitch.iter().any(|g| overlaps(g.at, r.area())))
    }

    /// Hands the long names to the compositor or takes them back, as `marquee_due` wants; the buttons are drawn again
    /// with or without them.
    fn sync_marquee(&mut self, gpu: &Gpu) -> Result<()> {
        let due = self.marquee_due();
        if due == self.marquee.as_ref().map(|m| m.1) {
            return Ok(());
        }
        self.drop_marquee(gpu)?;
        let (Some(top), Some(r)) = (&self.top, &self.rail) else { return Ok(()) };
        if let Some(focus) = due {
            self.marquee = Some((gpu.slides(top, &r.slides())?, focus));
        }
        self.repaint(gpu, r.area())
    }

    /// The compositor can run the gauges' fill: nothing else plays on them.
    fn glides(&self) -> bool {
        let playing = self.starting() || self.woke.is_some() || self.doze.is_some();
        self.widgets.as_ref().is_some_and(|w| !playing && w.runs() && !self.glitch.iter().any(|g| overlaps(g.at, w.gauges_area())))
    }

    /// Hands the gauges' fill to the compositor or takes it back, as `glides` wants, and draws them again without or
    /// with what moves; `anew`: for a new reading. Where they stand changed: the same.
    fn sync_glide(&mut self, gpu: &Gpu, anew: bool) -> Result<()> {
        let run = self.glides();
        let Some(w) = &self.widgets else { return Ok(()) };
        let kept = self.glide.as_ref().map(|g| run && w.from.as_ref().is_some_and(|f| f.1 == g.at) && w.movers() == g.movers);
        if !anew && kept.unwrap_or(!run) {
            return Ok(());
        }
        let done = gpu.together(|| {
            self.drop_glide(gpu)?;
            let (Some(w), Some(top)) = (&self.widgets, &self.top) else { return Ok(()) };
            w.given.set(run);
            self.repaint(gpu, w.gauges_area())?;
            if let (true, Some(from)) = (run, &w.from) {
                let (at, movers) = (from.1, w.movers());
                self.glide = w.run(gpu, top, &mut self.sheets)?.map(|(shown, turns)| Glide { shown, at, movers, turns });
            }
            Ok(())
        });
        // nothing moves what the paint left out: the next one draws it
        if let Some(w) = self.widgets.as_ref().filter(|_| self.glide.is_none()) {
            w.given.set(false);
        }
        done
    }

    fn drop_glide(&mut self, gpu: &Gpu) -> Result<()> {
        drop_on(gpu, self.top.as_ref(), self.glide.take().map(|g| g.shown))
    }

    fn drop_marquee(&mut self, gpu: &Gpu) -> Result<()> {
        drop_on(gpu, self.top.as_ref(), self.marquee.take().map(|m| m.0))
    }

    /// Draws the rail's menu on its layer; a menu opening unfolds.
    fn paint_menu(&mut self, gpu: &Gpu) -> Result<()> {
        let rail = self.rail.as_ref();
        let now = rail.and_then(|r| Some((r.opened()?, r.menu_area()?)));
        if now.is_none() {
            // a menu that closes gives its surface back: cleared, the tiles it was drawn on would stay
            if let (Some(_), Some(layer)) = (self.menu_shown.take(), &mut self.menu) {
                gpu.together(|| {
                    gpu.whole(layer)?;
                    gpu.renew(layer)
                })?;
            }
            return Ok(());
        }
        let Some(layer) = &self.menu else { return Ok(()) };
        // what played on the menu before this one would go on over it
        if self.menu_shown.is_some() && self.menu_shown != now {
            gpu.whole(layer)?;
        }
        // from one group to the next the menu changes in place; it unfolds only out of nothing. The clip goes first:
        // drawn first, the whole menu would show for a frame before it folds up to unfold
        if let Some((frame, rows, scale)) = rail.and_then(Rail::menu_rows).filter(|_| self.menu_shown.is_none()) {
            let from = rail.and_then(Rail::menu_aim).unwrap_or(frame.top);
            let way = if frame.left + frame.right > layer.w as f32 { arasaka_ui::Unfold::Left { from } } else { arasaka_ui::Unfold::Right { from } };
            Skin::of(Element::Rail).open(gpu, layer, frame, way, &rows, |dc| Skin::of(Element::Rail).desk_frame(gpu, dc, frame, scale), theme::Slot::MenuOpen, scale)?;
        }
        if let Some(part) = [self.menu_shown, now].into_iter().flatten().map(|m| m.1).reduce(union) {
            gpu.frame_in(layer, part, |dc| rail.map_or(Ok(()), |r| r.paint_menu(gpu, dc)))?;
        }
        self.menu_shown = now;
        Ok(())
    }

    fn repaint_deck(&self, gpu: &Gpu, part: D2D_RECT_F) -> Result<()> {
        let Some(deck) = &self.deck else { return Ok(()) };
        gpu.frame_in(deck, part, |dc| self.player.as_ref().map_or(Ok(()), |p| p.paint(gpu, dc, self.player_slides.is_some())))
    }

    /// Hands the player's long texts to the compositor while the pointer rests on them, or takes them back; the caller
    /// draws the block again.
    fn sync_player(&mut self, gpu: &Gpu) -> Result<()> {
        let want = self.player.as_ref().is_some_and(|p| p.scroll && p.overflow() > 0.0);
        if want == self.player_slides.is_some() {
            return Ok(());
        }
        if !want {
            return self.drop_player_slides(gpu);
        }
        let (Some(deck), Some(p)) = (&self.deck, &self.player) else { return Ok(()) };
        self.player_slides = Some(p.slides(gpu, deck)?);
        Ok(())
    }

    fn drop_player_slides(&mut self, gpu: &Gpu) -> Result<()> {
        drop_on(gpu, self.deck.as_ref(), self.player_slides.take())
    }

    /// A new reading of the gauges.
    pub fn stats(&mut self, gpu: &Gpu, r: Reading) -> Result<()> {
        let Some(w) = &mut self.widgets else { return Ok(()) };
        if w.reading.as_ref() == Some(&r) {
            return Ok(());
        }
        w.read(r, !self.dim && !self.calm);
        self.sync_glide(gpu, true)?;
        // the card's height is known once drawn: the player under it makes way
        let before = self.player.as_ref().map(Player::area);
        self.stack_player();
        if let (Some(a), Some(b)) = (before, self.player.as_ref().map(Player::area))
            && a.top != b.top
        {
            self.repaint_deck(gpu, union(a, b))?;
        }
        self.stack_rail(gpu)
    }

    /// The player sharing the clock's corner stands past it: under it at the top, over it at the bottom. In a top
    /// corner it also stands under the gauges' card on its side.
    fn stack_player(&mut self) {
        let Some(p) = &mut self.player else { return };
        let corner = theme::layout().player;
        if let Some(c) = self.clock.as_ref().filter(|_| corner == theme::layout().clock) {
            p.shift(if c.low { -(c.tall() + c.look.gap) } else { c.tall() + 2.0 * c.look.gap });
        }
        if let (Some(w), Corner::TopLeft | Corner::TopRight) = (&self.widgets, corner) {
            let under = w.top_bottom(corner == Corner::TopRight);
            if under > 0.0 && p.top() < under + w.look().gap {
                p.shift(under + w.look().gap - p.top());
            }
        }
    }

    /// The rail starts below what stands at the top on its side: the clock, the buttons, the gauges' card, measured as
    /// they are drawn.
    fn stack_rail(&mut self, gpu: &Gpu) -> Result<()> {
        let (Some(w), Some(r)) = (&self.widgets, &mut self.rail) else { return Ok(()) };
        let clock = self.clock.as_ref().filter(|c| !c.low && c.right == r.right).map_or(0.0, |c| c.under());
        let over = w.top_bottom(r.right).max(clock);
        let below = if over > 0.0 { over + w.look().gap } else { 0.0 };
        let gap = w.look().gap;
        let player = self.player.as_ref().map(Player::area).filter(|a| (a.left + a.right > r.w) == r.right).map(|a| a.top);
        let clock = self.clock.as_ref().filter(|c| c.low && c.right == r.right).map(|c| c.head);
        let acts = Some(w.acts_area()).filter(|a| !w.act_rects().is_empty() && w.acts_right == r.right && a.top > r.h / 2.0).map(|a| a.top);
        let floor = [player, clock, acts].into_iter().flatten().reduce(f32::min).map(|f| f - gap);
        let (right, half) = (r.right, r.w / 2.0);
        let across = self.placed().into_iter().filter(|(n, _)| !n.starts_with("rail")).map(|(_, a)| a).filter(|a| (a.left + a.right > 2.0 * half) != right).map(|a| if right { a.right } else { a.left }).reduce(if right { f32::max } else { f32::min });
        let Some(r) = &mut self.rail else { return Ok(()) };
        if (r.below, r.floor, r.across) == (below, floor, across) {
            return Ok(());
        }
        let before = r.area();
        (r.below, r.floor, r.across) = (below, floor, across);
        let part = union(before, r.area());
        self.repaint(gpu, part)
    }

    fn host_hwnd(&self) -> Option<HWND> {
        self.screens.get(self.host).map(|s| s.hwnd)
    }

    /// The dock moved: the action buttons start at `x` (0: their usual place), so it never covers them.
    pub fn acts_from(&mut self, gpu: &Gpu, x: f32) -> Result<()> {
        self.acts_left = x;
        let Some(w) = &mut self.widgets else { return Ok(()) };
        let left = x.max(w.look().inset(Side::Left));
        if w.left == left {
            return Ok(());
        }
        self.redo_acts(gpu, |w, gpu| {
            w.left = left;
            w.lay_acts(gpu)
        })
    }

    /// The settings changed the quick actions: they are read again in place.
    pub fn relist_acts(&mut self, gpu: &Gpu) -> Result<()> {
        self.redo_acts(gpu, Widgets::relist)
    }

    /// The action buttons changed by `change`, drawn again where they stood and where they stand.
    fn redo_acts(&mut self, gpu: &Gpu, change: impl FnOnce(&mut Widgets, &Gpu) -> Result<()>) -> Result<()> {
        let Some(w) = &mut self.widgets else { return Ok(()) };
        let before = w.acts_area();
        change(w, gpu)?;
        let part = union(before, w.acts_area());
        self.repaint(gpu, part)
    }

    pub fn host_rect(&self) -> Option<RECT> {
        self.screens.get(self.host).map(|s| s.rect)
    }

    /// The hover sweep on every button of the rail, or on the first action button when there is no rail, for the
    /// settings window; `false` puts them back. False when there is nothing to play it on.
    pub fn show_sweep(&mut self, gpu: &Gpu, on: bool) -> Result<bool> {
        let now = on.then(Instant::now);
        if let Some(r) = self.rail.as_mut().filter(|r| !r.empty()) {
            (r.swept, r.sweep, self.rail_sweep) = (on, 0.0, now);
            let part = r.area();
            return self.repaint(gpu, part).map(|_| true);
        }
        let Some(w) = self.widgets.as_mut().filter(|w| !w.act_rects().is_empty()) else { return Ok(false) };
        (w.hover, w.sweep, self.act_sweep) = (on.then_some(0), 0.0, now);
        let part = w.acts_area();
        self.repaint(gpu, part).map(|_| true)
    }

    /// The gauges filling from empty to what they read, for the settings window; false when none shows.
    pub fn show_gauges(&mut self) -> bool {
        crate::config::widget("gauges") && self.widgets.as_mut().is_some_and(Widgets::refill)
    }

    /// The pointer over a desktop window, or gone (`None`).
    pub fn hover(&mut self, gpu: &Gpu, hwnd: HWND, at: Option<(f32, f32)>) -> Result<()> {
        if Some(hwnd) != self.host_hwnd() {
            return Ok(());
        }
        if let Some(r) = &mut self.rail {
            let (before, was) = (r.area(), r.opened());
            let changed = if r.pressed() { at.is_some_and(|(x, y)| r.drag(x, y)) } else { r.hover(at) };
            if changed {
                if r.opened().is_some() && r.opened() != was {
                    r.sweep = 0.0;
                    self.rail_sweep = Some(Instant::now());
                }
                // a new row under the pointer only changes the menu
                if r.opened() != was || r.pressed() {
                    let part = union(before, r.area());
                    self.repaint(gpu, part)?;
                }
                self.paint_menu(gpu)?;
            }
            if let Some((x, y)) = at.filter(|_| self.rail.as_ref().is_some_and(Rail::dragging)) {
                self.follow(gpu, x, y)?;
            }
        }
        if let Some(p) = &mut self.player {
            let a = p.area();
            let scroll = at.is_some_and(|(x, y)| arasaka_ui::inside(&a, x, y)) && p.overflow() > 0.0 && crate::config::animation("marquee");
            let hit = at.and_then(|(x, y)| p.button_at(x, y));
            let changed = (hit, scroll) != (p.hover, p.scroll);
            (p.hover, p.scroll) = (hit, scroll);
            if changed {
                self.sync_player(gpu)?;
                self.repaint_deck(gpu, a)?;
            }
        }
        let Some(w) = &mut self.widgets else { return Ok(()) };
        let hit = at.and_then(|(x, y)| w.act_at(x, y));
        if hit == w.hover {
            return Ok(());
        }
        w.hover = hit;
        w.sweep = 0.0;
        self.act_sweep = hit.map(|_| Instant::now());
        let part = w.acts_area();
        self.repaint(gpu, part)
    }

    /// A click on a button: what to do, if anything. The shutdown button only arms on its first click; `armed` is
    /// told so the caller can disarm it after a while.
    pub fn click(&mut self, gpu: &Gpu, hwnd: HWND, x: f32, y: f32, armed: impl FnOnce()) -> Result<Option<Do>> {
        if Some(hwnd) != self.host_hwnd() {
            return Ok(None);
        }
        if std::mem::take(&mut self.held) {
            unsafe {
                let _ = ReleaseCapture();
            }
            // gone before the caller looks for the dock under the pointer
            self.hide_ghost();
            if let Some(r) = &mut self.rail {
                let before = r.area();
                let done = r.release(x, y);
                if !matches!(done, Some(Release::Click)) {
                    let part = union(before, r.area());
                    self.repaint(gpu, part)?;
                    self.paint_menu(gpu)?;
                    self.take_groups(gpu)?;
                    return Ok(if let Some(Release::Off(p)) = done { Some(Do::Pin(p)) } else { None });
                }
            }
        }
        if let Some(r) = &mut self.rail {
            if let Some(g) = r.group_at(x, y).filter(|g| crate::rail::adds(g)) {
                return Ok(Some(Do::NewGroup(format!("group:{}", g.dir.to_string_lossy()))));
            }
            let before = r.area();
            let (redraw, open) = r.click(gpu, x, y)?;
            if redraw {
                let part = union(before, r.area());
                self.repaint(gpu, part)?;
                self.paint_menu(gpu)?;
            }
            if let Some(p) = open {
                return Ok(Some(Do::Open(p)));
            }
        }
        if let Some(p) = &mut self.player
            && let Some(b) = p.click(x, y)
        {
            media::press(b);
            let part = p.area();
            self.repaint_deck(gpu, part)?;
            return Ok(None);
        }
        let Some(w) = &mut self.widgets else { return Ok(None) };
        let Some(i) = w.act_at(x, y) else { return Ok(None) };
        let a = &w.acts[i];
        let todo = match &a.action {
            _ if a.power && !w.armed => {
                w.armed = true;
                armed();
                None
            }
            Do::NextWall => Some(Do::NextWall),
            Do::Open(p) => Some(Do::Open(p.clone())),
            Do::Pin(p) => Some(Do::Pin(p.clone())),
            Do::NewGroup(e) => Some(Do::NewGroup(e.clone())),
        };
        if w.armed && todo.is_some() {
            w.armed = false;
        }
        self.redo_acts(gpu, Widgets::lay_acts)?;
        Ok(todo)
    }

    /// Moves the widgets to the screen they belong on now, the nearest free one while an app fills theirs (`away`: the
    /// screens such apps hold). True when effects play, so the caller runs `fx_tick`.
    pub fn place(&mut self, gpu: &Gpu, away: &[RECT]) -> Result<bool> {
        let list: Vec<(RECT, bool, bool)> = self.screens.iter().map(|s| (s.rect, s.main, away.contains(&s.rect))).collect();
        let host = pick_host(&list);
        if host == self.host {
            return Ok(false);
        }
        // a start-up cut short: the widgets stand whole on their new screen
        self.drop_strips(gpu)?;
        (self.scene, self.intro, self.rail_intro) = (None, None, None);
        // the new host's effects and veil come back under the widgets' layers, made first
        let s = &mut self.screens[host];
        for layer in [s.fx.take().map(|f| f.0), s.veil.take()].into_iter().flatten() {
            gpu.drop_layer(&s.surface, layer)?;
        }
        let old = &self.screens[self.host].surface;
        if let Some(d) = &mut self.doze {
            d.end(gpu, old)?;
        }
        // the names go with the layer they are on
        (self.marquee, self.glide, self.player_slides) = (None, None, None);
        if let Some(p) = &mut self.player {
            p.scroll = false;
        }
        for l in [self.menu.take(), self.top.take(), self.deck.take()].into_iter().flatten() {
            gpu.drop_layer(old, l)?;
        }
        let from = self.screens[self.host].rect;
        self.host = host;
        self.make_layers(gpu)?;
        if self.dim {
            self.darken(gpu)?;
        }
        self.lay_out(gpu)?;
        self.paint(gpu)?;
        if crate::config::animation("move") {
            // the widgets glide in from the side of the screen they left
            let s = &self.screens[host];
            let dx = ((from.left - s.rect.left).signum() as f32) * s.look.px(dims().slide_across);
            for l in [&self.top, &self.deck].into_iter().flatten() {
                let l2 = theme::global();
                gpu.slide(l, dx, 0.0, l2.get(Tok::Scene), 0.0)?;
                gpu.fade(l, 0.0, 1.0, l2.get(Tok::Sweep), 0.0)?;
            }
        }
        self.sync_marquee(gpu)?;
        self.sync_fx(gpu)
    }

    /// Builds the widgets again for the host screen's look, the gauges' reading and the glide toward it kept.
    fn lay_out(&mut self, gpu: &Gpu) -> Result<()> {
        let s = &self.screens[self.host];
        let (w, h) = (s.surface.w as f32, s.surface.h as f32);
        let mut widgets = Widgets::new(gpu, s.look, w, h)?;
        if let Some(old) = self.widgets.take() {
            (widgets.reading, widgets.from) = (old.reading, old.from);
        }
        widgets.left = widgets.left.max(self.acts_left);
        widgets.lay_acts(gpu)?;
        self.widgets = Some(widgets);
        if let Some(r) = self.rail.take() {
            self.rail = Some(r.resize(gpu, s.look, w, h)?);
        }
        if let Some(p) = self.player.take() {
            self.player = Some(p.moved(gpu, s.look, w, h)?);
            self.stack_player();
        }
        Ok(())
    }

    /// The widgets' settings changed: they are laid out again with the new spacing and drawn where they now stand.
    pub fn relayout(&mut self, gpu: &Gpu) -> Result<()> {
        for s in &mut self.screens {
            s.look = s.look.respaced();
        }
        if self.screens.get(self.host).is_none() {
            return Ok(());
        }
        self.drop_marquee(gpu)?;
        self.drop_glide(gpu)?;
        self.drop_player_slides(gpu)?;
        if let Some(p) = &mut self.player {
            p.scroll = false;
        }
        self.lay_out(gpu)?;
        self.paint_anew(gpu)?;
        self.sync_marquee(gpu)
    }

    /// Each screen's desktop window and where it stands.
    pub fn windows(&self) -> Vec<(HWND, RECT)> {
        self.screens.iter().map(|s| (s.hwnd, s.rect)).collect()
    }

    /// The desktop windows and the drag's ghost.
    pub fn all_windows(&self) -> Vec<HWND> {
        self.screens.iter().map(|s| s.hwnd).chain(self.ghost.as_ref().map(|g| g.0)).collect()
    }

    pub fn leave(self) -> Left {
        Left {
            reading: self.widgets.and_then(|w| w.reading),
            media: self.player.map(|p| p.now),
            focus: self.rail.as_ref().map_or(0, Rail::focus),
            groups: self.rail.map(Rail::into_groups),
        }
    }

    /// Shows what another desk left, or what was read since.
    pub fn resume(&mut self, gpu: &Gpu, left: Left) -> Result<()> {
        if let Some(g) = left.groups {
            groups::READY.lock().unwrap().get_or_insert(g);
        }
        media::READY.lock().unwrap().get_or_insert(left.media);
        self.take_groups(gpu)?;
        if let Some(r) = &mut self.rail {
            r.keep_focus(left.focus);
        }
        self.media(gpu)?;
        left.reading.map_or(Ok(()), |r| self.stats(gpu, r))
    }

    /// Every screen has its picture.
    pub fn pictured(&self) -> bool {
        self.screens.iter().all(|s| s.pictured)
    }

    /// The main screen, where the widgets are, is hidden by an app.
    pub fn host_busy(&self) -> bool {
        self.screens.get(self.host).is_none_or(|s| self.busy.contains(&s.rect))
    }

    /// Nothing adorns the screen `r`: a window hides it, or a game runs on any.
    fn still_on(&self, r: &RECT) -> bool {
        self.calm || self.busy.contains(r)
    }

    /// A game runs: what only adorns the desktop is stopped.
    pub fn calm(&self) -> bool {
        self.calm
    }

    /// Every screen is hidden by an app.
    pub fn all_busy(&self) -> bool {
        self.screens.iter().all(|s| self.busy.contains(&s.rect))
    }

    pub fn raised(&self) -> bool {
        self.raised
    }

    /// "Show desktop" put every app window down: the desktop comes over the desktop window Windows shows then.
    pub fn raise(&mut self) {
        self.raised = true;
        RAISED.store(true, Relaxed);
        for s in &self.screens {
            unsafe {
                let _ = SetWindowPos(s.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }

    /// Back under every window, once an app comes forward.
    pub fn lower(&mut self) {
        if !std::mem::take(&mut self.raised) {
            return;
        }
        RAISED.store(false, Relaxed);
        for s in &self.screens {
            unsafe {
                let _ = SetWindowPos(s.hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }

    /// Screen `i`'s veil, made the first time: under the effects and the widgets, over the picture.
    fn veil(&mut self, gpu: &Gpu, i: usize) -> Result<&Surface> {
        if self.screens[i].veil.is_none() {
            let under = self.screens[i].fx.as_ref().map(|f| &f.0).or(if i == self.host { self.deck.as_ref() } else { None });
            let veil = gpu.veil(&self.screens[i].surface, under)?;
            self.screens[i].veil = Some(veil);
        }
        Ok(self.screens[i].veil.as_ref().expect("made above"))
    }

    /// What darkens screen `i`: the cover an idle scene left there, else its veil; and its level at full shade.
    fn dark(&mut self, gpu: &Gpu, i: usize) -> Result<(&Surface, f32)> {
        if self.screens[i].cover.is_some() {
            return Ok((self.screens[i].cover.as_ref().expect("checked above"), 1.0));
        }
        let veil = self.veil(gpu, i)?;
        gpu.let_go(veil)?;
        Ok((veil, dims().shade))
    }

    /// Going idle as the scene `variant`, over every screen in `ms`.
    fn fall_asleep(&mut self, gpu: &Gpu, variant: &'static str, ms: f32) -> Result<()> {
        for i in 0..self.screens.len() {
            let v = self.veil(gpu, i)?;
            gpu.rest(v)?;
            gpu.fade(v, 0.0, 0.0, 1.0, 0.0)?;
        }
        let clock = self.clock.as_ref().map(|c| middle(c.area())).zip(self.screens.get(self.host)).map(|((x, y), s)| (x / s.surface.w as f32, y / s.surface.h as f32));
        let beds: Vec<Bed> = self.screens.iter().enumerate().map(|(i, s)| {
            let host = i == self.host;
            let veil = s.veil.as_ref().expect("made above");
            Bed { surface: &s.surface, veil, under: s.fx.as_ref().map(|f| &f.0).or(self.deck.as_ref().filter(|_| host)), widgets: self.menu.as_ref().filter(|_| host), clock: clock.filter(|_| host) }
        }).collect();
        let (mut scene, covers) = Doze::new(gpu, variant, ms, &beds)?;
        anim::doze(Some((scene.at, variant, ms)));
        scene.frame(gpu, covers.iter().map(Some), self.host)?;
        for (s, cover) in self.screens.iter_mut().zip(covers) {
            s.cover = Some(cover);
        }
        self.doze = Some(scene);
        Ok(())
    }

    /// The idle scene at its end at once: a wake shown on its own comes out of the dark it leaves.
    pub fn skip_doze(&mut self, gpu: &Gpu) -> Result<()> {
        let Some(d) = &mut self.doze else { return Ok(()) };
        d.skip();
        anim::doze(Some((d.at, d.variant, d.ms)));
        d.frame(gpu, self.screens.iter().map(|s| s.cover.as_ref()), self.host)?;
        self.end_doze(gpu)
    }

    /// The idle scene is over, its last frame standing. What it leaves is even, which the veil shows for a pixel of
    /// memory.
    fn end_doze(&mut self, gpu: &Gpu) -> Result<()> {
        let Some(d) = &mut self.doze else { return Ok(()) };
        d.end(gpu, &self.screens[self.host].surface)?;
        self.darken(gpu)
    }

    /// Every screen under its veil, as an idle leaves it.
    fn darken(&mut self, gpu: &Gpu) -> Result<()> {
        let full = dims().shade;
        gpu.together(|| {
            for i in 0..self.screens.len() {
                let veil = self.veil(gpu, i)?;
                gpu.let_go(veil)?;
                gpu.fade(veil, full, full, 1.0, 0.0)?;
            }
            self.drop_covers(gpu)
        })
    }

    fn drop_covers(&mut self, gpu: &Gpu) -> Result<()> {
        let mut any = false;
        for s in &mut self.screens {
            if let Some(c) = s.cover.take() {
                any = true;
                gpu.drop_layer(&s.surface, c)?;
            }
        }
        if any {
            gpu.trim();
        }
        Ok(())
    }

    /// The shade over every picture as `slot` plays it: down at once going idle without a scene, gone on the wake.
    fn shade(&mut self, gpu: &Gpu, slot: theme::Slot) -> Result<()> {
        let idle = slot == theme::Slot::Idle;
        let play = crate::slots::play(Element::Clock, slot).filter(|_| !idle);
        let origin = self.clock.as_ref().map(|c| middle(c.area())).zip(self.screens.get(self.host)).map(|((x, y), s)| (x / s.surface.w as f32, y / s.surface.h as f32));
        let host = self.host;
        for i in 0..self.screens.len() {
            let (w, h) = (self.screens[i].surface.w as f32, self.screens[i].surface.h as f32);
            let (veil, full) = self.dark(gpu, i)?;
            gpu.rest(veil)?;
            let Some(p) = play else {
                let level = if idle { full } else { 0.0 };
                gpu.fade(veil, level, level, 1.0, 0.0)?;
                continue;
            };
            if matches!(p.variant, "steps" | "wave") {
                let (d, accent) = (dims(), Skin::of(Element::Clock).accent());
                let (wide, tall, line) = (w / d.grid.cells.0 as f32, h / d.grid.cells.1 as f32, (d.grid.line * h / theme::LINES).round().max(1.0));
                let frame = Ink::Drawn(gpu.drawing(wide, tall, |dc| unsafe {
                    dc.Clear(Some(&rgba(accent, d.grid.wash)));
                    Ok(dc.DrawRectangle(&rect(line / 2.0, line / 2.0, wide - line, tall - line), &gpu.brush(rgba(accent, 1.0))?, line, None))
                })?);
                let pieces = if p.variant == "steps" {
                    districts((veil.w as f32, veil.h as f32), full, &frame)
                } else {
                    let (side, line) = (d.ring.0, d.ring.1 * h / theme::LINES);
                    let ring = gpu.drawing(side, side, |dc| unsafe {
                        // a bright stroke in its own soft light
                        for k in [2.0 * 2.0, 2.0, 1.0] {
                            let r = side / 2.0 - line * 2.0 * 2.0;
                            dc.DrawEllipse(&D2D1_ELLIPSE { point: v(side / 2.0, side / 2.0), radiusX: r, radiusY: r }, &gpu.brush(rgba(accent, 1.0 / k))?, line * k, None);
                        }
                        Ok(())
                    })?;
                    let from = origin.filter(|_| i == host).unwrap_or((0.5, 0.5));
                    ripple((w, h), from, full, (&frame, &Ink::Drawn(ring)))
                };
                gpu.pieces(veil, &pieces, p.ms, 0.0)?;
                gpu.flicker(veil, &[(0.0, 1.0), (p.ms, 0.0)], 0.0)?;
                crate::skin::rub_out_after(p.ms);
                continue;
            }
            let (away, keys, held) = shading(p.variant);
            let mut keys: Vec<(f32, f32)> = keys.iter().map(|&(t, a)| (t * p.ms, (a * full).min(1.0))).collect();
            if let Some((dx, dy)) = away {
                // put back at its place once off the screen: it is clear by then
                gpu.shift(veil, (0.0, 0.0), (dx * w, dy * h), p.ms, true)?;
                keys.push((p.ms, 0.0));
            }
            if held { gpu.flicker(veil, &keys, 0.0)? } else { gpu.glide(veil, &keys)? }
        }
        Ok(())
    }

    /// A failing neon tube on one picture no window hides, the idle aside; the time to the next one, 9 to 25 s.
    pub fn neon(&mut self, gpu: &Gpu) -> Result<u32> {
        let free: Vec<usize> = (0..self.screens.len()).filter(|&i| !self.still_on(&self.screens[i].rect)).collect();
        if !self.dim && !free.is_empty() && crate::config::animation("neon") {
            let i = free[self.dice.below(free.len())];
            gpu.flicker(self.veil(gpu, i)?, dims().neon, 0.0)?;
        }
        let (from, spread) = dims().neon_ms;
        Ok(from + self.dice.below(spread as usize) as u32)
    }

    /// The rail's menu closes, pinned or not.
    pub fn close_rail(&mut self, gpu: &Gpu) -> Result<()> {
        let Some(r) = self.rail.as_mut().filter(|r| r.opened().is_some()) else { return Ok(()) };
        let part = r.area();
        r.close();
        self.repaint(gpu, part)?;
        self.paint_menu(gpu)
    }

    /// Smart idle: dims the widgets, a playing track aside, and closes the rail's menu.
    pub fn set_dim(&mut self, gpu: &Gpu, on: bool) -> Result<()> {
        if self.dim == on {
            return Ok(());
        }
        self.dim = on;
        if !on {
            anim::rouse();
            if let Some(mut d) = self.doze.take() {
                d.end(gpu, &self.screens[self.host].surface)?;
            }
        }
        // a pointer left on a long title would scroll it for the whole idle time
        if let Some(p) = self.player.as_mut().filter(|p| on && p.scroll) {
            p.scroll = false;
            let a = p.area();
            self.sync_player(gpu)?;
            self.repaint_deck(gpu, a)?;
        }
        let lit = !self.player.as_ref().is_some_and(Player::playing);
        if !on && crate::config::animation("idle") {
            // waking: the widgets come on as the wake's pick says, each drawing its own dim until then, so the layer is
            // lit at once, once they are drawn so. The long wake also reboots the picture like a CRT behind them, its
            // keys shrunk to the wake's length, and shows the mark: the other picks would all look like it. The wave
            // starts from the clock.
            if let (Some(c), Some(s)) = (&self.clock, self.screens.get(self.host)) {
                anim::wave_from(middle(c.area()), (s.rect.left as f32, s.rect.top as f32), (s.surface.w as f32, s.surface.h as f32));
            }
            if anim::wake_reboots() {
                let k = anim::wake_scale();
                for i in 0..self.screens.len() {
                    let (shade, full) = self.dark(gpu, i)?;
                    let keys: Vec<(f32, f32)> = dims().reboot.iter().map(|&(ms, a)| (ms * k, (a / dims().shade * full).min(1.0))).collect();
                    gpu.rest(shade)?;
                    gpu.glide(shade, &keys)?;
                }
                self.play(gpu, Place::Boot, false, anim::wake_ms())?;
            } else {
                self.shade(gpu, theme::Slot::Wake)?;
            }
            self.woke = Some(Instant::now());
            let mut parts: Vec<D2D_RECT_F> = self.clock.as_ref().map(Clock::area).into_iter().collect();
            parts.extend(self.widgets.as_ref().into_iter().flat_map(|w| [w.gauges_area(), w.acts_area()]));
            parts.extend(self.rail.as_ref().map(Rail::area));
            for p in parts {
                self.repaint(gpu, p)?;
            }
            if let Some(t) = &self.top {
                gpu.fade(t, 1.0, 1.0, 1.0, 0.0)?;
            }
            if let Some((d, p)) = self.deck.as_ref().filter(|_| lit).zip(self.player.as_ref()) {
                let (keys, delay) = anim::wake_flicker(&anim::Part::Player, middle(p.area()));
                gpu.flicker(d, &keys, delay)?;
            }
        } else {
            // a wake cut short leaves its elements half struck on the layer
            let cut = self.woke.take().is_some();
            self.drop_covers(gpu)?;
            let idle = crate::slots::play(Element::Clock, theme::Slot::Idle).filter(|_| on);
            let staged = idle.filter(|p| p.prim != crate::slots::Prim::Fade);
            if on {
                anim::doze(None);
            }
            match staged {
                Some(p) => self.fall_asleep(gpu, p.variant, p.ms)?,
                None if on => self.shade(gpu, theme::Slot::Idle)?,
                None => {
                    for i in 0..self.screens.len() {
                        let shade = self.veil(gpu, i)?;
                        gpu.rest(shade)?;
                        gpu.fade(shade, dims().shade, 0.0, anim::wake_ms().max(1.0), 0.0)?;
                    }
                }
            }
            if cut || staged.is_some() {
                self.redraw(gpu)?;
            }
            for (l, part) in [(self.top.as_ref(), None), (self.deck.as_ref().filter(|_| lit), Some(anim::Part::Player))] {
                let Some(l) = l else { continue };
                // the widgets go one by one in what they draw
                match (staged, part.and_then(|p| anim::doze_keys(&p))) {
                    (Some(_), Some(keys)) => gpu.flicker(l, &keys, 0.0)?,
                    (Some(_), None) => gpu.fade(l, 1.0, 1.0, 1.0, 0.0)?,
                    (None, _) if on => gpu.fade(l, 1.0, DIM, 1.0, 0.0)?,
                    (None, _) => gpu.fade(l, DIM, 1.0, anim::wake_ms().max(1.0), 0.0)?,
                }
            }
        }
        if let Some(r) = &mut self.rail {
            let part = r.area();
            if on {
                self.resume = r.pinned_group();
                r.close();
            } else if let Some(g) = self.resume.take() {
                r.pin(gpu, g)?;
            }
            self.repaint(gpu, part)?;
            self.paint_menu(gpu)?;
        }
        self.sync_marquee(gpu)
    }

    /// The wheel at a point of the screen: turns the rail under it.
    pub fn wheel(&mut self, gpu: &Gpu, hwnd: HWND, sx: i32, sy: i32, down: bool) -> Result<()> {
        let Some(s) = self.screens.get(self.host).filter(|s| s.hwnd == hwnd) else { return Ok(()) };
        let (x, y) = ((sx - s.rect.left) as f32, (sy - s.rect.top) as f32);
        let Some(r) = &mut self.rail else { return Ok(()) };
        let before = r.area();
        if r.wheel(gpu, x, y, down)? {
            let part = union(before, r.area());
            self.repaint(gpu, part)?;
            self.paint_menu(gpu)?;
        }
        Ok(())
    }

    /// The rail's middle in screen pixels, and the window it is drawn in, for the bench's soak.
    pub fn rail_point(&self) -> Option<(HWND, i32, i32)> {
        let (s, r) = (self.screens.get(self.host)?, self.rail.as_ref()?.area());
        Some((s.hwnd, s.rect.left + ((r.left + r.right) / 2.0) as i32, s.rect.top + ((r.top + r.bottom) / 2.0) as i32))
    }

    /// Something that clicks under a point of the widgets' screen.
    pub fn hot(&self, hwnd: HWND, x: f32, y: f32) -> bool {
        Some(hwnd) == self.host_hwnd()
            && (self.rail.as_ref().is_some_and(|r| r.hot(x, y))
                || self.widgets.as_ref().is_some_and(|w| w.act_at(x, y).is_some())
                || self.player.as_ref().is_some_and(|p| p.button_at(x, y).is_some()))
    }

    /// The left button went down on the widgets' screen: the rail takes the mouse when a button or an app is under it.
    pub fn press(&mut self, hwnd: HWND, x: f32, y: f32) {
        if Some(hwnd) == self.host_hwnd() && self.rail.as_mut().is_some_and(|r| r.press(x, y)) {
            self.held = true;
            unsafe { SetCapture(hwnd) };
        }
    }

    /// The mouse went elsewhere mid-press (UAC, Ctrl+Alt+Del): no button-up will come.
    pub fn lost_press(&mut self, gpu: &Gpu) -> Result<()> {
        if !std::mem::take(&mut self.held) {
            return Ok(());
        }
        self.hide_ghost();
        let Some(r) = &mut self.rail else { return Ok(()) };
        let part = r.area();
        r.lost();
        self.repaint(gpu, part)?;
        self.paint_menu(gpu)?;
        self.take_groups(gpu)
    }

    /// What a drag holds follows the pointer, at (`x`, `y`) on the widgets' screen; drawn once as the drag starts.
    fn follow(&mut self, gpu: &Gpu, x: f32, y: f32) -> Result<()> {
        let (Some(r), Some(s)) = (&self.rail, self.screens.get(self.host)) else { return Ok(()) };
        let Some(((w, h), (gx, gy))) = r.ghost() else { return Ok(()) };
        if self.ghost.is_none() {
            let hwnd = ghost_window()?;
            self.ghost = Some((hwnd, gpu.surface(hwnd, 1, 1)?));
        }
        let Some((hwnd, surface)) = &mut self.ghost else { return Ok(()) };
        let (left, top) = (s.rect.left + (x - gx).round() as i32, s.rect.top + (y - gy).round() as i32);
        unsafe {
            if self.ghost_on {
                SetWindowPos(*hwnd, None, left, top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE)?;
            } else {
                let (w, h) = (w.ceil() as i32, h.ceil() as i32);
                gpu.resize(surface, w as u32, h as u32)?;
                gpu.frame(surface, |dc| r.paint_ghost(gpu, dc))?;
                SetWindowPos(*hwnd, Some(HWND_TOPMOST), left, top, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW)?;
                self.ghost_on = true;
            }
        }
        Ok(())
    }

    fn hide_ghost(&mut self) {
        if let Some((hwnd, _)) = self.ghost.as_ref().filter(|_| std::mem::take(&mut self.ghost_on)) {
            unsafe {
                let _ = ShowWindow(*hwnd, SW_HIDE);
            }
        }
    }

    /// The right-click menu of the group under a point of the widgets' screen.
    pub fn group_menu(&self, hwnd: HWND, x: f32, y: f32) -> Option<(String, Vec<crate::arrange::Row>, String)> {
        (Some(hwnd) == self.host_hwnd()).then_some(())?;
        Some(crate::arrange::group_menu(self.rail.as_ref()?.group_at(x, y)?))
    }

    /// The app under a right click on the widgets' screen: its name and path.
    pub fn app_at(&self, hwnd: HWND, x: f32, y: f32) -> Option<(String, std::path::PathBuf)> {
        (Some(hwnd) == self.host_hwnd()).then_some(())?;
        self.rail.as_ref()?.app_at(x, y)
    }

    pub fn disarm(&mut self, gpu: &Gpu) -> Result<()> {
        if !self.widgets.as_mut().is_some_and(|w| std::mem::take(&mut w.armed)) {
            return Ok(());
        }
        self.redo_acts(gpu, Widgets::lay_acts)
    }

    /// The widgets' screen as it shows now, for an offscreen check.
    pub fn snapshot(&mut self, gpu: &Gpu, reading: Reading) -> Result<Option<(u32, u32, Vec<u8>)>> {
        let t = crate::local_time();
        let Some(s) = self.screens.get(self.host) else { return Ok(None) };
        let c = Clock::new(gpu, s.look, s.surface.w as f32, s.surface.h as f32, &lang::time(&t), &lang::long_date(&t).to_uppercase())?;
        self.fill(gpu, reading)?;
        if let Some(r) = &mut self.rail {
            r.preview(gpu)?;
        }
        let s = &self.screens[self.host];
        let (w, h) = (s.surface.w, s.surface.h);
        let mut fx = s.kinds.any().then(|| Fx::new(s.kinds, (w / 2) as f32, (h / 2) as f32));
        for _ in 0..30 {
            fx.as_mut().map(Fx::step);
        }
        Ok(Some((w, h, gpu.snapshot(w, h, |dc| {
            draw_wall(dc, s)?;
            if let Some(f) = &fx {
                unsafe { dc.SetTransform(&windows_numerics::Matrix3x2::scale(2.0, 2.0)) };
                f.draw(gpu, dc, &self.sprites.0, &self.sprites.1)?;
                unsafe { dc.SetTransform(&windows_numerics::Matrix3x2::identity()) };
            }
            draw_widgets(gpu, dc, Some((&c, Face::Time)), &self.widgets, self.rail.as_ref().map(|r| (r, false)), (None, None, 1.0), None)?;
            // the layers as they stack live: the player's deck under the menu
            self.player.as_ref().map_or(Ok(()), |p| p.paint(gpu, dc, false))?;
            self.rail.as_ref().map_or(Ok(()), |r| r.paint_menu(gpu, dc))
        })?)))
    }

    /// The bench's player and gauges, when nothing plays.
    pub fn fill(&mut self, gpu: &Gpu, reading: Reading) -> Result<()> {
        if self.player.is_none() {
            let sample = Now { title: "Snapshot".into(), artist: "ArasakaOS".into(), playing: true, pos: 83.0, at: Instant::now(), dur: 214.0, can: [true; 3], art: None };
            self.show_media(gpu, Some(sample))?;
        }
        // as a reading comes live: the card measured, what stands under it moved
        self.stats(gpu, reading)?;
        if let Some(w) = &mut self.widgets {
            w.from = None;
        }
        // the menu opens within the room the widgets stacked around the rail leave it
        self.stack_rail(gpu)
    }

    /// The accent `place` plays, held whole over the wallpaper, cropped to it: `None` when it is off.
    pub fn scene_snapshot(&self, gpu: &Gpu, place: Place) -> Result<Option<(u32, u32, Vec<u8>)>> {
        let Some(s) = self.screens.get(self.host) else { return Ok(None) };
        let Some(scene) = Scene::new(gpu, place, true, s.surface.w as f32, s.surface.h as f32, s.look.scale, if place == Place::Boot { anim::intro_end() } else { f32::MAX })? else { return Ok(None) };
        let a = scene.area;
        let (x, y) = (a.left.max(0.0).floor(), a.top.max(0.0).floor());
        let (w, h) = (((a.right - x).ceil() as u32).min(s.surface.w), ((a.bottom - y).ceil() as u32).min(s.surface.h));
        Ok(Some((w, h, gpu.snapshot(w, h, |dc| unsafe {
            dc.SetTransform(&windows_numerics::Matrix3x2::translation(-x, -y));
            draw_wall(dc, s)?;
            let at = scene.still();
            scene.under(dc, at, &[]);
            scene.draw(gpu, dc, at, s.look.scale, &[])?;
            dc.SetTransform(&windows_numerics::Matrix3x2::identity());
            Ok(())
        })?)))
    }

    /// Where each widget stands now, as drawn, for the snapshot to check that none covers another.
    pub fn placed(&self) -> Vec<(&'static str, D2D_RECT_F)> {
        let mut out = Vec::new();
        if let Some(c) = &self.clock {
            let w = c.time.w.max(c.date.w);
            let own = rect(c.x(w), c.head, w, c.tall());
            out.push(("clock", c.script.as_ref().map_or(own, |s| union(own, s.1))));
        }
        if let Some(w) = &self.widgets {
            out.extend(crate::config::widget("gauges").then(|| ("gauges", w.card_rect())));
            out.extend(w.act_rects().iter().map(|&r| ("action", r)));
        }
        if let Some(p) = &self.player {
            out.push(("player", p.area()));
        }
        if let Some(r) = self.rail.as_ref().filter(|r| !r.empty()) {
            out.push(("rail", r.area()));
            out.extend(r.menu_area().map(|m| ("rail-menu", m)));
        }
        out
    }
}

fn drop_on(gpu: &Gpu, layer: Option<&Surface>, slides: Option<Slides>) -> Result<()> {
    match (layer, slides) {
        (Some(l), Some(s)) => gpu.drop_slides(l, s),
        _ => Ok(()),
    }
}

/// `shows`: what plays on the widgets and on the rail (the rail's entrance may come later), and the screen's scale.
/// `clock` comes with the logo when it shows in place of the time. `within`: the area drawn again, where only the
/// widgets it touches are painted; a widget in its entrance moves out of its area and is always painted. `rail` comes
/// with whether its scrolling names are on the compositor.
fn draw_widgets(gpu: &Gpu, dc: &Dc, clock: Option<(&Clock, Face)>, widgets: &Option<Widgets>, rail: Option<(&Rail, bool)>, shows: (Option<anim::Show>, Option<anim::Show>, f32), within: Option<D2D_RECT_F>) -> Result<()> {
    let (show, rail_show, scale) = shows;
    let away = |area: D2D_RECT_F| within.is_some_and(|w| !overlaps(area, w));
    // `mirror`: a widget on the other side of its usual one comes in from that side
    let mirrored = |pose: anim::Pose, mirror: bool| anim::Pose { dx: if mirror { -pose.dx } else { pose.dx }, ..pose };
    let part = |part: anim::Part, area: D2D_RECT_F, mirror: bool, draw: &dyn Fn(&Dc) -> Result<()>| match show {
        Some(s) => anim::posed(dc, area, mirrored(s.pose(&part, middle(area)), mirror), scale, draw),
        None if away(area) => Ok(()),
        None => draw(dc),
    };
    if let Some((c, face)) = clock {
        part(anim::Part::Clock, c.area(), false, &|dc| c.draw(gpu, dc, face))?;
    }
    if let Some(w) = widgets {
        if show.is_some() || !away(w.gauges_area()) {
            let area = w.gauges_area();
            let stage = |i, top| show.map(|s| mirrored(s.pose(&anim::Part::Gauge(i), ((area.left + area.right) / 2.0, top)), w.gauges_left));
            w.paint_gauges(gpu, dc, &stage)?;
        }
        part(anim::Part::Acts, w.acts_area(), w.acts_right, &|dc| w.paint_acts(gpu, dc))?;
    }
    if let Some((r, aside)) = rail.filter(|(r, _)| rail_show.is_some() || !away(r.area())) {
        r.paint(gpu, dc, rail_show, within, aside)?;
    }
    Ok(())
}

/// The middle of `r`.
fn middle(r: D2D_RECT_F) -> (f32, f32) {
    ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
}

/// Milliseconds since `at`, below zero while it is still to come.
fn ms_since(at: Instant) -> f32 {
    let now = Instant::now();
    if now >= at { (now - at).as_secs_f32() * 1000.0 } else { -(at - now).as_secs_f32() * 1000.0 }
}

/// The clock's gaps around the date and its rule, at size `k`.
fn rules(l: Look, d: &ClockDims, k: f32) -> f32 {
    l.px(d.date_gap + d.rule_gap * k + d.rule_under)
}

/// Where a part of the clock `part` wide starts on a screen `w` wide, against the edge on the clock's side.
fn clock_x(l: Look, w: f32, right: bool, part: f32) -> f32 {
    if right { w - l.inset(Side::Right) - part } else { l.inset(Side::Left) }
}

static LOGO: &[u8] = include_bytes!("../logo.png");

/// The logo at `w` pixels wide, as a mask: only its shape is drawn.
pub fn logo(gpu: &Gpu, w: f32) -> Result<ID2D1Bitmap1> {
    unsafe {
        let f = wall::wic()?;
        let conv = wall::decode(&f, LOGO)?;
        let (mut iw, mut ih) = (0, 0);
        conv.GetSize(&mut iw, &mut ih)?;
        let (w, h) = (w.round().max(1.0) as u32, ((w * ih as f32 / iw.max(1) as f32).round().max(1.0)) as u32);
        gpu.bitmap(w, h, &wall::scaled(&f, &conv, w, h)?)
    }
}

/// A Japanese accent played over the desktop at start-up, at wake and at unlock: it enters by the accents' motion,
/// stays, and fades out over the last `leave` ms of `ms`.
struct Scene {
    at: Instant,
    ms: f32,
    enter: f32,
    leave: f32,
    /// `None` when the look has it off: the start-up still comes out of the dark.
    mark: Option<Mark>,
    spot: (f32, f32),
    /// The Latin wordmark the script hands over to at start-up, and where it stands.
    word: Option<(Text, ID2D1Brush, (f32, f32))>,
    /// A rule or a seal's frame in the accent, `true` for a frame.
    line: Option<(D2D_RECT_F, bool, ID2D1Brush)>,
    dark: Option<Dark>,
    /// A start-up staged as a scene, in the dark's place.
    act: Option<Act>,
    area: D2D_RECT_F,
}

/// At start-up: the black the scene plays on, which leaves the desktop as the boot slot's variant says.
struct Dark {
    variant: &'static str,
    black: ID2D1Brush,
    pen: ID2D1Brush,
    glare: ID2D1Brush,
    /// The wordmark's glitch into the script, just before the mark leaves.
    glitch: Option<crate::script::Glitch>,
    line: f32,
}

impl Dark {
    fn new(gpu: &Gpu, skin: &Skin, word: bool, scale: f32) -> Result<Self> {
        let l = &skin.look;
        let px = l.tokens.scale.display.px;
        Ok(Self {
            variant: anim::boot_play().0,
            black: gpu.brush(rgba(0, 1.0))?,
            pen: gpu.brush(rgba(skin.accent(), 1.0))?,
            glare: gpu.brush(rgba(theme::global().desk().glare, 1.0))?,
            glitch: if word { crate::script::Glitch::new(gpu, skin, px, px, scale)? } else { None },
            line: l.tokens.rule(scale),
        })
    }

    /// The mark is gone from this share of the start-up on.
    fn mark_until(&self) -> f32 {
        let keys = anim::cover(self.variant);
        keys.iter().rev().find(|k| k.1 >= 1.0).map_or(0.0, |k| k.0)
    }

    /// The mark's opacity `p` into the start-up: with the black where the black fades, before it opens where it parts;
    /// the boot log and the plain fade come without it, the neon sign draws it.
    fn mark(&self, p: f32) -> f32 {
        match self.variant {
            "post" | "ignite" | "materializeAlt" | "fadeall" => 0.0,
            "cascade" => anim::covered(self.variant, p),
            _ => ((self.mark_until() - p) / theme::global().effects().mark_leaves).clamp(0.0, 1.0),
        }
    }

    /// The black over `r`, `p` into the start-up.
    fn draw(&self, dc: &Dc, r: &D2D_RECT_F, p: f32) {
        let (left, d) = (anim::covered(self.variant, p), theme::global().effects());
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        unsafe {
            match self.variant {
                // the dark parts from a line drawn across the middle
                "horizon" => {
                    let from = self.mark_until() - d.mark_leaves;
                    let (half, run) = (h / 2.0 * left, ((p - from) / d.mark_leaves).clamp(0.0, 1.0) * w);
                    dc.FillRectangle(&rect(0.0, 0.0, w, half), &self.black);
                    dc.FillRectangle(&rect(0.0, h - half, w, half), &self.black);
                    let m = theme::global().change();
                    for &(ahead, light) in m.blades {
                        let half = h / 2.0 * left.powf(ahead);
                        self.pen.SetOpacity(light * left.sqrt());
                        for y in [half - self.line, h - half] {
                            dc.FillRectangle(&rect((w - run) / 2.0, y, run, self.line), &self.pen);
                        }
                    }
                    if run < w {
                        let tip = w * m.tips;
                        for x in [(w - run) / 2.0, (w + run) / 2.0 - tip] {
                            dc.FillRectangle(&rect(x, h / 2.0 - self.line, tip.min(run), 2.0 * self.line), &self.glare);
                        }
                    }
                }
                // it falls by columns, one after the other
                "cascade" => {
                    let m = theme::global().change();
                    let wide = (w / m.columns as f32).ceil();
                    for i in 0..m.columns {
                        let late = m.column_late * i as f32 / m.columns as f32;
                        let gone = ((1.0 - left - late) / (1.0 - m.column_late)).clamp(0.0, 1.0);
                        let (x, y) = (i as f32 * wide, h * gone * gone);
                        dc.FillRectangle(&rect(x, y, wide, h - y), &self.black);
                        if gone > 0.0 && gone < 1.0 {
                            self.pen.SetOpacity(1.0 - gone);
                            dc.FillRectangle(&rect(x, y, wide, m.column_foot * self.line), &self.pen);
                        }
                    }
                }
                _ => {
                    self.black.SetOpacity(left);
                    dc.FillRectangle(r, &self.black);
                }
            }
        }
    }
}

impl Scene {
    /// The accent `place` shows on a screen `w` by `h` at `scale`; `boot`: with the wordmark, at start-up.
    fn new(gpu: &Gpu, place: Place, boot: bool, w: f32, h: f32, scale: f32, ms: f32) -> Result<Option<Self>> {
        let start = boot && place == Place::Boot;
        let found = crate::script::mark(gpu, place, scale, |layout| match (place, layout) {
            (Place::Boot, "corner") => ("display", "solid", false, false),
            (Place::Boot, "row") => ("hero", "solid", false, false),
            (Place::Boot, _) => ("hero", "solid", true, false),
            (_, "seal") => ("display", "solid", true, true),
            (_, "watermark") => ("hero", "veil", true, false),
            _ => ("hero", "glass", true, false),
        })?;
        if found.is_none() && !start {
            return Ok(None);
        }
        let (mark, layout) = found.unzip();
        let (mw, mh) = mark.as_ref().map_or((0.0, 0.0), |m| (m.w, m.h));
        let skin = Skin::of(Element::Clock);
        let l = skin.look;
        let sp = |t: Tok| l.px(t, scale);
        let [.., far] = l.spaces().map(|v| theme::px(v, scale));
        let hair = l.tokens.hair(scale);
        let word = (start && mark.is_some())
            .then(|| Ok::<_, windows::core::Error>((skin.head(gpu, crate::script::LATIN, l.tokens.scale.display.px, scale)?, gpu.brush(rgba(skin.dim(), 1.0))?)))
            .transpose()?;
        let accent = gpu.brush(rgba(skin.accent(), 1.0))?;
        let (cx, cy) = (w / 2.0, h / 2.0);
        let (gap, (ww, wh)) = (sp(Tok::Space6), word.as_ref().map_or((0.0, 0.0), |(t, _)| (t.w, t.h)));
        let (spot, word_at, line) = match (place, layout.unwrap_or_default()) {
            (Place::Boot, "row") => {
                let rule = far * 2.0;
                let wide = mw + if word.is_some() { gap * 2.0 + rule + ww } else { 0.0 };
                let x = cx - wide / 2.0;
                let rx = x + mw + gap;
                (
                    (x, cy - mh / 2.0),
                    (rx + rule + gap, cy - wh / 2.0),
                    word.is_some().then(|| (rect(rx, cy - hair / 2.0, rule, hair), false)),
                )
            }
            (Place::Boot, "corner") => {
                let (right, bottom) = (w - far, h - far);
                ((right - mw, bottom - mh), (right - mw - gap - ww, bottom - wh), None)
            }
            (Place::Boot, _) => {
                let tall = mh + if word.is_some() { gap + wh } else { 0.0 };
                let y = cy - tall / 2.0;
                ((cx - mw / 2.0, y), (cx - ww / 2.0, y + mh + gap), None)
            }
            (_, "seal") => {
                let pad = sp(Tok::Space4);
                let at = (cx - mw / 2.0, cy - mh / 2.0);
                (at, (0.0, 0.0), Some((rect(at.0 - pad, at.1 - pad, mw + pad * 2.0, mh + pad * 2.0), true)))
            }
            (_, "watermark") => ((w - far * 2.0 - mw, cy - mh / 2.0), (0.0, 0.0), None),
            _ => ((cx - mw / 2.0, cy - mh / 2.0), (0.0, 0.0), None),
        };
        let mut area = rect(spot.0, spot.1, mw, mh);
        if word.is_some() {
            area = union(area, rect(word_at.0, word_at.1, ww, wh));
        }
        if let Some((r, _)) = line {
            area = union(area, r);
        }
        // a frame's stroke and Neon's glow reach past the box
        let reach = sp(Tok::Space4);
        let area = rect(area.left - reach, area.top - reach, area.right - area.left + reach * 2.0, area.bottom - area.top + reach * 2.0);
        let dark = start.then(|| Dark::new(gpu, &skin, word.is_some(), scale)).transpose()?;
        let act = dark.as_ref().map(|d| Act::new(gpu, &skin, d.variant, (w, h), scale, mark.as_ref())).transpose()?.flatten();
        let area = if dark.is_some() { rect(0.0, 0.0, w, h) } else { area };
        Ok(Some(Self {
            at: Instant::now(),
            ms,
            enter: if place == Place::Lock { 0.0 } else { l.ms(Tok::Sweep) },
            leave: l.ms(Tok::Lift),
            mark,
            spot,
            word: word.map(|(t, b)| (t, b, word_at)),
            line: line.map(|(r, frame)| (r, frame, accent)),
            dark,
            act,
            area,
        }))
    }

    /// The moment a still of it shows.
    fn still(&self) -> f32 {
        self.dark.as_ref().and_then(|d| theme::boot_cues(d.variant)).map_or(self.enter.max(1.0), |c| c.still * self.ms)
    }

    /// What lies under the widgets `t` ms in, `items` being the elements it brings in.
    fn under(&self, dc: &Dc, t: f32, items: &[Item]) {
        if let Some(a) = &self.act {
            a.under(dc, t / self.ms, items);
        }
    }

    /// Played `t` ms in, over the widgets.
    fn draw(&self, gpu: &Gpu, dc: &Dc, t: f32, scale: f32, items: &[Item]) -> Result<()> {
        let p = t / self.ms;
        match (&self.act, &self.dark) {
            (Some(a), _) => a.over(gpu, dc, p, items, self.mark.as_ref())?,
            (None, Some(d)) => d.draw(dc, &self.area, p),
            (None, None) => {}
        }
        if let Some(mark) = &self.mark {
            self.script(dc, mark, t, scale);
        }
        Ok(())
    }

    /// The accent and its wordmark.
    fn script(&self, dc: &Dc, mark: &Mark, t: f32, scale: f32) {
        let p = t / self.ms;
        let (o, shown) = if self.enter > 0.0 { mark.enter(t / self.enter) } else { (1.0, 1.0) };
        let o = o * self.dark.as_ref().map_or(((self.ms - t) / self.leave).clamp(0.0, 1.0), |d| d.mark(p));
        if o <= 0.0 {
            return;
        }
        mark.draw(dc, self.spot.0, self.spot.1, o, shown);
        let lit = (t / self.enter.max(1.0)).clamp(0.0, 1.0) * o;
        if let Some((text, pen, (x, y))) = &self.word {
            // the name glitches into the script just before the mark leaves, when it has been there long enough to read
            let glitch = self.dark.as_ref().and_then(|d| d.glitch.as_ref().map(|g| (g, d.mark_until() * self.ms - g.ms())));
            match glitch.filter(|&(_, from)| from >= self.enter && t >= from).map(|(g, from)| (g, t - from)) {
                Some((g, gt)) => {
                    g.turn(dc, crate::script::LATIN, g.to, gt.min(g.ms() - 1.0), x + text.w / 2.0, y + text.h / 2.0, lit, 0);
                }
                None => {
                    unsafe { pen.SetOpacity(lit) };
                    text.decorate(dc, *x, *y, pen);
                }
            }
        }
        if let Some((r, frame, pen)) = &self.line {
            unsafe {
                pen.SetOpacity(lit);
                if *frame {
                    dc.DrawRectangle(r, pen, theme::of(Element::Clock).tokens.rule(scale), None);
                } else {
                    dc.FillRectangle(r, pen);
                }
            }
        }
    }
}

/// The clock in the top left corner: the time, the date and a red line, over a soft shadow for bright pictures. The
/// shadow is recorded before the frame: Direct2D draws one thing at a time.
struct Clock {
    look: Look,
    d: ClockDims,
    family: Family,
    /// The screen's width, and whether the clock stands in its top right corner, aligned on its right edge.
    w: f32,
    right: bool,
    /// Its size against the full clock's: the compact one is smaller, all of it.
    k: f32,
    /// The logo's width: smaller with the compact clock.
    logo_w: f32,
    face: Font,
    /// Netrunner's prompt over the time, where the clock starts, and where the time starts under the prompt.
    prefix: Option<Text>,
    head: f32,
    top: f32,
    /// In a bottom corner.
    low: bool,
    time: Text,
    date: Text,
    shadow: ID2D1Image,
    /// Neon's slanted plate under the date.
    plate: Option<ID2D1PathGeometry>,
    /// The Japanese accent: where it stands and its layout.
    script: Option<(Mark, D2D_RECT_F, &'static str)>,
    /// The logo's red, cyan and white, the time's ink, the date's, the rule's, the second colour, Netrunner's prefix.
    pens: Kept<[ID2D1Brush; 8]>,
}

/// What the clock shows in its time's place: the time or the logo flashing.
#[derive(Clone, Copy)]
enum Face<'a> {
    Time,
    Logo(&'a ID2D1Bitmap1),
}

impl Clock {
    /// `w`: the screen's width. The family sets the faces and the sizes against Corpo's, its glow and its rule.
    /// `h`: the screen's height, for a clock in a bottom corner.
    fn new(gpu: &Gpu, base: Look, w: f32, h: f32, time: &str, date: &str) -> Result<Self> {
        let skin = Skin::of(Element::Clock);
        let (t, family, d) = (skin.look.tokens, skin.family(), skin.look.clock());
        let l = crate::widgets::sized(base, Element::Clock);
        let k = if crate::config::widget_style("clockStyle", "compact") { d.compact } else { 1.0 };
        let hero = t.scale.hero.px / theme::tokens(Family::Corpo).scale.hero.px;
        let face = crate::widgets::font(t.hero, l.px(d.time * k * hero), d.time_track);
        let time = gpu.text(time, face.0, face.1, face.2, face.3)?;
        let df = crate::widgets::font(t.head, l.px(d.date * k), d.date_track);
        let date = gpu.text(date, df.0, df.1, df.2, df.3)?;
        let prefix = (family == Family::Netrunner).then(|| gpu.text("// sys.time", t.figures.family, l.px(d.prefix * k), DWRITE_FONT_WEIGHT(t.figures.weight as i32), 0.0)).transpose()?;
        let corner = theme::layout().clock;
        let right = matches!(corner, Corner::TopRight | Corner::BottomRight);
        let lead = prefix.as_ref().map_or(0.0, |p| p.h + l.px(d.prefix_gap));
        let tall = lead + rules(l, &d, k) + time.h + date.h;
        let low = matches!(corner, Corner::BottomLeft | Corner::BottomRight);
        // at the bottom, over the action buttons sharing its corner
        let head = if low { h - l.above_bars() - crate::widgets::acts_in(base, corner) - tall } else { l.inset(Side::Top) };
        let top = head + lead;
        let dy = top + l.px(d.date_gap) + time.h;
        // Neon's tubes glow in their colour, the others lift off the wallpaper on a soft shadow
        let tint = if family == Family::NeonStreet { skin.accent() } else { 0 };
        let (shade, sigma) = (gpu.brush(rgba(tint, d.shade_alpha))?, l.px(d.shade_blur));
        let shadow = gpu.glow(sigma, |dc| {
            time.draw(dc, clock_x(l, w, right, time.w), top + l.px(d.drop), &shade);
            date.draw(dc, clock_x(l, w, right, date.w), dy + l.px(d.drop), &shade);
            Ok(())
        })?;
        let plate = (family == Family::NeonStreet)
            .then(|| {
                let (x, pad, slant) = (clock_x(l, w, right, date.w), l.px(d.plate_pad), date.h * d.slant);
                let (x0, x1, y0, y1) = (x - pad, x + date.w + pad, dy - l.px(d.plate_rise), dy + date.h + l.px(d.plate_rise));
                gpu.polygon(&[v(x0 + slant, y0), v(x1 + slant, y0), v(x1 - slant, y1), v(x0 - slant, y1)])
            })
            .transpose()?;
        let script = Self::script(gpu, l, w, right, k, head, top + rules(l, &d, k) + time.h + date.h, low, time.w.max(date.w))?;
        Ok(Self { look: l, d, family, w, right, k, logo_w: l.px(d.logo * k), face, prefix, head, top, low, time, date, shadow, plate, script, pens: Kept::default() })
    }

    /// The accent of a clock `wide` px wide from `head` to `under`: a column on the side facing the screen, or
    /// behind its middle; at the bottom it stands on the clock's last line.
    #[allow(clippy::too_many_arguments)]
    fn script(gpu: &Gpu, l: Look, w: f32, right: bool, k: f32, head: f32, under: f32, low: bool, wide: f32) -> Result<Option<(Mark, D2D_RECT_F, &'static str)>> {
        let Some((m, layout)) = crate::script::mark(gpu, Place::Clock, l.px(1.0) * k, |layout| (if layout == "behind" { "hero" } else { "display" }, "veil", true, false))? else {
            return Ok(None);
        };
        let sp = |t: Tok| theme::of(Element::Clock).px(t, l.px(1.0));
        let x0 = clock_x(l, w, right, wide);
        let off = sp(Tok::Space4) * if layout == "rule" { 2.0 } else { 1.0 };
        let x = match layout {
            "behind" => x0 + (wide - m.w) / 2.0,
            _ if right => x0 - off - m.w,
            _ => x0 + wide + off,
        };
        let y = match layout {
            _ if low => under - m.h,
            "behind" => (head - sp(Tok::Space4)).max(0.0),
            _ => head + sp(Tok::Space4),
        };
        let at = rect(x, y, m.w, m.h);
        Ok(Some((m, at, layout)))
    }

    /// The time written `s`, as the digits of a new minute roll: the shadow stays the new minute's.
    fn digits(&self, gpu: &Gpu, s: &str) -> Result<Text> {
        gpu.text(s, self.face.0, self.face.1, self.face.2, self.face.3)
    }

    fn x(&self, w: f32) -> f32 {
        clock_x(self.look, self.w, self.right, w)
    }

    /// What it covers, its shadow and the logo that may stand in for the time included.
    fn area(&self) -> D2D_RECT_F {
        let l = self.look;
        let side = l.inset(if self.right { Side::Right } else { Side::Left });
        let w = side + l.px(self.d.reach) + self.time.w.max(self.date.w).max(self.logo_w).max(l.px(self.d.least * self.k));
        let top = (self.head - l.edge).max(0.0);
        let own = rect(if self.right { self.w - w } else { 0.0 }, top, w, self.under() + l.px(self.d.below) - top);
        self.script.as_ref().map_or(own, |s| union(own, s.1))
    }

    /// The clock's height, from its first line to its last.
    fn tall(&self) -> f32 {
        self.under() - self.head
    }

    /// The bottom of its rule.
    fn under(&self) -> f32 {
        self.top + rules(self.look, &self.d, self.k) + self.time.h + self.date.h
    }

    /// `face`: the time, or the logo flashing in its place, a white sign split into red and cyan.
    fn draw(&self, gpu: &Gpu, dc: &Dc, face: Face) -> Result<()> {
        let (l, gap, d) = (self.look, self.top, &self.d);
        let dy = gap + l.px(d.date_gap) + self.time.h;
        let skin = Skin::of(Element::Clock).on_desk(self.area());
        let pens = self.pens.get(|| {
            let b = |hex: u32, a: f32| gpu.brush(rgba(hex, a));
            let ink = if self.family == Family::Holo {
                gpu.gradient(0.0, 0.0, 1.0, 0.0, &[(0.0, rgba(skin.text(), 1.0)), (d.iridescence, rgba(skin.accent2(), 1.0)), (1.0, rgba(skin.accent(), 1.0))])?
            } else {
                b(skin.text(), 1.0)?
            };
            // Neon's date stands on its accent plate: the darker or lighter end of the palette, whichever reads on it
            let r = skin.look.roles;
            let on_plate = if theme::contrast(r.bg, r.accent2) >= theme::contrast(r.text, r.accent2) { r.bg } else { r.text };
            let date = if self.family == Family::NeonStreet { crate::skin::hex(on_plate) } else { skin.dim() };
            Ok([b(skin.accent(), d.red_alpha)?, b(d.cyan, d.cyan_alpha)?, b(d.white, 1.0)?, ink, b(date, 1.0)?, b(skin.accent(), 1.0)?, b(skin.accent2(), 1.0)?, b(crate::skin::hex(theme::legible(r.accent2, &r)), 1.0)?])
        })?;
        let [red, cyan, white, ink, soft, line, second, prefix] = &*pens;
        if let Some(p) = &self.prefix {
            p.draw(dc, self.x(p.w), self.head, prefix);
        }
        let logo = |b: &ID2D1Bitmap1| unsafe {
            let s = b.GetSize();
            let top = gap + (self.time.h - s.height) / 2.0;
            let src = rect(0.0, 0.0, s.width, s.height);
            dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            let split = l.px(d.split);
            for (dx, pen) in [(split, red), (-split, cyan), (0.0, white)] {
                dc.FillOpacityMask(b, pen, Some(&rect(self.x(s.width) + dx, top, s.width, s.height)), Some(&src));
            }
            dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        };
        if let Some((m, at, "behind")) = &self.script {
            m.draw(dc, at.left, at.top, 1.0, 1.0);
        }
        match face {
            Face::Logo(b) => logo(b),
            Face::Time => {
                unsafe { dc.DrawImage(&self.shadow, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER) };
                let x = self.x(self.time.w);
                unsafe { ink.SetTransform(&(windows_numerics::Matrix3x2::scale(self.time.w, 1.0) * windows_numerics::Matrix3x2::translation(x, 0.0))) };
                self.time.draw(dc, x, gap, ink);
            }
        }
        if let Some(p) = &self.plate {
            unsafe { dc.FillGeometry(p, second, None) };
        }
        self.date.draw(dc, self.x(self.date.w), dy, soft);
        let y = dy + self.date.h + l.px(d.rule_gap * self.k);
        let hair = skin.look.tokens.hair(l.scale);
        unsafe {
            match self.family {
                Family::Corpo => dc.FillRectangle(&rect(self.x(l.px(d.mark * self.k)), y, l.px(d.mark * self.k), hair), line),
                Family::Netrunner => {
                    let (w, lead) = (l.px(d.line * self.k), l.px(d.lead * self.k));
                    let x = self.x(w);
                    second.SetOpacity(0.5);
                    dc.FillRectangle(&rect(x, y, w, hair), second);
                    second.SetOpacity(1.0);
                    dc.FillRectangle(&rect(if self.right { x + w - lead } else { x }, y, lead, hair), line);
                }
                Family::NeonStreet => {}
                Family::Holo => {
                    let w = l.px(d.halo_line * self.k);
                    second.SetOpacity(d.halo_alpha);
                    dc.FillRectangle(&rect(self.x(w), y, w, hair), second);
                    second.SetOpacity(1.0);
                }
            }
        }
        if let Some((m, at, how)) = self.script.as_ref().filter(|s| s.2 != "behind") {
            m.draw(dc, at.left, at.top, 1.0, 1.0);
            if *how == "rule" {
                let gap = skin.look.px(Tok::Space4, l.px(1.0));
                let x = if self.right { at.right + gap } else { at.left - gap - hair };
                unsafe {
                    line.SetOpacity(skin.look.get(Tok::Plate));
                    dc.FillRectangle(&rect(x, at.top, hair, at.bottom - at.top), line);
                    line.SetOpacity(1.0);
                }
            }
        }
        Ok(())
    }
}

impl crate::live::Restyle for Desk {
    /// New colours or glass strength only need a paint: the widgets' brushes follow the look. A new family, layout or
    /// glass builds them again; the rail's pictures are made again in the background.
    fn restyle(&mut self, gpu: &Gpu, todo: &crate::live::Todo) -> Result<()> {
        if todo[Element::Rail as usize] == Some(crate::live::Change::Shape) {
            groups::reload();
        }
        self.relayout(gpu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_wake_choice_shades_the_desktop_its_own_way() {
        // the neon strike, the power grid and the wave play their own scene over it
        let all: Vec<_> = theme::Slot::Wake.variants().iter().filter(|v| !["strikeCur", "steps", "wave"].contains(v)).map(|v| (v, shading(v))).collect();
        for (i, (v, a)) in all.iter().enumerate() {
            assert!(all[..i].iter().all(|(_, b)| a != b), "{v} shades as another");
        }
    }

    #[test]
    fn the_power_grid_starts_dark_and_comes_back_whole() {
        let all = districts((1.0, 1.0), 0.6, &Ink::Colour(1));
        let shades: Vec<&Piece> = all.iter().filter(|p| p.ink.is_none()).collect();
        assert!((shades.iter().map(|p| (p.band.right - p.band.left) * (p.band.bottom - p.band.top)).sum::<f32>() - 1.0).abs() < 1e-3);
        assert!(shades.iter().all(|p| p.poses[0].show == 0.6));
        for p in &all {
            assert!(p.poses.windows(2).all(|k| k[0].at <= k[1].at) && p.poses.iter().all(|k| k.at <= 1.0) && p.poses.last().unwrap().show == 0.0, "{p:?}");
        }
    }

    #[test]
    fn the_wave_clears_from_the_clock_outwards_and_leaves_nothing() {
        let all = ripple((1920.0, 1080.0), (0.1, 0.1), 0.6, (&Ink::Colour(1), &Ink::Colour(2)));
        let shades: Vec<&Piece> = all.iter().filter(|p| p.ink.is_none()).collect();
        assert!((shades.iter().map(|p| (p.band.right - p.band.left) * (p.band.bottom - p.band.top)).sum::<f32>() - 1.0).abs() < 1e-3);
        let cleared = |p: &Piece| p.poses[1].at;
        let (near, far) = (shades.first().unwrap(), shades.last().unwrap());
        assert!(cleared(near) < cleared(far), "the corner by the clock clears first");
        for p in &all {
            assert!(p.poses.windows(2).all(|k| k[0].at <= k[1].at) && p.poses.iter().all(|k| k.at <= 1.0) && p.poses.last().unwrap().show == 0.0, "{p:?}");
        }
    }

    fn at(left: i32, main: bool, full: bool) -> (RECT, bool, bool) {
        (RECT { left, top: 0, right: left + 2560, bottom: 1440 }, main, full)
    }

    #[test]
    fn the_clock_keeps_the_margin_from_every_edge_and_bar() {
        use crate::bar::Skin as Bar;
        for side in [Side::Bottom, Side::Top, Side::Left, Side::Right] {
            let l = Look { scale: 1.5, icon: 60.0, pad: 12.0, lift: 15.0, edge: 30.0, gap: 30.0, bars: 99.0, side: 15.0, art: 1.0, font: 1.0, size: 1.0, skin: Bar::Plate, bar_side: side, second: false, compact: false, dims: winrust_common::theme::Setup::default().look(None).dock() };
            let (w, part) = (2560.0, 400.0);
            let past_bar = |s: Side| if s == side { l.lift + l.bar_h() + l.gap } else { 0.0 };
            assert_eq!(clock_x(l, w, false, part), l.edge + past_bar(Side::Left), "{side:?}");
            assert_eq!(w - clock_x(l, w, true, part) - part, l.edge + past_bar(Side::Right), "{side:?}");
        }
    }

    #[test]
    fn widgets_leave_a_fullscreen_main_screen_for_the_nearest_free_one() {
        assert_eq!(pick_host(&[at(-2560, false, false), at(0, true, false)]), 1);
        assert_eq!(pick_host(&[at(-2560, false, false), at(0, true, true)]), 0);
        assert_eq!(pick_host(&[at(-2560, false, false), at(0, true, true), at(2560, false, false)]), 2);
        assert_eq!(pick_host(&[at(-2560, false, true), at(0, true, true)]), 1);
    }
}
