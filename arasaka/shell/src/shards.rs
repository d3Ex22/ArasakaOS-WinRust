//! Popups coming and going in pieces: bands, planes, squares and lines, as `Gpu::pieces` plays them.
use crate::{boot::held, skin::side_of, slots::Prim};
use arasaka_winfx::motion::Signal;
use arasaka_ui::{Ink, Piece, Pose, SMOOTH, Unfold, motion::{ARRIVE, Bezier, LEAVE}, rect};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use winrust_common::theme::{self, Keys, ShardDims, SkinDims, uneven};

/// A popup about to come or go.
pub struct Shards {
    pub d: ShardDims,
    pub skin: SkinDims,
    /// Where it stands in its surface, and how many pixels a DIP is.
    pub r: D2D_RECT_F,
    pub scale: f32,
    pub accent: u32,
    pub accent2: u32,
    /// What lights whiter than the accent.
    pub glare: u32,
    /// What the pieces show besides its content and plain colours, made for the one that plays: outlines in its own shape,
    /// a trail, a pool of light.
    pub drawn: Vec<Ink>,
}

/// Keyframes as poses that only change its light.
fn lights(keys: Keys) -> Vec<Pose> {
    keys.iter().map(|&(at, show)| Pose::new(at, show)).collect()
}

impl Shards {
    fn width(&self) -> f32 {
        self.r.right - self.r.left
    }

    fn height(&self) -> f32 {
        self.r.bottom - self.r.top
    }

    fn middle(&self) -> (f32, f32) {
        ((self.r.left + self.r.right) / 2.0, (self.r.top + self.r.bottom) / 2.0)
    }

    fn picture(&self, band: D2D_RECT_F, curve: Option<Bezier>, poses: Vec<Pose>) -> Piece {
        Piece { ink: None, band, about: self.middle(), crop: false, curve, poses }
    }

    fn ink(&self, colour: u32, band: D2D_RECT_F, curve: Option<Bezier>, poses: Vec<Pose>) -> Piece {
        let about = ((band.left + band.right) / 2.0, (band.top + band.bottom) / 2.0);
        Piece { ink: Some(Ink::Colour(colour)), band, about, crop: false, curve, poses }
    }

    /// The `i`th picture drawn for it, over the whole popup.
    fn drawn(&self, i: usize, curve: Option<Bezier>, poses: Vec<Pose>) -> Option<Piece> {
        self.drawn.get(i).map(|ink| Piece { ink: Some(ink.clone()), ..self.picture(self.r, curve, poses) })
    }

    /// What `prim` comes in pieces as, from (`dx`, `dy`) pixels away; `from`: the point what opened it is at.
    pub fn arriving(&self, prim: Prim, (dx, dy): (f32, f32), from: (f32, f32)) -> Option<Vec<Piece>> {
        Some(match prim {
            Prim::Scan => self.scan(),
            Prim::Wire => self.wire((dx, dy), false),
            Prim::Fill => self.fill(),
            Prim::Grid => self.grid(from),
            Prim::Packets => self.packets(),
            Prim::Comb => self.comb(),
            Prim::Planes => self.meet(),
            Prim::Throw => self.throw(if dx < 0.0 { -self.width() } else { self.width() }),
            Prim::Drop => self.land(),
            Prim::Float => self.float((dx, dy)),
            _ => return None,
        })
    }

    /// What `prim` leaves in pieces as, `away` pixels toward where it goes; `way`: how it opened.
    pub fn leaving(&self, prim: Prim, away: (f32, f32), way: Unfold) -> Option<Vec<Piece>> {
        Some(match prim {
            Prim::Glitch => self.cut(),
            Prim::Flickout => self.die(),
            Prim::Fold => self.fold(way),
            Prim::Sink => self.part(away.1),
            Prim::Retract => self.wire(away, true),
            _ => return None,
        })
    }

    /// The signal cut: the whole popup jolts and the signal throws runs of its bands aside, harder as it goes, each band
    /// over a faint echo of itself further along; bands drop out, and the two that linger thin to shreds and go last.
    fn cut(&self) -> Vec<Piece> {
        let (d, w) = (&self.d, self.width());
        let mut times: Vec<f32> = self.skin.jolt.iter().chain(self.skin.glitch).map(|k| k.0).collect();
        times.sort_by(f32::total_cmp);
        times.dedup();
        let cut = if self.height() < d.low * self.scale { d.cut_low } else { d.cut };
        let (run, lone) = theme::global().effects().signal;
        let signal = Signal { slices: cut.len(), least: 0.0, run, lone, seed: cut.len() };
        let (mut echoes, mut bands) = (Vec::new(), Vec::new());
        let mut top = self.r.top;
        for (i, share) in cut.iter().enumerate() {
            let band = rect(self.r.left, top, w, share * self.height());
            top = band.bottom;
            let lingers = d.linger.contains(&i);
            let thin = |t: f32| if lingers && t >= d.last { d.shreds } else { 1.0 };
            // where the band stands at each step, how far the signal throws it there, and its light
            let stands: Vec<(f32, f32, f32, f32)> = times
                .iter()
                .enumerate()
                .map(|(n, &t)| {
                    let throw = signal.throw(i, n) * d.stray * t * w;
                    let show = match held(self.skin.glitch, t) {
                        s if s == 0.0 => 0.0,
                        _ if lingers => d.lingers,
                        _ if signal.lost(i, n, t) => 0.0,
                        s => s,
                    };
                    (t, held(self.skin.jolt, t) * w + throw, throw, show)
                })
                .collect();
            let about = (self.middle().0, (band.top + band.bottom) / 2.0);
            let echo = stands.iter().map(|&(t, x, throw, show)| Pose::new(t, if throw == 0.0 { 0.0 } else { show * d.echo }).by(x + throw, 0.0).size(1.0, thin(t))).collect();
            echoes.push(Piece { about, ..self.picture(band, None, echo) });
            bands.push(Piece { about, ..self.picture(band, None, stands.iter().map(|&(t, x, _, show)| Pose::new(t, show).by(x, 0.0).size(1.0, thin(t))).collect()) });
        }
        echoes.into_iter().chain(bands).collect()
    }

    /// The tube lets go: two misses, then only the gas glows along its outline, and dies.
    fn die(&self) -> Vec<Piece> {
        let d = &self.d;
        let mut all = vec![self.picture(self.r, None, lights(d.dies))];
        all.extend(self.drawn(0, None, lights(d.ions)));
        all
    }

    /// A blade shuts the panel onto the edge it opened from, then draws back to the point it opened at.
    fn fold(&self, way: Unfold) -> Vec<Piece> {
        let (d, r) = (&self.d, self.r);
        let blade = d.blade * self.scale;
        // the edge it shuts on, how far the blade comes from, and the point it ends at
        let (at, (fx, fy), end) = match way {
            Unfold::Right { from } => (rect(r.left, r.top, blade, self.height()), (self.width() - blade, 0.0), (r.left, from)),
            Unfold::Left { from } => (rect(r.right - blade, r.top, blade, self.height()), (blade - self.width(), 0.0), (r.right, from)),
            Unfold::Down { from } => (rect(r.left, r.top, self.width(), blade), (0.0, self.height() - blade), (from, r.top)),
            Unfold::Up { from } => (rect(r.left, r.bottom - blade, self.width(), blade), (0.0, blade - self.height()), (from, r.bottom)),
        };
        let shut = if fx != 0.0 { (0.0, 1.0) } else { (1.0, 0.0) };
        let point = if fx != 0.0 { (1.0, 0.0) } else { (0.0, 1.0) };
        let end = (end.0.clamp(r.left, r.right), end.1.clamp(r.top, r.bottom));
        let line = |colour: u32, k: f32| Piece {
            about: end,
            ..self.ink(colour, at, Some(d.shuts), vec![Pose::new(0.0, k).by(fx, fy), Pose::new(d.shut, k), Pose::new(1.0, k).size(point.0, point.1)])
        };
        vec![
            Piece { about: end, crop: true, ..self.picture(r, Some(d.shuts), vec![Pose::new(0.0, 1.0), Pose::new(d.shut, 1.0).size(shut.0, shut.1)]) },
            line(self.accent, 1.0),
            line(self.glare, d.white),
        ]
    }

    /// The panel sinks `down` pixels and away, and the empty panes of glass it stood between go after it, one by one.
    fn part(&self, down: f32) -> Vec<Piece> {
        let d = &self.d;
        let gone = |p: Pose| p.by(0.0, down).size(d.far, d.far);
        let long = 1.0 - d.plane_lag * d.planes as f32;
        let panes = (0..=d.planes).rev().filter_map(|i| {
            let late = d.plane_lag * i as f32;
            self.drawn(i % 2, Some(LEAVE), vec![Pose::new(0.0, 0.0), Pose::new(late + d.plane_lag / 2.0, 1.0), gone(Pose::new(late + long, 0.0))])
        });
        panes.chain([self.picture(self.r, Some(LEAVE), vec![Pose::new(0.0, 1.0), gone(Pose::new(long, 0.0))])]).collect()
    }

    /// The wire along the side (`dx`, `dy`) points at: the popup comes out of it once it is drawn, or goes into it and it
    /// closes.
    fn wire(&self, (dx, dy): (f32, f32), leaves: bool) -> Vec<Piece> {
        let (d, r) = (&self.d, self.r);
        let w = d.blade * self.scale;
        let (x, y) = side_of(r, (dx, dy));
        let across = dy != 0.0;
        let at = if across { rect(r.left, if dy > 0.0 { r.bottom - w } else { r.top }, self.width(), w) } else { rect(if dx > 0.0 { r.right - w } else { r.left }, r.top, w, self.height()) };
        let off = (dx.signum() * if dx == 0.0 { 0.0 } else { self.width() }, dy.signum() * if dy == 0.0 { 0.0 } else { self.height() });
        let none = if across { (0.0, 1.0) } else { (1.0, 0.0) };
        let (panel, line) = if leaves {
            (
                vec![Pose::new(0.0, 1.0), Pose::new(d.shut, 1.0).by(off.0, off.1)],
                vec![Pose::new(0.0, 1.0).size(none.0, none.1), Pose::new(d.drawn, 1.0), Pose::new(d.shut, 1.0), Pose::new(1.0, 1.0).size(none.0, none.1)],
            )
        } else {
            (vec![Pose::new(d.drawn, 1.0).by(off.0, off.1), Pose::new(1.0, 1.0)], vec![Pose::new(0.0, 1.0).size(none.0, none.1), Pose::new(d.drawn, 1.0), Pose::new(d.shut, 1.0), Pose::new(1.0, 0.0)])
        };
        let curve = if leaves { LEAVE } else { ARRIVE };
        vec![
            self.picture(r, Some(curve), panel),
            Piece { about: (x, y), ..self.ink(self.accent, at, Some(ARRIVE), line.clone()) },
            Piece { about: (x, y), ..self.ink(self.glare, at, Some(ARRIVE), line.into_iter().map(|p| Pose { show: p.show * d.white, ..p }).collect()) },
        ]
    }

    /// Read band by band, all at once and each at its own pace behind a cursor.
    fn scan(&self) -> Vec<Piece> {
        let d = &self.d;
        let n = (self.height() / (d.band * self.scale)).clamp(d.bands.0, d.bands.1).round();
        let h = self.height() / n;
        let cursor = d.cursor * self.scale;
        let mut all = Vec::new();
        for i in 0..n as usize {
            let y = self.r.top + i as f32 * h;
            let (from, to) = (uneven(i, 0, 0) * d.lag, 1.0 - uneven(i, 0, 1) * (1.0 - d.lag) / 2.0);
            all.push(Piece { about: (self.r.left, y), crop: true, ..self.picture(rect(self.r.left, y, self.width(), h), Some(d.reads), vec![Pose::new(from, 1.0).size(0.0, 1.0), Pose::new(to, 1.0)]) });
            let travel = self.width() - cursor;
            all.push(self.ink(self.accent, rect(self.r.left, y + self.scale, cursor, h - self.scale - self.scale), Some(d.reads), vec![Pose::new(0.0, 1.0), Pose::new(from, 1.0), Pose::new(to, 1.0).by(travel, 0.0), Pose::new(to, 0.0).by(travel, 0.0)]));
        }
        all
    }

    /// Filled from its left end behind a lit front.
    fn fill(&self) -> Vec<Piece> {
        let (d, r) = (&self.d, self.r);
        let (w, long, front) = (self.width(), d.trail * self.width(), d.blade * self.scale);
        let run = |light: f32| vec![Pose::new(0.0, light).by(-w, 0.0), Pose::new(d.shut, light), Pose::new(1.0, 0.0)];
        let mut all = vec![Piece { about: (r.left, r.top), crop: true, ..self.picture(r, Some(SMOOTH), vec![Pose::new(0.0, 1.0).size(0.0, 1.0), Pose::new(d.shut, 1.0)]) }];
        // the light thins out behind the front, and catches up with it at the end
        all.extend(self.drawn.first().map(|ink| {
            let mut poses = run(1.0);
            poses[2] = poses[2].size(0.0, 1.0);
            Piece { ink: Some(ink.clone()), about: (r.right, r.top), ..self.picture(rect(r.right - long, r.top, long, self.height()), Some(SMOOTH), poses) }
        }));
        all.push(self.ink(self.glare, rect(r.right - front, r.top, front, self.height()), Some(SMOOTH), run(1.0)));
        all
    }

    /// Its squares: where each is and how far along it, in shares of the popup.
    fn squares(&self) -> impl Iterator<Item = (usize, D2D_RECT_F)> {
        let (d, r) = (&self.d, self.r);
        let side = d.cell * self.scale;
        let cols = (self.width() / side).clamp(2.0, d.cells.0).round();
        let rows = (self.height() / side).clamp(2.0, d.cells.1).round();
        let (w, h) = (self.width() / cols, self.height() / rows);
        (0..(cols * rows) as usize).map(move |i| (i, rect(r.left + (i % cols as usize) as f32 * w, r.top + (i / cols as usize) as f32 * h, w, h)))
    }

    /// Squares light from `from` outward, and each turns into its part of the picture.
    fn grid(&self, from: (f32, f32)) -> Vec<Piece> {
        let d = &self.d;
        let far = |b: &D2D_RECT_F| ((b.left + b.right) / 2.0 - from.0).hypot((b.top + b.bottom) / 2.0 - from.1);
        let most = self.squares().map(|c| far(&c.1)).fold(1.0, f32::max);
        let mut all = Vec::new();
        for (_, b) in self.squares() {
            let at = d.cell_lag * far(&b) / most;
            let (full, end) = (at + d.cell_ms / 2.0, at + d.cell_ms);
            all.push(self.picture(b, None, vec![Pose::new(0.0, 0.0), Pose::new(full, 1.0)]));
            all.push(self.ink(self.accent, b, Some(ARRIVE), vec![Pose::new(0.0, 0.0), Pose::new(at, 0.0), Pose::new(at, d.cell_glow).size(d.cell_from, d.cell_from), Pose::new(full, d.cell_glow), Pose::new(end, 0.0)]));
        }
        all
    }

    /// Packets land out of order, each beside its place until the next moment sets it right.
    fn packets(&self) -> Vec<Piece> {
        let d = &self.d;
        let mut all = Vec::new();
        for (i, b) in self.squares() {
            let at = uneven(i, 0, 0) * d.cell_lag;
            let aside = (uneven(i, 0, 1) * 2.0 - 1.0) * d.packet * (b.right - b.left);
            let right = at + d.cell_ms / 2.0;
            all.push(self.picture(b, None, vec![Pose::new(0.0, 0.0), Pose::new(at, d.plane).by(aside, 0.0), Pose::new(right, 1.0)]));
            let colour = if uneven(i, 0, 2) > d.packet_white { self.accent } else { self.glare };
            let under = rect(b.left, b.bottom - d.blade * self.scale, b.right - b.left, d.blade * self.scale);
            all.push(self.ink(colour, under, None, vec![Pose::new(0.0, 0.0), Pose::new(at, 1.0).by(aside, 0.0), Pose::new(right, d.plane), Pose::new(at + d.cell_ms, 0.0)]));
        }
        all
    }

    /// Its lines slide in crossing, one from the left, the next from the right.
    fn comb(&self) -> Vec<Piece> {
        let d = &self.d;
        let n = (self.height() / (d.comb * self.scale)).clamp(2.0, d.combs).round();
        let (h, far, tip) = (self.height() / n, d.comb_far * self.width(), d.fringe * self.scale);
        (0..n as usize)
            .flat_map(|i| {
                let y = self.r.top + i as f32 * h;
                let (from, head, colour) = if i % 2 == 0 { (-far, self.r.right - tip, self.accent) } else { (far, self.r.left, self.accent2) };
                let cooling = vec![Pose::new(0.0, 1.0).by(from, 0.0), Pose::new(1.0, 0.0)];
                [
                    self.picture(rect(self.r.left, y, self.width(), h), Some(ARRIVE), vec![Pose::new(0.0, d.plane).by(from, 0.0), Pose::new(1.0, 1.0)]),
                    self.ink(colour, rect(head, y, tip, h), Some(ARRIVE), cooling),
                ]
            })
            .collect()
    }

    /// Planes before and behind meet into one.
    fn meet(&self) -> Vec<Piece> {
        let d = &self.d;
        let near = |k: f32, light: f32| self.picture(self.r, Some(ARRIVE), vec![Pose::new(0.0, 0.0).size(1.0 + k, 1.0 + k), Pose::new(d.drawn, light).size(1.0 + k / 2.0, 1.0 + k / 2.0), Pose::new(1.0, 0.0)]);
        let mut all = vec![self.picture(self.r, Some(ARRIVE), vec![Pose::new(0.0, 0.0).size(d.far, d.far), Pose::new(1.0, 1.0)])];
        all.extend((1..=d.planes).map(|i| near(d.plane_gap * i as f32, d.plane)));
        all.extend([d.plane_gap, -d.plane_gap].into_iter().enumerate().filter_map(|(i, k)| self.drawn(i, Some(ARRIVE), vec![Pose::new(0.0, 1.0).size(1.0 + k, 1.0 + k), Pose::new(1.0, 0.0)])));
        all
    }

    /// Thrown in from `far` pixels aside: past its place, then back, its own trail catching up.
    fn throw(&self, far: f32) -> Vec<Piece> {
        let d = &self.d;
        let past = -d.past * far;
        let mut all: Vec<Piece> = (1..=d.copies)
            .rev()
            .map(|i| {
                let late = d.plane_lag * i as f32 / d.copies as f32;
                self.picture(self.r, Some(ARRIVE), vec![Pose::new(late, d.copy).by(far, 0.0), Pose::new(d.past_at + late, d.copy).by(past, 0.0), Pose::new(d.past_at + late, 0.0).by(past, 0.0)])
            })
            .collect();
        all.push(self.picture(self.r, Some(ARRIVE), vec![Pose::new(0.0, 1.0).by(far, 0.0), Pose::new(d.past_at, 1.0).by(past, 0.0), Pose::new(1.0, 1.0)]));
        all
    }

    /// Weightless: up from the side (`dx`, `dy`) points at, past its place and settling there, over the light it rides on.
    fn float(&self, (dx, dy): (f32, f32)) -> Vec<Piece> {
        let d = &self.d;
        let up = d.floats.iter().map(|&(at, off, size, show)| Pose::new(at, show).by(dx * off, dy * off).size(size, size)).collect();
        let mut all = vec![self.picture(self.r, Some(SMOOTH), up)];
        all.extend(self.drawn(0, Some(SMOOTH), lights(d.rides)));
        all
    }

    /// Dropped onto its place: it bounces once and lights a pool where it lands.
    fn land(&self) -> Vec<Piece> {
        let d = &self.d;
        let h = self.height();
        let fall = vec![Pose::new(0.0, 0.0).by(0.0, -d.drop * h), Pose::new(d.lands, 1.0)];
        let back = vec![Pose::new(d.lands, 1.0), Pose::new((d.lands + 1.0) / 2.0, 1.0).by(0.0, -d.bounce * h), Pose::new(1.0, 1.0)];
        let (once, then) = (Pose::new(d.lands, 0.0), Pose::new(0.0, 0.0));
        let pool = rect(self.r.left, self.r.bottom - d.blade * self.scale, self.width(), d.blade * self.scale);
        vec![
            self.picture(self.r, Some(LEAVE), [fall, vec![once]].concat()),
            self.picture(self.r, Some(SMOOTH), [vec![then, once], back].concat()),
            self.ink(self.accent, pool, Some(ARRIVE), vec![Pose::new(d.lands, 0.0), Pose::new(d.lands, d.pool).size(d.cell_from, 1.0), Pose::new(1.0, 0.0)]),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPEN: (f32, f32) = (1.0, 1.0);
    const ARRIVALS: [Prim; 10] = [Prim::Float, Prim::Scan, Prim::Wire, Prim::Fill, Prim::Grid, Prim::Packets, Prim::Comb, Prim::Planes, Prim::Throw, Prim::Drop];
    const LEAVES: [Prim; 5] = [Prim::Glitch, Prim::Flickout, Prim::Fold, Prim::Sink, Prim::Retract];

    fn shards(w: f32, h: f32) -> Shards {
        let l = theme::global();
        Shards { d: l.shards(), skin: l.skin(), r: rect(0.0, 0.0, w, h), scale: 1.0, accent: 1, accent2: 2, glare: 3, drawn: vec![Ink::Colour(1), Ink::Colour(2)] }
    }

    #[test]
    fn every_arrival_ends_whole_and_every_leave_ends_empty() {
        for (w, h) in [(300.0, 60.0), (280.0, 900.0), (900.0, 200.0), (40.0, 20.0)] {
            let s = shards(w, h);
            for p in ARRIVALS {
                let all = s.arriving(p, (0.0, 30.0), (w / 2.0, h)).unwrap();
                let mut shown = 0.0;
                for x in &all {
                    let end = x.poses.last().unwrap();
                    assert!(x.poses.windows(2).all(|k| k[0].at <= k[1].at) && end.at <= 1.0 + 1e-4, "{p:?}: {:?}", x.poses);
                    if x.ink.is_none() && end.show == 1.0 {
                        assert_eq!((end.by, end.size), ((0.0, 0.0), OPEN), "{p:?}");
                        shown += (x.band.right - x.band.left) * (x.band.bottom - x.band.top);
                    } else {
                        assert_eq!(end.show, 0.0, "{p:?} leaves something over it");
                    }
                }
                assert!((shown - w * h).abs() < w * h * 1e-3, "{p:?} ends {shown} of {}", w * h);
            }
            for p in LEAVES {
                for way in [Unfold::Up { from: 9.0 }, Unfold::Down { from: 9.0 }, Unfold::Right { from: 9.0 }, Unfold::Left { from: 9.0 }] {
                    for x in s.leaving(p, (0.0, 30.0), way).unwrap() {
                        let end = x.poses.last().unwrap();
                        let off = end.by.1.abs() >= h || end.by.0.abs() >= w;
                        assert!(end.show == 0.0 || end.size.0 == 0.0 || end.size.1 == 0.0 || off, "{p:?} leaves {x:?}");
                        assert!(x.poses.windows(2).all(|k| k[0].at <= k[1].at) && end.at <= 1.0 + 1e-4, "{p:?}");
                    }
                }
            }
        }
    }
}
