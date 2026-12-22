//! Glass: each screen's wallpaper blurred once at half size, a quarter under a strong blur, when a picture comes, which a panel with glass lays under
//! itself where it stands on that screen, tinted with its surface only as much as its text needs to read. The
//! copies go when no element uses glass. The mean colours of each picture stay, for the ink of what is drawn on it.
use crate::{bar::{kept, solid}, skin::Skin};
use arasaka_ui::{D2D_RECT_F, Dc, Gpu, ID2D1Bitmap1, ID2D1Brush, bounds, rect, rgba};
use std::{
    cell::{Cell, RefCell},
    hash::{Hash, Hasher},
};
use windows::{
    Win32::{
        Foundation::RECT,
        Graphics::Direct2D::{
            Common::D2D1_COMPOSITE_MODE_SOURCE_OVER, D2D1_BITMAP_BRUSH_PROPERTIES1, D2D1_EXTEND_MODE_CLAMP, D2D1_INTERPOLATION_MODE_LINEAR, D2D1InvertMatrix, ID2D1BitmapBrush1,
        },
    },
    core::{Interface, Result},
};
use windows_numerics::Matrix3x2;
use winrust_common::theme::{self, Cut, Element};

/// The elements that lay glass under themselves.
const GLASSY: [Element; 13] = [
    Element::Clock, Element::Gauges, Element::Rail, Element::Player, Element::Actions, Element::Dock, Element::StatusBar,
    Element::SecondBar, Element::Start, Element::Flyouts, Element::Menus, Element::Toasts, Element::Osd,
];

/// One screen's blurred wallpaper.
struct Glass {
    screen: RECT,
    /// How many times smaller than the screen the copy is.
    down: f32,
    brush: ID2D1BitmapBrush1,
    /// The least tint found for each place asked, by the place and the colours.
    tints: RefCell<Vec<(u64, f32)>>,
}

const BLOCKS: (usize, usize) = (32, 18);

/// A block of the wallpaper (COLORREF): its mean, brightest and darkest colours.
type Block = [u32; 3];

thread_local! {
    static GLASS: RefCell<Vec<Glass>> = const { RefCell::new(Vec::new()) };
    /// Each screen's wallpaper as its blocks, and a count of the pictures seen.
    static WALLS: RefCell<Vec<(RECT, Vec<Block>)>> = const { RefCell::new(Vec::new()) };
    static WALL_GEN: Cell<u64> = const { Cell::new(0) };
    /// Where the desktop widgets' surface stands: the top left of the screen they are on.
    static DESK_AT: Cell<(f32, f32)> = const { Cell::new((0.0, 0.0)) };
    /// The blur the copies were made with.
    static BLURRED: Cell<f32> = const { Cell::new(0.0) };
    /// The screens a fullscreen app takes: what stands on them shows that app behind, not the wallpaper.
    static COVERED: RefCell<Vec<RECT>> = const { RefCell::new(Vec::new()) };
}

/// The screens a fullscreen app takes now; true when that changed, and what is inked against them is made again.
pub fn cover(screens: &[RECT]) -> bool {
    let changed = COVERED.with_borrow_mut(|c| c.as_slice() != screens && {
        *c = screens.to_vec();
        true
    });
    if changed {
        WALL_GEN.set(WALL_GEN.get() + 1);
    }
    changed
}

/// `skin` with no glass where an app takes `screen`: its plate as opaque as the family has it without glass.
pub fn bare_on(skin: Skin, screen: RECT) -> Skin {
    if COVERED.with_borrow(|c| c.contains(&screen)) { Skin { look: theme::Look { glass: None, ..skin.look }, ..skin } } else { skin }
}

/// The wallpaper of `s` shows at (`x`, `y`): the point is on it and no fullscreen app hides it.
fn shows(s: RECT, x: f32, y: f32) -> bool {
    x >= s.left as f32 && x < s.right as f32 && y >= s.top as f32 && y < s.bottom as f32 && COVERED.with_borrow(|c| !c.contains(&s))
}

/// Some element shows the wallpaper through glass.
pub fn used() -> bool {
    GLASSY.iter().any(|&e| theme::of(e).glass.is_some())
}

/// Some screen's wallpaper is blurred, as much as the glass asks now.
pub fn made() -> bool {
    GLASS.with_borrow(|g| !g.is_empty()) && BLURRED.get() == blur()
}

/// The blur radius: the glass step's, frosted by the strongest glass in use.
fn blur() -> f32 {
    let strength = GLASSY.iter().filter_map(|&e| theme::of(e).glass).max().unwrap_or(theme::GLASS_STRENGTH);
    theme::GLASS_BLUR * theme::frost(strength)
}

pub fn drop_all() {
    GLASS.with_borrow_mut(Vec::clear);
}

/// The desktop widgets stand on `screen` now.
pub fn desk_on(screen: RECT) {
    DESK_AT.set((screen.left as f32, screen.top as f32));
}

/// Blurs each screen's new wallpaper, its cut, once; none when no element uses glass.
/// `cuts`: each with its picture already on the GPU.
pub fn set<'a>(gpu: &Gpu, cuts: impl Iterator<Item = (RECT, &'a crate::wall::Cut, &'a ID2D1Bitmap1)>) -> Result<()> {
    drop_all();
    let cuts: Vec<_> = cuts.collect();
    WALLS.set(cuts.iter().map(|(screen, c, _)| (*screen, blocks(&c.pixels, c.w as usize, c.h as usize))).collect());
    WALL_GEN.set(WALL_GEN.get() + 1);
    if !used() {
        return Ok(());
    }
    let mut all = Vec::new();
    let radius = blur();
    let down: u32 = if radius >= theme::QUARTER_BLUR { 4 } else { 2 };
    let sigma = radius * 2.0 / down as f32;
    for (screen, c, src) in cuts {
        let (gw, gh) = (((screen.right - screen.left) as u32 / down).max(1), ((screen.bottom - screen.top) as u32 / down).max(1));
        // the edges carried on past the screen: a blur fades the copy out near them otherwise, where the dock and the
        // bars stand, and the sharp wallpaper shows through all the more as it grows
        let m = theme::BLUR_REACH * sigma;
        let props = D2D1_BITMAP_BRUSH_PROPERTIES1 { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR };
        let edges = unsafe { gpu.dc.CreateBitmapBrush(src, Some(&props), None)? };
        unsafe { edges.SetTransform(&Matrix3x2::scale(gw as f32 / c.w as f32, gh as f32 / c.h as f32)) };
        let blur = gpu.glow(sigma, |dc| unsafe {
            dc.FillRectangle(&rect(-m, -m, gw as f32 + 2.0 * m, gh as f32 + 2.0 * m), &edges);
            Ok(())
        })?;
        let pic = gpu.offscreen(gw, gh, |dc| unsafe {
            dc.DrawImage(&blur, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            Ok(())
        })?;
        let brush = unsafe { gpu.dc.CreateBitmapBrush(&pic, Some(&props), None)? };
        all.push(Glass { screen, down: down as f32, brush, tints: RefCell::default() });
    }
    GLASS.set(all);
    BLURRED.set(radius);
    Ok(())
}

/// The mean, brightest and darkest colours (COLORREF) of each of `BLOCKS` over BGRA `px`, a pixel in four each way
/// sampled.
fn blocks(px: &[u8], w: usize, h: usize) -> Vec<Block> {
    let (cols, rows) = BLOCKS;
    let mut out = Vec::with_capacity(cols * rows);
    for by in 0..rows {
        for bx in 0..cols {
            let (mut sum, mut n) = ([0u64; 3], 0u64);
            let (mut hi, mut lo) = ((0, 0), (u32::MAX, 0));
            for y in (by * h / rows..((by + 1) * h / rows).min(h)).step_by(4) {
                for x in (bx * w / cols..((bx + 1) * w / cols).min(w)).step_by(4) {
                    let i = (y * w + x) * 4;
                    for (s, k) in sum.iter_mut().zip([2, 1, 0]) {
                        *s += px[i + k] as u64;
                    }
                    let (b, g, r) = (px[i], px[i + 1], px[i + 2]);
                    let (l, c) = (r as u32 + g as u32 + b as u32, u32::from_le_bytes([r, g, b, 0]));
                    if l >= hi.0 {
                        hi = (l, c);
                    }
                    if l < lo.0 {
                        lo = (l, c);
                    }
                    n += 1;
                }
            }
            let m = |k: usize| sum[k].checked_div(n).unwrap_or(0) as u8;
            out.push([u32::from_le_bytes([m(0), m(1), m(2), 0]), hi.1, if n == 0 { 0 } else { lo.1 }]);
        }
    }
    out
}

/// The least share of `surface` over each of the blocks `under` that keeps `text` and the accent `ink` of the heads at
/// 4.5:1, and `dim` at 3:1, on all of them, in 5 % steps: their mean hides a bright stripe under the label. The pane
/// also keeps close to its surface: a darker picture under a `light` pane only greys it, a lighter one washes a dark one.
fn least_tint(under: &[u32], text: u32, dim: u32, ink: u32, surface: u32, light: bool) -> f32 {
    let lum = |c: u32| theme::contrast(c, 0);
    (0..=20).map(|i| i as f32 * 0.05).find(|&a| {
        under.iter().all(|&b| {
            let c = winrust_common::style::mix(b, surface, a);
            [text, ink].iter().all(|&t| theme::contrast(t, c) >= theme::LEGIBLE.0) && theme::contrast(dim, c) >= theme::LEGIBLE.1 && (light == (lum(c) > lum(surface)) || theme::contrast(surface, c) <= if light { theme::PANE_DRIFT.0 } else { theme::PANE_DRIFT.1 })
        })
    }).unwrap_or(1.0)
}

/// The tint to lay over the glass so that a plate of opacity `plate` on top reaches `least` together.
fn tint_under(least: f32, plate: f32) -> f32 {
    if plate >= 1.0 { 0.0 } else { (1.0 - (1.0 - least) / (1.0 - plate)).max(0.0) }
}

/// The blurred wallpaper under `r` and the tint to lay over it, for a surface standing at `at` on the screens whose
/// drawing `inside` moves to its own coordinates; `None` when `skin` has no glass or no copy is made.
pub fn brushes(gpu: &Gpu, skin: &Skin, r: D2D_RECT_F, inside: &Matrix3x2, at: (f32, f32)) -> Result<Option<(ID2D1Brush, ID2D1Brush)>> {
    if skin.look.glass.is_none() {
        return Ok(None);
    }
    let on = bounds(r, inside);
    let (cx, cy) = ((on.left + on.right) / 2.0 + at.0, (on.top + on.bottom) / 2.0 + at.1);
    GLASS.with_borrow(|all| {
        let Some(g) = all.iter().find(|g| shows(g.screen, cx, cy)) else { return Ok(None) };
        let (sx, sy) = (g.screen.left as f32, g.screen.top as f32);
        let local = D2D_RECT_F { left: on.left + at.0 - sx, top: on.top + at.1 - sy, right: on.right + at.0 - sx, bottom: on.bottom + at.1 - sy };
        let (roles, mut h) = (skin.look.roles, std::hash::DefaultHasher::new());
        (local.left.to_bits(), local.top.to_bits(), local.right.to_bits(), local.bottom.to_bits(), roles.text, roles.dim, skin.look.ink, roles.surface, skin.look.family, skin.look.glass).hash(&mut h);
        let least = kept(&g.tints, 32, h.finish(), || {
            let p = skin.look.plate(skin.bar_alpha());
            let blocks = means(under(on.left + at.0, on.top + at.1, on.right + at.0, on.bottom + at.1));
            // the plate shades from top to bottom: the text reads on both ends
            let least = [p.top.0, p.bottom.0].map(|c| least_tint(&blocks, roles.text, roles.dim, skin.look.ink, c, skin.look.light)).into_iter().fold(0.0, f32::max);
            Ok(tint_under(least, p.top.1.min(p.bottom.1)))
        })?;
        // the copy is smaller than the screen; the brush is shared, so each lay sets where it stands
        let mut back = *inside;
        unsafe {
            let _ = D2D1InvertMatrix(&mut back);
            g.brush.SetTransform(&(Matrix3x2::scale(g.down, g.down) * Matrix3x2::translation(sx - at.0, sy - at.1) * back));
        }
        // the plate's own fill, as see-through as the glass step, goes on top: the tint adds what the text needs, and
        // the strength's milk over that
        let milk = skin.look.glass.map_or(0.0, theme::milk);
        Ok(Some((g.brush.cast()?, solid(gpu, rgba(skin.surface(), 1.0 - (1.0 - least) * (1.0 - milk)))?)))
    })
}

/// The first screen's blurred copy as raw BGRA, at its own size, for `--snapshot`; `None` without glass.
pub fn copy(gpu: &Gpu) -> Result<Option<(u32, u32, Vec<u8>)>> {
    GLASS.with_borrow(|all| {
        let Some(g) = all.first() else { return Ok(None) };
        let size = unsafe { g.brush.GetBitmap()?.GetPixelSize() };
        let (w, h) = (size.width, size.height);
        unsafe { g.brush.SetTransform(&Matrix3x2::identity()) };
        let pixels = gpu.snapshot(w, h, |dc| unsafe {
            dc.FillRectangle(&rect(0.0, 0.0, w as f32, h as f32), &g.brush);
            Ok(())
        })?;
        Ok(Some((w, h, pixels)))
    })
}

/// The wallpaper blocks from (`x0`, `y0`) to (`x1`, `y1`) on the screens; none before a picture.
fn under(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Block> {
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    WALLS.with_borrow(|all| {
        let Some((s, blocks)) = all.iter().find(|(s, _)| shows(*s, cx, cy)) else { return Vec::new() };
        let (cols, rows) = BLOCKS;
        let span = |a: f32, b: f32, lo: i32, hi: i32, n: usize| {
            let k = n as f32 / (hi - lo) as f32;
            (((a - lo as f32) * k).floor().max(0.0) as usize, (((b - lo as f32) * k).ceil().max(0.0) as usize).min(n))
        };
        let ((c0, c1), (r0, r1)) = (span(x0, x1, s.left, s.right, cols), span(y0, y1, s.top, s.bottom, rows));
        (r0..r1).flat_map(|y| (c0..c1).map(move |x| y * cols + x)).filter_map(|i| blocks.get(i).copied()).collect()
    })
}

fn means(blocks: Vec<Block>) -> Vec<u32> {
    blocks.into_iter().map(|b| b[0]).collect()
}

/// Changes with each new picture: what is inked against the wallpaper is made again.
pub fn wall_key() -> u64 {
    WALL_GEN.get()
}

/// `look`, or its inverse when that reads better on the wallpaper under `r`, a box on a surface standing at `at`: the
/// mean contrast of its text over the blocks there decides.
pub fn on_wall(look: theme::Look, r: D2D_RECT_F, at: (f32, f32)) -> theme::Look {
    let blocks = means(under(r.left + at.0, r.top + at.1, r.right + at.0, r.bottom + at.1));
    let reads = |c: u32| blocks.iter().map(|&b| theme::contrast(c, b)).sum::<f32>();
    let l = if reads(look.roles.bg) > reads(look.roles.text) { look.inverted() } else { look };
    dim_on(l, &blocks)
}

/// The nearest shade of `c`, toward `look`'s text, that holds `need` on every one of `blocks`, not only on their mean:
/// a grey stripe would hide it.
fn hold(look: &theme::Look, c: u32, blocks: &[u32], need: f32) -> u32 {
    theme::shade(c, theme::light_on(look.roles.text, look.roles.bg), |c| worst(c, blocks) >= need).unwrap_or(look.roles.text)
}

fn worst(c: u32, blocks: &[u32]) -> f32 {
    blocks.iter().map(|&b| theme::contrast(c, b)).fold(f32::MAX, f32::min)
}

/// What an accent word holds on a card: legible, or as well as the text where the text itself falls short, so
/// Netrunner's cyan stays cyan on a light wallpaper.
fn accent_need(look: &theme::Look, blocks: &[u32]) -> f32 {
    theme::LEGIBLE.0.min(worst(look.roles.text, blocks))
}

/// `look` with its dim text at 3:1 on every one of `blocks`.
fn dim_on(look: theme::Look, blocks: &[u32]) -> theme::Look {
    let roles = theme::Roles { dim: hold(&look, look.roles.dim, blocks, theme::LEGIBLE.1), ..look.roles };
    theme::Look { roles, ..look }
}

/// The wallpaper blocks under a card of colour and opacity `plate` in `r`, a box on a surface standing at `at`: the
/// brightest and darkest of each block count, a small sign behind a label shows through as it is.
fn plate_blocks(r: D2D_RECT_F, at: (f32, f32), (fill, plate): (u32, f32)) -> Vec<u32> {
    under(r.left + at.0, r.top + at.1, r.right + at.0, r.bottom + at.1).into_iter().flatten().map(|b| winrust_common::style::mix(b, fill, plate)).collect()
}

/// `look` for text on a card of colour and opacity `plate` over the wallpaper under `r`, a box on a surface standing
/// at `at`.
pub fn on_plate(look: theme::Look, r: D2D_RECT_F, at: (f32, f32), plate: (u32, f32)) -> theme::Look {
    dim_on(look, &plate_blocks(r, at, plate))
}

/// `on_plate` on the desktop widgets' surface, its accent words held too: a card without glass has no tint that
/// makes room for them.
pub fn on_card(look: theme::Look, r: D2D_RECT_F, plate: (u32, f32)) -> theme::Look {
    let blocks = plate_blocks(r, DESK_AT.get(), plate);
    let need = accent_need(&look, &blocks);
    let roles = theme::Roles { accent2: hold(&look, look.roles.accent2, &blocks, need), ..look.roles };
    let look = theme::Look { roles, ink: hold(&look, look.ink, &blocks, need), ..look };
    dim_on(look, &blocks)
}

/// `on_wall` on the desktop widgets' surface.
pub fn on_desk(look: theme::Look, r: D2D_RECT_F) -> theme::Look {
    on_wall(look, r, DESK_AT.get())
}

/// Lays the glass under `r` in the family's `cut` shape on a surface standing at `at`; false when there is none.
pub fn lay(gpu: &Gpu, dc: &Dc, skin: &Skin, r: D2D_RECT_F, cut: Cut, scale: f32, at: (f32, f32)) -> Result<bool> {
    let Some((wall, tint)) = brushes(gpu, skin, r, &Matrix3x2::identity(), at)? else { return Ok(false) };
    skin.shape(gpu, dc, r, cut, scale, &wall, &wall)?;
    skin.shape(gpu, dc, r, cut, scale, &tint, &tint)?;
    Ok(true)
}

/// `lay` on the desktop widgets' surface.
pub fn desk(gpu: &Gpu, dc: &Dc, skin: &Skin, r: D2D_RECT_F, cut: Cut, scale: f32) -> Result<bool> {
    lay(gpu, dc, skin, r, cut, scale, DESK_AT.get())
}

/// Lays the glass under `r` in the dock plate's outline on a surface standing at `at`; false when there is none.
pub fn plate(gpu: &Gpu, dc: &Dc, skin: &Skin, r: D2D_RECT_F, scale: f32, at: (f32, f32)) -> Result<bool> {
    let Some((wall, tint)) = brushes(gpu, skin, r, &Matrix3x2::identity(), at)? else { return Ok(false) };
    skin.outline(gpu, dc, r, scale, &wall, &wall)?;
    skin.outline(gpu, dc, r, scale, &tint, &tint)?;
    Ok(true)
}

/// `plate` on the desktop widgets' surface.
pub fn desk_plate(gpu: &Gpu, dc: &Dc, skin: &Skin, r: D2D_RECT_F, scale: f32) -> Result<bool> {
    plate(gpu, dc, skin, r, scale, DESK_AT.get())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_tints_only_as_much_as_text_needs() {
        let (text, dim, surface) = (0x00F0F0F0, 0x00A0A0A0, 0x00101010);
        assert_eq!(least_tint(&[0x00000000], text, dim, dim, surface, false), 0.0);
        assert_eq!(least_tint(&[], text, dim, dim, surface, false), 0.0, "no picture yet");
        let bright = least_tint(&[0x00FFFFFF, 0x00000000], text, dim, dim, surface, false);
        let washed = |c: f32| theme::contrast(surface, winrust_common::style::mix(0x00FFFFFF, surface, c));
        assert!(washed(bright) <= theme::PANE_DRIFT.1, "a white picture washes a dark pane no further");
        assert!(bright > 0.3, "{bright}");
        for under in [0x00FFFFFF, 0x00000000] {
            let c = winrust_common::style::mix(under, surface, bright);
            assert!(theme::contrast(text, c) >= 4.5 && theme::contrast(dim, c) >= 3.0, "every block reads, the brightest too");
        }

        assert_eq!(tint_under(0.3, theme::GLASS), 0.0, "the plate alone reads");
        let t = tint_under(0.8, theme::GLASS);
        assert!((1.0 - (1.0 - t) * (1.0 - theme::GLASS) - 0.8).abs() < 1e-5, "{t}");
        let px: Vec<u8> = (0..64 * 36).flat_map(|i| if i % 64 < 32 { [0, 0, 255, 255] } else { [255, 0, 0, 255] }).collect();
        let b = blocks(&px, 64, 36);
        assert_eq!((b.len(), b[0], b[31]), (32 * 18, [0x000000FF; 3], [0x00FF0000; 3]));
        let px: Vec<u8> = (0..256 * 144).flat_map(|i| if i == 0 { [255, 255, 255, 255] } else { [0, 0, 0, 255] }).collect();
        assert_eq!(blocks(&px, 256, 144)[0], [0x003F3F3F, 0x00FFFFFF, 0], "a bright sign stays bright");
    }

    #[test]
    fn text_on_the_wallpaper_takes_the_ink_that_reads_there() {
        let screen = RECT { left: 0, top: 0, right: 3200, bottom: 1800 };
        let light = theme::Setup::parse("palette=trauma").look(None);
        assert_eq!(on_wall(light, rect(0.0, 0.0, 100.0, 100.0), (0.0, 0.0)), light, "no picture yet");
        WALLS.set(vec![(screen, vec![[0x00101010; 3]; BLOCKS.0 * BLOCKS.1])]);
        let inked = on_wall(light, rect(0.0, 0.0, 100.0, 100.0), (0.0, 0.0));
        assert_eq!((inked.roles.text, inked.roles.bg), (light.roles.bg, light.roles.text), "a light palette on a dark picture");
        assert!(theme::contrast(inked.roles.dim, inked.roles.bg) >= 4.5);
        let dark = theme::Setup::default().look(None);
        assert_eq!(on_wall(dark, rect(0.0, 0.0, 100.0, 100.0), (0.0, 0.0)), dark);
    }

    #[test]
    fn an_accent_keeps_its_hue_where_the_text_falls_short() {
        let look = theme::Setup::parse("family=netrunner").look(None);
        let grey = [0x00A0A0A0];
        let text = theme::contrast(look.roles.text, grey[0]);
        assert!(text < theme::LEGIBLE.0, "{text}");
        let held = hold(&look, look.roles.accent2, &grey, accent_need(&look, &grey));
        assert_ne!(held, look.roles.text, "not turned into the text");
        assert!(theme::contrast(held, grey[0]) >= text);
    }

    #[test]
    fn a_fullscreen_app_hides_the_wallpaper_from_what_stands_on_its_screen() {
        let (one, two) = (RECT { right: 1920, bottom: 1080, ..Default::default() }, RECT { left: 1920, right: 3840, bottom: 1080, ..Default::default() });
        WALLS.with_borrow_mut(|w| *w = vec![(one, vec![[0x00FFFFFF; 3]; BLOCKS.0 * BLOCKS.1]), (two, vec![[0; 3]; BLOCKS.0 * BLOCKS.1])]);
        let wall = |x: f32| under(x, 1000.0, x + 100.0, 1060.0).len();
        assert!(wall(100.0) > 0 && wall(2000.0) > 0, "the desktop: the wallpaper under the dock");
        assert!(cover(&[one]), "a game takes the first screen");
        assert_eq!((wall(100.0), wall(2000.0) > 0), (0, true), "no wallpaper behind the game, the other screen keeps it");
        assert!(!cover(&[one]), "the same game: nothing to make again");
        let plain = Skin::of(Element::Dock);
        let dock = Skin { look: theme::Look { glass: Some(theme::GLASS_STRENGTH), ..plain.look }, ..plain };
        assert_eq!(bare_on(dock, one).bar_alpha(), dock.look.get(theme::Tok::Plate), "the bars over the game: the plate without glass");
        assert_eq!(bare_on(dock, two).bar_alpha(), dock.look.get(theme::Tok::Glass), "the other screen keeps its glass");
        assert!(cover(&[]));
        assert!(wall(100.0) > 0, "the game left: the wallpaper again");
    }

    #[test]
    fn a_turned_drawing_is_bounded_where_it_lands() {
        let left_dock = Matrix3x2 { M11: 0.0, M12: 1.0, M21: -1.0, M22: 0.0, M31: 80.0, M32: 0.0 };
        let b = bounds(rect(0.0, 0.0, 600.0, 80.0), &left_dock);
        assert_eq!((b.left, b.top, b.right, b.bottom), (0.0, 0.0, 80.0, 600.0));
        let b = bounds(rect(10.0, 20.0, 30.0, 40.0), &Matrix3x2::identity());
        assert_eq!((b.left, b.top, b.right, b.bottom), (10.0, 20.0, 40.0, 60.0));
    }
}
