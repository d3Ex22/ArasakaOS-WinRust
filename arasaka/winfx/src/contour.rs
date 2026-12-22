//! The contour a window draws around itself from inside its process, at rest and as it takes the focus: bands of
//! colour, each with its poses over the time, laid out for a window `w` x `h` pixels at `scale`. The module plays them
//! on the compositor; the shell only describes them (`Focus`).

/// The contour at rest, picked in the settings: the system's edge in the theme's colours, or one we draw.
pub const SYSTEM: u32 = 0;
pub const LINE: u32 = 1;
pub const BRACKETS: u32 = 2;
pub const STEPPED: u32 = 3;
pub const BAR: u32 = 4;
pub const HALO: u32 = 5;
/// Drawn outside the window, in a frame band the window paints itself (`outer`).
pub const OUTER_BEVELS: u32 = 6;
pub const OUTER_BRACKETS: u32 = 7;
pub const NAMES: [&str; 8] = ["system", "line", "brackets", "stepped", "bar", "halo", "outer-bevels", "outer-brackets"];
/// The brackets without the line they stand on: outer brackets on the edge (`inner`), not offered in the settings.
pub const CORNERS: u32 = 8;

/// Whether `variant` is drawn outside the window rather than on its edge.
pub fn outside(variant: u32) -> bool {
    matches!(variant, OUTER_BEVELS | OUTER_BRACKETS)
}

/// The contour drawn on the edge closest to `variant`, for a window that cannot paint a band.
pub fn inner(variant: u32) -> u32 {
    match variant {
        OUTER_BEVELS => LINE,
        OUTER_BRACKETS => CORNERS,
        v => v,
    }
}

/// The opacity of the thin line the brackets stand on.
const THIN: f32 = 0.6;

/// The focus slot's choices, as the window taking the focus plays them; `OFF` plays nothing.
pub mod focus {
    pub const OFF: u32 = 0;
    pub const BRACKETS: u32 = 1;
    pub const STEPPED: u32 = 2;
    pub const BAR: u32 = 3;
    pub const HALO: u32 = 4;
    pub const NAMES: [&str; 5] = ["off", "brackets", "stepped", "bar", "halo"];
}

pub type Bezier = [f32; 4];
/// Starts and ends at rest: 3x^2 - 2x^3.
pub const SMOOTH: Bezier = [1.0 / 3.0, 0.0, 2.0 / 3.0, 1.0];
/// The most keys a curve of the contract holds.
pub const KEYS: usize = 8;

/// Keyframes: each its share of the time, its value and a third value some keys carry (the tube's width).
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Keys {
    pub n: u32,
    pub k: [[f32; 3]; KEYS],
}

impl Keys {
    pub fn of(keys: impl IntoIterator<Item = [f32; 3]>) -> Self {
        let mut out = Self::default();
        for key in keys.into_iter().take(KEYS) {
            out.k[out.n as usize] = key;
            out.n += 1;
        }
        out
    }

    pub fn iter(&self) -> impl Iterator<Item = [f32; 3]> + '_ {
        self.k[..(self.n as usize).min(KEYS)].iter().copied()
    }

    fn finite(&self) -> bool {
        self.k.iter().flatten().all(|v| v.is_finite())
    }
}

/// How the window in front plays the focus, as the shell's theme sets it. Lengths in pixels at 100 %, colours COLORREF.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Focus {
    pub variant: u32,
    pub ms: f32,
    pub accent: u32,
    pub accent2: u32,
    /// The ring's line, its corners' arms, how far they come from.
    pub line: f32,
    pub arm: f32,
    pub far: f32,
    /// The tube's glow: its height and its light.
    pub gas: [f32; 2],
    /// The stepped edge: its cells per side, the share of the time they take to be drawn and when they go.
    pub cells: u32,
    pub drawn: [f32; 2],
    /// When the brackets' light runs along the sides, and when it meets the other corner's.
    pub runs: [f32; 2],
    pub show: Keys,
    pub pulse: Keys,
    pub strike: Keys,
    /// How lit the system's edge is over the time, for windows that play the focus on it: held at each key, linear
    /// when empty.
    pub lit: Keys,
    pub arrive: Bezier,
    pub settle: Bezier,
}

impl Focus {
    /// Every time, size and curve of it a number: what a writer of another layout leaves is not.
    pub fn finite(&self) -> bool {
        let floats = [self.ms, self.line, self.arm, self.far].into_iter().chain(self.gas).chain(self.drawn).chain(self.runs).chain(self.arrive).chain(self.settle);
        floats.into_iter().all(f32::is_finite) && [self.show, self.pulse, self.strike, self.lit].iter().all(Keys::finite)
    }
}

/// Where a piece is at this share of the time: its shift in pixels, its size about its point and its opacity.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pose {
    pub at: f32,
    pub by: (f32, f32),
    pub size: (f32, f32),
    pub show: f32,
}

impl Pose {
    pub fn new(at: f32, show: f32) -> Self {
        Self { at, by: (0.0, 0.0), size: (1.0, 1.0), show }
    }

    pub fn by(self, x: f32, y: f32) -> Self {
        Self { by: (x, y), ..self }
    }

    pub fn size(self, w: f32, h: f32) -> Self {
        Self { size: (w, h), ..self }
    }
}

/// A band of one colour: left, top, width, height; the point its size changes about; along `curve` from pose to pose,
/// or held at each.
#[derive(Clone, PartialEq, Debug)]
pub struct Piece {
    pub colour: u32,
    pub band: [f32; 4],
    pub about: (f32, f32),
    pub curve: Option<Bezier>,
    pub poses: Vec<Pose>,
}

impl Piece {
    fn new(colour: u32, band: [f32; 4], curve: Option<Bezier>, poses: Vec<Pose>) -> Self {
        Self { colour, band, about: (band[0] + band[2] / 2.0, band[1] + band[3] / 2.0), curve, poses }
    }
}

/// A band of the contour at rest: its colour, its opacity, left, top, width, height.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bar {
    pub colour: u32,
    pub alpha: f32,
    pub band: [f32; 4],
}

/// The four sides of a `w` x `h` window, `t` thick, inset by `i`: top, right, bottom, left.
fn sides(w: f32, h: f32, t: f32, i: f32) -> [[f32; 4]; 4] {
    [[i, i, w - 2.0 * i, t], [w - i - t, i, t, h - 2.0 * i], [i, h - i - t, w - 2.0 * i, t], [i, i, t, h - 2.0 * i]]
}

/// A line's thickness at `scale`: whole pixels, one at least.
fn px(v: f32, scale: f32) -> f32 {
    (v * scale).round().max(1.0)
}

/// The ring the window plays as it takes the focus: corners locking onto it, an outline written part by part, a tube
/// taking along the top, or two outlines merging into one.
pub fn ring(f: &Focus, w: f32, h: f32, scale: f32) -> Vec<Piece> {
    let (line, arm, far) = (px(f.line, scale), f.arm * scale, f.far * scale);
    let s = sides(w, h, line, 0.0);
    match f.variant {
        focus::STEPPED => {
            let n = f.cells.clamp(1, 16) as usize;
            let [drawn, goes] = f.drawn;
            // clockwise from the top left corner
            (0..n * s.len())
                .map(|i| {
                    let (side, at) = (i / n, i % n);
                    let k = if side < 2 { at } else { n - 1 - at } as f32 / n as f32;
                    let b = s[side];
                    let band = if side % 2 == 0 { [k * w, b[1], w / n as f32, line] } else { [b[0], k * h, line, h / n as f32] };
                    let late = i as f32 / (n * s.len()) as f32;
                    Piece::new(f.accent, band, None, vec![Pose::new(0.0, 0.0), Pose::new(late * drawn, 1.0), Pose::new(goes + late * (1.0 - goes), 0.0)])
                })
                .collect()
        }
        focus::BAR => {
            let [gas, faint] = f.gas;
            [(gas * scale, faint), (2.0 * line, 1.0)].into_iter().map(|(tall, k)| Piece::new(f.accent, [0.0, 0.0, w, tall], None, f.strike.iter().map(|[at, light, wide]| Pose::new(at, light * k).size(wide, 1.0)).collect())).collect()
        }
        focus::HALO => [(f.accent, -far), (f.accent2, far)]
            .into_iter()
            .flat_map(|(colour, off)| s.map(|b| Piece::new(colour, b, Some(f.settle), f.pulse.iter().map(|[at, light, _]| Pose::new(at, light).by(off * (1.0 - at), off * (1.0 - at))).collect())))
            .collect(),
        focus::BRACKETS => [(0.0, 0.0, 1.0, 1.0), (w, 0.0, -1.0, 1.0), (0.0, h, 1.0, -1.0), (w, h, -1.0, -1.0)]
            .into_iter()
            .flat_map(|(x, y, sx, sy)| {
                let at = |wide: f32, tall: f32| [x.min(x + sx * wide), y.min(y + sy * tall), wide, tall];
                // once locked, the light runs along the sides until it meets the other corner's
                let [go, meet] = f.runs;
                let thin = (line / 2.0).round().max(1.0);
                let runs = |band: [f32; 4], none: (f32, f32)| Piece {
                    about: (x, y),
                    ..Piece::new(f.accent, band, Some(SMOOTH), vec![Pose::new(0.0, 0.0), Pose::new(go, 0.0), Pose::new(go, 1.0).size(none.0, none.1), Pose::new(meet, 1.0), Pose::new(1.0, 0.0)])
                };
                let poses: Vec<Pose> = f.show.iter().enumerate().map(|(i, [t, light, _])| Pose::new(t, light).by(if i == 0 { sx * far } else { 0.0 }, if i == 0 { sy * far } else { 0.0 })).collect();
                [runs(at(w / 2.0, thin), (0.0, 1.0)), runs(at(thin, h / 2.0), (1.0, 0.0)), Piece::new(f.accent, at(arm, line), Some(f.arrive), poses.clone()), Piece::new(f.accent, at(line, arm), Some(f.arrive), poses)]
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The contour `variant` at rest around a window `w` x `h`, into `out`: in `edge`, its own colour in front or not, the
/// focus's accents lighting the one in front. The same variant and activity give as many bars at any size.
#[allow(clippy::too_many_arguments)]
pub fn rest(out: &mut Vec<Bar>, variant: u32, f: &Focus, edge: u32, active: bool, w: f32, h: f32, scale: f32) {
    out.clear();
    let line = px(f.line, scale);
    let thin = (line / 2.0).round().max(1.0);
    let (accent, accent2) = if active { (f.accent, f.accent2) } else { (edge, edge) };
    let outline = |out: &mut Vec<Bar>, colour: u32, alpha: f32, t: f32, inset: f32| out.extend(sides(w, h, t, inset).map(|band| Bar { colour, alpha, band }));
    match variant {
        LINE => outline(out, edge, 1.0, line, 0.0),
        BRACKETS | CORNERS => {
            let arm = (f.arm * scale).round().max(2.0 * line);
            if variant == BRACKETS {
                outline(out, edge, THIN, thin, 0.0);
            }
            for (x, y, sx, sy) in [(0.0, 0.0, 1.0, 1.0), (w, 0.0, -1.0, 1.0), (0.0, h, 1.0, -1.0), (w, h, -1.0, -1.0)] {
                let at = |wide: f32, tall: f32| [f32::min(x, x + sx * wide), f32::min(y, y + sy * tall), wide, tall];
                out.push(Bar { colour: accent, alpha: 1.0, band: at(arm, line) });
                out.push(Bar { colour: accent, alpha: 1.0, band: at(line, arm) });
            }
        }
        STEPPED => {
            let n = f.cells.clamp(1, 16) as usize * 2;
            for (side, b) in sides(w, h, line, 0.0).into_iter().enumerate() {
                // three quarters of each cell drawn
                out.extend((0..n).map(|at| Bar {
                    colour: edge,
                    alpha: 1.0,
                    band: if side % 2 == 0 { [b[0] + at as f32 * w / n as f32, b[1], w / n as f32 * 0.75, line] } else { [b[0], b[1] + at as f32 * h / n as f32, line, h / n as f32 * 0.75] },
                }));
            }
        }
        BAR => {
            outline(out, edge, 1.0, line, 0.0);
            let [gas, faint] = f.gas;
            let glow = if active { faint } else { 0.0 };
            out.push(Bar { colour: accent, alpha: glow, band: [0.0, 0.0, w, (gas * scale).round().max(line)] });
            out.push(Bar { colour: accent, alpha: if active { 1.0 } else { 0.0 }, band: [0.0, 0.0, w, 2.0 * line] });
        }
        HALO => {
            outline(out, edge, 1.0, line, 0.0);
            outline(out, accent2, if active { 0.7 } else { 0.35 }, thin, line);
            outline(out, accent, if active { 0.25 } else { 0.0 }, thin, line + thin);
        }
        _ => {}
    }
}

/// How lit the system's edge is at `t`, a share of the focus's time: held at each key, linear without keys.
pub fn lit(f: &Focus, t: f32) -> f32 {
    if f.lit.n == 0 {
        return t.clamp(0.0, 1.0);
    }
    f.lit.iter().filter(|k| k[0] <= t).last().map_or(0.0, |k| k[1])
}

/// Colour `a` toward `b` by `k`, per channel, COLORREF.
pub fn mix(a: u32, b: u32, k: f32) -> u32 {
    let k = k.clamp(0.0, 1.0);
    (0..3).fold(0, |out, i| {
        let (x, y) = ((a >> (8 * i) & 0xFF) as f32, (b >> (8 * i) & 0xFF) as f32);
        out | ((x + (y - x) * k + 0.5) as u32) << (8 * i)
    })
}

/// The contours drawn outside the window, in the band of its frame the window paints itself: the system's resize
/// border, as wide as Windows makes it at each scale, a see-through gap between the contour and the window.
pub mod outer {
    use super::{Focus, OUTER_BEVELS, THIN, focus, mix};
    use std::f32::consts::SQRT_2;

    /// Sizes at 100 %, in px: how far out the contour stands, the bevels' line, the line under the brackets, the
    /// brackets and their arms, the corners' chamfer.
    const OUT: f32 = 6.0;
    const BEVEL_LINE: f32 = 2.0;
    const LINE: f32 = 1.0;
    const BRACKET: f32 = 3.0;
    const ARM: f32 = 22.0;
    const CUT: f32 = 6.0;
    /// The focus: how bright the corners flash, how far toward white the running light goes, its glow's length against
    /// the arms, and how much of their arm the bevels' corners show as they lock.
    const FLASH: f32 = 0.6;
    const GLARE: f32 = 0.8;
    const GLOW: f32 = 0.8;
    const BEVEL_ARM: f32 = 0.5;
    const WHITE: u32 = 0x00FF_FFFF;

    /// The contour's sizes in a band `band` px wide, in px.
    #[derive(Clone, Copy, PartialEq, Debug)]
    pub struct Geometry {
        pub band: i32,
        /// From the window's edge out to the contour's outer edge.
        pub out: f32,
        pub line: f32,
        pub bracket: f32,
        pub arm: f32,
        pub cut: f32,
    }

    /// `variant`'s sizes at `dpi` within `band`: the contour leaves a pixel of the band outside it and a pixel of gap
    /// inside, and the chamfer's inner edge keeps a pixel off the window's corner.
    pub fn geometry(variant: u32, dpi: u32, band: i32) -> Geometry {
        let s = dpi as f32 / 96.0;
        let px = |v: f32| (v * s).round().max(1.0);
        let out = px(OUT).min(band as f32 - 1.0).max(1.0);
        let inside = |v: f32| px(v).min(out - 1.0).max(1.0);
        let bracket = inside(BRACKET);
        let line = inside(if variant == OUTER_BEVELS { BEVEL_LINE } else { LINE });
        let cut = px(CUT).min(2.0 * out - (bracket + 1.0) * SQRT_2).floor().max(0.0);
        Geometry { band, out, line, bracket, arm: px(ARM), cut }
    }

    /// What the contour shows at one moment: the brackets' arm, colour and opacity, the line's, the light run from the
    /// corners toward the middle of each side (0 none, 1 met) and how bright its head is, the edge left unlit and the
    /// light's colour. Colours COLORREF.
    #[derive(Clone, Copy, PartialEq, Debug)]
    pub struct Look {
        pub arm: f32,
        pub bracket: (u32, f32),
        pub line: (u32, f32),
        pub run: f32,
        pub head: f32,
        pub unlit: u32,
        pub glare: u32,
    }

    /// At rest: in `on` in front, in `off` otherwise.
    pub fn rest(variant: u32, g: &Geometry, on: u32, off: u32, active: bool) -> Look {
        let edge = if active { on } else { off };
        let brackets = Look { arm: g.arm, bracket: (edge, 1.0), line: (edge, THIN), run: 0.0, head: 0.0, unlit: off, glare: mix(on, WHITE, GLARE) };
        if variant == OUTER_BEVELS { Look { arm: 0.0, bracket: (edge, 0.0), line: (edge, 1.0), ..brackets } } else { brackets }
    }

    /// Where the focus is after `ms`, a share of its time: `None` once played, or when it plays nothing.
    pub fn share(f: &Focus, ms: f32) -> Option<f32> {
        (f.variant != focus::OFF && f.ms > 0.0 && ms < f.ms).then(|| (ms / f.ms).max(0.0))
    }

    /// The focus at `u` of its time: the corners lock and flash, then the light runs from them along the sides, as
    /// `f.runs` times it, until it meets the other corner's, and fades.
    pub fn focus(variant: u32, g: &Geometry, f: &Focus, on: u32, off: u32, u: f32) -> Look {
        // max and min, not clamp: a bound out of order or not a number would stop the window's program
        #[allow(clippy::manual_clamp)]
        let go = f.runs[0].max(0.05).min(0.9);
        #[allow(clippy::manual_clamp)]
        let meet = f.runs[1].max(go + 0.05).min(0.95);
        let lock = (u / go).clamp(0.0, 1.0);
        let flash = FLASH * if u < go { lock } else { 1.0 - ((u - go) / (meet - go)).clamp(0.0, 1.0) };
        let head = 1.0 - smooth((u - meet) / (1.0 - meet));
        let lit = Look { run: smooth((u - go) / (meet - go)), head, ..rest(variant, g, on, off, true) };
        let corner = mix(on, lit.glare, flash);
        if variant == OUTER_BEVELS {
            Look { arm: g.arm * BEVEL_ARM * ease_out(lock), bracket: (corner, head), ..lit }
        } else {
            Look { arm: g.arm * ease_out(lock), bracket: (corner, lock.sqrt()), ..lit }
        }
    }

    /// The pixels of the band of a window `w` x `h`: its top and bottom rows, `w` x band each, then its left and right
    /// columns between them, band x (`h` - 2 band) each. 0 for a window too small to hold it.
    pub fn len(w: i32, h: i32, band: i32) -> usize {
        if band <= 0 || w <= 2 * band || h <= 2 * band { 0 } else { 2 * (w * band + band * (h - 2 * band)) as usize }
    }

    /// Paints the band of a window `w` x `h` into `px`, `len` long, premultiplied BGRA: see-through but for the
    /// contour.
    pub fn paint(px: &mut [u32], w: i32, h: i32, variant: u32, g: &Geometry, look: &Look) {
        let m = g.band;
        let n = len(w, h, m);
        if n == 0 || px.len() < n {
            return;
        }
        let (wu, mu) = (w as usize, m as usize);
        let shape = Shape::new(w, h, g);
        let (across, down) = px[..n].split_at_mut(2 * wu * mu);
        // past the chamfers, a pixel depends on its depth and on what lights its place only: a run of places lit alike
        // is shaded once
        let straight = m + g.cut as i32 + 2;
        let key_x = |x: i32| (x >= straight && x < w - straight).then(|| lights(shape.along_x(x), variant, g, look));
        let key_y = |y: i32| (y >= straight && y < h - straight).then(|| lights(shape.along_y(y), variant, g, look));
        let mut x = 0;
        while x < w {
            let (end, lit) = run(x, w, key_x);
            for (rows, y0) in across.chunks_exact_mut(wu * mu).zip([0, h - m]) {
                for y in 0..m {
                    let at = y as usize * wu;
                    rows[at + x as usize..at + end as usize].fill(shape.shade(x, y0 + y, variant, g, look, lit));
                }
            }
            x = end;
        }
        let mut y = m;
        while y < h - m {
            let (end, lit) = run(y, h - m, key_y);
            let first = (y - m) as usize * mu;
            for (cols, x0) in down.chunks_exact_mut(mu * (h - 2 * m) as usize).zip([0, w - m]) {
                (0..m).for_each(|x| cols[first + x as usize] = shape.shade(x0 + x, y, variant, g, look, lit));
                let (row, rest) = cols[first..(end - m) as usize * mu].split_at_mut(mu);
                for next in rest.chunks_exact_mut(mu) {
                    next.iter_mut().zip(row.iter()).for_each(|(p, &q)| *p = q);
                }
            }
            y = end;
        }
    }

    /// Where the run of places lit as `from` ends, before `to`, and their light: the next place, unlit, for a place
    /// on no straight.
    fn run(from: i32, to: i32, key: impl Fn(i32) -> Option<Lit>) -> (i32, Option<Lit>) {
        let Some(k) = key(from) else { return (from + 1, None) };
        ((from + 1..to).find(|&i| key(i) != Some(k)).unwrap_or(to), Some(k))
    }

    /// The resize handle at (`x`, `y`) of a window `w` x `h` whose band is `band` wide, each way -1 toward the left or
    /// top, 1 toward the right or bottom: `None` off the band. A corner reaches twice the band along each side.
    pub fn grip(x: i32, y: i32, w: i32, h: i32, band: i32) -> Option<(i8, i8)> {
        let side = |p: i32, size: i32, reach: i32| if p < reach { -1 } else if p >= size - reach { 1 } else { 0 };
        match (side(x, w, band), side(y, h, band)) {
            (0, 0) => None,
            (0, dy) => Some((side(x, w, 2 * band), dy)),
            (dx, _) => Some((dx, side(y, h, 2 * band))),
        }
    }

    /// The size to paint the band at ahead of a resize from `w` x `h` to `to`, when a side shrinks: DWM shows the old
    /// pixels cut to the new size for a frame before the window paints again. A side that grows keeps its band where it
    /// is meanwhile.
    pub fn ahead(w: i32, h: i32, to: (i32, i32)) -> Option<(i32, i32)> {
        (to.0 < w || to.1 < h).then(|| (to.0.min(w), to.1.min(h)))
    }

    /// The contour's outer octagon in window coordinates: left, top, right, bottom and the chamfer.
    struct Shape {
        l: f32,
        t: f32,
        r: f32,
        b: f32,
        k: f32,
    }

    impl Shape {
        fn new(w: i32, h: i32, g: &Geometry) -> Self {
            let m = g.band as f32;
            Self { l: m - g.out, t: m - g.out, r: w as f32 - m + g.out, b: h as f32 - m + g.out, k: g.cut }
        }

        /// How far pixel column `x` is along its side past the nearest chamfer, and half the side's length so.
        fn along_x(&self, x: i32) -> (f32, f32) {
            let x = x as f32 + 0.5;
            ((x - self.l).min(self.r - x) - self.k, (self.r - self.l) / 2.0 - self.k)
        }

        fn along_y(&self, y: i32) -> (f32, f32) {
            let y = y as f32 + 0.5;
            ((y - self.t).min(self.b - y) - self.k, (self.b - self.t) / 2.0 - self.k)
        }

        /// Pixel (`x`, `y`) of the band, antialiased against the octagon's sides and chamfers, its place's light given
        /// when known.
        fn shade(&self, x: i32, y: i32, variant: u32, g: &Geometry, look: &Look, lit: Option<Lit>) -> u32 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let sides = [px - self.l, py - self.t, self.r - px, self.b - py];
            let chamfers = [sides[0] + sides[1], sides[2] + sides[1], sides[0] + sides[3], sides[2] + sides[3]].map(|d| (d - self.k) / SQRT_2);
            let depth = sides.iter().chain(&chamfers).fold(f32::MAX, |a, &d| a.min(d));
            if !(-1.0..=g.bracket.max(g.line) + 1.0).contains(&depth) {
                return 0;
            }
            let (colour, alpha, cover) = lit.unwrap_or_else(|| lights(if sides[1].min(sides[3]) < sides[0].min(sides[2]) { self.along_x(x) } else { self.along_y(y) }, variant, g, look));
            let stroke = |thick: f32| (depth + 0.5).min(thick - depth + 0.5).clamp(0.0, 1.0);
            over((look.bracket.0, look.bracket.1 * cover * stroke(g.bracket)), (colour, alpha * stroke(g.line)))
        }
    }

    /// The line's colour and opacity at a place, and how much of the bracket covers it.
    type Lit = (u32, f32, f32);

    /// The light at `along` of a side `half` long each way.
    fn lights((along, half): (f32, f32), variant: u32, g: &Geometry, look: &Look) -> Lit {
        let mut line = look.line;
        if look.run > 0.0 || look.head > 0.0 {
            let reach = half * look.run;
            if variant == OUTER_BEVELS && along > reach {
                line = (look.unlit, 1.0);
            }
            let glow = (1.0 - (reach - along).abs() / (g.arm * GLOW)).clamp(0.0, 1.0) * look.head;
            if glow > 0.0 {
                line = (mix(line.0, look.glare, glow * GLARE), (line.1 + glow).min(1.0));
            }
        }
        let cover = if look.bracket.1 > 0.0 { (look.arm - along + 0.5).clamp(0.0, 1.0) } else { 0.0 };
        (line.0, line.1, cover)
    }

    /// Premultiplied BGRA of COLORREF `top` over `under`, each with its opacity.
    fn over(top: (u32, f32), under: (u32, f32)) -> u32 {
        let (ta, ua) = (top.1, under.1 * (1.0 - top.1));
        let a = ta + ua;
        if a <= 0.0 {
            return 0;
        }
        // rounded by adding a half: all of it is positive, and this path runs for every pixel shaded
        let ch = |s: u32| ((top.0 >> s & 0xFF) as f32 * ta + (under.0 >> s & 0xFF) as f32 * ua + 0.5).min(255.0) as u32;
        ((a * 255.0 + 0.5).min(255.0) as u32) << 24 | ch(0) << 16 | ch(8) << 8 | ch(16)
    }

    fn smooth(x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    }

    fn ease_out(x: f32) -> f32 {
        1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
    }

    #[cfg(test)]
    mod tests {
        use super::super::{OUTER_BRACKETS, tests::theme};
        use super::*;

        const ON: u32 = 0x2F14E0;
        const OFF: u32 = 0x3D3C3E;

        fn alpha(p: u32) -> u32 {
            p >> 24
        }

        /// The band painted pixel by pixel, as `paint` lays it out.
        fn each(w: i32, h: i32, variant: u32, g: &Geometry, look: &Look) -> Vec<u32> {
            let s = Shape::new(w, h, g);
            let m = g.band;
            let mut out = Vec::new();
            for y0 in [0, h - m] {
                out.extend((y0..y0 + m).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| s.shade(x, y, variant, g, look, None)));
            }
            for x0 in [0, w - m] {
                out.extend((m..h - m).flat_map(|y| (x0..x0 + m).map(move |x| (x, y))).map(|(x, y)| s.shade(x, y, variant, g, look, None)));
            }
            out
        }

        fn painted(w: i32, h: i32, variant: u32, g: &Geometry, look: &Look) -> Vec<u32> {
            let mut px = vec![u32::MAX; len(w, h, g.band)];
            paint(&mut px, w, h, variant, g, look);
            px
        }

        #[test]
        fn the_band_holds_the_contour_at_every_scale() {
            // dpi, the band Windows gives, then the gap, the brackets, their line and the chamfer
            for (dpi, band, gap, bracket, line, cut) in [(96, 8, 3.0, 3.0, 1.0, 6.0), (120, 9, 4.0, 4.0, 1.0, 8.0), (144, 11, 4.0, 5.0, 2.0, 9.0), (192, 13, 6.0, 6.0, 2.0, 12.0), (288, 18, 8.0, 9.0, 3.0, 18.0)] {
                let g = geometry(OUTER_BRACKETS, dpi, band);
                assert_eq!((g.out - g.bracket, g.bracket, g.line, g.cut), (gap, bracket, line, cut), "{dpi}");
            }
            let bevels = geometry(OUTER_BEVELS, 96, 8);
            assert_eq!((bevels.line, bevels.out - bevels.line), (2.0, 4.0), "a 2 px line, a 4 px gap");
        }

        #[test]
        fn the_contour_never_eats_its_gap() {
            for variant in [OUTER_BEVELS, OUTER_BRACKETS] {
                for dpi in (96..=480).step_by(24) {
                    for band in 3..=30 {
                        let g = geometry(variant, dpi, band);
                        assert!(g.out <= band as f32 - 1.0 && g.out - g.bracket.max(g.line) >= 1.0, "{variant} {dpi} {band} {g:?}");
                        assert!(2.0 * g.out - g.cut - g.bracket * SQRT_2 >= SQRT_2 - 1e-3, "the chamfer's inner edge clears the corner: {g:?}");
                    }
                }
            }
        }

        #[test]
        fn copied_columns_match_the_shading() {
            let f = theme();
            for variant in [OUTER_BEVELS, OUTER_BRACKETS] {
                for (dpi, band) in [(96, 8), (144, 11)] {
                    let g = geometry(variant, dpi, band);
                    let looks = [rest(variant, &g, ON, OFF, true), rest(variant, &g, ON, OFF, false), focus(variant, &g, &f, ON, OFF, 0.15), focus(variant, &g, &f, ON, OFF, 0.45), focus(variant, &g, &f, ON, OFF, 0.8)];
                    for look in looks {
                        assert_eq!(painted(420, 310, variant, &g, &look), each(420, 310, variant, &g, &look), "{variant} {dpi} {look:?}");
                    }
                }
            }
        }

        #[test]
        fn the_gap_is_see_through_and_the_contour_drawn() {
            let (w, h) = (400, 300);
            let g = geometry(OUTER_BRACKETS, 96, 8);
            let px = painted(w, h, OUTER_BRACKETS, &g, &rest(OUTER_BRACKETS, &g, ON, OFF, true));
            let column = |x: usize| (0..8).map(|y| alpha(px[y * w as usize + x])).collect::<Vec<_>>();
            assert_eq!(column(200), [0, 0, 153, 0, 0, 0, 0, 0], "mid side: the thin line, then the gap");
            assert_eq!(column(20), [0, 0, 255, 255, 255, 0, 0, 0], "by a corner: the bracket, then 3 px of gap");
            assert_eq!(px[2 * w as usize + 2], 0, "the corner is cut");
            let g = geometry(OUTER_BEVELS, 96, 8);
            let px = painted(w, h, OUTER_BEVELS, &g, &rest(OUTER_BEVELS, &g, ON, OFF, false));
            assert_eq!((0..8).map(|y| px[y * w as usize + 200]).collect::<Vec<_>>(), [0, 0, 0xFF3E3C3D, 0xFF3E3C3D, 0, 0, 0, 0], "2 px in the unlit edge, 4 px of gap");
        }

        #[test]
        fn the_focus_ends_on_the_rest_in_front() {
            let f = theme();
            for variant in [OUTER_BEVELS, OUTER_BRACKETS] {
                let g = geometry(variant, 120, 9);
                let start = painted(300, 200, variant, &g, &focus(variant, &g, &f, ON, OFF, 0.0));
                assert!(start != painted(300, 200, variant, &g, &rest(variant, &g, ON, OFF, true)));
                assert_eq!(painted(300, 200, variant, &g, &focus(variant, &g, &f, ON, OFF, 1.0)), painted(300, 200, variant, &g, &rest(variant, &g, ON, OFF, true)), "{variant}");
            }
            assert_eq!((share(&f, 360.0), share(&f, 720.0)), (Some(0.5), None));
            assert_eq!(share(&Focus { variant: focus::OFF, ..f }, 10.0), None, "the focus off plays nothing");
            let odd = Focus { runs: [f32::NAN, f32::INFINITY], ..f };
            let g = geometry(OUTER_BRACKETS, 96, 8);
            (0..=10).for_each(|i| _ = focus(OUTER_BRACKETS, &g, &odd, ON, OFF, i as f32 / 10.0));
            assert!(!odd.finite() && f.finite());
        }

        #[test]
        fn a_window_without_its_band_draws_the_closest_contour_on_its_edge() {
            use super::super::{CORNERS, HALO, LINE, inner, outside};
            assert_eq!([inner(OUTER_BRACKETS), inner(OUTER_BEVELS), inner(HALO)], [CORNERS, LINE, HALO]);
            assert!(!outside(inner(OUTER_BRACKETS)) && !outside(inner(OUTER_BEVELS)));
        }

        #[test]
        fn the_band_resizes_from_the_side_or_corner_under_it() {
            let at = |x, y| grip(x, y, 400, 300, 8);
            assert_eq!([at(200, 150), at(8, 8), at(391, 291)], [None; 3], "inside the band");
            assert_eq!([at(0, 150), at(399, 150), at(200, 0), at(200, 299)], [Some((-1, 0)), Some((1, 0)), Some((0, -1)), Some((0, 1))]);
            assert_eq!([at(2, 2), at(12, 3), at(3, 290), at(395, 284)], [Some((-1, -1)), Some((-1, -1)), Some((-1, 1)), Some((1, 1))]);
        }

        #[test]
        fn only_a_shrinking_side_is_painted_ahead() {
            assert_eq!(ahead(800, 600, (820, 600)), None);
            assert_eq!(ahead(800, 600, (780, 610)), Some((780, 600)));
            assert_eq!(ahead(800, 600, (800, 590)), Some((800, 590)));
            assert_eq!(len(16, 100, 8), 0, "too narrow for its band");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn theme() -> Focus {
        Focus {
            variant: focus::BRACKETS,
            ms: 720.0,
            accent: 0x2F14E0,
            accent2: 0xE0D000,
            line: 2.0,
            arm: 8.0,
            far: 8.0,
            gas: [5.0, 0.3],
            cells: 4,
            drawn: [0.4, 0.6],
            runs: [0.25, 0.6],
            show: Keys::of([[0.0, 0.0, 0.0], [0.25, 1.0, 0.0], [0.7, 1.0, 0.0], [1.0, 0.0, 0.0]]),
            pulse: Keys::of([[0.0, 0.0, 0.0], [0.2, 1.0, 0.0], [0.45, 0.25, 0.0], [0.7, 1.0, 0.0], [1.0, 0.0, 0.0]]),
            strike: Keys::of([[0.0, 1.0, 0.15], [0.2, 1.0, 0.45], [0.36, 1.0, 1.0], [1.0, 0.0, 1.0]]),
            lit: Keys::default(),
            arrive: [0.2, 0.8, 0.2, 1.0],
            settle: [0.34, 1.3, 0.5, 1.0],
        }
    }

    fn inside(p: &Piece, w: f32, h: f32) -> bool {
        let [x, y, bw, bh] = p.band;
        x >= -0.01 && y >= -0.01 && x + bw <= w + 0.01 && y + bh <= h + 0.01 && bw > 0.0 && bh > 0.0
    }

    #[test]
    fn every_focus_choice_plays_inside_the_window_and_ends_dark() {
        for variant in [focus::BRACKETS, focus::STEPPED, focus::BAR, focus::HALO] {
            let f = Focus { variant, ..theme() };
            let ring = ring(&f, 800.0, 600.0, 1.5);
            assert!(!ring.is_empty(), "{variant}");
            for p in &ring {
                assert!(inside(p, 800.0, 600.0), "{variant} {p:?}");
                assert!(p.poses.windows(2).all(|k| k[0].at <= k[1].at), "{variant}");
                assert_eq!(p.poses.last().map(|q| q.show), Some(0.0), "{variant} leaves nothing behind");
            }
        }
        assert!(ring(&Focus { variant: focus::OFF, ..theme() }, 800.0, 600.0, 1.0).is_empty());
    }

    #[test]
    fn every_contour_stays_on_the_edge_and_differs() {
        let f = theme();
        let of = |v: u32, active: bool, w: f32| {
            let mut out = Vec::new();
            rest(&mut out, v, &f, 0x303030, active, w, 480.0, 1.25);
            out
        };
        let all: Vec<Vec<Bar>> = [LINE, BRACKETS, CORNERS, STEPPED, BAR, HALO].iter().map(|&v| of(v, true, 640.0)).collect();
        for (i, v) in all.iter().enumerate() {
            assert!(!v.is_empty());
            let [x, y, w, h] = [0.0, 0.0, 640.0, 480.0];
            assert!(v.iter().all(|b| b.band[0] >= x && b.band[1] >= y && b.band[0] + b.band[2] <= w + 0.01 && b.band[1] + b.band[3] <= h + 0.01), "{i}");
            // nothing reaches further in than a tube's glow
            assert!(v.iter().all(|b| b.band[2] <= 12.0 || b.band[3] <= 12.0), "{i}");
            assert!(all[i + 1..].iter().all(|o| o != v));
            let v = [LINE, BRACKETS, CORNERS, STEPPED, BAR, HALO][i];
            assert_eq!(of(v, false, 900.0).len(), all[i].len(), "a resize or a change of focus moves the same bars");
        }
        assert!(of(SYSTEM, true, 640.0).is_empty());
        let dim = of(BAR, false, 640.0);
        assert!(dim.iter().all(|b| b.colour == 0x303030 || b.alpha == 0.0), "an inactive window shows no accent");
    }

    #[test]
    fn corners_are_the_brackets_without_their_line() {
        let f = theme();
        let of = |v: u32| {
            let mut out = Vec::new();
            rest(&mut out, v, &f, 0x303030, true, 640.0, 480.0, 1.25);
            out
        };
        let brackets: Vec<Bar> = of(BRACKETS).into_iter().filter(|b| b.alpha == 1.0).collect();
        assert_eq!(of(CORNERS), brackets);
        assert!(NAMES.get(CORNERS as usize).is_none(), "not offered in the settings");
    }

    #[test]
    fn the_edge_lights_by_its_keys() {
        let mut f = theme();
        assert_eq!((lit(&f, 0.5), lit(&f, 1.0)), (0.5, 1.0));
        f.lit = Keys::of([[0.0, 0.2, 0.0], [0.5, 0.6, 0.0], [0.9, 1.0, 0.0]]);
        assert_eq!((lit(&f, 0.1), lit(&f, 0.6), lit(&f, 1.0)), (0.2, 0.6, 1.0));
        assert_eq!(mix(0x000000, 0x0A1428, 0.5), 0x050A14);
    }
}
