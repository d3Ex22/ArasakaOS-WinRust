//! The idles played as scenes over the pictures. The rain of code draws a frame at a time on a layer of its own; the
//! others cut the veil into pieces the compositor runs, which end as the veil's whole shade. Nothing moves past the
//! end; the widgets go with it by `anim`.
use crate::{anim, rain::{Rain, Under}, skin::Skin, wall::Dice};
use arasaka_ui::{D2D_RECT_F, Gpu, Ink, Instant, Piece, Pose, Surface, motion::{self, ARRIVE, LEAVE}, rect, rgba, v};
use windows::{
    Win32::Graphics::{Direct2D::D2D1_ELLIPSE, DirectWrite::DWRITE_FONT_WEIGHT_BOLD},
    core::Result,
};
use winrust_common::theme::{self, Bezier, Curve, EVEN, Element, Keys, LINES};

/// A point of a screen, in shares of its width and height.
type Spot = (f32, f32);

/// The doors' weight: slow to start, fast, then they land.
const HEAVY: Bezier = Curve::Travel.bezier().unwrap();

pub struct Doze {
    pub at: Instant,
    pub variant: &'static str,
    pub ms: f32,
    /// How far it was when the widgets were last drawn.
    pub drawn: f32,
    /// The rain of code on each screen while it falls.
    rains: Vec<Rain>,
    /// The rain's signs over the widgets, on their screen: the dark it leaves stays under them.
    over: Option<Surface>,
    done: bool,
}

/// A screen to put to sleep: its surface and its veil, what a layer of its own goes under, what the signs over the
/// widgets go under on their screen, and where the clock's middle stands on it.
pub struct Bed<'a> {
    pub surface: &'a Surface,
    pub veil: &'a Surface,
    pub under: Option<&'a Surface>,
    pub widgets: Option<&'a Surface>,
    pub clock: Option<Spot>,
}

impl Doze {
    /// `variant` starting now for `ms` on each of `beds`, and the layers the rain draws on, in the beds' order.
    pub fn new(gpu: &Gpu, variant: &'static str, ms: f32, beds: &[Bed]) -> Result<(Self, Vec<Surface>)> {
        let (mut dice, full) = (Dice::new(), theme::global().desk().shade);
        let (mut rains, mut layers, mut over) = (Vec::new(), Vec::new(), None);
        for bed in beds {
            let s = bed.surface;
            let (w, h) = (s.w as f32, s.h as f32);
            if variant == "rain" {
                rains.push(Rain::code(gpu, w, h, bed.clock.map(|c| c.0 * w), &mut dice)?);
                layers.push(gpu.layer(s, s.w, s.h, false, bed.under)?);
                if let Some(widgets) = bed.widgets {
                    over = Some(gpu.layer(s, s.w, s.h, false, Some(widgets))?);
                }
                continue;
            }
            let scene = Scene { gpu, w, h, full, end: 1.0 - 1.0 / (2.0 * ms), clock: bed.clock.unwrap_or((0.5, 0.5)), skin: Skin::of(Element::Clock) };
            let pieces = match variant {
                "lockdown" => scene.lockdown()?,
                "blackout" => scene.blackout()?,
                "dissolve" => scene.dissolve(),
                _ => scene.iris()?,
            };
            gpu.let_go(bed.veil)?;
            gpu.pieces(bed.veil, &pieces, ms, 0.0)?;
            gpu.flicker(bed.veil, &[(0.0, 1.0), (ms, full)], 0.0)?;
        }
        Ok((Self { at: Instant::now(), variant, ms, drawn: 0.0, rains, over, done: false }, layers))
    }

    /// As if it had played out.
    pub fn skip(&mut self) {
        self.at = self.at - std::time::Duration::from_secs_f32(self.ms / 1000.0);
    }

    /// How far it is, in shares of its time.
    pub fn share(&self) -> f32 {
        anim::progress(self.at, self.ms)
    }

    /// Something still moves.
    pub fn playing(&self) -> bool {
        !self.done
    }

    /// The rain's frame of now on each screen's layer, `layers` in the screens' order, the widgets' at `host`.
    pub fn frame<'a>(&mut self, gpu: &Gpu, layers: impl Iterator<Item = Option<&'a Surface>>, host: usize) -> Result<()> {
        let (p, dark) = (self.share(), Under::Dark(theme::global().desk().shade));
        let t = p * self.ms;
        for (i, (rain, layer)) in self.rains.iter().zip(layers).enumerate() {
            let Some(layer) = layer else { continue };
            let over = self.over.as_ref().filter(|_| i == host);
            gpu.frame(layer, |dc| {
                rain.trails(dc, p, &dark);
                if over.is_some() { Ok(()) } else { rain.signs(dc, p, t) }
            })?;
            over.map_or(Ok(()), |o| gpu.frame(o, |dc| rain.signs(dc, p, t)))?;
        }
        Ok(())
    }

    /// What it drew with goes, the signs over the widgets of `host` too: nothing moves any more.
    pub fn end(&mut self, gpu: &Gpu, host: &Surface) -> Result<()> {
        self.done = true;
        self.rains.clear();
        self.over.take().map_or(Ok(()), |o| gpu.drop_layer(host, o))
    }
}

/// One screen's veil as a scene cuts it: the pieces are placed in shares of the screen, their poses in shares of the
/// scene's time. Each ends as the veil's whole shade, which the veil takes over at `end`.
struct Scene<'a> {
    gpu: &'a Gpu,
    w: f32,
    h: f32,
    full: f32,
    end: f32,
    clock: Spot,
    skin: Skin,
}

/// A pose at `at`, `show` opaque, shifted by `by` shares of the screen.
fn pose(at: f32, show: f32, by: Spot) -> Pose {
    Pose::new(at, show).by(by.0, by.1)
}

/// `keys`, shares of a time `long` from `from`, as poses `scale` times their value.
fn keyed(keys: Keys, from: f32, long: f32, scale: f32) -> impl Iterator<Item = Pose> {
    keys.iter().map(move |&(t, a)| Pose::new(from + t * long, a * scale))
}

fn piece(ink: Option<Ink>, band: D2D_RECT_F, curve: Option<Bezier>, poses: Vec<Pose>) -> Piece {
    Piece { ink, band, about: (band.left, band.top), crop: false, curve, poses }
}

impl Scene<'_> {
    /// Pixels at 1080 lines on this screen.
    fn px(&self, v: f32) -> f32 {
        v * self.h / LINES
    }

    /// How far `at` is from the clock, in pixels.
    fn far(&self, (x, y): Spot) -> f32 {
        ((x - self.clock.0) * self.w).hypot((y - self.clock.1) * self.h)
    }

    /// The farthest corner from the clock, in pixels.
    fn reach(&self) -> f32 {
        [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|c| self.far(c)).into_iter().fold(1.0, f32::max)
    }

    /// The last two poses of a piece of shade: whole at the veil's own level until the veil takes over.
    fn rest(&self) -> [Pose; 2] {
        [Pose::new(self.end, self.full), Pose::new(1.0, 1.0)]
    }

    /// Arasaka's lockdown: each door's slats come out of its edge together, the farthest the fastest, behind a warning
    /// on their lips, and land one after the other; where the doors meet the seam flares and the seal is stamped on it.
    fn lockdown(&self) -> Result<Vec<Piece>> {
        let d = theme::of(Element::Clock).lockdown();
        let (n, accent) = (d.slats, self.skin.accent());
        let (slat, lip, seam) = (0.5 / n as f32, self.px(d.lip) / self.h, self.px(d.seam) / self.h);
        let meet = d.start + d.travel.1;
        let tint = d.tint * self.full;
        let mut out = Vec::new();
        for top in [true, false] {
            let side = if top { -1.0 } else { 1.0 };
            // the doors wait with their lips in sight at the screen's edge
            out.push(piece(Some(Ink::Colour(accent)), rect(0.0, if top { 0.0 } else { 1.0 - lip }, 1.0, lip), None, keyed(d.warn, 0.0, 1.0, 1.0).chain([Pose::new(d.start, 0.0)]).collect()));
            for j in 0..n {
                let band = if top { rect(0.0, j as f32 * slat, 1.0, slat) } else { rect(0.0, 1.0 - (j + 1) as f32 * slat, 1.0, slat) };
                let away = (0.0, side * ((j + 1) as f32 * slat - lip));
                let land = d.start + d.travel.0 + (d.travel.1 - d.travel.0) * j as f32 / (n - 1).max(1) as f32;
                let moved = |show: f32| [pose(0.0, show, away), pose(d.start, show, away), pose(land, show, (0.0, 0.0))];
                let shade = moved(tint).into_iter().chain([Pose::new(meet, tint), Pose::new(meet + d.seam_keys[1].0, self.full)]).chain(self.rest());
                out.push(piece(None, band, Some(HEAVY), shade.collect()));
                let edge = rect(0.0, if top { band.bottom - lip } else { band.top }, 1.0, lip);
                let shut = keyed(d.shut, land, 1.0, 1.0).filter(|k| k.at < self.end);
                let start = [Pose::new(0.0, 0.0), Pose::new(d.start - (1.0 - self.end), 0.0)];
                let lit = moved(1.0).into_iter().skip(1).chain(shut).chain([Pose::new(self.end, 0.0)]);
                out.push(piece(Some(Ink::Colour(accent)), edge, Some(HEAVY), start.into_iter().chain(lit).collect()));
            }
        }
        let flare = |k: f32| [Pose::new(0.0, 0.0), Pose::new(meet, 0.0)].into_iter().chain(keyed(d.seam_keys, meet, 1.0, k).filter(|p| p.at < self.end)).chain([Pose::new(self.end, 0.0)]).collect::<Vec<_>>();
        out.push(piece(Some(Ink::Colour(accent)), rect(0.0, 0.5 - seam / 2.0, 1.0, seam), None, flare(1.0)));
        out.push(piece(Some(Ink::Colour(accent)), rect(0.0, 0.5 - seam * 2.0, 1.0, 2.0 * 2.0 * seam), Some(LEAVE), flare(0.5)));
        // the seal: a hanko of the company's name, cut out of the accent
        let side = self.px(d.seal);
        let face = theme::of(Element::Clock).code().face;
        let chars: Vec<char> = d.mark.chars().collect();
        let size = side * d.seal_text / chars.len() as f32;
        let seal = self.gpu.drawing(side, side, |dc| unsafe {
            let (line, ink, cut) = (self.px(d.seal_line), self.gpu.brush(rgba(accent, 1.0))?, self.gpu.brush(rgba(0, 1.0))?);
            dc.FillRectangle(&rect(0.0, 0.0, side, side), &ink);
            dc.DrawRectangle(&rect(2.0 * line, 2.0 * line, side - line * 2.0 * 2.0, side - line * 2.0 * 2.0), &cut, line, None);
            let top = (side - size * chars.len() as f32) / 2.0;
            for (i, c) in chars.iter().enumerate() {
                let t = self.gpu.text(&c.to_string(), face, size, DWRITE_FONT_WEIGHT_BOLD, 0.0)?;
                t.draw(dc, (side - t.w) / 2.0, top + i as f32 * size + (size - t.h) / 2.0, &cut);
            }
            Ok(())
        })?;
        let (sw, sh) = (side / self.w, side / self.h);
        let stamp = |at: f32, show: f32, k: f32| Pose::new(at, show).size(k, k);
        let down = d.seal_keys.iter().position(|k| k.1 > 0.0).map_or(0.0, |i| d.seal_keys[i].0);
        let mut poses = vec![stamp(0.0, 0.0, d.stamp)];
        poses.extend(d.seal_keys.iter().map(|&(t, a)| stamp(meet + t, a, if t < down { d.stamp } else { 1.0 })).filter(|p| p.at < self.end));
        poses.push(stamp(self.end, 0.0, 1.0));
        out.push(Piece { ink: Some(Ink::Drawn(seal)), band: rect(0.5 - sw / 2.0, 0.5 - sh / 2.0, sw, sh), about: (0.5, 0.5), crop: false, curve: Some(ARRIVE), poses });
        Ok(out)
    }

    /// Neon's blackout: the districts fail from the edges in to the clock, each flickering out under its lit rim.
    fn blackout(&self) -> Result<Vec<Piece>> {
        let d = theme::of(Element::Clock).blackout();
        let (cols, rows) = (d.cells.0 as f32, d.cells.1 as f32);
        let (cw, ch, line) = (self.w / cols, self.h / rows, self.px(d.line).max(1.0));
        let accent = self.skin.accent();
        let rim = self.gpu.drawing(cw, ch, |dc| unsafe {
            dc.Clear(Some(&rgba(accent, d.wash)));
            Ok(dc.DrawRectangle(&rect(line / 2.0, line / 2.0, cw - line, ch - line), &self.gpu.brush(rgba(accent, 1.0))?, line, None))
        })?;
        let reach = self.reach();
        let (mut shades, mut rims) = (Vec::new(), Vec::new());
        for i in 0..d.cells.0 * d.cells.1 {
            let (col, row) = ((i % d.cells.0) as f32, (i / d.cells.0) as f32);
            let band = rect(col / cols, row / rows, 1.0 / cols, 1.0 / rows);
            let near = 1.0 - self.far(((col + 0.5) / cols, (row + 0.5) / rows)) / reach;
            let start = d.span.0 + (d.span.1 - d.span.0) * (near * (1.0 - d.uneven) + theme::uneven(i, 0, 0) * d.uneven);
            shades.push(piece(None, band, None, [Pose::new(0.0, 0.0)].into_iter().chain(keyed(d.flicker, start, d.dying, self.full)).chain(self.rest()).collect()));
            rims.push(piece(Some(Ink::Drawn(rim.clone())), band, None, [Pose::new(0.0, 0.0)].into_iter().chain(keyed(d.rim, start, d.dying, 1.0)).collect()));
        }
        shades.extend(rims);
        Ok(shades)
    }

    /// Holo's dissolve: the scan lines slide in from the sides, every other one first, a glint on each one's head.
    fn dissolve(&self) -> Vec<Piece> {
        let d = theme::of(Element::Clock).dissolve();
        let rows = (self.h / self.px(d.line)).ceil().max(1.0) as usize;
        let (tall, glint) = (1.0 / rows as f32, Ink::Colour(self.skin.accent2()));
        let (mut lines, mut glints) = (Vec::new(), Vec::new());
        for i in 0..rows {
            let order = if i % 2 == 0 { i / 2 } else { rows.div_ceil(2) + i / 2 } as f32 / rows as f32;
            let start = d.span.0 + (d.span.1 - d.span.0) * (order * (1.0 - d.uneven) + theme::uneven(i, 0, 0) * d.uneven);
            let side = if (i / 2) % 2 == 0 { 1.0 } else { -1.0 };
            let away = (side * d.drift, 0.0);
            let band = rect(0.0, i as f32 * tall, 1.0, tall);
            let slid = [pose(0.0, self.full, away), pose(start, self.full, away), pose(start + d.long, self.full, (0.0, 0.0))];
            lines.push(piece(None, band, Some(ARRIVE), slid.into_iter().chain(self.rest()).collect()));
            // the glint rides the line's head, on the line's own curve
            let head = rect(if side > 0.0 { 0.0 } else { 1.0 - d.glint }, band.top, d.glint, tall);
            let lit = d.glint_keys.iter().map(|&(t, a)| pose(start + t * d.long, a, (away.0 * (1.0 - motion::ease(ARRIVE, t)), 0.0)));
            glints.push(piece(Some(glint.clone()), head, Some(EVEN), [pose(0.0, 0.0, away)].into_iter().chain(lit).collect()));
        }
        lines.extend(glints);
        lines
    }

    /// The iris: the dark closes on the clock like a lens, a reticle on its edge; it holds on the clock, then shuts.
    fn iris(&self) -> Result<Vec<Piece>> {
        let d = theme::of(Element::Clock).iris();
        let accent = self.skin.accent();
        let most = d.open.iter().map(|k| k.1).fold(f32::EPSILON, f32::max);
        let held = d.open.iter().map(|k| k.1).filter(|o| *o > 0.0).fold(most, f32::min);
        // the opening's picture at its widest: its clear edge on the farthest corner
        let side = 2.0 * most * self.reach() / d.clear;
        let (n, mid) = (d.size, d.size / 2.0);
        let dark = self.gpu.drawing(n, n, |dc| unsafe {
            let stops = [(0.0, rgba(0, 0.0)), (d.clear, rgba(0, 0.0)), (d.dark, rgba(0, 1.0)), (1.0, rgba(0, 1.0))];
            Ok(dc.FillRectangle(&rect(0.0, 0.0, n, n), &self.gpu.radial(mid, mid, mid, mid, &stops)?))
        })?;
        // the reticle's stroke as it holds on the clock
        let line = self.px(d.line) * n / (side * held / most);
        let ring = self.gpu.drawing(n, n, |dc| unsafe {
            let (ink, r) = (self.gpu.brush(rgba(accent, 1.0))?, d.clear * mid);
            dc.DrawEllipse(&D2D1_ELLIPSE { point: v(mid, mid), radiusX: r, radiusY: r }, &ink, line, None);
            for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                let (a, b) = (r * (1.0 - d.tick), r * (1.0 + d.tick));
                dc.DrawLine(v(mid + dx * a, mid + dy * a), v(mid + dx * b, mid + dy * b), &ink, 2.0 * line, None);
            }
            Ok(())
        })?;
        let mut times: Vec<f32> = d.open.iter().chain(d.ring_keys).map(|k| k.0).filter(|t| *t < self.end).collect();
        times.sort_by(f32::total_cmp);
        times.dedup();
        let open = |t: f32| anim::along(d.open, t) / most;
        let (ox, oy) = self.clock;
        let (hw, hh) = (side / self.w / 2.0, side / self.h / 2.0);
        let band = rect(ox - hw, oy - hh, 2.0 * hw, 2.0 * hh);
        let closed = |at: f32, show: f32| Pose::new(at, show).size(0.0, 0.0);
        let scaled = |ink: Ink, show: &dyn Fn(f32) -> f32, last: [Pose; 2]| Piece {
            ink: Some(ink),
            band,
            about: (ox, oy),
            crop: false,
            curve: Some(ARRIVE),
            poses: times.iter().map(|&t| Pose::new(t, show(t)).size(open(t), open(t))).chain(last).collect(),
        };
        let mut out = vec![scaled(Ink::Drawn(dark), &|_| self.full, [closed(self.end, self.full), closed(1.0, 1.0)])];
        // the dark past the opening's picture, its inner sides kept on the picture's edges
        let far = 2.0;
        let around = [
            (rect(-far, oy - hh - far, 1.0 + 2.0 * far, far), (0.0, hh), false),
            (rect(-far, oy + hh, 1.0 + 2.0 * far, far), (0.0, -hh), false),
            (rect(ox - hw - far, oy - hh, far, 2.0 * hh), (hw, 0.0), true),
            (rect(ox + hw, oy - hh, far, 2.0 * hh), (-hw, 0.0), true),
        ];
        for (band, (dx, dy), upright) in around {
            let at = |t: f32, show: f32, k: f32| {
                let p = pose(t, show, (dx * (1.0 - k), dy * (1.0 - k)));
                if upright { p.size(1.0, k) } else { p }
            };
            let poses = times.iter().map(|&t| at(t, self.full, open(t))).chain([at(self.end, self.full, 0.0), at(1.0, 1.0, 0.0)]).collect();
            out.push(Piece { ink: Some(Ink::Colour(0)), band, about: (band.left, oy), crop: false, curve: Some(ARRIVE), poses });
        }
        out.push(scaled(Ink::Drawn(ring), &|t| anim::along(d.ring_keys, t), [closed(self.end, 0.0), closed(1.0, 0.0)]));
        Ok(out)
    }
}
