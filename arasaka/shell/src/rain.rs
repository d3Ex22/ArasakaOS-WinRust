//! The rain of signs: isolated drops, a shower, the last ones. The change of picture writes the next picture with it, the
//! idle takes the light away with it in the film's code, mirrored katakana. What it draws with is made when it starts
//! and goes with it.
use crate::{bar::FONT, skin::Skin, wall::Dice};
use arasaka_ui::{D2D_RECT_F, DWRITE_FONT_WEIGHT_MEDIUM, Dc, Gpu, ID2D1Bitmap1, ID2D1Brush, rect, rgba, turned};
use std::cell::RefCell;
use windows::{
    Win32::Graphics::Direct2D::{Common::*, *},
    core::Result,
};
use windows_numerics::Matrix3x2;
use winrust_common::theme::{self, Element, RainDims};

const SIGNS: &str = "0123456789ABCDEFｱｻｶﾀﾅﾊﾏﾗ";

/// What a drop leaves where it writes: the next picture, or the dark at this level.
pub enum Under<'a> {
    Picture(&'a ID2D1Bitmap1),
    Dark(f32),
}

/// One drop: the depth it falls at and its column there, its time in shares of the rain's, the signs of its trail.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Drop {
    plane: usize,
    col: usize,
    start: f32,
    fall: f32,
    trail: usize,
    seed: usize,
    writes: bool,
}

impl Drop {
    /// Where its head is at `p`, in shares of its way; `None` while it does not fall.
    fn at(&self, p: f32) -> Option<f32> {
        let q = (p - self.start) / self.fall;
        (q > 0.0 && q < 1.0).then_some(q)
    }
}

/// Every drop of a rain over `cols` columns a depth, from the farthest to the nearest. Each column that writes does it
/// with one drop, done before the rain ends.
fn plan(cols: &[usize], d: &RainDims, dice: &mut Dice) -> Vec<Drop> {
    let mut out = Vec::new();
    for (plane, (&n, of)) in cols.iter().zip(d.planes).enumerate() {
        for col in 0..n {
            let mut put = |dice: &mut Dice, (from, spread): (f32, f32), writes: bool| {
                let fall = of.fall.0 + of.fall.1 * dice.unit();
                // most of them in the middle of the shower
                let start = (from + spread * (dice.unit() + dice.unit()) / 2.0).min(1.0 - fall);
                out.push(Drop { plane, col, start, fall, trail: of.trail.0 + dice.below(of.trail.1 + 1), seed: dice.below(usize::from(u16::MAX)), writes });
                (start, fall)
            };
            let writes = plane == d.writes;
            if writes && dice.unit() < d.first_odds {
                put(dice, d.first, false);
            }
            if dice.unit() < of.odds {
                let (start, fall) = put(dice, d.shower, writes);
                if writes && dice.unit() < d.second_odds {
                    put(dice, (start + fall * d.second, fall), false);
                }
            }
            if writes && dice.unit() < d.last_odds {
                put(dice, d.last, false);
            }
        }
    }
    out
}

/// The sign at `row` of the drop `seed` at `t` ms: each turns at its own pace, some never do.
fn sign(seed: usize, row: usize, t: f32, n: usize, d: &RainDims) -> usize {
    let h = scatter(seed, row);
    if h % d.frozen == 0 { h / d.frozen % n } else { (h / d.frozen + (t / (d.turn * (1 + h % d.turns) as f32)) as usize) % n }
}

/// A number of its own for each pair.
fn scatter(a: usize, b: usize) -> usize {
    let mut dice = Dice::seeded(((a as u64) << u16::BITS) ^ (b as u64 + 1).wrapping_mul(u64::from(u32::MAX)));
    dice.below(2);
    dice.below(usize::from(u16::MAX))
}

/// How a sign `j` places behind its head shines in a trail of `trail`: how white, and how much.
fn heat(j: usize, trail: usize, d: &RainDims) -> (f32, f32) {
    let far = j as f32 / trail as f32;
    ((1.0 - j as f32 / d.hot).max(0.0), (1.0 - far).powf(d.cool))
}

/// The signs of each depth on one picture: rows of them, then as many of their halos, twice as large.
struct Sheet {
    bmp: ID2D1Bitmap1,
    /// Each depth's cell and where its rows start.
    planes: Vec<(f32, f32)>,
    signs: usize,
    /// The signs in a row.
    across: usize,
}

/// How many of `n` signs a row takes, their halos `size` wide, on a picture no wider than `most`.
fn fitting(n: usize, size: f32, most: u32) -> usize {
    ((most as f32 / size) as usize).clamp(1, n)
}

/// The place of sign `g` in rows of `across` that start at `y`, its cell `size` wide.
fn spot(g: usize, across: usize, y: f32, size: f32) -> (f32, f32) {
    ((g % across) as f32 * size, y + (g / across) as f32 * size)
}

/// The signs a rain writes, in their face, mirrored or not.
struct Script<'a> {
    signs: &'a str,
    face: &'a str,
    mirrored: bool,
}

const LATIN: Script = Script { signs: SIGNS, face: FONT, mirrored: false };

fn sheet(gpu: &Gpu, cells: &[f32], d: &RainDims, script: &Script) -> Result<Sheet> {
    let white = gpu.brush(rgba(theme::global().desk().glare, 1.0))?;
    let n = script.signs.chars().count();
    let across = fitting(n, 2.0 * cells.iter().copied().fold(1.0, f32::max), unsafe { gpu.dc.GetMaximumBitmapSize() });
    let lines = n.div_ceil(across) as f32;
    // a sign is drawn about the middle of its cell, turned over for the film's code
    let put = |dc: &Dc, t: &arasaka_ui::Text, mid: f32, y: f32| {
        let flip = if script.mirrored { Matrix3x2 { M11: -1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 2.0 * mid, M32: 0.0 } } else { Matrix3x2::identity() };
        turned(dc, flip, || t.draw(dc, mid - t.w / 2.0, y - t.h / 2.0, &white));
    };
    let (mut planes, mut rows, mut y, mut w) = (Vec::new(), Vec::new(), 0.0, 0.0f32);
    for &cell in cells {
        let signs = script.signs.chars().map(|c| gpu.text(&c.to_string(), script.face, cell * d.sign, DWRITE_FONT_WEIGHT_MEDIUM, 0.0)).collect::<Result<Vec<_>>>()?;
        let halo = gpu.glow(cell * d.halo, |dc| {
            for (i, t) in signs.iter().enumerate() {
                let (x, y) = spot(i, across, 0.0, 2.0 * cell);
                put(dc, t, x + cell, y + cell);
            }
            Ok(())
        })?;
        planes.push((cell, y));
        rows.push((signs, halo));
        y += (cell * 2.0 + cell) * lines;
        w = w.max(across as f32 * 2.0 * cell);
    }
    let bmp = gpu.offscreen(w as u32, y as u32, |dc| {
        for (&(cell, y), (signs, halo)) in planes.iter().zip(&rows) {
            for (i, t) in signs.iter().enumerate() {
                let (x, y) = spot(i, across, y, cell);
                put(dc, t, x + cell / 2.0, y + cell / 2.0);
            }
            let at = windows_numerics::Vector2 { X: 0.0, Y: y + cell * lines };
            unsafe { dc.DrawImage(halo, Some(&at), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER) };
        }
        Ok(())
    })?;
    Ok(Sheet { bmp, planes, signs: n, across })
}

/// The sprites of a frame, their lists kept from one to the next.
#[derive(Default)]
struct Sprites {
    at: Vec<D2D_RECT_F>,
    of: Vec<D2D_RECT_U>,
    ink: Vec<D2D1_COLOR_F>,
}

impl Sprites {
    fn put(&mut self, at: D2D_RECT_F, of: D2D_RECT_U, (c, a): (D2D1_COLOR_F, f32)) {
        self.at.push(at);
        self.of.push(of);
        // the signs are premultiplied, so is what tints them
        self.ink.push(D2D1_COLOR_F { r: c.r * a, g: c.g * a, b: c.b * a, a });
    }
}

fn mix(a: D2D1_COLOR_F, b: D2D1_COLOR_F, t: f32) -> D2D1_COLOR_F {
    let m = |a: f32, b: f32| a + (b - a) * t;
    D2D1_COLOR_F { r: m(a.r, b.r), g: m(a.g, b.g), b: m(a.b, b.b), a: 1.0 }
}

pub struct Rain {
    d: RainDims,
    w: f32,
    h: f32,
    drops: Vec<Drop>,
    sheet: Sheet,
    batch: ID2D1SpriteBatch,
    sprites: RefCell<Sprites>,
    /// The next picture's colours, a cell of the writing depth each, by rows of this many.
    colours: Option<(usize, Vec<D2D1_COLOR_F>)>,
    inks: (D2D1_COLOR_F, D2D1_COLOR_F),
    glare: D2D1_COLOR_F,
    black: ID2D1Brush,
    /// The dark behind a drop, from 0 above to 1 at its head.
    wake: ID2D1Brush,
}

impl Rain {
    /// `picture`: the one it writes, whose colours its signs take, the family's otherwise. `last`: where across the
    /// screen the very last drop falls.
    pub fn new(gpu: &Gpu, w: f32, h: f32, picture: Option<&ID2D1Bitmap1>, last: Option<f32>, dice: &mut Dice) -> Result<Self> {
        Self::with(gpu, w, h, picture, last, dice, theme::of(Element::Clock).rain(), &LATIN)
    }

    /// The idle's rain of code, in the family's colours: the film's half-width katakana and digits mirrored, now and
    /// then a kanji.
    pub fn code(gpu: &Gpu, w: f32, h: f32, last: Option<f32>, dice: &mut Dice) -> Result<Self> {
        let c = theme::of(Element::Clock).code();
        let signs: String = c.kana.chars().chain(c.kanji.chars()).collect();
        Self::with(gpu, w, h, None, last, dice, c.rain, &Script { signs: &signs, face: c.face, mirrored: true })
    }

    #[allow(clippy::too_many_arguments)]
    fn with(gpu: &Gpu, w: f32, h: f32, picture: Option<&ID2D1Bitmap1>, last: Option<f32>, dice: &mut Dice, d: RainDims, script: &Script) -> Result<Self> {
        let mid = (d.cell.0 * h / theme::LINES).max(d.cell.1);
        let cells: Vec<f32> = d.planes.iter().map(|p| (mid * p.size).round()).collect();
        let cols: Vec<usize> = cells.iter().map(|c| (w / c).ceil() as usize).collect();
        let mut drops = plan(&cols, &d, dice);
        if let Some(x) = last {
            let of = &d.planes[d.writes];
            drops.push(Drop { plane: d.writes, col: (x / cells[d.writes]) as usize, start: 1.0 - of.fall.0, fall: of.fall.0, trail: of.trail.0, seed: 1, writes: false });
        }
        let colours = picture.map(|b| {
            let (across, down) = (cols[d.writes], (h / cells[d.writes]).ceil() as usize);
            let px = gpu.snapshot(across as u32, down as u32, |dc| unsafe { Ok(dc.DrawBitmap(b, Some(&rect(0.0, 0.0, across as f32, down as f32)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None)) })?;
            let lit = |p: &[u8]| {
                let [b, g, r] = [p[0], p[1], p[2]].map(|v| f32::from(v) / 255.0);
                let k = d.least / r.max(g).max(b).clamp(d.least / 255.0, d.least);
                D2D1_COLOR_F { r: r * k, g: g * k, b: b * k, a: 1.0 }
            };
            Ok::<_, windows::core::Error>((across, px.chunks_exact(size_of::<u32>()).map(lit).collect()))
        });
        let skin = Skin::of(Element::Clock);
        Ok(Self {
            d,
            w,
            h,
            drops,
            sheet: sheet(gpu, &cells, &d, script)?,
            batch: unsafe { gpu.dc.CreateSpriteBatch()? },
            sprites: RefCell::default(),
            colours: colours.transpose()?,
            inks: (rgba(skin.accent(), 1.0), rgba(skin.accent2(), 1.0)),
            glare: rgba(theme::global().desk().glare, 1.0),
            black: gpu.brush(rgba(0, 1.0))?,
            wake: gpu.gradient(0.0, 0.0, 0.0, 1.0, &[(0.0, rgba(0, 0.0)), (1.0, rgba(0, 1.0))])?,
        })
    }

    /// What the rain leaves behind it at `p`, a share of its time, under its signs.
    pub fn trails(&self, dc: &Dc, p: f32, under: &Under) {
        let d = self.d;
        for drop in &self.drops {
            let cell = self.sheet.planes[drop.plane].0;
            let x = drop.col as f32 * cell;
            let w = cell.min(self.w - x);
            let y = match drop.at(p) {
                Some(q) => self.reach(drop, q, &d),
                None if drop.writes && p >= drop.start + drop.fall => self.h,
                None => continue,
            };
            let part = rect(x, 0.0, w, y.min(self.h));
            unsafe {
                if drop.writes {
                    match under {
                        Under::Picture(b) => dc.DrawBitmap(*b, Some(&part), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, Some(&part), None),
                        Under::Dark(level) => {
                            self.black.SetOpacity(*level);
                            dc.FillRectangle(&part, &self.black);
                        }
                    }
                } else if drop.plane < d.writes {
                    continue;
                }
                let long = d.wake as f32 * cell;
                if y - long < self.h {
                    self.wake.SetTransform(&(Matrix3x2::scale(1.0, long) * Matrix3x2::translation(0.0, y - long)));
                    self.wake.SetOpacity(if drop.writes { d.wake_dark } else { d.wake_pass });
                    dc.FillRectangle(&rect(x, y - long, w, long), &self.wake);
                }
            }
        }
    }

    /// How far down the head of `drop` is, `q` into its way: it ends once its trail and its dark are past the bottom.
    fn reach(&self, drop: &Drop, q: f32, d: &RainDims) -> f32 {
        let cell = self.sheet.planes[drop.plane].0;
        (q * (self.h / cell + drop.trail.max(d.wake) as f32 + 1.0)).floor() * cell
    }

    /// Its signs at `p`, `t` ms into it.
    pub fn signs(&self, dc: &Dc, p: f32, t: f32) -> Result<()> {
        let (d, n, across) = (self.d, self.sheet.signs, self.sheet.across);
        let lines = n.div_ceil(across) as f32;
        let mut all = self.sprites.borrow_mut();
        let sprites = &mut *all;
        sprites.at.clear();
        sprites.of.clear();
        sprites.ink.clear();
        for drop in &self.drops {
            let Some(q) = drop.at(p) else { continue };
            let (cell, top) = self.sheet.planes[drop.plane];
            let (head, light) = ((self.reach(drop, q, &d) / cell) as usize, d.planes[drop.plane].light);
            let (x, plain) = (drop.col as f32 * cell, if drop.seed % d.second_ink == 0 { self.inks.1 } else { self.inks.0 });
            let of = |g: usize, y: f32, size: f32| {
                let (x, y) = spot(g, across, y, size);
                D2D_RECT_U { left: x as u32, top: y as u32, right: (x + size) as u32, bottom: (y + size) as u32 }
            };
            for (j, row) in (0..drop.trail).filter_map(|j| Some((j, head.checked_sub(j + 1)?))) {
                let y = row as f32 * cell;
                if y >= self.h {
                    continue;
                }
                let g = sign(drop.seed, row, t, n, &d);
                let (mut white, glow) = heat(j, drop.trail, &d);
                if scatter(row, drop.seed) % d.flare == (t / d.turn) as usize % d.flare {
                    white = 1.0;
                }
                let ink = self.colours.as_ref().map_or(plain, |(across, c)| {
                    let mid = self.sheet.planes[d.writes].0;
                    c.get((y / mid) as usize * across + ((x + cell / 2.0) / mid).min(*across as f32 - 1.0) as usize).copied().unwrap_or(plain)
                });
                if j == 0 {
                    sprites.put(rect(x - cell / 2.0, y - cell / 2.0, 2.0 * cell, 2.0 * cell), of(g, top + cell * lines, 2.0 * cell), (mix(ink, self.glare, 0.5), light));
                }
                sprites.put(rect(x, y, cell, cell), of(g, top, cell), (mix(ink, self.glare, white), light * glow.max(white * light)));
            }
        }
        if sprites.at.is_empty() {
            return Ok(());
        }
        unsafe {
            self.batch.Clear();
            let long = |n: usize| n as u32;
            self.batch.AddSprites(long(sprites.at.len()), sprites.at.as_ptr(), Some(sprites.of.as_ptr()), Some(sprites.ink.as_ptr()), None, long(size_of::<D2D_RECT_F>()), long(size_of::<D2D_RECT_U>()), long(size_of::<D2D1_COLOR_F>()), 0)?;
            let was = dc.GetAntialiasMode();
            dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            dc.DrawSpriteBatch(&self.batch, 0, long(sprites.at.len()), &self.sheet.bmp, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_SPRITE_OPTIONS_CLAMP_TO_SOURCE_RECTANGLE);
            dc.SetAntialiasMode(was);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dims() -> RainDims {
        theme::Setup::default().look(None).rain()
    }

    #[test]
    fn every_column_is_written_before_the_rain_ends() {
        let d = dims();
        let drops = plan(&[200, 120, 60], &d, &mut Dice::seeded(7));
        for col in 0..120 {
            assert_eq!(drops.iter().filter(|r| r.writes && r.col == col).count(), 1, "column {col}");
        }
        assert!(drops.iter().all(|r| r.start >= 0.0 && r.start + r.fall <= 1.0001));
        assert!(drops.iter().all(|r| r.at(1.0001).is_none()), "nothing falls past the end");
        assert!(drops.iter().filter(|r| r.writes).all(|r| r.start + r.fall < 0.9), "the last drops fall on the whole picture");
    }

    #[test]
    fn it_starts_thin_pours_then_thins_out() {
        let drops = plan(&[200, 120, 60], &dims(), &mut Dice::seeded(7));
        let falling = |p: f32| drops.iter().filter(|r| r.plane == 1 && r.at(p).is_some()).count();
        let (first, pour, last) = (falling(0.08), falling(0.45), falling(0.94));
        assert!((1..=pour / 4).contains(&first) && pour > 60 && (1..=pour / 4).contains(&last), "{first} {pour} {last}");
        let falls = drops.iter().filter(|r| r.writes).map(|r| r.fall);
        assert!(falls.clone().fold(0.0, f32::max) > 2.0 * falls.fold(1.0, f32::min), "the columns fall at one speed");
    }

    #[test]
    fn signs_turn_at_their_own_pace_and_some_never_do() {
        let d = dims();
        let turns = |row: usize| (0..40).map(|i| sign(3, row, i as f32 * 50.0, 24, &d)).collect::<Vec<_>>().windows(2).filter(|w| w[0] != w[1]).count();
        let all: Vec<usize> = (0..60).map(turns).collect();
        assert!(all.contains(&0) && all.iter().any(|&n| n > 20));
        assert!(all.iter().collect::<std::collections::BTreeSet<_>>().len() > 4);
    }

    #[test]
    fn the_signs_go_on_more_rows_when_one_is_too_wide() {
        assert_eq!((fitting(70, 100.0, 16384), fitting(70, 240.0, 16384)), (70, 68));
        let (across, size) = (fitting(70, 240.0, 16384), 240.0);
        let all: Vec<_> = (0..70).map(|g| spot(g, across, 10.0, size)).collect();
        assert!(all.iter().all(|&(x, _)| x + size <= 16384.0));
        assert_eq!((all[0], all[67], all[68]), ((0.0, 10.0), (67.0 * size, 10.0), (0.0, 10.0 + size)));
    }

    #[test]
    fn it_starts_on_a_tall_screen() {
        let gpu = Gpu::new(None, crate::bar::pal::red(), crate::bar::shape().cut).unwrap();
        for (w, h) in [(1440.0, 2560.0), (2160.0, 3840.0)] {
            assert!(Rain::code(&gpu, w, h, None, &mut Dice::seeded(7)).is_ok(), "{h}");
        }
    }

    #[test]
    fn a_trail_cools_from_its_head() {
        let d = dims();
        let all: Vec<_> = (0..20).map(|j| heat(j, 20, &d)).collect();
        assert_eq!(all[0], (1.0, 1.0));
        assert!(all.windows(2).all(|w| w[1].1 < w[0].1 && w[1].0 <= w[0].0));
    }
}
