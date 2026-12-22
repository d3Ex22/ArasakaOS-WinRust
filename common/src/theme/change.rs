//! What the changes of wallpaper play besides their own gesture: shares of the time and of the screen, sizes in pixels
//! at 1080 lines.
use super::{Keys, Look};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ChangeDims {
    /// The glitch: the odds and height of a shred kept from the frame before, from when no tear comes; the height of the
    /// tube's lines.
    pub kept: (f32, f32),
    pub spark: f32,
    pub spark_h: f32,
    /// The tear: the stubborn slice's place in the list, until when it holds, how far off it stands.
    pub stubborn: (f32, f32, f32),
    pub snap: f32,
    /// Its slices: the least height and what chance adds to it; how fine the dice are for their height and their sway;
    /// until when the last of them comes in.
    pub slice: (f32, f32),
    pub grains: (usize, usize),
    pub slices_in: f32,
    /// How far apart its red and cyan are, how far and how fast a slice sways, from which sway its edges are lit.
    pub parted: f32,
    pub sway: (f32, f32),
    pub lit_from: f32,
    /// The dark bar rolling over it: its turns, its height, its dark.
    pub roll: (f32, f32, f32),
    /// The tube: how far apart its colours are, how bright; the flare on its dot; the bar rolling over the new picture,
    /// its height, its light and its turns.
    pub apart: f32,
    pub beams: f32,
    pub flare: f32,
    pub hum: (f32, f32, f32),
    /// Its times: until when it goes off, then the shares of that for the squeeze and the line; until when the dot
    /// stays, and for how long; how long it comes back on, then the shares of that for the line and the picture.
    pub tube_off: (f32, f32, f32),
    pub tube_dot: (f32, f32),
    pub tube_on: (f32, f32, f32),
    /// The line's red glow, its height and its light, the white height of the line, the width of the dot.
    pub glow: (f32, f32),
    pub core: f32,
    pub dot: f32,
    /// How white the squeezed picture gets, the white and the red the new one opens under, the back-out it opens with.
    pub squeezed: f32,
    pub flash: (f32, f32),
    pub back_out: (f32, f32),
    /// Its lines: one dark row in this many, and how dark, of 255.
    pub tube_lines: (u32, u8),
    /// The blocks: how many burn at a step, their light, how many rows slip, until which step.
    pub hot: usize,
    pub hot_light: f32,
    pub slips: usize,
    pub slip_steps: usize,
    /// When the last blocks go, how bright they start, the smallest that show their grid and its light.
    pub sharp: f32,
    pub block_gain: f32,
    pub grid: (f32, f32),
    /// The breach: one cell in this many holds until then; the cyan behind a cell, how far and how bright.
    pub holds: (usize, f32),
    pub shadow: (f32, f32),
    /// When its farthest cell starts, and what chance adds; a cell traced until then, how bright; its blinks and their
    /// light; filled until then, how bright, how long that takes to leave; the mark in its corner, in lines.
    pub spread: (f32, f32),
    pub traced: (f32, f32),
    pub blink: (f32, f32),
    pub filled: (f32, f32, f32),
    pub mark: f32,
    /// The slats: how many, how late the last one leaves, how bright their feet are.
    pub slats: usize,
    pub slat_late: f32,
    pub foot: (f32, f32),
    /// The heavy door: how late the picture follows the thread and the panel, the panel's dark, how deep the picture
    /// starts.
    pub follow: f32,
    pub panel: f32,
    pub deep: f32,
    /// The door itself: its lines, its hazard stripes (how wide the band, how far apart, how thick, how bright), its ribs
    /// (how far apart, how bright), and the shadow it leaves on the picture behind it (how wide, how dark).
    pub door_line: f32,
    pub stripes: (f32, f32, f32, f32),
    pub ribs: (f32, f32),
    pub cast: (f32, f32),
    /// The fade: the next picture's lights come first, alone until this share of it; how much light a point needs to be
    /// one, and how fast it counts as one past that.
    pub dark_from: f32,
    pub lights: (f32, f32),
    /// The share of each change from which the next picture stands behind the widgets, which then take its glass and its
    /// ink; the band and the door tell by where they are.
    pub behind: &'static [(&'static str, f32)],
    /// The 45° band: the thread before it and the cuts after it, how far (screen pixels) and how wide, how bright.
    pub slits: &'static [(f32, f32, f32)],
    /// The start's black leaving by columns: how many, how late the last, its lit foot.
    pub columns: usize,
    pub column_late: f32,
    pub column_foot: f32,
    /// The horizon's blades: how far each is ahead of the black (a power of what is left) and how bright; its white ends.
    pub blades: &'static [(f32, f32)],
    pub tips: f32,
    /// The idle's edge: its light as it goes, its width, how far the second colour trails.
    pub edge: Keys,
}

impl Look {
    pub fn change(&self) -> ChangeDims {
        ChangeDims {
            kept: (0.55, 0.3),
            spark: 0.84,
            spark_h: 2.0,
            stubborn: (0.37, 0.8, 0.045),
            snap: 0.1,
            slice: (0.02, 0.1),
            grains: (100, 200),
            slices_in: 0.15,
            parted: 0.014,
            sway: (0.07, 14.0),
            lit_from: 0.6,
            roll: (2.3, 0.04, 0.35),
            apart: 7.0,
            beams: 0.6,
            flare: 90.0,
            hum: (0.16, 0.1, 1.5),
            tube_off: (0.4, 0.75, 0.25),
            tube_dot: (0.48, 0.08),
            tube_on: (0.52, 0.15, 0.85),
            glow: (16.0, 0.45),
            core: 3.0,
            dot: 4.0,
            squeezed: 0.8,
            flash: (0.85, 0.25),
            back_out: (1.70158, 2.70158),
            tube_lines: (3, 150),
            hot: 14,
            hot_light: 0.7,
            slips: 3,
            slip_steps: 8,
            sharp: 0.9,
            block_gain: 1.6,
            grid: (16.0, 0.3),
            holds: (19, 0.69),
            shadow: (5.0, 0.55),
            spread: (0.55, 0.1),
            traced: (0.3, 0.95),
            blink: (20.0, 0.2),
            filled: (0.6, 0.85, 0.4),
            mark: 3.0,
            slats: 24,
            slat_late: 0.45,
            foot: (14.0, 0.8),
            follow: 0.13,
            panel: 0.88,
            deep: 0.12,
            door_line: 3.0,
            stripes: (34.0, 46.0, 15.0, 0.85),
            ribs: (110.0, 0.35),
            cast: (90.0, 0.8),
            dark_from: 0.45,
            lights: (0.22, 2.6),
            // the tube's is its black, the fade's and the falls' their middle, the glitch's the last frame that may show the old one
            behind: &[("glitch", 0.8), ("fade", 0.7), ("tear", 0.15), ("crt", 0.45), ("pixel", 0.45), ("rain", 0.55), ("edge", 0.6), ("breach", 0.5)],
            slits: &[(170.0, 3.0, 1.0), (-760.0, 10.0, 0.5), (-810.0, 4.0, 0.3)],
            columns: 16,
            column_late: 0.6,
            column_foot: 3.0,
            blades: &[(1.0, 1.0), (1.7, 0.6), (3.0, 0.3)],
            tips: 0.06,
            edge: &[(0.0, 1.0), (0.12, 0.8), (0.25, 0.55), (0.35, 0.8), (0.4, 0.3), (0.5, 0.15), (0.6, 0.0)],
        }
    }
}
