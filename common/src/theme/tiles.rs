//! What a dock tile plays over itself when hovered, pressed, launched or calling: shares of its size and of its time.
use super::{Keys, Look};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TileDims {
    /// The accent bar's ticks (DIP), from which share of the hover they come, and how white the bar is as it runs.
    pub tick: f32,
    pub locks: f32,
    pub white: f32,
    /// The aim lines closing on a target, in shares of the tile, and the veil that goes as it locks.
    pub aim: f32,
    pub veil: f32,
    /// The light under a grown tile: how far past it on each side in shares of it, its height (DIP), its light.
    pub under: f32,
    pub under_h: f32,
    pub under_light: f32,
    /// A reflection on glass: its band in shares of the tile, its light.
    pub gloss: f32,
    pub gloss_light: f32,
    /// A dip's swing: half turns before it stands.
    pub swing: f32,
    /// A print leaving a pressed tile: how much larger it gets, its width (DIP), how long the tile stays marked, the light
    /// of that; a second one starts this much later.
    pub print: f32,
    pub print_w: f32,
    pub marked: f32,
    pub mark: f32,
    pub next: f32,
    /// A tube's halo around its line: widths (DIP) and their light.
    pub halo: &'static [(f32, f32)],
    /// How far clamping brackets stand from the tile (DIP).
    pub clamp: f32,
    /// A loading line's trail in this many parts, and its head (DIP).
    pub trail: usize,
    pub head: f32,
    /// A spark going round a tile: how long it takes (ms), its length in shares of the way round.
    pub round_ms: f32,
    pub spark: f32,
    /// An icon not yet built: its light, the front's height (DIP).
    pub ghost: f32,
    pub front: f32,
    /// An alarm's line opens in this share of a beat and stays this bright between two; brackets come from this far (DIP).
    pub opens: f32,
    pub between: f32,
    pub thrown: f32,
    /// A failing tube: how far it shakes (DIP) where its light drops.
    pub shake: Keys,
    /// The second reflection: how far behind the first, in shares of a pass.
    pub again: f32,
    /// How many layers a tile leaves under itself as it rises.
    pub layers: usize,
}

impl Look {
    pub fn tiles(&self) -> TileDims {
        TileDims {
            tick: 5.0,
            locks: 0.75,
            white: 0.9,
            aim: 0.3,
            veil: 0.22,
            under: 0.12,
            under_h: 12.0,
            under_light: 0.75,
            gloss: 0.5,
            gloss_light: 0.34,
            swing: 3.0,
            print: 0.22,
            print_w: 2.0,
            marked: 0.45,
            mark: 0.5,
            next: 0.25,
            halo: &[(8.0, 0.12), (4.0, 0.3), (1.5, 1.0)],
            clamp: 9.0,
            trail: 6,
            head: 3.0,
            round_ms: 900.0,
            spark: 0.09,
            ghost: 0.2,
            front: 2.0,
            opens: 0.35,
            between: 0.3,
            thrown: 9.0,
            shake: &[(0.0, 0.0), (0.1, 1.5), (0.15, 0.0), (0.22, -1.0), (0.3, 0.0)],
            again: 0.22,
            layers: 3,
        }
    }
}
