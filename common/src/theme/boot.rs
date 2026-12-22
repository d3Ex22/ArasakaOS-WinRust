//! The start-ups staged as scenes: what happens when, as shares of the whole, and how large, in pixels at 1080 lines.
use super::{Keys, Parts};

/// How many times the motion scale's whole sequence `variant` lasts.
pub fn boot_length(variant: &str) -> f32 {
    match variant {
        "post" => 2.7,
        "ignite" | "materializeAlt" => 2.25,
        "materialize" => 1.6,
        _ => 1.0,
    }
}

/// When the picture's bands play in the start-up `variant`, from and for how long in shares of it: Materialize alt.
/// strikes the neon sign first, then plays them at Materialize's pace to its end.
pub fn bands_run(variant: &str) -> (f32, f32) {
    match variant {
        "materializeAlt" => {
            let long = boot_length("materialize") / boot_length(variant);
            (1.0 - long, long)
        }
        _ => (0.0, 1.0),
    }
}

/// `p` of the start-up in the bands' own time, by their `run`.
pub fn in_bands((from, long): (f32, f32), p: f32) -> f32 {
    (p - from) / long
}

/// A moment `p` of the bands' own time in the start-up's; their first key holds from the start-up's start.
pub fn of_bands((from, long): (f32, f32), p: f32) -> f32 {
    if p > 0.0 { from + p * long } else { 0.0 }
}

/// When each element comes in and for how long; the rail's buttons and the gauges follow each other by `step`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cues {
    pub parts: Parts<(f32, f32)>,
    pub step: f32,
    pub dock: (f32, f32),
    /// The picture, and the other screens' whole.
    pub wall: (f32, f32),
    /// The moment that shows the scene best, for a still of it.
    pub still: f32,
}

/// The cues of the start-ups that bring each element in themselves.
pub fn boot_cues(variant: &str) -> Option<&'static Cues> {
    match variant {
        "post" => Some(&POST_CUES),
        "ignite" => Some(&IGNITE_CUES),
        _ => None,
    }
}

const POST_CUES: Cues = Cues {
    parts: Parts { tray: (0.71, 0.07), clock: (0.77, 0.07), gauge: (0.8, 0.05), button: (0.83, 0.05), acts: (0.865, 0.05), player: (0.885, 0.06) },
    step: 0.006,
    dock: (0.74, 0.07),
    wall: (0.66, 0.11),
    still: 0.27,
};

const IGNITE_CUES: Cues = Cues {
    parts: Parts { clock: (0.5, 0.06), tray: (0.53, 0.07), button: (0.55, 0.06), gauge: (0.57, 0.16), acts: (0.62, 0.06), player: (0.65, 0.07) },
    step: 0.007,
    dock: (0.59, 0.07),
    wall: (0.45, 0.3),
    still: 0.58,
};

/// The POST: a Linux-like boot log.
pub struct PostDims {
    /// The type's size, and the margin around the log.
    pub px: f32,
    pub margin: f32,
    /// The log's lines, the lines of one page, and the one the boot stops on.
    pub lines: usize,
    pub page: usize,
    pub fault: usize,
    /// How many lines are out.
    pub rows: Keys,
    /// While the boot is stuck, from and until, what is left of the other lines' light; the light behind that line.
    pub hush: (f32, f32, f32),
    pub alarm: f32,
    /// The cursor is on, then off, for this long.
    pub blink: f32,
    /// The screen is cleared; then a name is typed at the prompt.
    pub clear: f32,
    pub typed: (f32, f32),
    /// A status line's columns: its bracket, the status, the other bracket, the text; a kernel line's text.
    pub columns: (usize, usize, usize, usize),
    pub stamp: usize,
    /// The memory dump at the right: its width in letters, how many lines it runs and rests, and its light.
    pub dump: (usize, usize, usize),
    pub faint: f32,
    /// The share of kernel lines, then among the others those below each: failed, slow, starting.
    pub kernel: f32,
    pub odds: (f32, f32, f32),
    /// The kernel's clock, in seconds: at its first line, and a line's step.
    pub clock: (f32, f32),
    /// The base of the dump's digits, and the largest of the small numbers.
    pub hex: u32,
    pub small: usize,
    /// From one unit of the log to the next, so that all have their turn.
    pub stride: usize,
    /// The picture's rows, how dark it stays until the desktop is whole, and when it lights up.
    pub wall_rows: f32,
    pub shade: f32,
    pub light: (f32, f32),
    /// An element's frame is drawn in this share of its time, then it fills in this many steps; its name's size,
    /// and the room around the element.
    pub frame: f32,
    pub fill: f32,
    pub label: f32,
    pub room: f32,
    /// The console over the desktop: its width in letters and its plate's opacity, its names' column, its bars'
    /// length and what a full one counts, and when it closes.
    pub console: (f32, f32),
    pub name: usize,
    pub bar: usize,
    pub whole: usize,
    pub close: (f32, f32),
}

pub const POST: PostDims = PostDims {
    px: 12.5,
    margin: 18.0,
    lines: 476,
    page: 64,
    fault: 219,
    rows: &[
        (0.0, 0.0), (0.03, 0.0), (0.032, 1.0), (0.048, 2.0), (0.06, 4.0), (0.078, 5.0), (0.085, 8.0), (0.1, 9.0), (0.108, 13.0), (0.122, 14.0),
        (0.135, 41.0), (0.15, 43.0), (0.172, 94.0), (0.186, 96.0), (0.208, 150.0), (0.215, 151.0), (0.238, 205.0), (0.252, 207.0), (0.262, 216.0), (0.27, 219.0),
        (0.282, 219.0), (0.283, 220.0), (0.355, 220.0), (0.356, 221.0), (0.376, 221.0), (0.377, 222.0), (0.396, 222.0), (0.397, 224.0),
        (0.412, 225.0), (0.44, 268.0), (0.452, 270.0), (0.49, 372.0), (0.498, 374.0), (0.535, 470.0), (0.545, 472.0), (0.556, 476.0), (1.0, 476.0),
    ],
    hush: (0.283, 0.397, 0.4),
    alarm: 0.16,
    blink: 0.022,
    clear: 0.585,
    typed: (0.6, 0.03),
    columns: (0, 1, 7, 9),
    stamp: 15,
    dump: (60, 34, 15),
    faint: 0.35,
    kernel: 0.36,
    odds: (0.01, 0.04, 0.2),
    clock: (0.0004, 0.031),
    hex: 16,
    small: 32,
    stride: 29,
    wall_rows: 22.0,
    shade: 0.5,
    light: (0.93, 0.07),
    frame: 0.42,
    fill: 5.0,
    label: 11.0,
    room: 5.0,
    console: (64.0, 0.8),
    name: 30,
    bar: 18,
    whole: 100,
    close: (0.955, 0.035),
};

/// The emblem's tubes as the logo's picture has them, in its pixels.
pub struct SignDims {
    /// The picture's size, the ring's middle and radius, and each fruit's.
    pub size: (f32, f32),
    pub ring: (f32, f32, f32),
    pub fruits: [(f32, f32, f32); 3],
    /// The trunk and the two branches, from their foot.
    pub wood: [[(f32, f32); 2]; 3],
    /// Where the name starts and its middle, shares of the height.
    pub name: (f32, f32),
    /// A circle's sides.
    pub sides: usize,
}

pub const SIGN: SignDims = SignDims {
    size: (1049.0, 361.0),
    ring: (525.0, 101.0, 94.0),
    fruits: [(473.0, 93.0, 31.0), (525.0, 49.0, 31.0), (577.0, 93.0, 31.0)],
    wood: [[(525.0, 184.0), (525.0, 80.0)], [(525.0, 146.0), (497.0, 118.0)], [(525.0, 146.0), (553.0, 118.0)]],
    name: (0.6, 0.82),
    sides: 72,
};

/// The ignition: a neon sign strikes and lights the desktop.
pub struct IgniteDims {
    /// The sign's width, its gap to the script beside it, and the script's size against it.
    pub wide: f32,
    pub gap: f32,
    pub script: f32,
    /// The spark draws the ring, then the wood, then the fruits.
    pub ring: (f32, f32),
    pub wood: (f32, f32),
    pub fruits: (f32, f32),
    /// From the middle of the name to its ends, sparks light its letters' glass.
    pub name: (f32, f32),
    /// The tube's width, its glow's behind the spark, its light unlit, and the share of it still hot; the spark's core
    /// and halo.
    pub tube: (f32, f32, f32, f32),
    pub spark: (f32, f32),
    /// The sign's strike, then the script's: levels held in turn.
    pub strike: Keys,
    pub script_strike: Keys,
    /// The halo's reach and light, and where it falls to what; the glow baked around the letters, far and near.
    pub halo: (f32, f32),
    pub halo_fall: (f32, f32),
    pub glow: (f32, f32),
    /// The lit tube: how far to white it goes.
    pub white: u32,
    pub heat: f32,
    /// The circuit lines: how long the light travels, its bright tail, their width and light, the pads' radius.
    pub travel: f32,
    pub tail: f32,
    pub wire: (f32, f32),
    pub pad: f32,
    /// Where the lines to the picture's parts end, in shares of the screen, when the light gets there, and the share of
    /// its straight way each goes before it turns.
    pub sectors: [(f32, f32, f32, f32); 16],
    /// A pool of light: its radius as it opens and once open, in shares of the screen's width, and how long it takes;
    /// where its light starts to fall and how much is there.
    pub pool: (f32, f32, f32),
    pub pool_rim: (f32, f32),
    /// The side it is drawn at, then stretched.
    pub pool_px: f32,
    /// The last of the dark leaves; the surge, the dark it lets back; the sign and the lines leave.
    pub rest: (f32, f32),
    pub surge: Keys,
    pub leave: (f32, f32),
    /// The one element that hesitates: its levels, held in turn, in shares of its own time.
    pub falter: Keys,
}

pub const IGNITE: IgniteDims = IgniteDims {
    wide: 600.0,
    gap: 56.0,
    script: 0.94,
    ring: (0.025, 0.095),
    wood: (0.105, 0.035),
    fruits: (0.13, 0.04),
    name: (0.115, 0.055),
    tube: (2.0, 8.0, 0.42, 0.09),
    spark: (3.5, 22.0),
    strike: &[
        (0.0, 0.0), (0.188, 0.85), (0.194, 0.12), (0.199, 0.5), (0.207, 0.0),
        (0.25, 0.65), (0.2535, 0.0), (0.2615, 1.0), (0.266, 0.22), (0.2735, 0.8), (0.279, 1.0),
    ],
    script_strike: &[(0.0, 0.0), (0.302, 0.7), (0.308, 0.0), (0.338, 1.0), (0.343, 0.3), (0.35, 1.0)],
    halo: (620.0, 0.26),
    halo_fall: (0.4, 0.3),
    glow: (22.0, 5.0),
    white: 0xFFFFFF,
    heat: 0.62,
    travel: 0.13,
    tail: 150.0,
    wire: (1.5, 0.42),
    pad: 4.0,
    sectors: [
        (0.36, 0.26, 0.44, 0.3), (0.64, 0.74, 0.452, 0.6), (0.69, 0.22, 0.47, 0.45), (0.3, 0.7, 0.482, 0.7),
        (0.2, 0.34, 0.5, 0.55), (0.83, 0.6, 0.508, 0.35), (0.5, 0.06, 0.522, 0.5), (0.5, 0.95, 0.534, 0.4),
        (0.08, 0.58, 0.55, 0.2), (0.93, 0.4, 0.556, 0.75), (0.16, 0.9, 0.574, 0.6), (0.84, 0.92, 0.588, 0.5),
        (0.88, 0.08, 0.6, 0.3), (0.12, 0.1, 0.606, 0.65), (0.98, 0.76, 0.63, 0.5), (0.02, 0.8, 0.642, 0.4),
    ],
    pool: (0.04, 0.21, 0.15),
    pool_rim: (0.45, 0.8),
    pool_px: 256.0,
    rest: (0.7, 0.1),
    surge: &[(0.0, 0.0), (0.8, 0.0), (0.825, 0.22), (0.855, 0.04), (0.9, 0.0), (1.0, 0.0)],
    leave: (0.855, 0.12),
    falter: &[(0.0, 0.0), (0.06, 0.6), (0.11, 0.0), (0.44, 0.35), (0.48, 0.0), (0.7, 0.9), (0.76, 0.4), (0.81, 1.0)],
};

/// A strip of the materialized picture out of its place: its top and its height in bands, its sides in shares of the
/// width, and how far it is thrown across and down from each moment on.
pub struct Tear {
    pub top: f32,
    pub tall: f32,
    pub sides: (f32, f32),
    pub keys: &'static [(f32, f32, f32)],
}

/// A band that stops before the edge or has a hole: its top and its height in bands, and from where to where it stays
/// black from each moment on, in shares of the width.
pub struct Cut {
    pub top: f32,
    pub tall: f32,
    pub keys: &'static [(f32, f32, f32)],
}

/// The strips thrown and the bands cut, set once by hand; every one ends in place.
pub const TEARS: [Tear; 12] = [
    // near the top, two strips to the right, back in two jerks
    Tear { top: 2.0, tall: 0.45, sides: (0.0, 1.0), keys: &[(0.0, 58.0, 0.0), (0.6, 22.0, 0.0), (0.64, 0.0, 0.0)] },
    Tear { top: 2.45, tall: 0.9, sides: (0.0, 1.0), keys: &[(0.0, 128.0, 0.0), (0.585, 46.0, 0.0), (0.64, 0.0, 0.0)] },
    // to the left, the last strip on half the width only
    Tear { top: 7.2, tall: 0.6, sides: (0.0, 1.0), keys: &[(0.0, -74.0, 0.0), (0.69, -18.0, 0.0), (0.715, 0.0, 0.0)] },
    Tear { top: 7.8, tall: 1.1, sides: (0.0, 1.0), keys: &[(0.0, -168.0, 0.0), (0.66, -96.0, 0.0), (0.7, 14.0, 0.0), (0.715, 0.0, 0.0)] },
    Tear { top: 8.9, tall: 0.35, sides: (0.0, 0.56), keys: &[(0.0, -48.0, 0.0), (0.715, 0.0, 0.0)] },
    // the wrong piece of the picture, then the right one
    Tear { top: 11.6, tall: 0.8, sides: (0.0, 1.0), keys: &[(0.0, 0.0, -236.0), (0.63, 64.0, 0.0), (0.665, 0.0, 0.0)] },
    Tear { top: 12.4, tall: 0.5, sides: (0.34, 1.0), keys: &[(0.0, 40.0, 310.0), (0.65, 0.0, 0.0)] },
    // low, the widest throw
    Tear { top: 15.8, tall: 0.4, sides: (0.0, 1.0), keys: &[(0.0, 70.0, 0.0), (0.77, 24.0, 0.0), (0.8, 0.0, 0.0)] },
    Tear { top: 16.2, tall: 1.2, sides: (0.0, 1.0), keys: &[(0.0, 214.0, 0.0), (0.735, 122.0, 0.0), (0.775, 30.0, 0.0), (0.8, 0.0, 0.0)] },
    // the stubborn one, alone after all the others
    Tear { top: 20.1, tall: 0.35, sides: (0.0, 1.0), keys: &[(0.0, -52.0, 0.0), (0.83, -38.0, 0.0), (0.935, 0.0, 0.0)] },
    Tear { top: 20.45, tall: 0.95, sides: (0.0, 1.0), keys: &[(0.0, -190.0, 0.0), (0.79, -118.0, 0.0), (0.9, -140.0, 0.0), (0.935, 0.0, 0.0)] },
    Tear { top: 21.4, tall: 0.3, sides: (0.0, 0.7), keys: &[(0.0, -64.0, 0.0), (0.85, 0.0, 0.0)] },
];

pub const CUTS: [Cut; 6] = [
    Cut { top: 1.0, tall: 1.0, keys: &[(0.0, 0.62, 1.0), (0.46, 0.83, 1.0), (0.54, 1.0, 1.0)] },
    Cut { top: 5.0, tall: 1.0, keys: &[(0.0, 0.36, 0.55), (0.55, 0.41, 0.5), (0.62, 0.0, 0.0)] },
    Cut { top: 10.0, tall: 1.0, keys: &[(0.0, 0.44, 1.0), (0.56, 0.71, 1.0), (0.64, 0.93, 1.0), (0.68, 1.0, 1.0)] },
    Cut { top: 14.0, tall: 1.0, keys: &[(0.0, 0.0, 0.48), (0.63, 0.0, 0.31), (0.71, 0.0, 0.0)] },
    Cut { top: 18.5, tall: 0.5, keys: &[(0.0, 0.58, 1.0), (0.69, 0.78, 1.0), (0.76, 1.0, 1.0)] },
    Cut { top: 22.0, tall: 1.0, keys: &[(0.0, 0.0, 0.36), (0.74, 0.0, 0.15), (0.84, 0.0, 0.0)] },
];

pub struct BandDims {
    /// The bands the picture resolves in, how far the last one lags, and their edges' opacity.
    pub count: f32,
    pub lag: f32,
    pub edge: f32,
    /// A strip thrown farther than `far` has its colours part, by this share of the throw; their opacity, the width of
    /// the fringes at its end and its wash.
    pub far: f32,
    pub apart: f32,
    pub ghost: f32,
    pub fringe: f32,
    pub wash: f32,
}

pub const BANDS: BandDims = BandDims { count: 24.0, lag: 0.4, edge: 0.5, far: 60.0, apart: 0.1, ghost: 0.55, fringe: 5.0, wash: 0.06 };

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_torn_bands_all_end_in_place() {
        for t in TEARS {
            let last = t.keys[t.keys.len() - 1];
            assert_eq!((last.1, last.2), (0.0, 0.0), "the strip at {} stays thrown", t.top);
            assert!(last.0 < 1.0 && t.keys.windows(2).all(|k| k[0].0 < k[1].0));
            assert!(t.top + t.tall <= BANDS.count);
        }
        for c in CUTS {
            let last = c.keys[c.keys.len() - 1];
            assert_eq!(last.1, last.2, "the band at {} stays cut", c.top);
        }
    }

    #[test]
    fn the_alt_bands_open_on_the_struck_sign_and_end_with_the_scene() {
        assert_eq!(bands_run("materialize"), (0.0, 1.0));
        let run = bands_run("materializeAlt");
        assert!((run.1 * boot_length("materializeAlt") - boot_length("materialize")).abs() < 1e-5);
        assert!((of_bands(run, 1.0) - 1.0).abs() < 1e-6 && (in_bands(run, of_bands(run, 0.5)) - 0.5).abs() < 1e-6);
        let opens = crate::theme::global().effects().cover_bands[1].0;
        assert!(of_bands(run, opens) > IGNITE.script_strike[IGNITE.script_strike.len() - 1].0);
    }

    #[test]
    fn every_element_is_in_before_the_start_ends() {
        for c in [POST_CUES, IGNITE_CUES] {
            let (p, far) = (c.parts, 8.0 * c.step);
            for (from, long) in [p.clock, p.acts, p.player, p.tray, c.dock, c.wall, (p.button.0 + far, p.button.1), (p.gauge.0 + far, p.gauge.1)] {
                assert!(from + long < 0.98, "{from} + {long}");
            }
        }
        assert!(POST.rows.windows(2).all(|k| k[0].0 < k[1].0 && k[0].1 <= k[1].1));
        assert_eq!(POST.rows[POST.rows.len() - 1].1 as usize, POST.lines);
    }
}
