//! The animations' and the wallpaper effects' derived values: keyframes as (share of the time, value).
use super::{Bezier, Keys, Look, Tok};

/// The height, in lines, the effects' sizes are given at.
pub const LINES: f32 = 1080.0;
/// What the widgets and the bars keep of their opacity while idle.
pub const IDLE_DIM: f32 = 0.28;
/// The previous theme's wake, the long one: the picture reboots like a CRT for this long (ms).
pub const LONG_WAKE: f32 = 2400.0;

/// A compositor curve that keeps an even pace.
pub const EVEN: Bezier = [1.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0];

/// Six keyframes.
pub type Keys6 = [(f32, f32); 6];
/// A neon tube striking from dim: a burst, a dead time, a miss on its own, then it holds.
pub const STRIKE: Keys = &[(0.0, IDLE_DIM), (0.05, 0.75), (0.08, 0.35), (0.11, 1.0), (0.16, 0.5), (0.18, 0.8), (0.21, 0.34), (0.5, 0.92), (0.69, 0.48), (0.72, 0.94), (0.86, 0.98), (1.0, 1.0)];
/// A power-up that takes its steps as they come: two at once, a wait, one lost and caught again, then it holds.
pub const STEPS: Keys = &[(0.0, IDLE_DIM), (0.06, 0.45), (0.11, 0.68), (0.4, 0.5), (0.45, 0.8), (0.74, 0.92), (1.0, 1.0)];
/// A light coming up, quick then calm.
pub const RAMP: Keys = &[(0.0, IDLE_DIM), (0.2, 0.56), (0.4, 0.76), (0.6, 0.89), (0.8, 0.97), (1.0, 1.0)];
/// An element the wave reaches: a surge past its light, a breath back, then it holds.
pub const SURGE: Keys = &[(0.0, IDLE_DIM), (0.16, 1.0), (0.34, 0.62), (0.58, 1.0), (1.0, 1.0)];
/// A light coming up evenly.
pub const RISE: Keys = &[(0.0, IDLE_DIM), (0.5, 0.64), (0.8, 0.9), (1.0, 1.0)];
/// The hover tube's strike, from dark.
pub const TUBE: Keys6 = [(0.0, 0.0), (0.12, 1.0), (0.2, 0.35), (0.34, 1.0), (0.46, 0.6), (0.58, 1.0)];
/// Neon's flash fill: the halo around the gauges while they arrive.
pub const FLASH: Keys6 = [(0.0, 0.0), (0.1, 1.0), (0.25, 0.3), (0.4, 0.9), (0.65, 0.4), (1.0, 0.0)];
/// The clock typing itself in, flickering like a striking tube; it is whole at the last key.
pub const TYPE_IN: Keys6 = [(0.0, 0.0), (0.3, 1.0), (0.38, 0.25), (0.46, 1.0), (0.54, 0.5), (0.62, 1.0)];
/// The rail's buttons sliding in.
pub const SLIDE_IN: [(f32, f32); 4] = [(0.0, 0.0), (0.45, 1.0), (0.55, 0.4), (0.65, 1.0)];
/// A glitch: its share, how hard its bands are thrown (times the glitch's shift), how far a thrown band's red and cyan
/// split (DIP, 0 = not at all), and the element's light.
pub const GLITCH: [(f32, f32, f32, f32); 6] = [(0.0, 0.0, 0.0, 1.0), (0.14, 1.0, 2.0, 1.0), (0.28, 0.8, 1.5, 1.0), (0.42, 0.5, 1.0, 1.0), (0.58, 0.0, 0.0, 0.55), (0.72, 0.6, 1.0, 1.0)];
/// What a glitching letter turns into, a moment at a time.
pub const GLITCH_SIGNS: [char; 15] = ['▓', '▒', '░', '█', '▌', '#', '@', '%', '&', '/', '|', '<', '>', '0', '1'];
/// How long each frame of the Japanese accents' glitch is held (ms): a few frames make one turn.
pub const SCRIPT_FRAME_MS: f32 = 40.0;
/// The logo flashing in place of the time: the ends of its on and off spans (ms), on first.
pub const LOGO_FLASH: [f32; 5] = [90.0, 135.0, 265.0, 300.0, 560.0];
/// The pixel change's block sizes at 1080 lines, coarsest first; the picture comes whole after the last.
pub const BLOCKS: [f32; 11] = [72.0, 48.0, 32.0, 24.0, 16.0, 12.0, 8.0, 6.0, 4.0, 3.0, 2.0];
/// The living wallpaper's flash: its levels and how long each holds (ms).
pub const FLICKER: [(f32, u64); 7] = [(0.7, 60), (0.1, 70), (0.45, 50), (0.0, 90), (0.9, 80), (0.3, 120), (0.0, 0)];

/// A value for each element of the entrance and of the wake.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Parts<T> {
    pub clock: T,
    pub button: T,
    pub gauge: T,
    pub acts: T,
    pub player: T,
    pub tray: T,
}

/// The motions' and effects' distances (DIP, or pixels at 1080 lines), times (ms), shares and opacities.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct EffectDims {
    /// The buttons and the gauges cascade this many steps at most.
    pub cascade_max: usize,
    /// The wake: each element's delay and strike against the long wake; where it sits down the screen for the scan,
    /// a step per button or gauge and the most steps.
    pub wake: Parts<(f32, f32)>,
    pub height: Parts<(f32, f32, usize)>,
    /// The wake variants' times for a scene-long wake: steps, strike, the scan's spread and strike.
    pub wake_steps: f32,
    pub wake_strike: f32,
    pub scan: (f32, f32),
    /// How unevenly the elements of a glitching wake strike, in turn: how much later each comes and how much longer it
    /// takes, in shares of its time.
    pub wake_uneven: &'static [(f32, f32)],
    /// A light that comes up without steps is told to the compositor in this many.
    pub wake_fine: usize,
    /// The wave out of the clock, in shares of the wake's time: its front's crossing of the screen and each element's
    /// strike once it is reached, and how much each swells as it passes.
    pub wave: (f32, f32),
    pub wave_pop: Parts<f32>,
    /// What covers the desktop at the start, shares of the start's time: the black's level as the cascade and the
    /// fade play it; when the horizon then the materialized picture open and are open, and how long before it opens the
    /// mark leaves.
    pub cover_cascade: Keys,
    pub cover_fade: Keys,
    pub cover_open: Keys,
    pub cover_bands: Keys,
    pub mark_leaves: f32,
    /// The entrance: each element's delay; the clock's typing steps.
    pub intro: Parts<f32>,
    pub type_steps: f32,
    /// How far the rail's buttons, the gauges and the action buttons come in from at the entrance.
    pub travel: (f32, f32, f32),
    /// Holo comes forward from this much larger.
    pub depth: f32,
    /// The gauges' stepped fills.
    pub fill_steps: (f32, f32),
    /// What leads a gauge filling by steps, cooling until the next: the step just lit and its light, or the eight steps'
    /// thin cursor and its.
    pub fill_block: f32,
    pub fill_cursor: (f32, f32),
    /// The share of that light left when the next step comes.
    pub fill_rest: f32,
    /// The half turns of a gauge settling.
    pub fill_swing: f32,
    /// The hover sweep: the chamfer's inset; the underline's height share, least height and opacity; the scanline's
    /// wash and fade; the brackets' start size, steps, arm share, least arm and wash; Neon's tube height share,
    /// inset share, halo and its opacity; the interlace's line and wash opacities and pitch; the sweep's reach and
    /// slant; the glow from bottom to top, and the fill's start, end and where it ends.
    pub chamfer_in: f32,
    pub underline: (f32, f32, f32),
    pub scanline: (f32, f32),
    pub brackets: (f32, f32, f32, f32, f32),
    pub tube: (f32, f32, f32, f32),
    pub interlace: (f32, f32, f32),
    pub sweep: (f32, f32),
    pub sweep_glow: (f32, f32),
    pub sweep_fill: (f32, f32, f32),
    /// Its front's white edge, a share of the button; the underline's white head and the tube's electrodes, shares too;
    /// the scanline's trail: how many lines and how faint the first; the light of the brackets as they lock.
    pub sweep_edge: f32,
    pub sweep_head: f32,
    pub electrode: f32,
    pub scan_trail: (usize, f32),
    pub locked: f32,
    /// Every glitch's tear: the share of the slices a step throws together at most, the odds one outside jumps alone.
    pub signal: (f32, f32),
    /// A glitch: its cyan (0xRRGGBB), the split copies' opacity, its least shift and spread (hundredths), its time and
    /// spread, its bands and the least weight of one, its margin and reach past the shift.
    pub cyan: u32,
    pub ghost: f32,
    pub glitch_shift: (f32, f32),
    pub glitch_ms: (f32, f32),
    pub glitch_bands: (usize, f32),
    pub glitch_margin: f32,
    pub glitch_reach: f32,
    /// Places garbled at most; the scramble's digits settle from this share on, over this share.
    pub garble_spots: usize,
    pub settle: (f32, f32),
    /// The glitch rates, events a minute: drawn again every this many s, the least and its spread (per mille), the
    /// clock's boost and the roll's tick (min).
    pub rates_s: u64,
    pub rate: (f32, f32),
    pub boost: f32,
    pub tick: f32,
    /// How long each wallpaper change takes, the others' time; a frame's longest step.
    pub wipe_ms: [(&'static str, f32); 6],
    pub wipe_other_ms: f32,
    pub wipe_step: f32,
    /// The breach's rows and a cell's time.
    pub breach_rows: f32,
    pub cell_time: f32,
    /// The living wallpaper: a frame, a flash's step; a raindrop per this many square pixels, a grain of dust per
    /// this many; the rain's shades.
    pub frame_ms: u32,
    pub flash_ms: u32,
    pub rain_area: f32,
    pub dust_area: f32,
    pub rain_alpha: [f32; 4],
    /// A raindrop: the room it starts in past the right edge, above the top and its spread, its speed and length
    /// (least, spread), the share of bright ones, its slant, and how far past the bottom it goes.
    pub drop_room: (f32, f32, f32),
    pub drop_speed: (f32, f32),
    pub drop_len: (f32, f32),
    pub bright: f32,
    pub slant: f32,
    pub drop_out: f32,
    /// A grain of dust: its radius, drift across, rise (least, spread), opacity (least, spread), the share of
    /// embers, its phase's range and step, its twinkle (least, spread), how far out it goes and comes back in, and
    /// its sprite's opacity.
    pub mote_r: (f32, f32),
    pub mote_vx: f32,
    pub mote_vy: (f32, f32),
    pub mote_alpha: (f32, f32),
    pub embers: f32,
    pub phase: (f32, f32),
    pub twinkle: (f32, f32),
    pub mote_out: f32,
    pub mote_in: f32,
    pub sprite: f32,
    /// Lightning: the wait to the next (least, spread), where it lights across and down (least, spread), its glow's
    /// light near and far (white to red, opacity) and its size against the picture.
    pub bolt_ms: (u64, u64),
    pub bolt_at: (f32, f32, f32, f32),
    pub bolt_glow: [(f32, f32, f32); 2],
    pub bolt_size: (f32, f32),
}

impl Look {
    pub fn effects(&self) -> EffectDims {
        let scene = self.get(Tok::Scene);
        EffectDims {
            cascade_max: 8,
            wake: Parts { tray: (400.0, 600.0), clock: (500.0, 700.0), button: (600.0, 600.0), gauge: (700.0, 600.0), acts: (1000.0, 600.0), player: (1100.0, 600.0) },
            height: Parts { clock: (0.1, 0.0, 0), gauge: (0.12, 0.06, 6), button: (0.3, 0.04, 10), player: (0.8, 0.0, 0), acts: (0.92, 0.0, 0), tray: (0.96, 0.0, 0) },
            wake_steps: 560.0,
            wake_strike: 620.0,
            scan: (700.0, 200.0),
            wake_uneven: &[(0.0, 1.0), (0.16, 0.8), (0.05, 1.12), (0.28, 0.72), (0.1, 0.94), (0.2, 1.05), (0.02, 0.86)],
            wake_fine: 24,
            wave: (0.58, 0.42),
            wave_pop: Parts { clock: 0.05, button: 0.14, gauge: 0.04, acts: 0.1, player: 0.0, tray: 0.0 },
            cover_cascade: &[(0.0, 1.0), (0.12, 1.0), (0.4, 0.0)],
            cover_fade: &[(0.0, 1.0), (1.0, 0.0)],
            cover_open: &[(0.0, 1.0), (0.3, 1.0), (0.85, 0.0)],
            cover_bands: &[(0.0, 1.0), (0.22, 1.0), (0.66, 0.0)],
            mark_leaves: 0.1,
            intro: Parts { clock: 100.0, button: 450.0, gauge: 600.0, acts: 900.0, player: 1350.0, tray: 1350.0 },
            type_steps: 24.0,
            travel: (90.0, 50.0, 40.0),
            depth: 0.035,
            fill_steps: (6.0, 8.0),
            fill_block: 0.7,
            fill_cursor: (0.08, 1.0),
            fill_rest: 0.5,
            fill_swing: 2.2,
            chamfer_in: 0.7,
            underline: (0.16, 3.0, 1.0),
            scanline: (0.22, 0.6),
            brackets: (1.12, 3.0, 0.45, 6.0, 0.04),
            tube: (0.25, 0.1, 6.0, 0.5),
            interlace: (0.1, 0.12, 3.0),
            sweep: (1.3, 0.3),
            sweep_glow: (0.4, 0.06),
            sweep_fill: (0.42, 0.85, 0.12),
            sweep_edge: 0.02,
            sweep_head: 0.14,
            electrode: 0.06,
            scan_trail: (6, 0.45),
            locked: 0.18,
            signal: (0.45, 0.15),
            cyan: 0x20E0FF,
            ghost: 0.6,
            glitch_shift: (4.0, 1200.0),
            glitch_ms: (250.0, 350.0),
            glitch_bands: (6, 0.4),
            glitch_margin: 3.0,
            glitch_reach: 6.0,
            garble_spots: 3,
            settle: (0.4, 0.6),
            rates_s: 45,
            rate: (0.02, 430.0),
            boost: 6.0,
            tick: 0.25 / 60.0,
            wipe_ms: [("fade", scene), ("edge", scene), ("glitch", 600.0), ("tear", 1000.0), ("crt", 1100.0), ("rain", 3000.0)],
            wipe_other_ms: 1200.0,
            wipe_step: 50.0,
            breach_rows: 9.0,
            cell_time: 0.3,
            frame_ms: 80,
            flash_ms: 40,
            rain_area: 4000.0,
            dust_area: 960.0 * 540.0 / 70.0,
            rain_alpha: [0.07, 0.12, 0.19, 0.28],
            drop_room: (100.0, 20.0, 100.0),
            drop_speed: (20.0, 24.0),
            drop_len: (12.0, 20.0),
            bright: 0.06,
            slant: 0.18,
            drop_out: 20.0,
            mote_r: (2.0, 5.0),
            mote_vx: 0.5,
            mote_vy: (0.1, 0.35),
            mote_alpha: (0.15, 0.45),
            embers: 0.12,
            phase: (6.3, 0.08),
            twinkle: (0.55, 0.45),
            mote_out: 10.0,
            mote_in: 5.0,
            sprite: 0.9,
            bolt_ms: (6000, 14000),
            bolt_at: (0.15, 0.7, 0.05, 0.2),
            bolt_glow: [(0.0, 0.05, 0.55), (0.55, 0.25, 0.12)],
            bolt_size: (0.45 / 0.75, 0.38 / 0.75),
        }
    }
}
