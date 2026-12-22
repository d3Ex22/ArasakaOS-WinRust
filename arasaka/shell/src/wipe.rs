//! The changes from one picture to the next. What a change draws with (the new picture with its shades, brushes,
//! effects and the noise it plays) is made when it starts and let go when it ends.
use crate::{rail::at, rain::{Rain, Under}, skin::Skin, wall::Dice};
use winrust_common::theme::{self, BLOCKS, ChangeDims, EffectDims, Slot, uneven};
use arasaka_ui::{D2D_RECT_F, Dc, Gpu, ID2D1Bitmap1, ID2D1Brush, ID2D1Image, Instant, Surface, rect, rgba, v};
use std::{
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};
use windows::{
    Win32::Graphics::Direct2D::{Common::*, *},
    core::{GUID, Result},
};
use windows_numerics::Matrix3x2;

/// The variants of `wipeStyle`, the first the default.
pub const STYLES: [&str; 11] = ["band", "fade", "glitch", "tear", "crt", "pixel", "rain", "breach", "edge", "wipe", "random"];

/// How much each channel counts in how bright a point is.
const LUMA: [f32; 3] = [0.3, 0.59, 0.11];

/// How long a change takes, in ms.
pub fn ms(style: &str) -> f32 {
    let d = fx();
    d.wipe_ms.iter().find(|(s, _)| *s == style).map_or(d.wipe_other_ms, |&(_, ms)| ms)
}

fn fx() -> EffectDims {
    theme::global().effects()
}

fn more() -> ChangeDims {
    theme::global().change()
}

/// The styles drawn here, from the new picture with its shades; the others are the desk's own.
pub fn drawn(style: &str) -> bool {
    matches!(style, "tear" | "crt" | "pixel" | "rain" | "breach" | "edge" | "wipe")
}

/// The styles that start from the new picture with its shades: those drawn here, and the glitch's strips.
pub fn pictured(style: &str) -> bool {
    drawn(style) || style == "glitch"
}

static LAST: AtomicUsize = AtomicUsize::new(usize::MAX);

/// The style a change plays: "random" draws one unlike the last it drew.
pub fn pick(style: &'static str, dice: &mut Dice) -> &'static str {
    if style != "random" {
        return style;
    }
    let n = STYLES.len() - 1;
    let i = match LAST.load(Relaxed) {
        last if last < n => {
            let i = dice.below(n - 1);
            if i >= last { i + 1 } else { i }
        }
        _ => dice.below(n),
    };
    LAST.store(i, Relaxed);
    STYLES[i]
}

const IDENTITY: [f32; 20] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
const RED_ONLY: [f32; 20] = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
const CYAN_ONLY: [f32; 20] = [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];

/// A change running: its time so far and its last frame.
pub struct Run {
    pub style: &'static str,
    ms: f32,
    t: f32,
    last: Instant,
    /// The step the last frame showed, for the styles that move by steps: no frame is drawn until it changes.
    shown: usize,
    red: ID2D1Brush,
    white: ID2D1Brush,
    cyan: ID2D1Brush,
    black: ID2D1Brush,
    /// The heavy door's shadow, one pixel wide.
    cast: ID2D1Brush,
    scanlines: Option<ID2D1Brush>,
    /// The glitch's tears on the last frame.
    pub rips: Vec<Rip>,
    /// The widgets took the new picture's glass.
    pub glazed: bool,
    /// The tear's slices, drawn at the start.
    noise: Vec<[f32; 4]>,
    shots: Vec<Option<Shot>>,
}

/// A strip of a screen torn aside: its top and height in shares of the screen, its way from -1 to 1.
#[derive(Clone, Copy)]
pub struct Rip {
    pub screen: usize,
    pub y: f32,
    pub h: f32,
    pub way: f32,
}

/// One screen's part: its new picture at the surface's size, shades included, and what its style draws it with.
struct Shot {
    /// None once the tear has its halves.
    full: Option<ID2D1Bitmap1>,
    w: f32,
    h: f32,
    /// The red and cyan halves of the tear and the glitch, or the pixelation's effects and their output.
    out: Vec<ID2D1Image>,
    fx: Vec<ID2D1Effect>,
    rain: Option<Rain>,
    cell: f32,
    /// When each breach cell starts, as a fraction of the change.
    cells: Vec<f32>,
}

impl Shot {
    fn full(&self) -> &ID2D1Bitmap1 {
        self.full.as_ref().expect("only the tear lets it go")
    }
}

fn effect(gpu: &Gpu, id: &GUID, input: &ID2D1Image) -> Result<ID2D1Effect> {
    let fx = unsafe { gpu.dc.CreateEffect(id)? };
    unsafe { fx.SetInput(0, input, true) };
    Ok(fx)
}

/// `full` with nothing of it but its lights.
pub fn lights(gpu: &Gpu, full: ID2D1Bitmap1) -> Result<ID2D1Image> {
    let fx = effect(gpu, &CLSID_D2D1ColorMatrix, &full.into())?;
    let (from, gain) = more().lights;
    let [r, g, b] = LUMA.map(|l| l * gain);
    matrix(&fx, &[1.0, 0.0, 0.0, r, 0.0, 1.0, 0.0, g, 0.0, 0.0, 1.0, b, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -from * gain])?;
    set(&fx, D2D1_COLORMATRIX_PROP_CLAMP_OUTPUT.0 as u32, D2D1_PROPERTY_TYPE_BOOL, &windows::core::BOOL(1))?;
    unsafe { fx.GetOutput() }
}

/// Sets an effect's property from a plain value, with no buffer.
fn set<T>(fx: &ID2D1Effect, prop: u32, ty: D2D1_PROPERTY_TYPE, value: &T) -> Result<()> {
    let bytes = unsafe { std::slice::from_raw_parts((value as *const T).cast::<u8>(), size_of::<T>()) };
    unsafe { fx.SetValue(prop, ty, bytes) }
}

fn matrix(fx: &ID2D1Effect, m: &[f32; 20]) -> Result<()> {
    set(fx, D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32, D2D1_PROPERTY_TYPE_MATRIX_5X4, m)
}

fn scale(fx: &ID2D1Effect, k: f32) -> Result<()> {
    set(fx, D2D1_SCALE_PROP_SCALE.0 as u32, D2D1_PROPERTY_TYPE_VECTOR2, &[k, k])
}

fn inset(r: D2D_RECT_F, by: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: r.left + by, top: r.top + by, right: r.right - by, bottom: r.bottom - by }
}

/// The accent of the desktop, whose element plays the wallpaper slot.
fn accent() -> u32 {
    Skin::of(Slot::Wallpaper.element()).accent()
}

impl Run {
    /// `fulls`: per screen, the new picture with its shades where it changes, for the styles drawn here.
    pub fn new(gpu: &Gpu, style: &'static str, fulls: Vec<Option<ID2D1Bitmap1>>, dice: &mut Dice) -> Result<Self> {
        let unit = |d: &mut Dice, n: usize| d.below(n + 1) as f32 / n as f32;
        let noise = match style {
            // slices down the screen: top, bottom, sway, and the phase that also says when
            // the slice first shows
            "tear" => {
                let (m, mut out) = (more(), Vec::new());
                let ((least, chance), (fine, finer)) = (m.slice, m.grains);
                let mut y = 0.0;
                while y < 1.0 {
                    let h = least + chance * unit(dice, fine);
                    out.push([y, (y + h).min(1.0), 2.0 * unit(dice, finer) - 1.0, std::f32::consts::TAU * unit(dice, fine)]);
                    y += h;
                }
                out
            }
            _ => Vec::new(),
        };
        let red = gpu.brush(rgba(accent(), 1.0))?;
        let mut shots = Vec::with_capacity(fulls.len());
        for full in fulls {
            let Some(full) = full else {
                shots.push(None);
                continue;
            };
            let size = unsafe { full.GetSize() };
            let (w, h) = (size.width, size.height);
            let image: ID2D1Image = full.clone().into();
            let mut shot = Shot { full: Some(full), w, h, out: Vec::new(), fx: Vec::new(), rain: None, cell: 0.0, cells: Vec::new() };
            match style {
                "tear" => {
                    // split once into bitmaps: an effect drawn per slice would run its graph for each
                    for m in [&RED_ONLY, &CYAN_ONLY] {
                        let fx = effect(gpu, &CLSID_D2D1ColorMatrix, &image)?;
                        matrix(&fx, m)?;
                        let half = gpu.offscreen(w as u32, h as u32, |dc| unsafe { Ok(dc.DrawImage(&fx.GetOutput()?, None, None, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPOSITE_MODE_SOURCE_OVER)) })?;
                        shot.out.push(half.into());
                    }
                    shot.full = None;
                }
                "glitch" => {
                    // drawn a strip at a time from the effects, each strip only where it shows
                    for m in [&RED_ONLY, &CYAN_ONLY] {
                        let fx = effect(gpu, &CLSID_D2D1ColorMatrix, &image)?;
                        matrix(&fx, m)?;
                        shot.out.push(unsafe { fx.GetOutput()? });
                        shot.fx.push(fx);
                    }
                }
                "pixel" => {
                    let down = effect(gpu, &CLSID_D2D1Scale, &image)?;
                    set(&down, D2D1_SCALE_PROP_INTERPOLATION_MODE.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &D2D1_SCALE_INTERPOLATION_MODE_MULTI_SAMPLE_LINEAR.0)?;
                    let up = effect(gpu, &CLSID_D2D1Scale, &unsafe { down.GetOutput()? })?;
                    set(&up, D2D1_SCALE_PROP_INTERPOLATION_MODE.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &D2D1_SCALE_INTERPOLATION_MODE_NEAREST_NEIGHBOR.0)?;
                    for fx in [&down, &up] {
                        set(fx, D2D1_SCALE_PROP_BORDER_MODE.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &D2D1_BORDER_MODE_HARD.0)?;
                    }
                    let tint = effect(gpu, &CLSID_D2D1ColorMatrix, &unsafe { up.GetOutput()? })?;
                    shot.out.push(unsafe { tint.GetOutput()? });
                    shot.fx = vec![down, up, tint];
                }
                "rain" => shot.rain = Some(Rain::new(gpu, w, h, shot.full.as_ref(), None, dice)?),
                "breach" => {
                    shot.cell = (h / fx().breach_rows).ceil();
                    let (cols, rows) = ((w / shot.cell).ceil() as i32, (h / shot.cell).ceil() as i32);
                    let (ox, oy) = (dice.below(cols as usize) as i32, dice.below(rows as usize) as i32);
                    let far = (cols - 1 - ox).max(ox).max(rows - 1 - oy).max(oy).max(1) as f32;
                    let ((late, chance), fine) = (more().spread, more().grains.0);
                    shot.cells = (0..rows * cols).map(|k| ((k % cols - ox).abs().max((k / cols - oy).abs()) as f32 / far) * late + chance * unit(dice, fine)).collect();
                    // a few hold out
                    let (one_in, until) = more().holds;
                    shot.cells.iter_mut().skip(dice.below(one_in)).step_by(one_in).for_each(|c| *c = until);
                }
                _ => {}
            }
            shots.push(Some(shot));
        }
        let tall = shots.iter().flatten().map(|s| s.h).fold(0.0, f32::max);
        let scanlines = if style == "crt" { Some(scanlines(gpu, tall)?) } else { None };
        Ok(Self { style, ms: ms(style), t: 0.0, last: Instant::now(), shown: usize::MAX, red, white: gpu.brush(rgba(theme::global().desk().glare, 1.0))?, cyan: gpu.brush(rgba(fx().cyan, 1.0))?, black: gpu.brush(rgba(0, 1.0))?, cast: gpu.gradient(0.0, 0.0, 1.0, 0.0, &[(0.0, rgba(0, 0.0)), (1.0, rgba(0, more().cast.1))])?, scanlines, rips: Vec::new(), glazed: false, noise, shots })
    }

    /// The red brush at `alpha`.
    pub fn red(&self, alpha: f32) -> &ID2D1Brush {
        at(&self.red, alpha)
    }

    /// The cyan brush at `alpha`.
    pub fn cyan(&self, alpha: f32) -> &ID2D1Brush {
        at(&self.cyan, alpha)
    }

    /// Screen `i`'s new picture between `y` and `y + th`, moved `dx`, its red and its cyan `split` apart.
    pub fn strip(&self, dc: &Dc, i: usize, (y, th): (f32, f32), dx: f32, split: f32) {
        let Some(Some(s)) = self.shots.get(i) else { return };
        let part = rect(0.0, y, s.w, th);
        unsafe {
            dc.PushAxisAlignedClip(&part, D2D1_ANTIALIAS_MODE_ALIASED);
            dc.Clear(Some(&rgba(0, 0.0)));
            dc.DrawImage(&s.out[0], Some(&v(dx + split, y)), Some(&part), D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            dc.DrawImage(&s.out[1], Some(&v(dx - split, y)), Some(&part), D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPOSITE_MODE_PLUS);
            dc.PopAxisAlignedClip();
        }
    }

    /// Moves the time on and returns how far the change is, 0 to 1. Time moves 50 ms at most per frame: a late
    /// first frame would skip the start.
    pub fn advance(&mut self) -> f32 {
        self.t += (self.last.elapsed().as_secs_f32() * 1000.0).min(fx().wipe_step);
        self.last = Instant::now();
        (self.t / self.ms).min(1.0)
    }

    /// At `p` the new picture stands behind the widgets, which end `right` pixels across a screen `w` wide; the band is the
    /// desk's own.
    pub fn behind(&self, p: f32, right: f32, w: f32) -> bool {
        match more().behind.iter().find(|(s, _)| *s == self.style) {
            Some(&(_, from)) => p >= from,
            None => self.style == "wipe" && door(p, w, 2.0) >= right,
        }
    }

    /// Draws the frame at `p` on each screen's layer, `pics` in the screens' order.
    pub fn frame<'a>(&mut self, gpu: &Gpu, pics: impl Iterator<Item = Option<&'a Surface>>, p: f32) -> Result<()> {
        if self.style == "pixel" {
            let step = block_step(p);
            if std::mem::replace(&mut self.shown, step) == step {
                return Ok(());
            }
        }
        for (pic, shot) in pics.zip(&self.shots) {
            if let (Some(pic), Some(shot)) = (pic, shot) {
                gpu.frame(pic, |dc| self.draw(dc, shot, p))?;
            }
        }
        Ok(())
    }

    fn draw(&self, dc: &Dc, s: &Shot, p: f32) -> Result<()> {
        match self.style {
            "tear" => self.tear(dc, s, p),
            "crt" => self.crt(dc, s, p),
            "pixel" => self.pixel(dc, s, p)?,
            "rain" => {
                if let Some(r) = &s.rain {
                    r.trails(dc, p, &Under::Picture(s.full()));
                    r.signs(dc, p, self.t)?;
                }
            }
            "edge" => self.edge(dc, s, p),
            "wipe" => self.wipe(dc, s, p),
            _ => self.breach(dc, s, p),
        }
        Ok(())
    }

    /// The new picture rolls in torn into slices swaying sideways, its red and cyan apart, calmer as it goes.
    fn tear(&self, dc: &Dc, s: &Shot, p: f32) {
        let (w, h, i) = (s.w, s.h, (1.0 - p).powi(2));
        let m = more();
        let split = (w * m.parted * i).round();
        let line = (h / theme::LINES).max(1.0);
        let (wide, fast) = m.sway;
        let (stubborn, until, off) = m.stubborn;
        let held = (self.noise.len() as f32 * stubborn) as usize;
        for (n, &[y0, y1, sway, phase]) in self.noise.iter().enumerate() {
            if p < phase / std::f32::consts::TAU * m.slices_in {
                continue;
            }
            let (y, sh) = ((y0 * h).round(), (y1 * h).round() - (y0 * h).round());
            // one slice stays off until it snaps into place, under a flash
            let (late, snaps) = (n == held && p < until, n == held && (until..until + m.snap).contains(&p));
            let dx = if late { w * off } else { w * wide * i * sway * (phase + p * fast).sin() }.round();
            let split = if late { w * off / 2.0 } else { split }.min(w * m.parted).round();
            let part = rect(0.0, y, w, sh);
            unsafe {
                dc.DrawImage(&s.out[0], Some(&v(dx + split, y)), Some(&part), D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
                dc.DrawImage(&s.out[1], Some(&v(dx - split, y)), Some(&part), D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPOSITE_MODE_PLUS);
                if sway.abs() > m.lit_from {
                    dc.FillRectangle(&rect(0.0, y, w, line), self.red(i));
                    dc.FillRectangle(&rect(0.0, y + sh - line, w, line), self.cyan(i));
                }
                if snaps {
                    let left = 1.0 - (p - until) / m.snap;
                    dc.FillRectangle(&rect(0.0, y, w, line), at(&self.white, left));
                    dc.FillRectangle(&rect(0.0, y + sh - line, w, line), &self.white);
                }
            }
        }
        let (turns, tall, dark) = m.roll;
        unsafe { dc.FillRectangle(&rect(0.0, (p * turns).fract() * h, w, h * tall), at(&self.black, dark * i)) };
    }

    /// A CRT switched off, the old picture squeezed to a bright line then a dot, and on again: a line opening into
    /// the new picture, which overshoots and settles under fading scanlines.
    fn crt(&self, dc: &Dc, s: &Shot, p: f32) {
        let (w, h) = (s.w, s.h);
        let (cx, cy, k) = (w / 2.0, h / 2.0, (h / theme::LINES).max(1.0));
        let m = more();
        let gap = m.apart * k;
        // the tube's colours meet as the line does
        let beams = |lw: f32, off: f32| unsafe {
            dc.FillRectangle(&rect(cx - lw / 2.0, cy - off, lw, m.spark_h * k), self.red(m.beams));
            dc.FillRectangle(&rect(cx - lw / 2.0, cy + off, lw, m.spark_h * k), self.cyan(m.beams));
        };
        let (tall, light) = m.glow;
        let lit = |lw: f32| unsafe {
            dc.FillRectangle(&rect(cx - lw / 2.0, cy - tall / 2.0 * k, lw, tall * k), self.red(light));
            dc.FillRectangle(&rect(cx - lw / 2.0, cy - m.core / 2.0 * k, lw, m.core * k), at(&self.white, 1.0));
        };
        let ((off, squeeze, line), (dot, dot_time), (on, opening, open)) = (m.tube_off, m.tube_dot, m.tube_on);
        unsafe {
            if p < off {
                let a = p / off;
                if a < squeeze {
                    let q = a / squeeze;
                    let band = (h * (1.0 - q * q)).max(m.core * k);
                    let (top, bottom) = (cy - band / 2.0, cy + band / 2.0);
                    dc.FillRectangle(&rect(0.0, 0.0, w, top), at(&self.black, 1.0));
                    dc.FillRectangle(&rect(0.0, bottom, w, h - bottom), &self.black);
                    dc.FillRectangle(&rect(0.0, top, w, band), at(&self.white, m.squeezed * q));
                    if let Some(l) = &self.scanlines {
                        dc.FillRectangle(&rect(0.0, top, w, band), at(l, q));
                    }
                } else {
                    let q = (a - squeeze) / line;
                    dc.Clear(Some(&rgba(0, 1.0)));
                    beams(w * (1.0 - q), gap * (1.0 + q));
                    lit((w * (1.0 - q * q)).max(m.dot * k));
                }
            } else if p < dot {
                dc.Clear(Some(&rgba(0, 1.0)));
                let d = m.dot * k;
                let left = 1.0 - (p - off) / dot_time;
                let arm = m.flare * k * left;
                for r in [rect(cx - arm, cy - k / 2.0, 2.0 * arm, k), rect(cx - k / 2.0, cy - arm / 2.0, k, arm), rect(cx - d / 2.0, cy - d / 2.0, d, d)] {
                    dc.FillRectangle(&r, at(&self.white, left));
                }
            } else {
                let c = (p - dot) / on;
                dc.Clear(Some(&rgba(0, 1.0)));
                if c < opening {
                    let q = c / opening;
                    beams(w * q, gap * (2.0 - q));
                    lit(w * (1.0 - (1.0 - q).powi(3)));
                } else {
                    let q = (c - opening) / open;
                    // back-out: past the full height, then back
                    let ((b1, b3), (white, red)) = (m.back_out, m.flash);
                    let band = h * (1.0 + b3 * (q - 1.0).powi(3) + b1 * (q - 1.0).powi(2));
                    dc.DrawBitmap(s.full(), Some(&rect(0.0, cy - band / 2.0, w, band)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                    dc.FillRectangle(&rect(0.0, 0.0, w, h), at(&self.white, white * (1.0 - q).powi(3)));
                    dc.FillRectangle(&rect(0.0, 0.0, w, h), self.red(red * (1.0 - q).powi(2)));
                    if let Some(l) = &self.scanlines {
                        dc.FillRectangle(&rect(0.0, 0.0, w, h), at(l, 1.0 - q));
                    }
                    let (tall, light, turns) = m.hum;
                    dc.FillRectangle(&rect(0.0, (q * turns).fract() * (1.0 + tall) * h - tall * h, w, tall * h), at(&self.white, light * (1.0 - q)));
                    let off = gap * 2.0 * (1.0 - q);
                    dc.FillRectangle(&rect(0.0, cy - band / 2.0, w, off), self.red(m.beams * (1.0 - q)));
                    dc.FillRectangle(&rect(0.0, cy + band / 2.0 - off, w, off), self.cyan(m.beams * (1.0 - q)));
                }
            }
        }
    }

    /// The new picture cuts in as big red blocks that sharpen step by step into the picture in its colours.
    fn pixel(&self, dc: &Dc, s: &Shot, p: f32) -> Result<()> {
        let step = block_step(p);
        let Some(&block) = BLOCKS.get(step) else {
            unsafe { dc.DrawBitmap(s.full(), None, 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None) };
            return Ok(());
        };
        let block = (block * s.h / theme::LINES).round().max(2.0);
        scale(&s.fx[0], 1.0 / block)?;
        scale(&s.fx[1], block)?;
        let a = step as f32 / (BLOCKS.len() - 1) as f32;
        let c = rgba(accent(), 1.0);
        let d = more();
        let mut m = IDENTITY;
        for (row, luma) in LUMA.into_iter().enumerate() {
            for (col, ink) in [c.r, c.g, c.b].into_iter().enumerate() {
                m[row * 4 + col] = (1.0 - a) * d.block_gain * luma * ink + a * IDENTITY[row * 4 + col];
            }
        }
        matrix(&s.fx[2], &m)?;
        unsafe { dc.DrawImage(&s.out[0], None, None, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPOSITE_MODE_SOURCE_OVER) };
        let (cols, rows) = ((s.w / block).ceil(), (s.h / block).ceil());
        if step < d.slip_steps {
            // rows a block off, cells that burn
            for n in 0..d.slips {
                let (y, off) = ((uneven(n, step, 0) * rows).floor() * block, if uneven(n, step, 1) < 0.5 { block } else { -block });
                unsafe { dc.DrawImage(&s.out[0], Some(&v(off, y)), Some(&rect(0.0, y, s.w, block)), D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPOSITE_MODE_SOURCE_OVER) };
            }
            for n in 0..d.hot {
                let cell = rect((uneven(n, step, 0) * cols).floor() * block, (uneven(n, step, 1) * rows).floor() * block, block, block);
                let ink = [&self.red, &self.cyan, &self.white][(uneven(n, step, 2) * 3.0) as usize % 3];
                unsafe { dc.FillRectangle(&cell, at(ink, d.hot_light * (1.0 - a))) };
            }
        }
        let (least, light) = d.grid;
        if block >= least {
            let grid = self.red(light * (1.0 - a));
            let mut x = 0.0;
            while x < s.w {
                unsafe { dc.FillRectangle(&rect(x, 0.0, 1.0, s.h), grid) };
                x += block;
            }
            let mut y = 0.0;
            while y < s.h {
                unsafe { dc.FillRectangle(&rect(0.0, y, s.w, 1.0), grid) };
                y += block;
            }
        }
        Ok(())
    }

    /// The new picture coming down in slats, each in its own time, a light at its foot until it lands.
    fn edge(&self, dc: &Dc, s: &Shot, p: f32) {
        let d = more();
        let (wide, k) = ((s.w / d.slats as f32).ceil(), (s.h / theme::LINES).max(1.0));
        for i in 0..d.slats {
            let q = ((p - d.slat_late * uneven(i, 0, 0)) / (1.0 - d.slat_late)).clamp(0.0, 1.0);
            let y = s.h * arasaka_ui::motion::ease(arasaka_ui::SMOOTH, q);
            let (x, (foot, light)) = (i as f32 * wide, d.foot);
            let shown = rect(x, 0.0, wide.min(s.w - x), y);
            unsafe {
                dc.DrawBitmap(s.full(), Some(&shown), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, Some(&shown), None);
                if q > 0.0 && q < 1.0 {
                    let tall = (foot * k).min(y);
                    dc.FillRectangle(&rect(x, y - tall, wide, tall), self.red(light * (1.0 - q)));
                    dc.FillRectangle(&rect(x, y - d.spark_h * k, wide, d.spark_h * k), at(&self.white, 1.0 - q * q));
                }
            }
        }
    }

    /// A heavy door: a thread crosses from the left, a dark panel slides after it, then the new picture, which comes out of
    /// the depth behind.
    fn wipe(&self, dc: &Dc, s: &Shot, p: f32) {
        let (d, line) = (more(), more().door_line * (s.h / theme::LINES).max(1.0));
        let (thread, panel, x) = (door(p, s.w, 0.0), door(p, s.w, 1.0), door(p, s.w, 2.0));
        let off = d.deep * (s.w - x);
        unsafe {
            dc.FillRectangle(&rect(x, 0.0, panel - x, s.h), at(&self.black, d.panel));
            let k = line / d.door_line;
            let ((wide, pitch, thick, light), (gap, rib)) = (d.stripes, d.ribs);
            let (band, pitch) = (wide * k, pitch * k);
            if panel > x && panel < s.w {
                let from = (panel - band).max(x);
                dc.PushAxisAlignedClip(&rect(from, 0.0, panel - from, s.h), D2D1_ANTIALIAS_MODE_ALIASED);
                for i in 0..(s.h / pitch) as usize + 2 {
                    let y = i as f32 * pitch;
                    dc.DrawLine(v(panel - band - line, y + line), v(panel + line, y - band - line), self.red(light), thick * k, None);
                }
                dc.PopAxisAlignedClip();
                let mut at_x = panel - band - line;
                while at_x > x {
                    dc.FillRectangle(&rect(at_x, 0.0, k, s.h), self.red(rib));
                    at_x -= gap * k;
                }
            }
            dc.DrawBitmap(s.full(), Some(&rect(0.0, 0.0, x, s.h)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, Some(&rect(off.min(s.w - x), 0.0, x, s.h)), None);
            if x < s.w {
                // the door's shadow on what it uncovers
                let cast = d.cast.0 * k;
                self.cast.SetTransform(&(Matrix3x2::scale(cast, 1.0) * Matrix3x2::translation(x - cast, 0.0)));
                dc.FillRectangle(&rect(x - cast, 0.0, cast, s.h), &self.cast);
            }
            for (at_x, ink) in [(thread, self.red(1.0)), (panel, self.red(1.0))] {
                if at_x < s.w {
                    dc.FillRectangle(&rect(at_x - line, 0.0, line, s.h), ink);
                }
            }
            if x < s.w {
                dc.FillRectangle(&rect(x - line, 0.0, line, s.h), at(&self.white, 1.0));
            }
        }
    }

    /// A breach spreads from one cell of a grid: each cell is traced in red, filled red, then opens on the new
    /// picture.
    fn breach(&self, dc: &Dc, s: &Shot, p: f32) {
        let (m, cell, cell_time) = (more(), s.cell, fx().cell_time);
        let ((off, light), (traced, trace), (blinks, blink), (filled, fill, leaving)) = (m.shadow, m.traced, m.blink, m.filled);
        let cols = (s.w / cell).ceil() as usize;
        let line = 2.0 * (s.h / theme::LINES).max(1.0);
        for (k, &start) in s.cells.iter().enumerate() {
            let q = (p - start) / cell_time;
            if q <= 0.0 {
                continue;
            }
            let (x, y) = ((k % cols) as f32 * cell, (k / cols) as f32 * cell);
            let r = rect(x, y, cell.min(s.w - x), cell.min(s.h - y));
            unsafe {
                if q < traced {
                    let off = off * line / 2.0;
                    dc.DrawRectangle(&inset(rect(x + off, y + off, r.right - r.left, r.bottom - r.top), line), self.cyan(light * (1.0 - q / traced)), line, None);
                    dc.DrawRectangle(&inset(r, line), self.red(trace), line, None);
                    if (q * blinks) as i32 % 2 == 0 {
                        dc.FillRectangle(&inset(r, line), self.red(blink));
                    }
                } else if q < filled {
                    dc.FillRectangle(&inset(r, 1.0), self.red(fill));
                    dc.FillRectangle(&rect(x + 2.0 * line, y + 2.0 * line, m.mark * line, m.mark * line), at(&self.white, 1.0));
                } else {
                    dc.DrawBitmap(s.full(), Some(&r), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, Some(&r), None);
                    if q < 1.0 {
                        dc.FillRectangle(&r, self.red(fill * (1.0 - (q - filled) / leaving)));
                    }
                }
            }
        }
    }
}

/// How far across a screen `w` wide the heavy door is at `p`: its thread, or what comes `after` it, the panel then the
/// picture.
fn door(p: f32, w: f32, after: f32) -> f32 {
    let follow = more().follow;
    w * arasaka_ui::motion::ease(arasaka_ui::SMOOTH, ((p - after * follow) / (1.0 - 2.0 * follow)).clamp(0.0, 1.0))
}

/// Which of `BLOCKS` shows at `p`, past the last once the picture is whole.
fn block_step(p: f32) -> usize {
    ((p / more().sharp) * BLOCKS.len() as f32) as usize
}

/// Dark lines at even gaps across the screen, thicker on a taller one.
fn scanlines(gpu: &Gpu, tall: f32) -> Result<ID2D1Brush> {
    let k = (tall / theme::LINES).round().max(1.0) as u32;
    let (one_in, dark) = more().tube_lines;
    let mut px = vec![[0u8; size_of::<u32>()]; (one_in * k) as usize];
    px[..k as usize].fill([0, 0, 0, dark]);
    let bmp = gpu.bitmap(1, one_in * k, px.as_flattened())?;
    unsafe {
        let brush = D2D1_BITMAP_BRUSH_PROPERTIES1 { extendModeX: D2D1_EXTEND_MODE_WRAP, extendModeY: D2D1_EXTEND_MODE_WRAP, interpolationMode: D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR };
        Ok(gpu.dc.CreateBitmapBrush(&bmp, Some(&brush), None)?.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_never_repeats_nor_picks_itself() {
        let mut dice = Dice::new();
        let mut last = "";
        for _ in 0..200 {
            let s = pick("random", &mut dice);
            assert!(s != "random" && s != last);
            last = s;
        }
        assert_eq!(pick("crt", &mut dice), "crt");
    }

    #[test]
    fn every_change_says_when_its_picture_stands_behind_the_widgets() {
        for s in STYLES.iter().filter(|s| !["random", "band", "wipe"].contains(s)) {
            assert!(more().behind.iter().any(|(b, from)| b == s && (0.0..1.0).contains(from)), "{s}");
        }
        assert!(door(1.0, 100.0, 2.0) == 100.0 && door(more().follow, 100.0, 2.0) == 0.0);
    }
}
