//! The Japanese accents: 荒坂社 or アラサカ社 set as decoration beside the shell's marks, never in a label. Each is
//! a few cached texts drawn in the paint its surface already makes.
use crate::skin::Skin;
use arasaka_ui::{Dc, Gpu, ID2D1Brush, ID2D1Image, Text, rect, rgba, v};
use winrust_common::theme::{self, Element, Family, Look, Tok};
use windows::{
    Win32::Graphics::{
        Direct2D::{Common::D2D1_COMPOSITE_MODE_SOURCE_OVER, D2D1_ANTIALIAS_MODE_ALIASED, D2D1_INTERPOLATION_MODE_LINEAR},
        DirectWrite::{DWRITE_FONT_WEIGHT_LIGHT, DWRITE_FONT_WEIGHT_REGULAR},
    },
    core::Result,
};
use windows_numerics::Matrix3x2;

const KANJI: &str = "荒坂社";
const KATAKANA: &str = "アラサカ社";
pub const LATIN: &str = "ARASAKA";
/// Installed with Windows, for both scripts.
const FACE: &str = "Yu Gothic UI";

/// Where an accent stands.
#[derive(Clone, Copy, PartialEq)]
pub enum Place {
    Boot,
    Lock,
    Start,
    Clock,
    Logo,
    Dock,
}

impl Place {
    /// The element whose family and colours it takes: the desktop's scenes take the clock's, the logo the dock's.
    fn element(self) -> Element {
        match self {
            Place::Start => Element::Start,
            Place::Dock | Place::Logo => Element::Dock,
            _ => Element::Clock,
        }
    }

    /// Its tokens: shown, layout, then its own size, opacity and motion, which the logo's glitch has not.
    fn toks(self) -> (Tok, Tok, Option<(Tok, Tok, Tok)>) {
        match self {
            Place::Boot => (Tok::ScriptBoot, Tok::ScriptBootLayout, Some((Tok::ScriptBootSize, Tok::ScriptBootAlpha, Tok::ScriptBootMotion))),
            Place::Lock => (Tok::ScriptLock, Tok::ScriptLockLayout, Some((Tok::ScriptLockSize, Tok::ScriptLockAlpha, Tok::ScriptLockMotion))),
            Place::Start => (Tok::StartScript, Tok::StartScriptLayout, Some((Tok::StartScriptSize, Tok::StartScriptAlpha, Tok::StartScriptMotion))),
            Place::Clock => (Tok::ClockScript, Tok::ClockScriptLayout, Some((Tok::ClockScriptSize, Tok::ClockScriptAlpha, Tok::ClockScriptMotion))),
            Place::Logo => (Tok::LogoScript, Tok::LogoScriptLayout, None),
            Place::Dock => (Tok::DockScript, Tok::DockScriptLayout, Some((Tok::DockScriptSize, Tok::DockScriptAlpha, Tok::DockScriptMotion))),
        }
    }

    /// The script and the layout shown here, or `None` when the accents or this one are off.
    pub fn shown(self) -> Option<(&'static str, &'static str)> {
        let l = theme::of(self.element());
        let (on, layout, _) = self.toks();
        let kind = l.pick(Tok::Script);
        (kind != "off" && l.pick(on) == "on").then(|| (kind, l.pick(layout)))
    }
}

/// The script in one or two lines, set across or down.
pub struct Mark {
    main: Text,
    /// Both scripts: the katakana under the kanji, or beside them when set down, at half size or the smallest step.
    sub: Option<Text>,
    pens: [ID2D1Brush; 2],
    /// Neon's tube: the main line blurred in its colour, drawn under it once lit.
    glow: Option<ID2D1Image>,
    holo: bool,
    vertical: bool,
    gap: f32,
    glyphs: usize,
    alpha: f32,
    motion: &'static str,
    pub w: f32,
    pub h: f32,
}

impl Mark {
    /// `kind` as `Place::shown` gives it, its main line `px` high at opacity `alpha`, entering by `motion`, in `skin`'s
    /// family and colours.
    /// `accent`: the main line in the accent whatever the family, as on a seal.
    pub fn new(gpu: &Gpu, skin: &Skin, kind: &str, vertical: bool, px: f32, alpha: f32, accent: bool, motion: &'static str, scale: f32) -> Result<Self> {
        let l = &skin.look;
        let weight = if l.pick(Tok::ScriptWeight) == "light" { DWRITE_FONT_WEIGHT_LIGHT } else { DWRITE_FONT_WEIGHT_REGULAR };
        let set = |s: &str| if vertical { s.chars().map(String::from).collect::<Vec<_>>().join("\n") } else { s.to_string() };
        let main_s = if kind == "katakana" { KATAKANA } else { KANJI };
        let main = gpu.text(&set(main_s), FACE, px, weight, 0.0)?;
        // half the main line, but never under the smallest type step: smaller, katakana is a smudge
        let sub_px = (px / 2.0).max(l.tokens.scale.label.px * scale);
        let sub = (kind == "both").then(|| gpu.text(&set(KATAKANA), FACE, sub_px, weight, 0.0)).transpose()?;
        let gap = l.px(Tok::Space2, scale);
        let (w, h) = match &sub {
            Some(s) if vertical => (main.w + gap + s.w, main.h.max(s.h)),
            Some(s) => (main.w.max(s.w), main.h + gap + s.h),
            None => (main.w, main.h),
        };
        let family = skin.family();
        let (ink, sub_ink) = match family {
            _ if accent => (skin.accent(), skin.text()),
            Family::Corpo => (skin.text(), skin.dim()),
            Family::Netrunner => (skin.accent(), skin.text()),
            Family::NeonStreet | Family::Holo => (skin.accent(), skin.accent2()),
        };
        let holo = family == Family::Holo && !accent;
        let pen = if holo {
            let d = l.clock();
            gpu.gradient(0.0, 0.0, 1.0, 1.0, &[(0.0, rgba(skin.text(), 1.0)), (d.iridescence, rgba(skin.accent2(), 1.0)), (1.0, rgba(skin.accent(), 1.0))])?
        } else {
            gpu.brush(rgba(ink, 1.0))?
        };
        let glow = (family == Family::NeonStreet)
            .then(|| {
                let tube = gpu.brush(rgba(ink, 1.0))?;
                gpu.glow(l.px(Tok::Space2, scale), |dc| Ok(main.decorate(dc, 0.0, 0.0, &tube)))
            })
            .transpose()?;
        let glyphs = main_s.chars().count();
        Ok(Self { main, sub, pens: [pen, gpu.brush(rgba(sub_ink, 1.0))?], glow, holo, vertical, gap, glyphs, alpha, motion, w, h })
    }

    /// Its opacity and the share of it shown `t`, 0 to 1, into its entrance, by the motion set.
    pub fn enter(&self, t: f32) -> (f32, f32) {
        self.by(self.motion, t)
    }

    /// `enter` by `motion`.
    pub fn by(&self, motion: &str, t: f32) -> (f32, f32) {
        let t = t.clamp(0.0, 1.0);
        match motion {
            // glyph by glyph, as if read out
            "decode" => (1.0, (t * self.glyphs as f32).ceil() / self.glyphs as f32),
            "strike" => (crate::anim::strike(t, 0.0, 1.0), 1.0),
            "focus" => (t, 1.0),
            _ => (1.0, t),
        }
    }

    /// At (`x`, `y`), `o` of its opacity, the first `reveal` of it along its reading.
    pub fn draw(&self, dc: &Dc, x: f32, y: f32, o: f32, reveal: f32) {
        if o <= 0.0 || reveal <= 0.0 {
            return;
        }
        let shown = if self.vertical { rect(x, y, self.w, self.h * reveal) } else { rect(x, y, self.w * reveal, self.h) };
        let [pen, sub_pen] = &self.pens;
        unsafe {
            dc.PushAxisAlignedClip(&shown, D2D1_ANTIALIAS_MODE_ALIASED);
            if let Some(g) = self.glow.as_ref().filter(|_| o >= 1.0) {
                dc.DrawImage(g, Some(&v(x, y)), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            }
            if self.holo {
                pen.SetTransform(&(Matrix3x2::scale(self.main.w, self.main.h) * Matrix3x2::translation(x, y)));
            }
            pen.SetOpacity(self.alpha * o);
            sub_pen.SetOpacity(self.alpha * o);
        }
        self.main.decorate(dc, x, y, pen);
        if let Some(s) = &self.sub {
            let (sx, sy) = if self.vertical { (x + self.main.w + self.gap, y) } else { (x, y + self.main.h + self.gap) };
            s.decorate(dc, sx, sy, sub_pen);
        }
        unsafe { dc.PopAxisAlignedClip() };
    }
}

/// The mark `place` shows, with its layout, or `None` when it is off. `size` gives, for the layout in the look, the
/// main line's type step and opacity step, whether it is set down, and whether it takes the accent; the place's own
/// settings override the steps.
pub fn mark(gpu: &Gpu, place: Place, scale: f32, size: impl Fn(&str) -> (&'static str, &'static str, bool, bool)) -> Result<Option<(Mark, &'static str)>> {
    let Some((kind, layout)) = place.shown() else { return Ok(None) };
    let skin = Skin::of(place.element());
    let l = &skin.look;
    let (step, opacity, vertical, accent) = size(layout);
    let own = |t: Option<Tok>| t.map(|t| l.pick(t)).filter(|&v| v != "auto");
    let (s, a, m) = place.toks().2.map_or((None, None, None), |(s, a, m)| (Some(s), Some(a), Some(m)));
    let motion = own(m).unwrap_or(l.pick(Tok::ScriptMotion));
    let px = type_px(l, own(s).unwrap_or(step));
    let alpha = l.get(match own(a).unwrap_or(opacity) {
        "veil" => Tok::Veil,
        "glass" => Tok::Glass,
        "plate" => Tok::Plate,
        _ => Tok::Solid,
    });
    Ok(Some((Mark::new(gpu, &skin, kind, vertical, px * scale, alpha, accent, motion, scale)?, layout)))
}

/// A type step's size, by its name in `theme::SCRIPT_SIZES`.
fn type_px(l: &Look, step: &str) -> f32 {
    let s = &l.tokens.scale;
    match step {
        "label" => s.label.px,
        "body" => s.body.px,
        "title" => s.title.px,
        "large" => s.large.px,
        "display" => s.display.px,
        _ => s.hero.px,
    }
}

/// What a decoding glitch shows before the glyphs settle.
const POOL: &str = "電脳網都市夜光影鋼刃アイウカキサシタナラABCDEKMNRSTXZ0123";

/// Glyphs flickering between the Latin name and the script in held frames: the boot's handoff to the desktop and the
/// Start logo on hover. Each frame is drawn from cached glyphs, nothing made per frame.
pub struct Glitch {
    cells: Vec<(char, Text)>,
    pen: ID2D1Brush,
    /// The split copies under the even frames, in the accent and the second colour, and their light against the glyphs'.
    ghosts: [ID2D1Brush; 2],
    faint: f32,
    layout: &'static str,
    frame: f32,
    frames: usize,
    shift: f32,
    jitter: f32,
    track: f32,
    /// Wider than any line it draws: the width of its bands.
    span: f32,
    /// The script the name turns into.
    pub to: &'static str,
}

impl Glitch {
    /// The glitch `Place::Logo`'s layout plays in `skin`, Latin at `latin` and the script at `px` (DIP), or `None`
    /// when the accents are off.
    pub fn new(gpu: &Gpu, skin: &Skin, latin: f32, px: f32, scale: f32) -> Result<Option<Self>> {
        let l = &skin.look;
        let kind = l.pick(Tok::Script);
        // a logo or a name set at no size has nothing to glitch
        if kind == "off" || latin <= 0.0 || px <= 0.0 {
            return Ok(None);
        }
        let layout = theme::of(Element::Dock).pick(Tok::LogoScriptLayout);
        let to = if kind == "katakana" { KATAKANA } else { KANJI };
        let weight = if l.pick(Tok::ScriptWeight) == "light" { DWRITE_FONT_WEIGHT_LIGHT } else { DWRITE_FONT_WEIGHT_REGULAR };
        let mut cells: Vec<(char, Text)> = Vec::new();
        let pool = if layout == "decode" { POOL } else { "" };
        for c in LATIN.chars().chain(KANJI.chars()).chain(KATAKANA.chars()).chain(pool.chars()) {
            if cells.iter().any(|(k, _)| *k == c) {
                continue;
            }
            let t = if c.is_ascii() { skin.head(gpu, &c.to_string(), latin, scale)? } else { gpu.text(&c.to_string(), FACE, px * scale, weight, 0.0)? };
            cells.push((c, t));
        }
        let span = cells.iter().map(|(_, t)| t.w).sum();
        let frames = (l.ms(Tok::Sweep) / theme::SCRIPT_FRAME_MS).round().max(1.0) as usize;
        Ok(Some(Self {
            cells,
            pen: gpu.brush(rgba(skin.text(), 1.0))?,
            ghosts: [gpu.brush(rgba(skin.accent(), 1.0))?, gpu.brush(rgba(skin.accent2(), 1.0))?],
            faint: theme::global().effects().ghost,
            layout,
            frame: theme::SCRIPT_FRAME_MS,
            frames,
            shift: l.px(Tok::Space2, scale),
            jitter: l.px(Tok::Space4, scale),
            track: l.px(Tok::Space2, scale),
            span,
            to,
        }))
    }

    /// How long one turn lasts (ms).
    pub fn ms(&self) -> f32 {
        self.frames as f32 * self.frame
    }

    fn cell(&self, c: char) -> Option<&Text> {
        self.cells.iter().find(|(k, _)| *k == c).map(|(_, t)| t)
    }

    /// Frame `f`, how far through the turn, and whether it is the last.
    fn at(&self, t: f32) -> (usize, f32, bool) {
        let f = ((t / self.frame) as usize).min(self.frames - 1);
        (f, (f + 1) as f32 / self.frames as f32, f + 1 == self.frames)
    }

    /// `s` centred on (`cx`, `cy`) at `o` opacity, moved `dx`, with the split copies under it when `ghost`.
    fn line(&self, dc: &Dc, s: &[char], cx: f32, cy: f32, dx: f32, o: f32, ghost: bool) {
        let wide = s.iter().filter_map(|&c| self.cell(c)).map(|t| t.w + self.track).sum::<f32>() - self.track;
        let mut x = cx - wide / 2.0 + dx;
        let pens: &[(&ID2D1Brush, f32, f32)] = if ghost { &[(&self.ghosts[0], self.shift, self.faint), (&self.ghosts[1], -self.shift, self.faint), (&self.pen, 0.0, 1.0)] } else { &[(&self.pen, 0.0, 1.0)] };
        for t in s.iter().filter_map(|&c| self.cell(c)) {
            for (pen, off, light) in pens {
                unsafe { pen.SetOpacity(o * light) };
                t.decorate(dc, x + off, cy - t.h / 2.0, pen);
            }
            x += t.w + self.track;
        }
    }

    /// `t` ms into the turn from `from` to `to`, centred on (`cx`, `cy`); false once it is over.
    #[allow(clippy::too_many_arguments)]
    pub fn turn(&self, dc: &Dc, from: &str, to: &str, t: f32, cx: f32, cy: f32, o: f32, seed: u32) -> bool {
        if t >= self.ms() {
            return false;
        }
        let (f, p, last) = self.at(t);
        let (a, b): (Vec<char>, Vec<char>) = (from.chars().collect(), to.chars().collect());
        let r = |k: usize| noise(seed, f, k);
        let jx = if last { 0.0 } else { (r(a.len() + b.len()) * 2.0 - 1.0) * self.jitter };
        let ghost = !last && f % 2 == 0;
        match self.layout {
            // bands of the old and the new, the new shaken sideways
            "slice" => {
                let h = self.cells.iter().map(|(_, t)| t.h).fold(0.0, f32::max);
                let bands = b.len();
                for i in 0..bands {
                    let band = rect(cx - self.span, cy - h / 2.0 + h * i as f32 / bands as f32, 2.0 * self.span, h / bands as f32);
                    unsafe { dc.PushAxisAlignedClip(&band, D2D1_ANTIALIAS_MODE_ALIASED) };
                    if last || r(i) < p { self.line(dc, &b, cx, cy, jx, o, ghost) } else { self.line(dc, &a, cx, cy, 0.0, o, false) }
                    unsafe { dc.PopAxisAlignedClip() };
                }
            }
            // the new glyphs come out of noise left to right
            "decode" => {
                let s: Vec<char> = b.iter().enumerate().map(|(i, &c)| if last || f >= (i + 1) * (self.frames - 1) / b.len() { c } else { pooled(r(i)) }).collect();
                self.line(dc, &s, cx, cy, jx, o, ghost);
            }
            // each glyph turns on its own, more of them each frame
            _ => {
                let n = a.len().max(b.len());
                let mut s = Vec::with_capacity(n);
                let mut prev = None;
                for i in 0..n {
                    let new = last || r(i) < p;
                    let (src, len) = if new { (&b, b.len()) } else { (&a, a.len()) };
                    let key = (new, i * len / n);
                    if prev != Some(key) {
                        s.push(src[key.1]);
                    }
                    prev = Some(key);
                }
                self.line(dc, &s, cx, cy, jx, o, ghost);
            }
        }
        true
    }

    /// `t` ms into a flicker of the script over `emblem`, centred on (`cx`, `cy`); the emblem comes back at the end.
    /// False once it is over.
    pub fn flicker(&self, dc: &Dc, t: f32, cx: f32, cy: f32, seed: u32, emblem: impl Fn()) -> bool {
        if t >= self.ms() {
            return false;
        }
        let (f, p, last) = self.at(t);
        let r = |k: usize| noise(seed, f, k);
        let glyph = [self.to.chars().nth(f % self.to.chars().count()).unwrap_or_default()];
        let w = (p * std::f32::consts::PI).sin();
        let ghost = f % 2 == 0;
        match self.layout {
            "slice" if !last => {
                let h = self.cells.iter().map(|(_, t)| t.h).fold(0.0, f32::max);
                let bands = self.to.chars().count();
                for i in 0..bands {
                    let band = rect(cx - self.span, cy - h / 2.0 + h * i as f32 / bands as f32, 2.0 * self.span, h / bands as f32);
                    unsafe { dc.PushAxisAlignedClip(&band, D2D1_ANTIALIAS_MODE_ALIASED) };
                    if r(i) < w { self.line(dc, &glyph, cx, cy, (r(bands) * 2.0 - 1.0) * self.shift, 1.0, ghost) } else { emblem() }
                    unsafe { dc.PopAxisAlignedClip() };
                }
            }
            "decode" if !last => {
                let c = if f < self.frames / 2 { pooled(r(0)) } else { glyph[0] };
                self.line(dc, &[c], cx, cy, 0.0, 1.0, ghost);
            }
            _ if !last && r(0) < w => self.line(dc, &glyph, cx, cy, 0.0, 1.0, ghost),
            _ => emblem(),
        }
        true
    }
}

/// The pool's glyph at `r`, 0 to 1.
fn pooled(r: f32) -> char {
    let n = POOL.chars().count();
    POOL.chars().nth((r * n as f32) as usize % n).unwrap_or_default()
}

/// A steady value in 0..1 for frame `f`'s item `k` of a play `seed`: the frames flicker the same on every paint.
fn noise(seed: u32, f: usize, k: usize) -> f32 {
    let mut d = crate::wall::Dice::seeded(u64::from(seed) ^ (f as u64).rotate_left(u16::BITS) ^ (k as u64).rotate_left(u32::BITS));
    d.unit();
    d.unit()
}
