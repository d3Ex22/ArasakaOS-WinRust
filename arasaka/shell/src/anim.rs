//! The desktop widgets' motions, as the previous theme played them: their entrance, the red sweep entering a hovered
//! button, the gauges filling to a new reading, and the glitch that now and then tears an element apart.
use crate::{GLITCH_MS, bar::pal, config::glitch_style, skin::Skin, slots, wall::Dice};
use arasaka_winfx::motion::Signal;
use arasaka_ui::{
    D2D_RECT_F, Dc, Gpu, ID2D1Brush, ID2D1Image, Surface,
    motion::{self, ARRIVE, SETTLE},
    clipped, rgba, turned, v,
};
use winrust_common::theme::{self, Cues, EffectDims, Element, FLASH, GLITCH, GLITCH_SIGNS, LOGO_FLASH, LONG_WAKE, Parts, RAMP, RISE, SLIDE_IN, STEPS, STRIKE, SURGE, Shape, Slot, TUBE, TYPE_IN, Tok};
pub use winrust_common::theme::IDLE_DIM;
use arasaka_ui::Instant;
use std::cell::Cell;
use windows::{
    Win32::Graphics::Direct2D::{
        Common::{D2D1_COMPOSITE_MODE_SOURCE_OVER, D2D_RECT_F as Rect},
        D2D1_ROUNDED_RECT, D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1, ID2D1Geometry,
    },
    core::{Interface, Result},
};
use windows_numerics::{Matrix3x2, Vector2};

/// The motions' derived values.
fn fx() -> EffectDims {
    theme::global().effects()
}

/// The keys a wake lights along in `variant`, and whether each holds until the next: a glitch jumps, a light glides.
fn wake_keys(variant: &str) -> (theme::Keys, bool) {
    match variant {
        "ramp" => (RAMP, false),
        "scan" | "depth" => (RISE, false),
        "wave" => (SURGE, false),
        "steps" => (STEPS, true),
        _ => (STRIKE, true),
    }
}

/// The long wake: the picture reboots like a CRT and the mark shows, behind the widgets striking on.
pub fn wake_reboots() -> bool {
    slots::of(Slot::Wake).is_some_and(|p| p.variant == "strikeCur")
}

/// The opacity at `p`, a share of the wake's time, along `keys`: dim before it starts.
fn lit((keys, held): (theme::Keys, bool), p: f32) -> f32 {
    if held || p < 0.0 { keys.iter().rev().find(|k| k.0 <= p).map_or(IDLE_DIM, |k| k.1) } else { along(keys, p) }
}

/// An element waking `t` ms ago that strikes after `delay` ms, for `ms`: dim until then.
pub fn strike(t: f32, delay: f32, ms: f32) -> f32 {
    lit(wake_keys(wake_of_all()), (t - delay) / ms)
}

fn wake_of_all() -> &'static str {
    slots::of(Slot::Wake).map_or("strikeCur", |p| p.variant)
}

/// When tile `k` of a bar strikes in a wake and for how long, `delay` and `ms` the wake's: each at its own pace where
/// the wake glitches, so that they never blink together, or as the wave reaches it at `at` on the screens, the last
/// one when it is not said.
pub fn tile_wake(k: usize, (delay, ms): (f32, f32), at: Option<Spot>) -> (f32, f32) {
    match wake_of_all() {
        "wave" => waved(at.map_or(1.0, |at| reach(on_widgets(at)))),
        variant => uneven_in(variant, k, (delay, ms)),
    }
}

fn uneven_in(variant: &str, k: usize, (delay, ms): (f32, f32)) -> (f32, f32) {
    let paces = fx().wake_uneven;
    let (late, long) = if wake_keys(variant).1 { paces[k % paces.len()] } else { (0.0, 1.0) };
    (delay + late * ms, ms * long)
}

/// A point of the widgets' screen, in pixels from its top left corner.
pub type Spot = (f32, f32);

/// When an element the wave reaches `reach` of its way out strikes and for how long, in ms.
fn waved(reach: f32) -> (f32, f32) {
    let (spread, long) = fx().wave;
    (reach * spread * wake_ms(), long * wake_ms())
}

/// The wave starts at `origin`, the clock's middle on the widgets' screen, which stands at `corner` on the screens and
/// is `size` pixels.
pub fn wave_from(origin: Spot, corner: Spot, size: (f32, f32)) {
    WAVE.set((origin, corner, size));
}

/// A point of the screens on the widgets' screen.
pub fn on_widgets((x, y): Spot) -> Spot {
    let (_, (cx, cy), _) = WAVE.get();
    (x - cx, y - cy)
}

/// How far out the wave is when it reaches `at`, 0 at its start, 1 in the farthest corner of the widgets' screen and
/// past it.
fn reach(at: Spot) -> f32 {
    let ((ox, oy), _, (w, h)) = WAVE.get();
    let far = |(x, y): Spot| (x - ox).hypot(y - oy);
    (far(at) / [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].map(far).into_iter().fold(1.0, f32::max)).min(1.0)
}

thread_local! {
    static WAVE: Cell<(Spot, Spot, (f32, f32))> = const { Cell::new(((0.0, 0.0), (0.0, 0.0), (1.0, 1.0))) };
    /// The idle staged as a scene that plays or has played: since when, its variant and its length in ms. Then, from the
    /// wake on, its variant and how far it was.
    static DOZE: Cell<Option<(Instant, &'static str, f32)>> = const { Cell::new(None) };
    static SLEPT: Cell<Option<(&'static str, f32)>> = const { Cell::new(None) };
}

/// The desktop goes idle, as a scene or not.
pub fn doze(scene: Option<(Instant, &'static str, f32)>) {
    DOZE.set(scene);
    SLEPT.set(None);
}

/// The desktop wakes: its elements come up from where the scene had them.
pub fn rouse() {
    SLEPT.set(DOZE.take().map(|(at, variant, ms)| (variant, progress(at, ms))));
}

/// What `part` keeps of its light at `p`, a share of the idle scene `variant`.
fn dozing(part: &Part, variant: &str, p: f32) -> f32 {
    let d = theme::global().doze();
    let fall = d.fall(variant);
    let (from, long) = part.of(&fall.parts);
    let q = ((p - from - d.step * part.place() as f32) / long).clamp(0.0, 1.0);
    let gone = if fall.held { held(fall.way, q) } else { along(fall.way, q) };
    1.0 - (1.0 - d.rest(matches!(part, Part::Clock))) * gone
}

/// The idle scene `variant` changed the light of an element among `parts` between `was` and `now`, shares of its time.
pub fn dims(parts: fn(usize) -> Part, variant: &str, was: f32, now: f32) -> bool {
    (0..=fx().cascade_max).any(|i| {
        let level = |p: f32| (dozing(&parts(i), variant, p) * 255.0).round();
        level(was) != level(now)
    })
}

/// The value of `keys` at `p`, each held until the next.
fn held(keys: theme::Keys, p: f32) -> f32 {
    keys.iter().rev().find(|k| k.0 <= p).map_or(0.0, |k| k.1)
}

/// The light a wake finds on `part`.
pub fn floor(part: &Part) -> f32 {
    SLEPT.get().map_or(0.0, |(variant, p)| dozing(part, variant, p))
}

/// `part` going idle with the scene that plays, as the compositor runs it: `None` without one.
pub fn doze_keys(part: &Part) -> Option<Vec<(f32, f32)>> {
    let (_, variant, ms) = DOZE.get()?;
    let (from, long) = part.of(&theme::global().doze().fall(variant).parts);
    let n = 2 * fx().wake_fine;
    let at = (0..=n).map(|i| from + long * i as f32 / n as f32);
    Some(std::iter::once(0.0).chain(at).map(|p| (p * ms, dozing(part, variant, p))).collect())
}

/// The wake's length, as look.txt sets it.
pub fn wake_ms() -> f32 {
    crate::slots::of(Slot::Wake).map_or_else(|| theme::of(Slot::Wake.element()).get(Tok::Scene), |p| p.ms)
}

/// The wake's timing against the long one: its delays and strikes shrink with it, its cascades do not.
pub fn wake_scale() -> f32 {
    wake_ms() / LONG_WAKE
}

/// An element of the entrance and of the wake; the rail's buttons come one after the other by their distance from
/// the focused one, the gauges from the top down.
pub enum Part {
    Clock,
    Button(usize),
    Gauge(usize),
    Acts,
    Player,
    Tray,
}

/// The step of a cascade before `part`.
fn cascade(part: &Part) -> f32 {
    match part {
        Part::Button(_) | Part::Gauge(_) => part.step(Tok::Cascade) * part.place() as f32,
        _ => 0.0,
    }
}

impl Part {
    /// A step of its element's motion scale, ms.
    fn step(&self, t: Tok) -> f32 {
        theme::of(self.element()).get(t)
    }

    /// The element whose look and motions it takes.
    pub fn element(&self) -> Element {
        match self {
            Part::Clock => Element::Clock,
            Part::Button(_) => Element::Rail,
            Part::Gauge(_) => Element::Gauges,
            Part::Acts => Element::Actions,
            Part::Player => Element::Player,
            Part::Tray => Element::StatusBar,
        }
    }

    /// Its value in `p`.
    pub fn of<T: Copy>(&self, p: &Parts<T>) -> T {
        match self {
            Part::Clock => p.clock,
            Part::Button(_) => p.button,
            Part::Gauge(_) => p.gauge,
            Part::Acts => p.acts,
            Part::Player => p.player,
            Part::Tray => p.tray,
        }
    }

    /// Its place among those like it, as far as a cascade goes.
    pub fn place(&self) -> usize {
        match self {
            Part::Button(i) | Part::Gauge(i) => (*i).min(fx().cascade_max),
            _ => 0,
        }
    }

    /// Where it sits down the screen, 0 to 1, for the wake that scans down.
    fn height(&self) -> f32 {
        let (at, step, most) = self.of(&fx().height);
        let i = match self {
            Part::Button(i) | Part::Gauge(i) => *i,
            _ => 0,
        };
        at + step * i.min(most) as f32
    }

    /// Its turn among the elements of a wake.
    fn turn(&self) -> usize {
        match self {
            Part::Clock => 0,
            Part::Acts => 1,
            Part::Player => 2,
            Part::Button(_) | Part::Tray => self.place(),
            Part::Gauge(_) => self.place() + fx().wake_uneven.len() / 2,
        }
    }
}

/// How an element wakes: its keys and whether they are held, its delay and its length in ms.
struct Lighting {
    keys: (theme::Keys, bool),
    delay: f32,
    ms: f32,
}

impl Lighting {
    /// Its light `t` ms into the wake.
    fn at(&self, t: f32) -> f32 {
        lit(self.keys, (t - self.delay) / self.ms)
    }
}

/// When `part` strikes on in a wake and for how long, in ms: the previous theme's times, shrunk to the wake's length.
fn wake_slot(part: &Part) -> (f32, f32) {
    let (delay, ms) = part.of(&fx().wake);
    let k = wake_scale();
    (delay * k + cascade(part), ms * k)
}

/// How `part` wakes in `variant` of its element's wake slot, the wave reaching it `reach` of its way out. The variants'
/// times are the design's for a scene-long wake, scaled to look.txt's.
fn wake_in(part: &Part, variant: &str, reach: f32) -> Lighting {
    let (k, d) = (wake_ms() / part.step(Tok::Scene), fx());
    let (delay, ms) = wake_slot(part);
    let (at, ms) = match variant {
        "steps" => (cascade(part), d.wake_steps * k),
        "strike" => (cascade(part), d.wake_strike * k),
        "scan" => (part.height() * d.scan.0 * k, d.scan.1 * k),
        "depth" => (cascade(part), part.step(Tok::Scene) * k),
        "wave" => waved(reach),
        _ => (delay, ms),
    };
    let (delay, ms) = uneven_in(variant, part.turn(), (at, ms));
    Lighting { keys: wake_keys(variant), delay, ms }
}

fn wake_variant(part: &Part) -> &'static str {
    slots::play(part.element(), Slot::Wake).map_or("strikeCur", |p| p.variant)
}

fn wake_of(part: &Part, reach: f32) -> Lighting {
    wake_in(part, wake_variant(part), reach)
}

/// The wake of `part` at `at` on the compositor: its keys, each held, and its delay.
pub fn wake_flicker(part: &Part, at: Spot) -> (Vec<(f32, f32)>, f32) {
    let w = wake_of(part, reach(at));
    let n = fx().wake_fine;
    let at: Vec<f32> = if w.keys.1 { w.keys.0.iter().map(|k| k.0).collect() } else { (0..=n).map(|i| i as f32 / n as f32).collect() };
    (at.into_iter().map(|p| (p * w.ms, lit(w.keys, p).max(floor(part)))).collect(), w.delay)
}

/// The elements are all lit again this long after a wake began.
pub fn wake_end() -> f32 {
    let cascades = (0..=fx().cascade_max).flat_map(|i| [Part::Button(i), Part::Gauge(i)]);
    [Part::Tray, Part::Clock, Part::Acts, Part::Player].into_iter().chain(cascades).map(|p| wake_of(&p, 1.0)).map(|w| w.delay + w.ms).fold(0.0, f32::max)
}

/// When `part` comes in at the shell's start and for how long, in ms. The dock rises from 900 ms over a scene, the
/// status bar comes with the player: the whole boot ends after a sequence.
pub fn intro_slot(part: &Part) -> (f32, f32) {
    let ms = part.step(if matches!(part, Part::Clock) { Tok::Scene } else { Tok::Deploy });
    (part.of(&fx().intro) + cascade(part), ms)
}

/// The start-up as its slot picks it, at its speed: the variant and its length in ms.
pub fn boot_play() -> (&'static str, f32) {
    slots::of(Slot::Boot).map_or_else(|| ("cascade", intro_end()), |p| (p.variant, p.ms))
}

/// The level of the black over the desktop as the start-up plays `variant`, in shares of its time.
pub fn cover(variant: &str) -> theme::Keys {
    let d = fx();
    match variant {
        "cascade" => d.cover_cascade,
        "fadeall" => d.cover_fade,
        "materialize" | "materializeAlt" => d.cover_bands,
        _ => d.cover_open,
    }
}

/// How much of the black is left `p` into the start-up.
pub fn covered(variant: &str, p: f32) -> f32 {
    along(cover(variant), theme::in_bands(theme::bands_run(variant), p))
}

/// `s`, which the black does not cover, comes in as the black leaves the desktop, or at its own `cue` when the start-up
/// brings each element in.
pub fn uncover(gpu: &Gpu, s: &Surface, cue: impl Fn(&Cues) -> (f32, f32)) -> Result<()> {
    let (variant, ms) = boot_play();
    let Some((from, long)) = theme::boot_cues(variant).map(cue) else {
        let run = theme::bands_run(variant);
        return gpu.glide(s, &cover(variant).iter().map(|&(p, level)| (theme::of_bands(run, p) * ms, 1.0 - level)).collect::<Vec<_>>());
    };
    if variant == "post" {
        let n = theme::POST.fill as usize;
        let keys: Vec<(f32, f32)> = (0..=n * 2).map(|i| i as f32 / (n * 2) as f32).map(|q| ((from + long * q) * ms, crate::boot::pose(variant, &Part::Tray, q).1)).collect();
        return gpu.flicker(s, &[&[(0.0, 0.0)], &keys[..]].concat(), 0.0);
    }
    gpu.glide(s, &[(0.0, 0.0), (from * ms, 0.0), ((from + long) * ms, 1.0)])
}

/// The entrance lasts this long, every element in.
pub fn intro_end() -> f32 {
    let last = fx().cascade_max;
    [Part::Clock, Part::Button(last), Part::Gauge(last), Part::Acts, Part::Player].iter().map(intro_slot).map(|(d, ms)| d + ms).fold(0.0, f32::max)
}

/// How an element shows during the entrance: its opacity, its shift in pixels before scaling, the share of its
/// width revealed from the left, and its size around its middle.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pose {
    pub alpha: f32,
    pub dx: f32,
    pub reveal: f32,
    pub scale: f32,
}

/// Holo comes forward from slightly larger, settling on its size.
fn depth(p: f32) -> f32 {
    1.0 + fx().depth * (1.0 - motion::ease(SETTLE, p.clamp(0.0, 1.0)))
}

/// The value at `p` along keys `(share, value)`, linear between them.
pub fn along(keys: &[(f32, f32)], p: f32) -> f32 {
    let i = keys.iter().rposition(|k| k.0 <= p).unwrap_or(0);
    match keys.get(i + 1) {
        Some(&(t1, v1)) => keys[i].1 + (v1 - keys[i].1) * (p - keys[i].0) / (t1 - keys[i].0),
        None => keys[i].1,
    }
}

/// What plays on the widgets, and for how long it has: the entrance, the wake from idle, or the idle staged as a scene,
/// which they keep to its end and after, and how far it is in shares of its time.
#[derive(Clone, Copy)]
pub enum Show {
    Intro(f32),
    Wake(f32),
    Doze(&'static str, f32),
}

impl Show {
    /// How `part`, its middle at `at`, shows: on a wake the elements strike on like neon tubes, or swell
    /// for a moment as the wave out of the clock passes them.
    pub fn pose(self, part: &Part, at: Spot) -> Pose {
        match self {
            Show::Intro(t) => intro(part, t),
            Show::Wake(t) => {
                let w = wake_of(part, reach(at));
                let p = (t - w.delay) / w.ms;
                let scale = match wake_variant(part) {
                    "depth" => depth(p),
                    "wave" => 1.0 + part.of(&fx().wave_pop) * (std::f32::consts::PI * p.clamp(0.0, 1.0)).sin() * (1.0 - p.clamp(0.0, 1.0)),
                    _ => 1.0,
                };
                Pose { alpha: w.at(t).max(floor(part)), scale, ..SHOWN }
            }
            Show::Doze(variant, p) => Pose { alpha: dozing(part, variant, p), ..SHOWN },
        }
    }
}

const SHOWN: Pose = Pose { alpha: 1.0, dx: 0.0, reveal: 1.0, scale: 1.0 };

/// An element `t` ms into the entrance, as its element's boot slot picks.
pub fn intro(part: &Part, t: f32) -> Pose {
    match slots::play(part.element(), Slot::Boot) {
        Some(p) => intro_as(part, t, p.variant, theme::boot_cues(boot_play().0)),
        None => SHOWN,
    }
}

/// The cascade: the clock types itself in and flickers like a striking tube, the rail's buttons slide in from the
/// left, the gauges from the right, the actions last. Corpo's horizon reveals each from the left, Netrunner's POST
/// prints it in hard steps, Neon ignites it, Holo materializes it. `cues`: the start-up's on this screen, which then
/// say when the element comes in, whatever its own pick.
fn intro_as(part: &Part, t: f32, variant: &str, cues: Option<&Cues>) -> Pose {
    let slot = match cues {
        Some(c) => {
            let (from, long) = crate::boot::cue(c, part);
            (from * intro_end(), long * intro_end())
        }
        None if variant == "fadeall" => intro_slot(&Part::Clock),
        None => intro_slot(part),
    };
    let (delay, ms) = slot;
    if t < delay {
        return Pose { alpha: 0.0, dx: 0.0, reveal: 0.0, scale: 1.0 };
    }
    let p = ((t - delay) / ms).min(1.0);
    let (e, d) = (motion::ease(ARRIVE, p), fx());
    match variant {
        "horizon" => return Pose { alpha: e, dx: 0.0, reveal: e, scale: 1.0 },
        "post" | "ignite" => {
            let (alpha, reveal) = crate::boot::pose(variant, part, p);
            return Pose { alpha, dx: 0.0, reveal, scale: 1.0 };
        }
        "fadeall" => return Pose { alpha: e, dx: 0.0, reveal: 1.0, scale: 1.0 },
        "materialize" | "materializeAlt" => return Pose { alpha: e, dx: 0.0, reveal: 1.0, scale: depth(p) },
        _ => {}
    }
    match part {
        Part::Clock => {
            let p = (p * d.type_steps).floor() / d.type_steps;
            Pose { alpha: along(&TYPE_IN, p), dx: 0.0, reveal: (p / TYPE_IN[TYPE_IN.len() - 1].0).min(1.0), scale: 1.0 }
        }
        Part::Button(_) => Pose { alpha: along(&SLIDE_IN, p), dx: -d.travel.0 * (1.0 - e), reveal: e, scale: 1.0 },
        Part::Gauge(_) => Pose { alpha: e, dx: d.travel.1 * (1.0 - e), reveal: 1.0, scale: 1.0 },
        Part::Acts => Pose { alpha: e, dx: -d.travel.2 * (1.0 - e), reveal: 1.0, scale: 1.0 },
        Part::Player | Part::Tray => Pose { alpha: e, dx: 0.0, reveal: 1.0, scale: 1.0 },
    }
}

/// Draws `area` as `pose` shows it, `scale` turning its shift into pixels.
pub fn posed(dc: &Dc, area: D2D_RECT_F, pose: Pose, scale: f32, draw: impl FnOnce(&Dc) -> Result<()>) -> Result<()> {
    if pose.alpha <= 0.0 || pose.reveal <= 0.0 {
        return Ok(());
    }
    let (cx, cy) = ((area.left + area.right) / 2.0, (area.top + area.bottom) / 2.0);
    let grown = Matrix3x2::translation(-cx, -cy) * Matrix3x2::scale(pose.scale, pose.scale) * Matrix3x2::translation(cx, cy);
    turned(dc, grown * Matrix3x2::translation(pose.dx * scale, 0.0), || unsafe {
        dc.PushAxisAlignedClip(&D2D_RECT_F { right: area.left + (area.right - area.left) * pose.reveal, ..area }, D2D1_ANTIALIAS_MODE_ALIASED);
        if pose.alpha < 1.0 {
            let all = Rect { left: -f32::MAX, top: -f32::MAX, right: f32::MAX, bottom: f32::MAX };
            let params = D2D1_LAYER_PARAMETERS1 { contentBounds: all, maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: Matrix3x2::identity(), opacity: pose.alpha, layerOptions: D2D1_LAYER_OPTIONS1_NONE, ..Default::default() };
            dc.PushLayer(&params, None);
        }
        let drawn = draw(dc);
        if pose.alpha < 1.0 {
            dc.PopLayer();
        }
        dc.PopAxisAlignedClip();
        drawn
    })
}

/// How far a motion started `at` has gone, 0 to 1, over `ms`.
pub fn progress(at: Instant, ms: f32) -> f32 {
    (at.elapsed().as_secs_f32() * 1000.0 / ms).min(1.0)
}

/// The gauges' share of the way to the new reading, `ms` the time to the next one, as their gauge slot picks:
/// steady until the next reading or in six steps over it, or arriving, stepping or settling in the slot's own time.
pub fn fill(at: Instant, ms: f32) -> f32 {
    let (variant, own) = gauge_play();
    gauge_share(at.elapsed().as_secs_f32() * 1000.0, ms, variant, own)
}

/// The rest of a fill started `at` from now on, as the compositor can run it, steady between two moments: in seconds
/// and shares, curves cut every `piece` ms. `None` for the fills that jump, light or lead.
pub fn fill_keys(at: Instant, ms: f32, piece: f32) -> Option<Vec<(f32, f32)>> {
    let (variant, own) = gauge_play();
    let gone = at.elapsed().as_secs_f32() * 1000.0;
    let left = fill_ms(ms, variant, own) - gone;
    let pieces = match variant {
        "smooth" => 1,
        "arrive" | "settle" => (left / piece).ceil().max(1.0) as u32,
        _ => return None,
    };
    (left > 0.0).then(|| (0..=pieces).map(|i| left * i as f32 / pieces as f32).map(|t| (t / 1000.0, gauge_share(gone + t, ms, variant, own))).collect())
}

/// The share of its way a fill goes to at its farthest: past the mark for the one that settles.
pub fn fill_reach() -> f32 {
    match gauge_play() {
        ("settle", own) => (0..=255).map(|i| gauge_share(i as f32, 255.0, "settle", own)).fold(1.0, f32::max),
        _ => 1.0,
    }
}

/// The fill of a gauge started `at`, `ms` before the next reading, has ended.
pub fn filled(at: Instant, ms: f32) -> bool {
    let (variant, own) = gauge_play();
    progress(at, fill_ms(ms, variant, own)) >= 1.0
}

/// The halo Neon's flash fill flickers around the bars while they arrive, 0 when it is not lit or not this variant.
pub fn gauge_flash(at: Instant, ms: f32) -> f32 {
    match gauge_play() {
        ("flash", own) => flash_at(at.elapsed().as_secs_f32() * 1000.0 / fill_ms(ms, "flash", own)),
        _ => 0.0,
    }
}

/// What leads a gauge filling by steps, a share of its width and a light: `None` once it is full, or for the glides.
pub fn gauge_lead(at: Instant, ms: f32) -> Option<(f32, f32)> {
    if filled(at, ms) {
        return None;
    }
    let (d, (variant, own)) = (fx(), gauge_play());
    let cooling = |steps: f32| 1.0 - (1.0 - d.fill_rest) * (progress(at, fill_ms(ms, variant, own)) * steps).fract();
    match variant {
        "steps" => Some((1.0 / d.fill_steps.0, d.fill_block * cooling(d.fill_steps.0))),
        "steps8" => Some((d.fill_cursor.0, d.fill_cursor.1 * cooling(d.fill_steps.1))),
        _ => None,
    }
}

fn flash_at(p: f32) -> f32 {
    if p >= 1.0 { 0.0 } else { FLASH.iter().rev().find(|k| k.0 <= p).map_or(0.0, |k| k.1) }
}

fn gauge_play() -> (&'static str, f32) {
    slots::play(Element::Gauges, Slot::Gauge).map_or_else(|| ("smooth", theme::of(Element::Gauges).get(Tok::Sweep)), |p| (p.variant, p.ms))
}

/// How long a fill of `period` ms in `variant` lasts, its own moves `own` ms long: a glide fills the whole period, so
/// the bars never stand still between two readings; Netrunner's eight steps keep a pace of their own.
fn fill_ms(period: f32, variant: &str, own: f32) -> f32 {
    if variant == "steps8" { 2.0 * own } else { period }.clamp(1.0, period.max(1.0))
}

/// `t` ms into a fill of `period` ms in `variant`.
fn gauge_share(t: f32, period: f32, variant: &str, own: f32) -> f32 {
    let p = (t / fill_ms(period, variant, own)).min(1.0);
    let (six, eight) = fx().fill_steps;
    match variant {
        "steps" => (p * six).floor() / six,
        "steps8" => (p * eight).floor() / eight,
        "arrive" | "flash" => motion::ease(ARRIVE, p),
        // past its mark and back, less each time
        "settle" => 1.0 - (p * fx().fill_swing * std::f32::consts::PI).cos() * (1.0 - p),
        _ => p,
    }
}

/// The hover entering button `r` of element `e`, `p` from 0 to 1, as its hover sweep slot draws it, inside the
/// family's shape (`cut` its corner): a fill sweeping in with a slanted front, an underline growing, a glow rising,
/// Corpo's scanline, Netrunner's closing brackets, Neon's tubes over and under the label, Holo's interlace opening.
pub fn sweep(gpu: &Gpu, dc: &Dc, e: Element, r: D2D_RECT_F, cut: f32, p: f32) -> Result<()> {
    let Some(play) = slots::play(e, Slot::HoverSweep).filter(|_| p > 0.0) else { return Ok(()) };
    let skin = Skin::of(e);
    let (w, h, k, d) = (r.right - r.left, r.bottom - r.top, motion::ease(ARRIVE, p), fx());
    let inner = D2D_RECT_F { left: r.left + 1.0, top: r.top + 1.0, right: r.right - 1.0, bottom: r.bottom - 1.0 };
    let shape: ID2D1Geometry = match skin.look.tokens.shape {
        Shape::Chamfer => gpu.chamfer(inner, cut - d.chamfer_in)?.cast()?,
        Shape::Square => unsafe { gpu.factory.CreateRectangleGeometry(&inner)?.cast()? },
        Shape::Round => unsafe { gpu.factory.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT { rect: inner, radiusX: cut, radiusY: cut })?.cast()? },
    };
    let (accent, accent2) = (skin.accent(), skin.accent2());
    let solid = |c: u32, a: f32| crate::bar::solid(gpu, rgba(c, a));
    // what only shows on the way
    let (glare, rush) = (theme::global().desk().glare, 1.0 - (2.0 * p - 1.0).powi(2));
    match play.variant {
        "underline" => {
            let (share, least, alpha) = d.underline;
            let under = D2D_RECT_F { top: r.bottom - (h * share).max(least), right: r.left + k * w, ..r };
            let head = D2D_RECT_F { left: (under.right - w * d.sweep_head).max(r.left), ..under };
            clipped(dc, &shape, |dc| unsafe {
                dc.FillRectangle(&under, &solid(accent, alpha)?);
                Ok(dc.FillRectangle(&head, &solid(glare, rush)?))
            })
        }
        "glow" => {
            let glow = sweep_brushes(gpu, accent)?.0;
            unsafe {
                glow.SetTransform(&(Matrix3x2::scale(1.0, h) * Matrix3x2::translation(0.0, r.top)));
                glow.SetOpacity(k);
            }
            clipped(dc, &shape, |dc| unsafe { Ok(dc.FillRectangle(&r, &glow)) })
        }
        "scanline" => {
            let y = r.top + k * h;
            clipped(dc, &shape, |dc| unsafe {
                dc.FillRectangle(&r, &solid(accent2, d.scanline.0 * k)?);
                let (n, light) = d.scan_trail;
                for i in 0..n {
                    let top = y - (i + 1) as f32 * 2.0;
                    dc.FillRectangle(&D2D_RECT_F { top, bottom: top + 2.0, ..r }, &solid(accent2, rush * light * (1.0 - i as f32 / n as f32))?);
                }
                dc.FillRectangle(&D2D_RECT_F { top: y - 1.0, bottom: y + 1.0, ..r }, &solid(accent2, 1.0 - d.scanline.1 * k)?);
                Ok(())
            })
        }
        "brackets" => {
            let (from, steps, share, least, wash) = d.brackets;
            let s = from - (from - 1.0) * ((p * steps).ceil() / steps).min(1.0);
            let (cx, cy, arm) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0, (h * share).max(least));
            let b = D2D_RECT_F { left: cx - w * s / 2.0, top: cy - h * s / 2.0, right: cx + w * s / 2.0, bottom: cy + h * s / 2.0 };
            let lock = if s > 1.0 { 0.0 } else { (1.0 - p) * steps * d.locked };
            unsafe { dc.FillRectangle(&r, &solid(accent2, wash + lock)?) };
            crate::skin::brackets(dc, b, arm, 2.0, &solid(accent2, 1.0)?);
            Ok(())
        }
        "tube" => {
            let a = held(&TUBE, p);
            let (rise, side, halo, glow) = d.tube;
            let (left, right) = (r.left + w * side, r.right - w * side);
            clipped(dc, &shape, |dc| unsafe {
                for y in [r.top + h * rise, r.bottom - h * rise] {
                    dc.FillRectangle(&D2D_RECT_F { left, top: y - halo, right, bottom: y + halo }, &solid(accent, glow * a)?);
                    dc.FillRectangle(&D2D_RECT_F { left, top: y - 1.0, right, bottom: y + 1.0 }, &solid(accent, a)?);
                    for x in [left, right - w * d.electrode] {
                        dc.FillRectangle(&D2D_RECT_F { left: x, top: y - 1.0, right: x + w * d.electrode, bottom: y + 1.0 }, &solid(glare, rush)?);
                    }
                }
                Ok(())
            })
        }
        "interlace" => {
            let (cy, half) = ((r.top + r.bottom) / 2.0, k * h / 2.0);
            let (line, wash, pitch) = d.interlace;
            let pens = [solid(skin.text(), line)?, solid(accent, 1.0 - k)?, solid(accent2, 1.0 - k)?];
            clipped(dc, &shape, |dc| unsafe {
                dc.FillRectangle(&D2D_RECT_F { top: cy - half, bottom: cy + half, ..r }, &solid(accent, wash)?);
                let mut y = (cy - half).ceil();
                let mut even = true;
                while y < cy + half {
                    // every other line comes from the other side
                    let off = (1.0 - k) * if even { w } else { -w };
                    let at = D2D_RECT_F { left: r.left + off, top: y, right: r.right + off, bottom: y + 1.0 };
                    dc.FillRectangle(&at, &pens[0]);
                    dc.FillRectangle(&at, if even { &pens[1] } else { &pens[2] });
                    even = !even;
                    y += pitch;
                }
                Ok(())
            })
        }
        _ => {
            let (reach, slant) = d.sweep;
            let x = r.left + k * reach * w;
            let fill = sweep_brushes(gpu, accent)?.1;
            unsafe { fill.SetTransform(&(Matrix3x2::scale(w, 1.0) * Matrix3x2::translation(r.left, 0.0))) };
            let front = gpu.polygon(&[v(r.left, r.top), v(x, r.top), v(x - slant * w, r.bottom), v(r.left, r.bottom)])?;
            let e = d.sweep_edge * w;
            let edge = gpu.polygon(&[v(x - e, r.top), v(x, r.top), v(x - slant * w, r.bottom), v(x - slant * w - e, r.bottom)])?;
            clipped(dc, &shape, |dc| unsafe {
                dc.FillGeometry(&front, &fill, None);
                Ok(dc.FillGeometry(&edge, &solid(glare, rush)?, None))
            })
        }
    }
}

thread_local! {
    /// The sweep's glow and fill in one colour, made once from 0 to 1 and laid over each button by their transform.
    static SWEEP: std::cell::RefCell<Option<(u32, ID2D1Brush, ID2D1Brush)>> = const { std::cell::RefCell::new(None) };
}

/// Lets go of what is kept on the graphics device.
pub fn forget() {
    SWEEP.take();
}

fn sweep_brushes(gpu: &Gpu, c: u32) -> Result<(ID2D1Brush, ID2D1Brush)> {
    if let Some(b) = SWEEP.with_borrow(|s| s.as_ref().filter(|s| s.0 == c).map(|s| (s.1.clone(), s.2.clone()))) {
        return Ok(b);
    }
    let d = fx();
    let ((bottom, top), (from, end, to)) = (d.sweep_glow, d.sweep_fill);
    let glow = gpu.gradient(0.0, 1.0, 0.0, 0.0, &[(0.0, rgba(c, bottom)), (1.0, rgba(c, top))])?;
    let fill = gpu.gradient(0.0, 0.0, 1.0, 0.0, &[(0.0, rgba(c, from)), (end, rgba(c, to))])?;
    SWEEP.set(Some((c, glow.clone(), fill.clone())));
    Ok((glow, fill))
}

/// How a glitch shows, from `glitchStyle`: the element torn with its red and cyan apart where it tears, torn alone, or
/// whole, its letters only turning.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Split,
    Tear,
    Letters,
}

/// One glitch of an element: its area, how far it tears, for how long, and how.
pub struct Glitch {
    pub at: D2D_RECT_F,
    gx: f32,
    ms: f32,
    start: Instant,
    signal: Signal,
    kind: Kind,
}

impl Glitch {
    pub fn new(at: D2D_RECT_F, scale: f32, dice: &mut Dice) -> Self {
        let d = fx();
        let gx = (d.glitch_shift.0 + dice.below(d.glitch_shift.1 as usize) as f32 / 100.0) * scale;
        let ms = d.glitch_ms.0 + dice.below(d.glitch_ms.1 as usize) as f32;
        let kind = match glitch_style() {
            "tear" => Kind::Tear,
            "letters" => Kind::Letters,
            _ => Kind::Split,
        };
        let ((slices, least), (run, lone)) = (d.glitch_bands, d.signal);
        let signal = Signal { slices, least, run, lone, seed: dice.below(usize::from(u16::MAX)) };
        // the borders of an element straddle its edges
        let (m, reach) = (d.glitch_margin * scale, gx + d.glitch_reach);
        Self { at: D2D_RECT_F { left: at.left - reach, top: at.top - m, right: at.right + reach, bottom: at.bottom + m }, gx, ms, start: Instant::now(), signal, kind }
    }

    /// The keyframe now, or `None` once the glitch is over.
    pub fn key(&self) -> Option<usize> {
        let t = progress(self.start, self.ms);
        (t < 1.0).then(|| GLITCH.iter().rposition(|k| k.0 <= t).unwrap_or(0))
    }

    /// The time to the next keyframe, in ms.
    pub fn wait(&self) -> u32 {
        let t = progress(self.start, self.ms);
        let next = GLITCH.iter().map(|k| k.0).find(|&k| k > t).unwrap_or(1.0);
        ((next - t) * self.ms).ceil().max(1.0) as u32
    }

    /// Draws `img` (the whole layer, recorded) with the element's area at keyframe `key`: its bands thrown aside by the
    /// signal, a thrown band's red and cyan apart.
    pub fn draw(&self, gpu: &Gpu, dc: &Dc, img: &ID2D1Image, key: usize, scale: f32) -> Result<()> {
        let (_, hard, split, alpha) = GLITCH[key];
        unsafe {
            dc.DrawImage(img, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            if self.kind == Kind::Letters {
                return Ok(());
            }
            dc.PushAxisAlignedClip(&self.at, D2D1_ANTIALIAS_MODE_ALIASED);
            dc.Clear(Some(&rgba(0, 0.0)));
            let d = fx();
            let ghosts = if self.kind == Kind::Split && split != 0.0 { Some([(gpu.tint(img, rgba(pal::red(), d.ghost))?, split * scale), (gpu.tint(img, rgba(d.cyan, d.ghost))?, -split * scale)]) } else { None };
            let h = self.at.bottom - self.at.top;
            for i in 0..self.signal.slices {
                let (top, bottom) = self.signal.slice(i);
                let dx = (self.gx * hard * self.signal.throw(i, key)).round();
                dc.PushAxisAlignedClip(&D2D_RECT_F { top: self.at.top + h * top, bottom: self.at.top + h * bottom, ..self.at }, D2D1_ANTIALIAS_MODE_ALIASED);
                for (ghost, off) in ghosts.iter().flatten().filter(|_| dx != 0.0) {
                    dc.DrawImage(ghost, Some(&Vector2 { X: dx + off, Y: 0.0 }), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
                }
                dc.DrawImage(img, Some(&Vector2 { X: dx, Y: 0.0 }), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
                dc.PopAxisAlignedClip();
            }
            if alpha < 1.0 {
                // darker, on the element's own pixels only
                dc.DrawImage(&gpu.tint(img, rgba(0, 1.0 - alpha))?, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            }
            dc.PopAxisAlignedClip();
        }
        Ok(())
    }
}

/// A text worth glitching: two letters or digits in a row somewhere.
pub fn wordy(src: &[u16]) -> bool {
    let word = |c: u16| char::from_u32(u32::from(c)).is_some_and(char::is_alphanumeric);
    src.windows(2).any(|w| word(w[0]) && word(w[1]))
}

/// One to three places of `src` to glitch, spaces left alone; empty when only spaces came up.
pub fn garble_spots(src: &[u16], dice: &mut Dice) -> Vec<usize> {
    let mut at: Vec<usize> = (0..1 + dice.below(fx().garble_spots)).map(|_| dice.below(src.len())).filter(|&i| src.get(i).is_some_and(|&c| c != u16::from(b' '))).collect();
    at.sort_unstable();
    at.dedup();
    at
}

/// A sign for each of `spots`.
pub fn signs(spots: &[usize], dice: &mut Dice) -> Vec<(usize, char)> {
    spots.iter().map(|&i| (i, GLITCH_SIGNS[dice.below(GLITCH_SIGNS.len())])).collect()
}

/// The logo flashing in place of the time `t` ms after it began, on and off as a failing sign; `None` once over.
pub fn logo_on(t: f32) -> Option<bool> {
    let i = LOGO_FLASH.iter().position(|&end| t < end)?;
    Some(t >= 0.0 && i % 2 == 0)
}

/// `new` while its changed digits still roll, at `t` from 0 to 1: they settle from left to right.
pub fn scrambled(old: &str, new: &str, t: f32, dice: &mut Dice) -> String {
    let (n, (from, over)) = (new.chars().count().max(1) as f32, fx().settle);
    new.chars()
        .enumerate()
        .map(|(i, c)| {
            let changed = c.is_ascii_digit() && old.chars().nth(i) != Some(c);
            if changed && t < from + over * i as f32 / n { char::from(b'0' + dice.below(10) as u8) } else { c }
        })
        .collect()
}

/// What glitches on a tick: an element of the widgets, a text.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Due {
    pub element: Option<usize>,
    pub text: bool,
}

/// Each element's glitch rate, in events a minute, drawn again every 45 s as the previous theme did.
pub struct Rates {
    rates: Vec<f32>,
    /// The ticks these rates still hold for.
    left: u32,
}

impl Rates {
    pub fn new() -> Self {
        Self { rates: Vec::new(), left: 0 }
    }

    /// Rolls the ticks to come up to the first on which one of `n` elements or a text glitches: how many they are, and what
    /// it is, nothing when the rates end before. `boost` holds the clock's place, which glitches six times as often;
    /// `text` is the chance of a text on a tick.
    pub fn ahead(&mut self, n: usize, boost: Option<usize>, text: f32, intensity: f32, dice: &mut Dice) -> (u32, Due) {
        let d = fx();
        if self.rates.len() != n || self.left == 0 {
            self.rates = (0..n).map(|i| (d.rate.0 + dice.below(d.rate.1 as usize) as f32 / 1000.0) * if Some(i) == boost { d.boost } else { 1.0 }).collect();
            self.left = d.rates_s as u32 * 1000 / GLITCH_MS;
        }
        let roll = |dice: &mut Dice| dice.below(1_000_000) as f32 / 1_000_000.0;
        let ticks = self.left;
        while self.left > 0 {
            self.left -= 1;
            let element = (0..n).find(|&i| roll(dice) < self.rates[i] * intensity * d.tick);
            let due = Due { element, text: (dice.below(1000) as f32) < 1000.0 * text * intensity };
            if due != Due::default() {
                return (ticks - self.left, due);
            }
        }
        (ticks, Due::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_idle_scene_draws_an_element_only_while_its_light_goes() {
        for variant in Slot::Idle.variants() {
            let moves = (0..500).filter(|i| dims(|_| Part::Clock, variant, *i as f32 / 500.0, (i + 1) as f32 / 500.0)).count();
            assert!((1..400).contains(&moves), "{variant}: {moves} of 500 frames");
            assert!(dims(Part::Button, variant, 0.0, 1.0) && !dims(Part::Button, variant, 1.0, 1.0));
        }
    }

    #[test]
    fn glitches_drawn_ahead_keep_the_odds_of_each_tick() {
        let (mut rates, mut dice, d) = (Rates::new(), Dice::new(), fx());
        let life = d.rates_s as u32 * 1000 / GLITCH_MS;
        let (mut ticks, mut texts, mut clocks, mut others) = (0, 0, 0, 0);
        while ticks < 400_000 {
            let (n, due) = rates.ahead(4, Some(0), 0.3, 1.0, &mut dice);
            assert!((1..=life).contains(&n));
            ticks += n;
            texts += due.text as u32;
            clocks += (due.element == Some(0)) as u32;
            others += due.element.is_some_and(|i| i > 0) as u32;
        }
        let near = |seen: u32, odds: f32| (seen as f32 / ticks as f32 / odds - 1.0).abs() < 0.15;
        // the middle of the rates drawn, in events a tick
        let mean = (d.rate.0 + d.rate.1 / 2000.0) * d.tick;
        assert!(near(texts, 0.3), "{texts} texts of {ticks} ticks");
        assert!(near(clocks, mean * d.boost), "{clocks} clocks of {ticks} ticks");
        assert!(near(others, 3.0 * mean), "{others} others of {ticks} ticks");
        assert_eq!(rates.ahead(4, Some(0), 0.3, 0.0, &mut dice).1, Due::default(), "none at intensity 0");
    }

    #[test]
    fn a_glitch_runs_its_keys_then_ends() {
        let g = Glitch { at: D2D_RECT_F::default(), gx: 8.0, ms: 300.0, start: Instant::now(), signal: Signal { slices: 5, least: 0.4, run: 0.5, lone: 0.1, seed: 0 }, kind: Kind::Split };
        assert_eq!(g.key(), Some(0));
        assert!(g.wait() <= 43);
        let done = Glitch { start: Instant::now() - std::time::Duration::from_millis(400), ..g };
        assert_eq!(done.key(), None);
    }

    #[test]
    fn scrambled_digits_settle_on_the_new_time() {
        let mut dice = Dice::new();
        assert_eq!(scrambled("12:59", "13:00", 1.0, &mut dice), "13:00");
        // the time set forward mid-roll: the roll lands on the new time, no digit of the old one left
        assert_eq!(scrambled("12:59", "20:46", 1.0, &mut dice), "20:46");
        let rolling = scrambled("12:59", "13:00", 0.0, &mut dice);
        assert_eq!((&rolling[..1], &rolling[2..3]), ("1", ":"));
        assert!(rolling.chars().all(|c| c.is_ascii_digit() || c == ':'));
    }

    #[test]
    fn the_entrance_ends_with_everything_shown() {
        for variant in Slot::Boot.variants() {
            for part in [Part::Clock, Part::Button(9), Part::Gauge(4), Part::Acts] {
                for cues in [None, theme::boot_cues("post"), theme::boot_cues("ignite")] {
                    assert_eq!(intro_as(&part, 0.0, variant, cues).alpha, 0.0, "{variant}");
                    assert_eq!(intro_as(&part, intro_end(), variant, cues), SHOWN, "{variant}");
                }
            }
        }
        assert_eq!(intro_end(), theme::def(Tok::Sequence));
    }

    #[test]
    fn the_logo_flashes_three_times() {
        let on: Vec<Option<bool>> = [-10.0, 50.0, 100.0, 200.0, 280.0, 400.0, 600.0].map(logo_on).to_vec();
        assert_eq!(on, [Some(false), Some(true), Some(false), Some(true), Some(false), Some(true), None]);
    }

    #[test]
    fn a_text_glitch_spares_the_spaces() {
        let src: Vec<u16> = "a b".encode_utf16().collect();
        let mut dice = Dice::new();
        for _ in 0..50 {
            assert!(garble_spots(&src, &mut dice).iter().all(|&i| i != 1));
        }
        assert!(wordy(&"CPU 42".encode_utf16().collect::<Vec<_>>()));
        assert!(!wordy(&"4 %".encode_utf16().collect::<Vec<_>>()));
    }

    #[test]
    fn a_wake_strikes_from_dim_to_lit() {
        let _w = crate::slots::tests::writing();
        let strikes = wake_keys("strikeCur");
        assert_eq!([-0.5, 0.12, 0.3].map(|p| lit(strikes, p)), [IDLE_DIM, 1.0, 0.34]);
        assert!(RAMP.windows(2).all(|k| k[0].1 < k[1].1));
        // a glitch is composed: no two of its holds alike, each wait unlike the one before
        for keys in [STRIKE, STEPS] {
            let holds: Vec<f32> = keys.windows(2).map(|k| k[1].0 - k[0].0).collect();
            assert!(holds.iter().fold(0.0f32, |a, b| a.max(*b)) > 5.0 * holds.iter().fold(1.0f32, |a, b| a.min(*b)), "{holds:?}");
        }
        for part in [Part::Tray, Part::Clock, Part::Button(12), Part::Gauge(4), Part::Acts, Part::Player] {
            let (delay, ms) = wake_slot(&part);
            assert_eq!(strike(wake_end(), delay, ms), 1.0);
            assert!(wake_of(&part, 1.0).delay + wake_of(&part, 1.0).ms <= wake_end());
            for variant in Slot::Wake.variants() {
                let w = wake_in(&part, variant, 0.7);
                assert_eq!(w.at(w.delay - 1.0), IDLE_DIM, "{variant}");
                assert_eq!(w.at(w.delay + w.ms * 1.001), 1.0, "{variant}");
            }
        }
    }

    #[test]
    fn a_wake_takes_each_element_up_from_where_the_idle_had_it() {
        let _w = crate::slots::tests::writing();
        for &variant in Slot::Idle.variants() {
            for share in [0.0, 0.3, 0.5, 0.9, 1.0] {
                SLEPT.set(Some((variant, share)));
                for part in [Part::Tray, Part::Clock, Part::Button(3), Part::Gauge(2), Part::Acts, Part::Player] {
                    let before = dozing(&part, variant, share);
                    assert!(Show::Wake(0.0).pose(&part, (0.0, 0.0)).alpha >= before, "{variant} {share}");
                    assert!(before < 1.0 || Show::Wake(50.0).pose(&part, (0.0, 0.0)).alpha == 1.0, "{variant} {share}");
                }
            }
            for part in [Part::Tray, Part::Clock, Part::Button(99), Part::Gauge(9), Part::Acts, Part::Player] {
                let rest = theme::global().doze().rest(matches!(part, Part::Clock));
                let (first, last) = (dozing(&part, variant, 0.0), dozing(&part, variant, 1.0));
                assert!(first == 1.0 && (last - rest).abs() < 1e-4, "{variant} leaves an element unsettled: {first} {last}");
            }
        }
        SLEPT.set(None);
    }

    #[test]
    fn fill_and_fade() {
        assert_eq!(fill(Instant::now() - std::time::Duration::from_millis(1000), 500.0), 1.0);
        assert!(gauge_share(10.0, 1000.0, "smooth", 350.0) < 0.05);
        assert_eq!([100.0, 500.0, 1000.0].map(|t| gauge_share(t, 1000.0, "steps", 350.0)), [0.0, 0.5, 1.0]);
        for variant in Slot::Gauge.variants() {
            assert_eq!(gauge_share(1000.0, 1000.0, variant, 350.0), 1.0, "{variant}");
            assert!(fill_ms(1000.0, variant, 350.0) <= 1000.0);
        }
        assert_eq!(fill_ms(200.0, "settle", 350.0), 200.0);
        // a glide moves on every frame of the period: no share jumps by more than a step of its curve
        for variant in Slot::Gauge.variants().iter().filter(|v| !v.starts_with("steps")) {
            let shares: Vec<f32> = (0..=50).map(|i| gauge_share(i as f32 * 10.0, 500.0, variant, 350.0)).collect();
            assert!(shares.windows(2).all(|w| w[1] - w[0] <= 0.12), "{variant} jumps: {shares:?}");
            assert!(shares[40] != shares[50], "{variant} stands still before the next reading");
        }
        assert_eq!((flash_at(0.0), flash_at(0.15), flash_at(1.0)), (0.0, 1.0, 0.0));
    }
}
