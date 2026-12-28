//! rust-settings: the window's glass. The picture behind everything (computed once per size and style, then only copied),
//! the translucent cards on it, sliders, and fading things back into that picture.

use super::*;
use windows_sys::Win32::Graphics::GdiPlus::*;
use winrust_common::{look, style::{self, Style}, theme::{self, Cut, Shape}};

mod back;
pub(super) use back::{aurora_enabled, backdrop, dib, fade, follows, reload_aurora, set_aurora_enabled, use_aurora};

pub(super) fn argb(color: u32, a: f32) -> u32 {
    ((a.clamp(0.0, 1.0) * 255.0) as u32) << 24 | (color & 255) << 16 | (color & 0xFF00) | (color >> 16 & 255)
}

/// Runs `f` on an anti-aliased GDI+ canvas for `dc`, always releasing it afterwards. When `dc` draws into a `dib`, GDI+
/// writes its pixels directly: through the DC every translucent shape is read back and copied, ten times slower.
pub(super) unsafe fn with_canvas(dc: HDC, f: impl FnOnce(*mut GpGraphics)) {
    const RGB32: i32 = 0x0002_2009; // PixelFormat32bppRGB
    unsafe {
        let (mut g, mut img) = (null_mut(), null_mut());
        let mut d: DIBSECTION = std::mem::zeroed();
        let n = GetObjectW(GetCurrentObject(dc, OBJ_BITMAP as u32), size_of::<DIBSECTION>() as i32, &mut d as *mut _ as _);
        if n == size_of::<DIBSECTION>() as i32 && !d.dsBm.bmBits.is_null() && d.dsBm.bmBitsPixel == 32 && d.dsBmih.biHeight < 0 {
            GdiFlush();
            if GdipCreateBitmapFromScan0(d.dsBm.bmWidth, d.dsBm.bmHeight, d.dsBm.bmWidthBytes, RGB32, d.dsBm.bmBits as _, &mut img) == Ok && GdipGetImageGraphicsContext(img as _, &mut g) == Ok {
                let mut c: RECT = std::mem::zeroed();
                GetClipBox(dc, &mut c); // the window clips by rectangles only
                GdipSetClipRectI(g, c.left, c.top, c.right - c.left, c.bottom - c.top, CombineModeReplace);
            }
        } else {
            GdipCreateFromHDC(dc, &mut g);
        }
        if !g.is_null() {
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
            f(g);
            GdipDeleteGraphics(g);
        }
        if !img.is_null() {
            GdipDisposeImage(img as _);
        }
    }
}

/// The corner (device px) of a box `h` tall asked for corners `d` across: never more than the apps' family gives a control.
pub(super) fn corner(d: i32, h: i32) -> i32 {
    look::corner(Cut::Control, h).min(d / 2).max(0)
}

/// A box in the apps' family shape, its corners `k` px: cut top-left and bottom-right, round, or square.
unsafe fn boxed(x: f32, y: f32, w: f32, h: f32, k: f32) -> *mut GpPath {
    let shape = theme::tokens(look::family()).shape;
    let k = k.min(w / 2.0).min(h / 2.0);
    unsafe {
        let mut path = null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        if k <= 0.25 || shape == Shape::Square {
            GdipAddPathRectangle(path, x, y, w, h);
        } else if shape == Shape::Chamfer {
            let pts = [(x + k, y), (x + w, y), (x + w, y + h - k), (x + w - k, y + h), (x, y + h), (x, y + k)].map(|(x, y)| PointF { X: x, Y: y });
            GdipAddPathPolygon(path, pts.as_ptr(), pts.len() as i32);
        } else {
            let d = 2.0 * k;
            GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
            GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
            GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
            GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
            GdipClosePathFigure(path);
        }
        path
    }
}

/// Fills a box in the family's shape, its corners at most `d` across, with opacity `a`; skips empty rects and zero alpha.
pub(super) unsafe fn fill_rounded_on(g: *mut GpGraphics, r: RECT, color: u32, a: f32, d: i32) {
    if a <= 0.0 || r.right <= r.left || r.bottom <= r.top {
        return;
    }
    unsafe {
        let mut br = null_mut();
        if GdipCreateSolidFill(argb(color, a), &mut br) != Ok || br.is_null() {
            return;
        }
        let (x, y, w, h) = (r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
        if d <= 0 {
            GdipFillRectangle(g, br as *mut GpBrush, x, y, w, h);
        } else {
            let path = boxed(x, y, w, h, corner(d, r.bottom - r.top) as f32);
            GdipFillPath(g, br as *mut GpBrush, path);
            GdipDeletePath(path);
        }
        GdipDeleteBrush(br as *mut GpBrush);
    }
}

pub(super) unsafe fn outline(g: *mut GpGraphics, r: RECT, color: u32, a: f32, width: f32, d: i32) {
    unsafe {
        let mut pen = null_mut();
        if GdipCreatePen1(argb(color, a), width, UnitPixel, &mut pen) != Ok || pen.is_null() {
            return;
        }
        let half = width / 2.0;
        let k = corner(d, r.bottom - r.top) as f32;
        let path = boxed(r.left as f32 + half, r.top as f32 + half, (r.right - r.left) as f32 - width, (r.bottom - r.top) as f32 - width, k - half);
        GdipDrawPath(g, pen, path);
        GdipDeletePath(path);
        GdipDeletePen(pen);
    }
}

/// A card on the picture: the style's surface, over the aurora a film of it.
pub(super) unsafe fn card(g: *mut GpGraphics, r: RECT, t: &Theme, d: i32) {
    unsafe {
        fill_rounded_on(g, r, t.card, if t.glass { 0.72 } else { 1.0 }, d);
        outline(g, r, t.sep, 1.0, 1.0, d);
    }
}

/// A field, a button or a tile inside a card; `lit` 0..1 brightens it under the pointer.
pub(super) unsafe fn field(g: *mut GpGraphics, r: RECT, t: &Theme, d: i32, lit: f32) {
    unsafe {
        fill_rounded_on(g, r, t.fg, if t.light { 0.045 } else { 0.085 } + 0.06 * lit, d);
        outline(g, r, t.fg, 0.12 + 0.14 * lit, 1.0, d);
    }
}

/// The chosen thing (a page in the sidebar, a card under the pointer, a status that is fine), marked as the apps' family
/// marks a chosen row. Drawn through GDI: also inside `with_canvas`, whose canvas writes the same pixels.
pub(super) unsafe fn chosen(dc: HDC, r: RECT, t: &Theme, d: i32) {
    unsafe {
        GdiFlush();
        look::chosen(dc, r, t.card, corner(d, r.bottom - r.top), true);
        GdiFlush();
    }
}

/// A slider from `l` to `r` (device px) at height `cy`, filled to `v`; without a value only its track.
pub(super) unsafe fn slider(g: *mut GpGraphics, l: i32, r: i32, cy: i32, v: Option<f32>, t: &Theme, dpi: i32) {
    let p = |v: i32| v * dpi / 96;
    let h = p(steps(&[S2]));
    let bar = RECT { left: l, top: cy - h / 2, right: r, bottom: cy - h / 2 + h };
    unsafe {
        fill_rounded_on(g, bar, t.off, 1.0, h);
        let Some(v) = v else { return };
        let x = l + ((r - l) as f32 * v.clamp(0.0, 1.0)) as i32;
        fill_rounded_on(g, RECT { right: x, ..bar }, t.accent, 1.0, h);
        let knob = |rad: i32, color: u32| fill_rounded_on(g, RECT { left: x - rad, top: cy - rad, right: x + rad, bottom: cy + rad }, color, 1.0, rad * 2);
        knob(p(11), t.sep);
        knob(p(10), t.fg);
    }
}

/// A switch that ends at `right`; `at` 0 (off) .. 1 (on), None: disabled.
pub(super) unsafe fn switch(g: *mut GpGraphics, right: i32, cy: i32, at: Option<f32>, t: &Theme, dpi: i32) {
    let p = |v: i32| v * dpi / 96;
    let (w, h, gap) = (p(42), p(24), p(3));
    let r = RECT { left: right - w, top: cy - h / 2, right, bottom: cy - h / 2 + h };
    let (track, knob) = match at {
        Some(at) => (mix(t.off, t.accent, at), mix(t.fg, t.on_accent, at)),
        None => (mix(t.card, t.off, 0.5), t.off),
    };
    let x = r.left + gap + ((w - h) as f32 * at.unwrap_or(0.0)) as i32;
    unsafe {
        fill_rounded_on(g, r, track, 1.0, h);
        fill_rounded_on(g, RECT { left: x, top: r.top + gap, right: x + h - 2 * gap, bottom: r.bottom - gap }, knob, 1.0, h - 2 * gap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winrust_common::style::rgb;

    #[test]
    fn colours_keep_their_channels() {
        assert_eq!(argb(rgb(1, 2, 3), 1.0), 0xFF01_0203);
        assert_eq!(argb(rgb(1, 2, 3), 0.0), 0x0001_0203);
    }
}
