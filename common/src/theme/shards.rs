//! A popup taken apart, coming or going: shares of its time and of its size, and sizes in DIP.
use super::{Bezier, Keys, Look};

/// Irregular numbers in 0..1: what makes two pieces differ, the same every time.
const UNEVEN: [f32; 11] = [0.52, 0.93, 0.18, 0.71, 0.04, 0.63, 0.86, 0.31, 0.99, 0.43, 0.12];

/// An irregular number in 0..1 for piece `i` at its moment `n`, another for each thing it is `about`.
pub fn uneven(i: usize, n: usize, about: usize) -> f32 {
    UNEVEN[(7 * i + 4 * (i / UNEVEN.len()) + 3 * n + 5 * about) % UNEVEN.len()]
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ShardDims {
    /// A thin line, a blade, a cursor, the lit tip of a comb's line.
    pub line: f32,
    pub blade: f32,
    pub cursor: f32,
    pub fringe: f32,
    /// A cut: the bands' heights, those of a popup lower than this (DIP), how far the signal throws one by the end, the
    /// light of the echo it leaves, those that linger, how bright and how thin they end, and from when.
    pub cut: &'static [f32],
    pub cut_low: &'static [f32],
    pub low: f32,
    pub stray: f32,
    pub echo: f32,
    pub linger: &'static [usize],
    pub lingers: f32,
    pub shreds: f32,
    pub last: f32,
    /// A tube letting go: the panel, its outline, the halo inside it as widths (DIP) and their light.
    pub dies: Keys,
    pub ions: Keys,
    pub halo: &'static [(f32, f32)],
    /// How white the edge of a blade or a wire is.
    pub white: f32,
    /// Planes of glass: how many behind the first, how much later each leaves, how far apart they come together from, and
    /// the light of those behind.
    pub planes: usize,
    pub plane_lag: f32,
    pub plane_gap: f32,
    pub plane: f32,
    pub far: f32,
    /// A blade or a wire closing: the panel is gone at this share, the line shrinks after it; a wire is drawn by this one.
    pub shut: f32,
    pub shuts: Bezier,
    pub drawn: f32,
    /// A ragged read: a band's height, the fewest and the most of them, how late the last one can start, its pace.
    pub band: f32,
    pub bands: (f32, f32),
    pub lag: f32,
    pub reads: Bezier,
    /// Squares: their side, how many across and down at most, how late the farthest lights, how long a square glows, how
    /// small it starts; packets: how far they land from their place, how many lie over a white line (an uneven number
    /// up to this).
    pub cell: f32,
    pub cells: (f32, f32),
    pub cell_lag: f32,
    pub cell_ms: f32,
    pub cell_from: f32,
    pub cell_glow: f32,
    pub packet: f32,
    pub packet_white: f32,
    /// A comb: its lines' height and how many at most, how far they come from, in shares of the width.
    pub comb: f32,
    pub combs: f32,
    pub comb_far: f32,
    /// A fill's trail behind its front: its width in shares of the panel's, its light at the front.
    pub trail: f32,
    pub trail_light: f32,
    /// A throw: how far past its place it goes, when it gets there, the copies after it and their light.
    pub past: f32,
    pub past_at: f32,
    pub copies: usize,
    pub copy: f32,
    /// A drop: from how high, when it lands, how far it bounces, the pool it lights.
    pub drop: f32,
    pub lands: f32,
    pub bounce: f32,
    pub pool: f32,
    /// A float: when, how far from its place (shares of the way it comes), its size and its light; then the light under it,
    /// and how bright that is at its heart.
    pub floats: &'static [(f32, f32, f32, f32)],
    pub rides: Keys,
    pub ride: f32,
}

impl Look {
    pub fn shards(&self) -> ShardDims {
        ShardDims {
            line: 2.0,
            blade: 3.0,
            cursor: 9.0,
            fringe: 6.0,
            cut: &[0.11, 0.04, 0.17, 0.07, 0.02, 0.2, 0.09, 0.05, 0.25],
            cut_low: &[0.3, 0.12, 0.36, 0.22],
            low: 160.0,
            stray: 0.16,
            echo: 0.35,
            linger: &[2, 6],
            lingers: 0.9,
            shreds: 0.3,
            last: 0.8,
            dies: &[(0.0, 1.0), (0.12, 0.15), (0.22, 0.95), (0.34, 0.3), (0.4, 1.0), (0.56, 0.0)],
            ions: &[(0.0, 0.0), (0.12, 1.0), (0.22, 0.25), (0.34, 1.0), (0.4, 0.35), (0.56, 1.0), (0.7, 0.4), (0.78, 0.75), (0.9, 0.2), (1.0, 0.0)],
            halo: &[(12.0, 0.06), (8.0, 0.09), (4.0, 0.2)],
            white: 0.35,
            planes: 2,
            plane_lag: 0.16,
            plane_gap: 0.2,
            plane: 0.4,
            far: 0.75,
            shut: 0.82,
            shuts: [0.65, 0.0, 0.6, 1.0],
            drawn: 0.3,
            band: 28.0,
            bands: (4.0, 18.0),
            lag: 0.4,
            reads: [0.3, 0.3, 0.7, 0.8],
            cell: 56.0,
            cells: (16.0, 5.0),
            cell_lag: 0.6,
            cell_ms: 0.4,
            cell_from: 0.3,
            cell_glow: 0.42,
            packet: 0.5,
            packet_white: 0.45,
            comb: 5.0,
            combs: 24.0,
            comb_far: 0.45,
            trail: 0.22,
            trail_light: 0.45,
            past: 0.05,
            past_at: 0.6,
            copies: 3,
            copy: 0.35,
            drop: 0.55,
            lands: 0.5,
            bounce: 0.1,
            pool: 1.0,
            floats: &[(0.0, 0.9, 0.86, 0.0), (0.42, -0.2, 1.012, 1.0), (0.68, 0.09, 0.997, 1.0), (0.86, -0.03, 1.0, 1.0), (1.0, 0.0, 1.0, 1.0)],
            rides: &[(0.0, 0.0), (0.3, 1.0), (0.5, 0.75), (0.68, 1.0), (1.0, 0.0)],
            ride: 0.6,
        }
    }
}
