//! How a popup opens: shares of its time, and sizes in pixels.
use super::{Bezier, Keys, Look};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct OpeningDims {
    /// The line it opens from, the outline the line leaves, the line a split throws to both sides.
    pub line: f32,
    pub outline: f32,
    pub halves: f32,
    /// The line runs along the edge until this share, the panel comes out of it after; the front's light holds until
    /// this share of that.
    pub runs: f32,
    pub front: f32,
    /// The split: its line stands up until this share, its halves' light goes over this many times the opening's end.
    pub stands: f32,
    pub melts: f32,
    /// An empty menu's outline: along the edge, up both sides, closed across.
    pub traced: (f32, f32, f32),
    /// How far a fade slides, when the panel has surfaced, the light that crosses it as widths and how bright, and the light
    /// a wipe cools from.
    pub fade: f32,
    pub surfaces: f32,
    pub reads: &'static [(f32, f32)],
    pub wipe: f32,
    /// The rows' times in an opening of `rows_of` ms: after an opening in two times, after an outline, after the others,
    /// how much of their stagger is left after an outline, between two of them and each one's own.
    pub rows_of: f32,
    pub rows_two: f32,
    pub rows_traced: f32,
    pub rows_after: f32,
    pub rows_hurry: f32,
    pub rows_step: f32,
    pub rows_ms: f32,
    /// A strike: the dark the panel stands in before the arc lights it, the highlight, the outline and the arc, held.
    pub dark: Keys,
    pub flash: Keys,
    pub lit: Keys,
    pub arc: Keys,
    pub arc_again: Keys,
    /// The arc's way: how far along it, and how far aside in shares of its length; its width and its glow's.
    pub zigzag: &'static [(f32, f32)],
    pub arc_w: f32,
    pub arc_glow: f32,
    /// A lens: the size it comes from, its opacity, the copies out of focus (how many, how far they spread, the turn from
    /// one to the next, how much larger the outer one is), how long they stay, how far its two colours stand apart and how much they show.
    pub lens_from: f32,
    pub lens: Keys,
    pub blur: (usize, f32, f32, f32),
    pub blurred: Keys,
    pub fringe: f32,
    pub fringe_keys: Keys,
    /// The dock coming out, in shares of its time: sliding along the edge on this curve, the tiles swaying this share of an icon
    /// against the way they go, as the keys say, each this much after the one in front of it and those at the back this
    /// much less; rising, the plate's way up (share of the time, share of its way left) as it comes, locks and bounces,
    /// then each tile from this share of an icon down in this long, one after the other from the pointer out.
    pub brakes: Bezier,
    pub sway: f32,
    pub sways: Keys,
    pub sway_step: f32,
    pub sway_back: f32,
    pub lifts: Keys,
    pub locked: f32,
    pub sunk: f32,
    pub tile: f32,
    pub tile_step: f32,
}

/// How many times the dock's base coming out as `variant` takes: more of it moves.
pub fn reveal_length(variant: &str) -> f32 {
    match variant {
        "slide" => 1.7,
        "rise" => 1.9,
        "float" => 1.4,
        _ => 1.0,
    }
}

impl Look {
    pub fn opening(&self) -> OpeningDims {
        OpeningDims {
            line: 4.0,
            outline: 1.0,
            halves: 6.0,
            runs: 0.36,
            front: 0.7,
            stands: 0.3,
            melts: 0.4,
            traced: (0.2, 0.22, 0.16),
            fade: 12.0,
            surfaces: 0.85,
            reads: &[(56.0, 0.1), (24.0, 0.16), (2.0, 1.0)],
            wipe: 0.6,
            rows_of: 450.0,
            rows_two: 260.0,
            rows_traced: 170.0,
            rows_after: 120.0,
            rows_hurry: 0.4,
            rows_step: 20.0,
            rows_ms: 250.0,
            dark: &[(0.0, 0.9), (0.13, 0.0), (0.36, 0.78), (0.43, 0.0)],
            flash: &[(0.0, 0.0), (0.13, 0.26), (0.2, 0.1), (0.36, 0.0), (0.43, 0.18), (0.56, 0.0)],
            lit: &[(0.0, 1.0), (0.07, 0.35), (0.13, 1.0), (0.36, 0.0), (0.43, 1.0), (0.78, 0.4), (0.92, 0.0)],
            arc: &[(0.0, 1.0), (0.07, 0.0)],
            arc_again: &[(0.0, 0.0), (0.1, 1.0), (0.2, 0.0)],
            zigzag: &[(0.0, 0.0), (0.13, 0.05), (0.21, -0.03), (0.38, 0.04), (0.46, -0.07), (0.63, 0.02), (0.71, 0.08), (0.86, -0.02), (1.0, 0.0)],
            arc_w: 2.0,
            arc_glow: 7.0,
            lens_from: 0.92,
            lens: &[(0.0, 0.0), (0.4, 1.0), (1.0, 1.0)],
            blur: (18, 6.0, 2.4, 0.07),
            blurred: &[(0.0, 1.0), (0.55, 1.0), (1.0, 0.0)],
            fringe: 9.0,
            fringe_keys: &[(0.0, 0.85)],
            brakes: [0.3, 0.6, 0.35, 1.0],
            sway: 0.34,
            sways: &[(0.0, 1.0), (0.3, 0.9), (0.56, -0.6), (0.74, 0.26), (0.88, -0.1), (1.0, 0.0)],
            sway_step: 0.006,
            sway_back: 0.5,
            lifts: &[(0.0, 1.0), (0.14, 0.9), (0.4, 0.0), (0.47, 0.07), (0.54, 0.0), (0.59, 0.02), (0.63, 0.0)],
            locked: 0.4,
            sunk: 0.8,
            tile: 0.34,
            tile_step: 0.04,
        }
    }
}
