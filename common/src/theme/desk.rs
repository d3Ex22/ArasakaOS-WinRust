//! The clock's and the desktop's derived values.
use super::{Keys, Look, Tok};

/// The clock's sizes (DIP), text sizes, opacities and colours (0xRRGGBB, as the shell takes them).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ClockDims {
    /// The compact style's size against the full one.
    pub compact: f32,
    /// The time against the family's hero size, its spacing; the date and its spacing; Netrunner's prompt.
    pub time: f32,
    pub time_track: f32,
    pub date: f32,
    pub date_track: f32,
    pub prefix: f32,
    /// Under the prompt, over the date, between the date and the rule, under the rule; before compact.
    pub prefix_gap: f32,
    pub date_gap: f32,
    pub rule_gap: f32,
    pub rule_under: f32,
    /// The shadow the texts lift off on, or Neon's glow: opacity, blur and drop.
    pub shade_alpha: f32,
    pub shade_blur: f32,
    pub drop: f32,
    /// Neon's slanted plate under the date: its padding across and up, its slant against the date's height.
    pub plate_pad: f32,
    pub plate_rise: f32,
    pub slant: f32,
    /// A redraw reaches past the widest line, is at least this wide, and this far under the rule.
    pub reach: f32,
    pub least: f32,
    pub below: f32,
    /// The logo's width, its red and cyan copies' offset, their opacities and colours.
    pub logo: f32,
    pub split: f32,
    pub red_alpha: f32,
    pub cyan_alpha: f32,
    pub cyan: u32,
    pub white: u32,
    /// Holo's time turns from text to accent2 at this share.
    pub iridescence: f32,
    /// The rules: Corpo's mark, Netrunner's line and its lead, Holo's line and its opacity.
    pub mark: f32,
    pub line: f32,
    pub lead: f32,
    pub halo_line: f32,
    pub halo_alpha: f32,
}

/// The districts of a screen coming back on: how many across and down, in how many beats, how uneven their order is, what
/// is left of the shade after the first of two steps, and the frame of the second (its line in pixels at 1080 lines, how
/// bright it is inside).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GridDims {
    pub cells: (usize, usize),
    pub beats: f32,
    pub uneven: f32,
    pub half: f32,
    pub line: f32,
    pub wash: f32,
}

/// The desktop's sizes, times (ms), chances and keyframes: the wallpaper's band and shades, the glitches, the neon.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DeskDims {
    /// The band ahead of a new picture.
    pub band: f32,
    /// The band's light: where it starts, grows and whitens, and how bright.
    pub band_stops: [f32; 3],
    pub band_alpha: [f32; 2],
    /// The shades over every picture: the corner's reach across and down and its darkness, the other corner's, the
    /// sides' darkness and where it clears.
    pub corner: (f32, f32, f32),
    pub corner2: (f32, f32, f32),
    pub sides: (f32, f32, f32, f32),
    /// The light the band ends in and the sprites start from (0xRRGGBB); the dust's toward ink, the ember's red
    /// toward it.
    pub glare: u32,
    pub dust_ink: f32,
    pub ember_white: f32,
    /// The widgets coming in from a side, and moving to another screen.
    pub slide_in: f32,
    pub slide_across: f32,
    /// A frame while something moves, the fade's wait, the glitch cut's frame and its spread.
    pub frame_ms: u32,
    pub fade_ms: u32,
    pub cut_ms: (u32, u32),
    /// The glitch cut: lines against a 540-line screen, the chance of a whole frame at first, the tears, their
    /// height and spread, how far they shift and how far their red and cyan split.
    pub cut_lines: f32,
    pub cut_whole: f32,
    pub cut_tears: f32,
    pub tear_h: (f32, f32),
    pub tear_shift: f32,
    pub tear_split: f32,
    /// How far past its text a garbled line may reach.
    pub garble_reach: f32,
    /// A garbled letter's beat and its spread; how many beats at most past two.
    pub garble_ms: (u32, u32),
    pub garble_steps: usize,
    /// The chances: the logo for the time, a glitch turning letters, a text turning on its own, the logo in a surge.
    pub logo_chance: f32,
    pub garble_chance: f32,
    pub text_chance: f32,
    pub surge_logo: f32,
    /// A surge's interval and spread, the texts it turns at most, the logo's delay in it.
    pub surge_ms: (u32, u32),
    pub surge_texts: usize,
    pub surge_logo_ms: u64,
    /// A failing tube's flicker over a picture, and the time to the next and its spread.
    pub neon: Keys,
    pub neon_ms: (u32, u32),
    /// The picture rebooting behind the waking widgets, against the long wake.
    pub reboot: Keys,
    /// The shade over the pictures while idle, and how it comes down and leaves: shares of the time and of the shade.
    pub shade: f32,
    pub shade_still: Keys,
    /// The wake by steps: a power grid coming back.
    pub grid: GridDims,
    /// The wave: the ring its front draws, its picture's side in pixels, its stroke at 1080 lines and its light
    /// against the front's travel; how long a district takes to clear once it is reached, a share of the wake.
    pub ring: (f32, f32),
    pub ring_keys: Keys,
    pub wave_clear: f32,
    pub wake_strike: Keys,
    pub wake_depth: Keys,
    pub wake_ramp: Keys,
}

impl Look {
    pub fn clock(&self) -> ClockDims {
        let s = |n| self.space(n);
        let ts = self.get(Tok::TypeScale);
        ClockDims {
            compact: 0.55,
            time: 112.0,
            time_track: self.col([0.04, 0.0, 0.04, 0.04]),
            date: 22.0 * ts,
            date_track: self.col([0.3, 0.05, 0.3, 0.3]),
            prefix: 15.0 * ts,
            prefix_gap: s(2),
            date_gap: s(2),
            rule_gap: 18.0,
            rule_under: 3.0,
            shade_alpha: self.col([0.45, 0.45, 0.7, 0.45]),
            shade_blur: self.col([7.0, 7.0, 14.0, 7.0]),
            drop: s(1),
            plate_pad: s(4) + s(1),
            plate_rise: 3.0,
            slant: 0.21,
            reach: 30.0,
            least: 260.0,
            below: 40.0,
            logo: 325.0,
            split: 5.0,
            red_alpha: 0.85,
            cyan_alpha: 0.65,
            cyan: 0x20E0FF,
            white: 0xEDEDED,
            iridescence: 0.6,
            mark: 48.0,
            line: 260.0,
            lead: 40.0,
            halo_line: 220.0,
            halo_alpha: 0.6,
        }
    }

    pub fn desk(&self) -> DeskDims {
        DeskDims {
            band: 700.0,
            band_stops: [0.86, 0.985, 1.0],
            band_alpha: [0.55, 0.95],
            corner: (0.4, 0.56, 0.62),
            corner2: (0.3, 0.3, 0.4),
            sides: (0.45, 0.4, 0.7, 0.35),
            glare: 0xFFFFFF,
            dust_ink: 0.4,
            ember_white: 0.2,
            slide_in: 40.0,
            slide_across: 260.0,
            frame_ms: 16,
            fade_ms: 50,
            cut_ms: (30, 20),
            cut_lines: 540.0,
            cut_whole: 20.0,
            cut_tears: 5.0,
            tear_h: (0.015, 0.08),
            tear_shift: 0.06,
            tear_split: 0.012,
            garble_reach: self.space(4),
            garble_ms: (45, 70),
            garble_steps: 4,
            logo_chance: 0.4,
            garble_chance: 0.75,
            text_chance: 0.3,
            surge_logo: 0.6,
            surge_ms: (60_000, 90_000),
            surge_texts: 8,
            surge_logo_ms: 150,
            neon: &[(0.0, 0.28), (60.0, 0.0), (150.0, 0.18), (220.0, 0.0), (350.0, 0.1), (390.0, 0.0)],
            neon_ms: (9_000, 16_000),
            reboot: &[(0.0, 0.6), (240.0, 0.3), (720.0, 0.5), (1300.0, 0.18), (1480.0, 0.28), (2400.0, 0.0)],
            shade: 0.6,
            shade_still: &[(0.0, 1.0)],
            ring: (1024.0, 3.0),
            ring_keys: &[(0.0, 0.0), (0.04, 1.0), (0.5, 0.7), (1.0, 0.0)],
            wave_clear: 0.3,
            grid: GridDims { cells: (16, 9), beats: 12.0, uneven: 0.45, half: 0.5, line: 1.0, wash: 0.08 },
            wake_strike: &[(0.0, 1.0), (0.12, 0.3), (0.16, 0.95), (0.3, 0.45), (0.33, 0.9), (0.52, 0.3), (0.7, 0.3), (1.0, 0.0)],
            wake_depth: &[(0.0, 1.0), (0.35, 1.6), (1.0, 0.0)],
            wake_ramp: &[(0.0, 1.0), (1.0, 0.0)],
        }
    }
}
