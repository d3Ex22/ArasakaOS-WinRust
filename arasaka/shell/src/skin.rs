//! The status bars, menus, OSD, toasts, panels and Start as their element's family draws them (`theme::of`): type,
//! shapes, frames, and the moves they open and close with. Brushes and shapes come from caches: a paint makes none.
use crate::{
    bar::{self, Boxed, kept, plate, solid},
    dock::Form,
    shards::Shards,
    slots::{self, Play, Prim},
};
use arasaka_ui::*;
use std::cell::RefCell;
use windows::{
    Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT,
    core::{Interface, Result},
};
use winrust_common::theme::{self, Cut, Element, Family, Shape, Slot, Tok, Tokens};

/// COLORREF (0x00BBGGRR) to the 0xRRGGBB `rgba` takes.
pub fn hex(c: u32) -> u32 {
    (c & 0xFF) << 16 | (c & 0xFF00) | (c >> 16 & 0xFF)
}

type PlateKey = (theme::Plate, Option<(u32, u32)>, [u32; 5]);

#[derive(Clone, Copy, Debug)]
pub struct Skin {
    pub e: Element,
    pub look: theme::Look,
}

thread_local! {
    /// Rounded boxes by size and radius, as `bar::plate` keeps its chamfers.
    static ROUNDS: RefCell<Vec<([u32; 3], Boxed)>> = const { RefCell::new(Vec::new()) };
    /// The dock plate's brushes by what they are made of and where.
    static PLATES: RefCell<Vec<(PlateKey, (ID2D1Brush, ID2D1Brush))>> = const { RefCell::new(Vec::new()) };
}

/// Lets go of what is kept on the graphics device.
pub fn forget() {
    ROUNDS.take();
    PLATES.take();
}

impl Skin {
    pub fn of(e: Element) -> Self {
        Self { e, look: theme::of(e) }
    }

    /// This skin with the ink that reads on the wallpaper under `r`, a box on a surface standing at `at`.
    pub fn on_wall(self, r: D2D_RECT_F, at: (f32, f32)) -> Self {
        Self { look: crate::glass::on_wall(self.look, r, at), ..self }
    }

    /// `on_wall` on the desktop widgets' surface.
    pub fn on_desk(self, r: D2D_RECT_F) -> Self {
        Self { look: crate::glass::on_desk(self.look, r), ..self }
    }

    /// This skin with dim text that reads on the `desk_frame` card in `r`; glass already tints for it.
    pub fn on_card(self, r: D2D_RECT_F) -> Self {
        if self.look.glass.is_some() {
            return self;
        }
        // the family's plate thins toward one end: the text holds where it lets the most wallpaper through
        let p = self.look.plate(self.look.get(Tok::Plate));
        let thin = if p.top.1 <= p.bottom.1 { p.top } else { p.bottom };
        Self { look: crate::glass::on_card(self.look, r, thin), ..self }
    }

    /// This skin with dim text that reads on a popup's plate in `r`, on a surface standing at `at`, wherever its
    /// thinnest part lets the wallpaper through.
    pub fn on_popup(self, r: D2D_RECT_F, at: (f32, f32)) -> Self {
        let p = self.look.plate(if self.look.glass.is_some() { self.popup_alpha() } else { self.look.get(Tok::Solid) });
        let thin = if p.top.1 <= p.bottom.1 { p.top } else { p.bottom };
        Self { look: crate::glass::on_plate(self.look, r, at, thin), ..self }
    }

    pub fn family(&self) -> Family {
        self.look.family
    }

    fn t(&self) -> &Tokens {
        &self.look.tokens
    }

    pub fn accent(&self) -> u32 {
        hex(self.look.roles.accent)
    }
    pub fn accent2(&self) -> u32 {
        hex(self.look.roles.accent2)
    }
    pub fn text(&self) -> u32 {
        hex(self.look.roles.text)
    }
    pub fn dim(&self) -> u32 {
        hex(self.look.roles.dim)
    }
    pub fn surface(&self) -> u32 {
        hex(self.look.roles.surface)
    }
    pub fn danger(&self) -> u32 {
        hex(self.look.roles.danger)
    }
    /// Small text in the accent colour, readable on the surface.
    pub fn ink(&self) -> u32 {
        hex(self.look.ink)
    }
    /// The accent mixed toward the surface: `t` 0 is the surface.
    pub fn tint(&self, t: f32) -> u32 {
        winrust_common::style::mix(self.surface(), self.accent(), t)
    }
    /// Fields and inset boxes.
    pub fn field(&self) -> u32 {
        winrust_common::style::mix(hex(self.look.roles.bg), self.text(), self.look.skin().field)
    }
    /// The colour of line art drawn as SVG: `#RRGGBB`.
    pub fn svg(c: u32) -> String {
        format!("#{c:06X}")
    }

    pub fn brush(&self, gpu: &Gpu, c: u32, a: f32) -> Result<ID2D1Brush> {
        solid(gpu, rgba(c, a))
    }

    /// The family's text sizes against Corpo's, which the callers give.
    fn size(&self, corpo: f32, body: bool) -> f32 {
        let s = &self.t().scale;
        corpo * if body { s.body.px / theme::def(Tok::TypeBody) } else { s.title.px / theme::def(Tok::TypeTitle) }
    }

    /// A label or a title: capitals in the family's head face, tracked as it tracks them.
    pub fn head(&self, gpu: &Gpu, s: &str, corpo: f32, scale: f32) -> Result<Text> {
        let (t, f) = (self.t(), self.t().head);
        let track = if corpo <= theme::def(Tok::TypeLabel) + 0.5 { t.scale.label.track } else { t.scale.title.track };
        let px = self.size(corpo, false) * scale;
        gpu.text(&s.to_uppercase(), f.family, px, DWRITE_FONT_WEIGHT(f.weight as i32), px * track)
    }

    /// A head that keeps within `room` px: set smaller, never cut.
    pub fn head_in(&self, gpu: &Gpu, s: &str, corpo: f32, scale: f32, room: f32) -> Result<Text> {
        self.head_min(gpu, s, corpo, scale, room, 0.0)
    }

    /// `head_in`, never set under `min` px at 100 %: past that it takes more than `room`.
    pub fn head_min(&self, gpu: &Gpu, s: &str, corpo: f32, scale: f32, room: f32, min: f32) -> Result<Text> {
        let t = self.head(gpu, s, corpo, scale)?;
        if t.w <= room { Ok(t) } else { self.head(gpu, s, corpo, scale * (room / t.w).max(min / self.size(corpo, false)).min(1.0)) }
    }

    pub fn body(&self, gpu: &Gpu, s: &str, corpo: f32, scale: f32) -> Result<Text> {
        let f = self.t().body;
        gpu.text(s, f.family, self.size(corpo, true) * scale, DWRITE_FONT_WEIGHT(f.weight as i32), 0.0)
    }

    /// Figures: the clock, levels, days; `heavy` takes the head face's weight.
    pub fn figures(&self, gpu: &Gpu, s: &str, corpo: f32, scale: f32, track: f32, heavy: bool) -> Result<Text> {
        let f = self.t().figures;
        let w = if heavy { self.t().head.weight.max(f.weight) } else { f.weight };
        let px = self.size(corpo, false) * scale;
        gpu.text(s, f.family, px, DWRITE_FONT_WEIGHT(w as i32), px * track)
    }

    /// The corner of a `cut` box `h` pixels tall.
    pub fn corner(&self, cut: Cut, h: f32, scale: f32) -> f32 {
        self.t().corner(cut, h / scale) * scale
    }

    /// A box in the family's shape: a 1-pixel `edge` with `fill` inside.
    pub fn shape(&self, gpu: &Gpu, dc: &Dc, r: D2D_RECT_F, cut: Cut, scale: f32, edge: &ID2D1Brush, fill: &ID2D1Brush) -> Result<()> {
        let k = self.corner(cut, r.bottom - r.top, scale);
        match self.t().shape {
            Shape::Chamfer => plate(gpu, dc, r, k, edge, fill),
            // the edge as a ring: a see-through fill must not show it through
            Shape::Square => unsafe {
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                for q in [rect(r.left, r.top, w, 1.0), rect(r.left, r.bottom - 1.0, w, 1.0), rect(r.left, r.top + 1.0, 1.0, h - 2.0), rect(r.right - 1.0, r.top + 1.0, 1.0, h - 2.0)] {
                    dc.FillRectangle(&q, edge);
                }
                dc.FillRectangle(&D2D_RECT_F { left: r.left + 1.0, top: r.top + 1.0, right: r.right - 1.0, bottom: r.bottom - 1.0 }, fill);
                Ok(())
            },
            Shape::Round => round(gpu, dc, r, k, edge, fill),
        }
    }

    /// The dock's plate opacity, the status bar's and the widgets' alike: the glass step, else a plate. The glass
    /// strength frosts the glass more, it does not thin the plate: a thinner one let the stripes through.
    pub fn bar_alpha(&self) -> f32 {
        if self.look.glass.is_some() { self.look.get(Tok::Glass) } else { self.look.get(Tok::Plate) }
    }

    /// A plate over the apps keeps its text readable: as see-through as the dock only on glass, which lays the blurred
    /// wallpaper under it.
    fn popup_alpha(&self) -> f32 {
        if self.look.glass.is_some() { self.bar_alpha() } else { self.look.get(Tok::Solid) }

    }

    /// The corner of a bar `h` pixels tall, the dock's and the status bar's alike: side by side they match.
    pub fn bar_corner(&self, h: f32, scale: f32) -> f32 {
        (self.t().bar * scale).min(h / 2.0)
    }

    /// The inside colour of a popup: the dock plate's surface, see-through on glass.
    pub fn fill(&self) -> D2D1_COLOR_F {
        rgba(self.surface(), self.popup_alpha())
    }

    /// The dock's plate brushes, the family's one reference: its fill running across `r` at opacity `o` (across the
    /// thickness of a `vertical` bar) and its edge. With no override every surface draws with these.
    pub fn plate_brushes(&self, gpu: &Gpu, r: D2D_RECT_F, vertical: bool, o: f32) -> Result<(ID2D1Brush, ID2D1Brush)> {
        // the plate the apps draw too: one source for the shell and the apps
        let p = self.look.plate(o);
        let accents = p.iridescent.then_some((self.look.roles.accent, self.look.roles.accent2));
        let key = (p, accents, [r.left, r.top, r.right, r.bottom, f32::from(u8::from(vertical))].map(f32::to_bits));
        PLATES.with(|all| kept(all, 32, key, || {
            let c = |(colour, a): (u32, f32)| rgba(hex(colour), a);
            let fill = if vertical { gpu.gradient(r.left, 0.0, r.right, 0.0, &[(0.0, c(p.top)), (1.0, c(p.bottom))])? } else { gpu.gradient(0.0, r.top, 0.0, r.bottom, &[(0.0, c(p.top)), (1.0, c(p.bottom))])? };
            let edge = if p.iridescent {
                let r2 = &self.look.roles;
                let a = p.edge.1;
                let [a2, light, b2] = theme::IRIDESCENT;
                let stops = [(0.0, c((r2.accent, a))), (a2, c((r2.accent2, a))), (light, c((theme::HOLO_LIGHT, a))), (b2, c((r2.accent2, a))), (1.0, c((r2.accent, a)))];
                if vertical { gpu.gradient(0.0, r.top, 0.0, r.bottom, &stops)? } else { gpu.gradient(r.left, 0.0, r.right, 0.0, &stops)? }
            } else {
                solid(gpu, c(p.edge))?
            };
            Ok((fill, edge))
        }))
    }

    /// The dock plate's outline in `r`: Corpo's chamfer, Netrunner's square, Neon's and Holo's rounded corners.
    pub fn outline(&self, gpu: &Gpu, dc: &Dc, r: D2D_RECT_F, scale: f32, edge: &ID2D1Brush, fill: &ID2D1Brush) -> Result<()> {
        let k = self.bar_corner(r.bottom - r.top, scale).min((r.right - r.left) / 2.0);
        match self.family() {
            Family::Corpo => plate(gpu, dc, r, k, edge, fill),
            Family::Netrunner => unsafe {
                dc.FillRectangle(&r, fill);
                Ok(())
            },
            Family::NeonStreet | Family::Holo => round(gpu, dc, r, k, edge, fill),
        }
    }

    /// The dock's plate in `r` at opacity `o`: its fill and edge, Corpo's accent on top, Netrunner's brackets on a
    /// baseline.
    fn plate(&self, gpu: &Gpu, dc: &Dc, r: D2D_RECT_F, scale: f32, o: f32) -> Result<()> {
        let (fill, edge) = self.plate_brushes(gpu, r, false, o)?;
        self.outline(gpu, dc, r, scale, &edge, &fill)?;
        self.marks(gpu, dc, r, scale, &edge)?;
        let (w, d) = (r.right - r.left, self.look.dock());
        match self.family() {
            Family::Netrunner => {
                // the dock's graduated baseline
                let (step, tall) = ((d.tick * scale).round().max(2.0), (d.tick_h * scale).round());
                let ticks = self.brush(gpu, self.accent(), d.tick_alpha)?;
                let mut x = r.left;
                while x < r.right {
                    unsafe { dc.FillRectangle(&rect(x, r.bottom - 1.0 - tall, 1.0, tall), &ticks) };
                    x += step;
                }
                unsafe { dc.FillRectangle(&rect(r.left, r.bottom - 1.0, w, 1.0), &edge) };
            }
            // the dock's unlit tube along the edge
            Family::NeonStreet => stroke_round(gpu, dc, r, self.bar_corner(r.bottom - r.top, scale).min(w / 2.0), &self.brush(gpu, self.accent2(), d.rest_alpha)?, d.tube_w * scale)?,
            _ => {}
        }
        Ok(())
    }

    /// What the dock's plate and the status bar's share over their outline: Corpo's accent on top, Netrunner's brackets.
    fn marks(&self, gpu: &Gpu, dc: &Dc, r: D2D_RECT_F, scale: f32, edge: &ID2D1Brush) -> Result<()> {
        match (self.family(), self.look.plate(1.0).mark) {
            (Family::Corpo, Some((from, len))) => unsafe {
                let w = r.right - r.left;
                dc.FillRectangle(&rect(r.left + w * from, r.top, w * len, 1.0), &self.brush(gpu, self.accent(), 1.0)?);
            },
            (Family::Netrunner, _) => brackets(dc, r, self.t().arm * scale, self.t().rule(scale).max(1.0), edge),
            _ => {}
        }
        Ok(())
    }

    /// A popup's frame with the glass under it, on a surface standing at `at` on the screens; solid where no glass
    /// could be laid. How opaque it is.
    pub fn glass_frame(&self, gpu: &Gpu, dc: &Dc, r: D2D_RECT_F, scale: f32, at: (f32, f32)) -> Result<f32> {
        let glass = crate::glass::plate(gpu, dc, self, r, scale, at)?;
        self.on_glass(gpu, dc, r, scale, glass.then(|| self.popup_alpha()), Tok::Solid)
    }

    /// A popup's frame in `r` with no glass under it: the dock's plate, as opaque as reading over the apps needs.
    pub fn frame(&self, gpu: &Gpu, dc: &Dc, r: D2D_RECT_F, scale: f32) -> Result<()> {
        // no glass is laid under a frame: its plate holds the text as it would without glass
        let bare = Skin { look: theme::Look { glass: None, ..self.look }, ..*self };
        bare.plate(gpu, dc, r, scale, self.look.get(Tok::Solid))
    }

    /// A desktop widget's card in `r`: the dock's plate on the wallpaper, as see-through as the dock over its glass,
    /// a plate where no glass could be laid. How opaque it is.
    pub fn desk_frame(&self, gpu: &Gpu, dc: &Dc, r: D2D_RECT_F, scale: f32) -> Result<f32> {
        let glass = crate::glass::desk_plate(gpu, dc, self, r, scale)?;
        self.on_glass(gpu, dc, r, scale, glass.then(|| self.bar_alpha()), Tok::Plate)
    }

    /// The plate at opacity `over` on its glass, at `bare` without: how opaque both are, the picture under the glass being
    /// whole.
    fn on_glass(&self, gpu: &Gpu, dc: &Dc, r: D2D_RECT_F, scale: f32, over: Option<f32>, bare: Tok) -> Result<f32> {
        let o = over.unwrap_or_else(|| self.look.get(bare));
        self.plate(gpu, dc, r, scale, o)?;
        let p = self.look.plate(o);
        Ok(if over.is_some() { 1.0 } else { (p.top.1 + p.bottom.1) / 2.0 })
    }

    /// The inside of a `frame` in `r`, clear of its edge and corners.
    pub fn inside(&self, r: D2D_RECT_F, scale: f32) -> D2D_RECT_F {
        let (k, d) = (self.bar_corner(r.bottom - r.top, scale), self.look.skin());
        let inset = d.inset * scale;
        let (side, top) = match self.t().shape {
            Shape::Chamfer => (inset, k.max(inset)),
            Shape::Square => (inset, inset),
            Shape::Round => (k * d.round_share + d.round_pad * scale, k * d.round_share + d.round_pad * scale),
        };
        D2D_RECT_F { left: r.left + side, top: r.top + top, right: r.right - side, bottom: r.bottom - side.max(inset) }
    }

    /// A chosen row: a veil and a mark in the accent, as the family marks it.
    pub fn chosen(&self, gpu: &Gpu, dc: &Dc, r: D2D_RECT_F, scale: f32) -> Result<()> {
        let rule = self.t().rule(scale).max(2.0);
        let (fill, rim) = self.look.chosen_alpha();
        let (veil, lit) = (self.brush(gpu, self.accent(), fill)?, self.brush(gpu, self.accent(), 1.0)?);
        match self.family() {
            Family::Corpo => unsafe {
                dc.FillRectangle(&r, &veil);
                dc.FillRectangle(&rect(r.left, r.top, rule, r.bottom - r.top), &lit);
            },
            Family::Netrunner => {
                unsafe { dc.FillRectangle(&r, &veil) };
                brackets(dc, r, self.look.skin().chosen_arm * scale, self.t().rule(scale), &lit);
            }
            Family::NeonStreet => round(gpu, dc, r, self.corner(Cut::Control, r.bottom - r.top, scale), &lit, &self.brush(gpu, self.tint(fill), 1.0)?)?,
            // a light veil and a pale rim, as the apps choose: accent2 reads as an error on some palettes
            Family::Holo => round(gpu, dc, r, self.corner(Cut::Control, r.bottom - r.top, scale), &self.brush(gpu, self.text(), rim)?, &self.brush(gpu, self.text(), fill)?)?,
        }
        Ok(())
    }

    /// A row under the pointer.
    pub fn hovered(&self, gpu: &Gpu, dc: &Dc, r: D2D_RECT_F, scale: f32) -> Result<()> {
        let veil = self.brush(gpu, self.text(), self.look.hover())?;
        match self.t().shape {
            Shape::Round => round(gpu, dc, r, self.corner(Cut::Control, r.bottom - r.top, scale), &veil, &veil),
            _ => unsafe { Ok(dc.FillRectangle(&r, &veil)) },
        }
    }

    /// The small mark on a popup's edge that points at the button it belongs to.
    pub fn pointer(&self, gpu: &Gpu, dc: &Dc, r: D2D_RECT_F) -> Result<()> {
        let lit = self.brush(gpu, self.accent(), 1.0)?;
        match self.t().shape {
            Shape::Round => round(gpu, dc, r, (r.bottom - r.top).min(r.right - r.left) / 2.0, &lit, &lit),
            _ => unsafe { Ok(dc.FillRectangle(&r, &lit)) },
        }
    }

    /// What lies behind the status bar's buttons, as its look (`kind`) and its family draw it.
    pub fn base(&self, gpu: &Gpu, dc: &Dc, r: D2D_RECT_F, scale: f32, kind: bar::Skin, edge: &ID2D1Brush, fill: &ID2D1Brush) -> Result<()> {
        let th = (2.0 * scale).round().max(1.0);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        match kind {
            bar::Skin::Plate => {
                match self.family() {
                    Family::Corpo => plate(gpu, dc, r, self.bar_corner(h, scale), edge, fill)?,
                    Family::Netrunner => unsafe { dc.FillRectangle(&r, fill) },
                    Family::NeonStreet | Family::Holo => round(gpu, dc, r, self.bar_corner(w.min(h), scale), edge, fill)?,
                }
                self.marks(gpu, dc, r, scale, edge)?;
            }
            bar::Skin::Strip => unsafe {
                dc.FillRectangle(&r, fill);
                dc.FillRectangle(&rect(r.left, r.top, w, th), edge);
            },
            bar::Skin::Line => {
                let inset = self.look.skin().line_inset * scale;
                unsafe { dc.FillRectangle(&rect(r.left + inset, r.bottom - th, w - 2.0 * inset, th), edge) }
            }
            bar::Skin::Tiles => {}
        }
        Ok(())
    }

    /// How `slot` moves here, `None` when it is off.
    fn play(&self, slot: Slot) -> Option<Play> {
        slots::play(self.e, slot)
    }

    /// How long `open` on `slot` takes, 0 when it shows at once.
    pub fn opening_ms(&self, slot: Slot) -> f32 {
        self.play(slot).map_or(0.0, |p| p.ms)
    }

    /// Opens a popup on `s`, `frame` in it, from the side `way` names, its `rows` (each one's place in their order and its band)
    /// coming in as the element's open and rows slots choose; `cover` draws the popup's plate, glass included, and says how
    /// opaque it is. Call it before the first paint.
    pub fn open(&self, gpu: &Gpu, s: &Surface, frame: D2D_RECT_F, way: Unfold, rows: &[(usize, D2D_RECT_F)], cover: impl FnOnce(&Dc) -> Result<f32>, slot: Slot, scale: f32) -> Result<()> {
        gpu.whole(s)?;
        gpu.fade(s, 1.0, 1.0, 1.0, 0.0)?;
        s.opened.set(Some((frame, way, scale)));
        let opening = self.play(slot);
        let (with_rows, ms, unfolds) = match opening.map(|p| (p, p.prim)) {
            Some((p, Prim::Unfold(o, with_rows))) => {
                gpu.unfold(s, frame, p.ms, way, o)?;
                (with_rows, p.ms, o)
            }
            Some((p, prim)) => {
                let from = match way {
                    Unfold::Up { from } => (from, frame.bottom),
                    Unfold::Down { from } => (from, frame.top),
                    Unfold::Right { from } => (frame.left, from),
                    Unfold::Left { from } => (frame.right, from),
                };
                self.arrive(gpu, s, p, (0.0, 0.0), &[frame], from, scale)?;
                // the arc strikes the whole menu: its rows move on their own only if asked to; the lens focuses it whole and the
                // scan reads them itself
                let asked = match prim {
                    Prim::Scan | Prim::Holo => false,
                    Prim::Strike => theme::setup().anim.slots[Slot::Rows as usize].variant.is_some(),
                    _ => true,
                };
                (slot == Slot::MenuOpen && asked, p.ms, Opening::Fade)
            }
            // a popup showing at once still has its rows come in
            None => (slot == Slot::MenuOpen, 0.0, Opening::Fade),
        };
        let all_in = match self.play(Slot::Rows).filter(|_| with_rows) {
            // out of a menu splitting in two, they come from its middle both ways
            Some(r) if matches!(opening.map(|p| p.prim), Some(Prim::Unfold(Opening::Split, _))) => {
                let last = rows.iter().map(|r| r.0).max().unwrap_or(0);
                let parted: Vec<(usize, D2D_RECT_F)> = rows.iter().map(|&(i, r)| ((2 * i).abs_diff(last), r)).collect();
                gpu.rows_in(s, cover, &parted, ms.max(r.ms), RowsIn { up: false, ..self.rows_in(r, scale) }, unfolds)?
            }
            Some(r) => {
                // the light of a menu that surfaces goes up it: its rows come in after it
                let after = matches!(way, Unfold::Up { .. }) && matches!(opening.map(|p| p.prim), Some(Prim::Unfold(Opening::Fade, _)));
                let how = self.rows_in(r, scale);
                gpu.rows_in(s, cover, rows, ms.max(r.ms), RowsIn { up: how.up != after, ..how }, unfolds)?
            }
            None => 0.0,
        };
        if all_in > 0.0 {
            rub_out_after(all_in);
        }
        Ok(())
    }

    /// How the rows come in as `r` plays, at `scale`.
    fn rows_in(&self, r: Play, scale: f32) -> RowsIn {
        let (d, s) = (self.look.skin(), self.look.shards());
        let plain = RowsIn { dx: 0.0, dy: 0.0, keys: None, stagger: 1.0, typed: false, up: false, rider: None };
        let slide = |dx: f32, stagger: f32| RowsIn { dx: -dx * scale, stagger, ..plain };
        match r.prim {
            Prim::Rows(slots::RowStyle::Far) => RowsIn { rider: Some(Rider::Crosses(s.blade * scale)), ..slide(d.rows_slide.1, 2.0) },
            Prim::Rows(slots::RowStyle::Type) => RowsIn { keys: Some(&[(0.0, 1.0)]), stagger: 2.0, typed: true, rider: Some(Rider::Crosses(s.cursor * scale)), ..plain },
            Prim::Rows(slots::RowStyle::Strike) => RowsIn { keys: Some(d.strike), stagger: 0.5, rider: Some(Rider::Under(s.line * scale)), ..plain },
            Prim::Rows(slots::RowStyle::Rise) => RowsIn { dy: d.rows_rise * scale, up: true, ..plain },
            _ => slide(d.rows_slide.0, 1.0),
        }
    }

    /// A small popup coming in (the OSD, a toast), (`dx`, `dy`) pixels from its place, toward the bar.
    pub fn pop_in(&self, gpu: &Gpu, s: &Surface, slot: Slot, (dx, dy): (f32, f32), scale: f32) -> Result<()> {
        let frame = rect(0.0, 0.0, s.w as f32, s.h as f32);
        gpu.whole(s)?;
        s.opened.set(Some((frame, Unfold::Up { from: frame.right / 2.0 }, scale)));
        match self.play(slot) {
            Some(p) => self.arrive(gpu, s, p, (dx, dy), &[frame], side_of(frame, (dx, dy)), scale),
            None => gpu.fade(s, 1.0, 1.0, 1.0, 0.0),
        }
    }

    /// `s` coming in as `p` plays: a rise from (`dx`, `dy`) pixels away, or in pieces. `frames`: the plates in it, which an arc strikes and a lens shows, `from` the point what opened
    /// it is at.
    #[allow(clippy::too_many_arguments)]
    pub fn arrive(&self, gpu: &Gpu, s: &Surface, p: Play, (dx, dy): (f32, f32), frames: &[D2D_RECT_F], from: (f32, f32), scale: f32) -> Result<()> {
        if let Some(r) = frames.iter().copied().reduce(union)
            && let Some(pieces) = self.shards(gpu, p.prim, r, (dx, dy), scale)?.arriving(p.prim, (dx, dy), from)
        {
            gpu.fade(s, 1.0, 1.0, 1.0, 0.0)?;
            rub_out_after(p.ms);
            return gpu.pieces(s, &pieces, p.ms, 0.0);
        }
        match p.prim {
            Prim::Strike => {
                gpu.fade(s, 1.0, 1.0, 1.0, 0.0)?;
                self.strike(gpu, s, frames, from, p.ms, scale)
            }
            Prim::Holo => {
                let o = self.look.opening();
                let (a, b) = (self.accent(), self.accent2());
                let far = o.fringe * scale;
                let mut fringe = Vec::new();
                for r in frames {
                    for (colour, off) in [(a, -far), (b, far)] {
                        fringe.push(Stroke { at: Stroke::fill(*r), ink: self.rim(gpu, (r.right - r.left, r.bottom - r.top), scale, &[(2.0 * o.outline, 1.0)], colour)?, keys: o.fringe_keys, drift: (off, off) });
                    }
                }
                rub_out_after(p.ms);
                gpu.sketch(s, &fringe, p.ms)?;
                gpu.defocus(s, rect(0.0, 0.0, s.w as f32, s.h as f32), self.solid(), scale, p.ms)?;
                gpu.zoom(s, o.lens_from, p.ms)?;
                gpu.glide(s, &keyed(o.lens, p.ms))
            }
            Prim::Fade | Prim::Unfold(..) => gpu.fade(s, 0.0, 1.0, p.ms, 0.0),
            _ => {
                gpu.slide(s, dx, dy, p.ms, 0.0)?;
                gpu.fade(s, 0.0, 1.0, p.ms, 0.0)
            }
        }
    }

    /// A popup standing at `r`, for `prim` to take apart; it comes from (`dx`, `dy`) pixels away.
    fn shards(&self, gpu: &Gpu, prim: Prim, r: D2D_RECT_F, (dx, dy): (f32, f32), scale: f32) -> Result<Shards> {
        let (d, size) = (self.look.shards(), (r.right - r.left, r.bottom - r.top));
        let (accent, accent2) = (self.accent(), self.accent2());
        let drawn = match prim {
            Prim::Flickout => vec![self.rim(gpu, size, scale, &[d.halo, &[(d.line, 1.0)]].concat(), accent)?],
            Prim::Sink | Prim::Planes => vec![self.rim(gpu, size, scale, &[(d.line, 1.0)], accent)?, self.rim(gpu, size, scale, &[(d.line, 1.0)], accent2)?],
            Prim::Fill => {
                let long = d.trail * size.0;
                vec![Ink::Drawn(gpu.drawing(long, 1.0, |dc| unsafe {
                    Ok(dc.FillRectangle(&rect(0.0, 0.0, long, 1.0), &gpu.gradient(0.0, 0.0, long, 0.0, &[(0.0, rgba(accent, 0.0)), (1.0, rgba(accent, d.trail_light))])?))
                })?)]
            }
            Prim::Float => {
                // at the middle of the side it comes from, as wide as that side and as deep as the popup
                let (x, y) = side_of(rect(0.0, 0.0, size.0, size.1), (dx, dy));
                let (rx, ry) = if dy != 0.0 { (size.0 / 2.0, size.1) } else { (size.0, size.1 / 2.0) };
                vec![Ink::Drawn(gpu.drawing(size.0, size.1, |dc| unsafe {
                    Ok(dc.FillRectangle(&rect(0.0, 0.0, size.0, size.1), &gpu.radial(x, y, rx, ry, &[(0.0, rgba(accent, d.ride)), (1.0, rgba(accent, 0.0))])?))
                })?)]
            }
            _ => Vec::new(),
        };
        Ok(Shards { d, skin: self.look.skin(), r, scale, accent, accent2, glare: theme::global().desk().glare, drawn })
    }

    /// The outline of a popup `w` by `h` in the family's shape, in `lines`: each one's width (DIP) and its light, all
    /// inside it.
    fn rim(&self, gpu: &Gpu, (w, h): (f32, f32), scale: f32, lines: &[(f32, f32)], colour: u32) -> Result<Ink> {
        let k = self.bar_corner(h, scale).min(w / 2.0);
        let rim = gpu.drawing(w, h, |dc| {
            lines.iter().try_for_each(|&(wide, light)| {
                let wide = wide * scale;
                Form::new(gpu, self.family(), w, h, k, wide).and_then(|f| Ok(f.stroke(dc, 0.0, 0.0, &solid(gpu, rgba(colour, light))?, wide)))
            })
        })?;
        Ok(Ink::Drawn(rim))
    }

    /// How opaque a popup's plate is, its glass included.
    fn solid(&self) -> f32 {
        if self.look.glass.is_some() {
            return 1.0;
        }
        let p = self.look.plate(self.look.get(Tok::Solid));
        (p.top.1 + p.bottom.1) / 2.0
    }

    /// An arc from `from` strikes `frames`: they stand dark, light up whole, miss once, then hold.
    fn strike(&self, gpu: &Gpu, s: &Surface, frames: &[D2D_RECT_F], from: (f32, f32), ms: f32, scale: f32) -> Result<()> {
        let (o, glare) = (self.look.opening(), theme::global().desk().glare);
        let over = |r: D2D_RECT_F, ink: Ink, keys: theme::Keys| Stroke { at: Stroke::fill(r), ink, keys, drift: (0.0, 0.0) };
        let mut all = Vec::new();
        for &r in frames {
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let form = Form::new(gpu, self.family(), w, h, self.bar_corner(h, scale).min(w / 2.0), 0.0)?;
            let full = |colour: u32| gpu.drawing(w, h, |dc| Ok(form.fill(dc, 0.0, 0.0, &solid(gpu, rgba(colour, 1.0))?))).map(Ink::Drawn);
            all.extend([over(r, full(0)?, o.dark), over(r, full(glare)?, o.flash), over(r, self.rim(gpu, (w, h), scale, &[(2.0 * o.outline, 1.0)], self.accent())?, o.lit)]);
        }
        if let Some(r) = frames.iter().max_by(|a, b| (a.right - a.left).total_cmp(&(b.right - b.left))) {
            let from = (from.0.clamp(r.left, r.right), from.1.clamp(r.top, r.bottom));
            // to the corner farthest from where it strikes, then to the middle of that side
            let x = if from.0 - r.left > r.right - from.0 { r.left } else { r.right };
            let y = if from.1 - r.top > r.bottom - from.1 { r.top } else { r.bottom };
            for (to, keys) in [((x, y), o.arc), (((r.left + r.right) / 2.0, y), o.arc_again)] {
                let (dx, dy) = (to.0 - from.0, to.1 - from.1);
                let at = |&(along, aside): &(f32, f32)| ((from.0 + dx * along - dy * aside).clamp(r.left, r.right), (from.1 + dy * along + dx * aside).clamp(r.top, r.bottom));
                for (colour, w) in [(self.accent(), o.arc_glow), (glare, o.arc_w)] {
                    all.extend(o.zigzag.windows(2).map(|p| Stroke { at: Stroke::line(at(&p[0]), at(&p[1]), w * scale), ink: Ink::Colour(colour), keys, drift: (0.0, 0.0) }));
                }
            }
        }
        rub_out_after(ms);
        gpu.sketch(s, &all, ms)
    }

    /// Takes a popup away as the element's close slot says, `away` pixels toward where it goes: how long until its
    /// window can hide, 0 at once.
    pub fn leave(&self, gpu: &Gpu, s: &Surface, slot: Slot, away: (f32, f32)) -> u32 {
        let Some(p) = self.play(slot) else { return 0 };
        let d = self.look.skin();
        let ms = if slot == Slot::MenuClose && p.prim != Prim::Fade { p.ms * d.leave_slow } else { p.ms };
        let pieces = s.opened.get().and_then(|(frame, way, scale)| self.shards(gpu, p.prim, frame, away, scale).ok()?.leaving(p.prim, away, way));
        let done = match pieces {
            Some(pieces) => {
                // gone until its window has hidden
                rub_out_after(2.0 * ms);
                gpu.pieces(s, &pieces, ms, ms)
            }
            None => gpu.fade(s, 1.0, 0.0, ms, 0.0),
        };
        done.map_or(0, |_| ms as u32)
    }
}

/// What was just put on a surface for `ms` goes once played.
pub fn rub_out_after(ms: f32) {
    unsafe { crate::pace::SetTimer(Some(crate::host()), crate::T_RUB_OUT, ms as u32 + crate::AFTER_MS, None) };
}

/// The middle of the side of `r` that (`dx`, `dy`) points at.
pub fn side_of(r: D2D_RECT_F, (dx, dy): (f32, f32)) -> (f32, f32) {
    let mid = |a: f32, b: f32, toward: f32| (a + b + (b - a) * if toward == 0.0 { 0.0 } else { toward.signum() }) / 2.0;
    (mid(r.left, r.right, dx), mid(r.top, r.bottom, dy))
}

/// Keyframes given as shares of a duration, at `ms` milliseconds.
pub fn keyed(keys: theme::Keys, ms: f32) -> Vec<(f32, f32)> {
    keys.iter().map(|&(t, v)| (t * ms, v)).collect()
}

/// Four corner brackets around `r`.
pub fn brackets(dc: &Dc, r: D2D_RECT_F, arm: f32, th: f32, b: &ID2D1Brush) {
    let D2D_RECT_F { left: l, top: t, right: rt, bottom: bt } = r;
    unsafe {
        for q in [
            rect(l, t, arm, th), rect(l, t, th, arm), rect(rt - arm, t, arm, th), rect(rt - th, t, th, arm),
            rect(l, bt - th, arm, th), rect(l, bt - arm, th, arm), rect(rt - arm, bt - th, arm, th), rect(rt - th, bt - arm, th, arm),
        ] {
            dc.FillRectangle(&q, b);
        }
    }
}

/// A rounded box `w` x `h` of radius `k` at the origin.
fn rounded(gpu: &Gpu, w: f32, h: f32, k: f32) -> Result<Boxed> {
    let at = |r: D2D_RECT_F, k: f32| unsafe { gpu.factory.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT { rect: r, radiusX: k, radiusY: k })?.cast() };
    // popups come in many sizes: the cache starts again rather than grow
    ROUNDS.with(|all| kept(all, 64, [w, h, k].map(f32::to_bits), || Boxed::new(gpu, at(rect(0.0, 0.0, w, h), k)?, at(rect(1.0, 1.0, w - 2.0, h - 2.0), (k - 1.0).max(0.0))?)))
}

/// A rounded box of radius `k`: a 1-pixel `edge` with `fill` inside.
pub fn round(gpu: &Gpu, dc: &Dc, r: D2D_RECT_F, k: f32, edge: &ID2D1Brush, fill: &ID2D1Brush) -> Result<()> {
    rounded(gpu, r.right - r.left, r.bottom - r.top, k)?.fill(dc, r.left, r.top, edge, fill);
    Ok(())
}

pub fn stroke_round(gpu: &Gpu, dc: &Dc, r: D2D_RECT_F, k: f32, b: &ID2D1Brush, w: f32) -> Result<()> {
    let outer = rounded(gpu, r.right - r.left, r.bottom - r.top, k)?.outer;
    bar::moved(dc, r.left, r.top, b, b, || unsafe { dc.DrawGeometry(&outer, b, w, None) });
    Ok(())
}
