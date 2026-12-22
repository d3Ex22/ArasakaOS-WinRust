//! The window frame (our caption and border, the frame drawn over other programs' windows): derived values.
use super::{Family, Keys, Look, Tok};

/// Marks outside a frame's corners (DIP): their width, their gap to the edge, their arms, on all four corners or only
/// on the two Corpo keeps uncut.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FrameMarks {
    pub w: f32,
    pub gap: f32,
    pub len: f32,
    pub all: bool,
}

/// The frame's sizes (DIP), durations (ms) and colour mixes, from its tokens, the bar corner and the spacing scale.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FrameDims {
    /// The caption's height, a button's width, Corpo's cut corners, rounded by DWM, the corner marks.
    pub bar: f32,
    pub button: f32,
    pub cut: f32,
    pub round: bool,
    pub marks: Option<FrameMarks>,
    /// DWM's two corner radii: the small one is taken for a bar corner up to its size.
    pub dwm_small: f32,
    pub dwm_round: f32,
    /// The rule's sweep, the buttons' fade, the one-shot accent on activation.
    pub sweep_ms: f32,
    pub fade_ms: f32,
    pub wake_ms: f32,
    /// The resize grip inside an owned window's edge and its corners' length; the corners of a system frame's top edge.
    pub grip: f32,
    pub grip_corner: f32,
    pub sys_corner: f32,
    /// A floating owned window's edge: Neon's tube with its glow, a heavier edge (bevel, Neon), a plain one.
    pub edge_tube: f32,
    pub edge_heavy: f32,
    pub edge: f32,
    /// Netrunner's dotted rule: pitch and dash, its ink. Holo's and Neon's unlit rule.
    pub dots: (f32, f32),
    pub dots_mix: f32,
    pub holo_rule: f32,
    pub neon_rule: f32,
    /// The mark at the bar's left: where it starts, its width and height, the room after it before the title; Neon's
    /// second tube below the first, and how far the pair rises above the middle.
    pub mark_x: f32,
    pub mark: (f32, f32),
    pub mark_gap: f32,
    pub neon_pitch: f32,
    pub neon_rise: f32,
    /// The room between the title and the buttons, the steps Netrunner types its title in, Neon's unlit title.
    pub title_room: f32,
    pub type_steps: f32,
    pub neon_title: f32,
    /// The ink on a caption whose lightness differs from the palette's: text and dim off black or white. The symbols
    /// at rest: toward the accent (Netrunner), over the caption (Neon), toward dim (the others); unlit, toward the bg.
    pub off_text: f32,
    pub off_dim: f32,
    pub glyph: f32,
    pub rest: f32,
    /// Netrunner's buttons: the plate's inset (x, y), its veil (blocks at rest, lit, pressed), the brackets shown at
    /// rest in blocks, their inset (x, y) and how far they close in when lit, their arms.
    pub net_inset: (f32, f32),
    pub net_veil: [f32; 3],
    pub net_shown: f32,
    pub net_bracket: (f32, f32),
    pub net_close: (f32, f32),
    pub net_arm: f32,
    /// Neon's buttons: the tube's inset (x, y), corner and stroke, its underline, the tube shown at rest in blocks.
    pub neon_inset: (f32, f32),
    pub neon_cut: f32,
    pub neon_stroke: f32,
    pub neon_line: f32,
    pub neon_shown: f32,
    /// Holo's buttons: the underline's inset, its rise and width; the disc and its veils (blocks at rest, lit, more
    /// for blades, pressed), the danger close takes on.
    pub holo_inset: f32,
    pub holo_rise: f32,
    pub holo_line: f32,
    pub holo_disc: f32,
    pub holo_veil: [f32; 4],
    pub holo_danger: f32,
    /// Corpo's buttons: the plate's inset (x, y) and cut, the underline; the plate's veils: blocks at rest, blocks
    /// lit, blocks pressed, blades lit, blades pressed, and how much a pressed close darkens the accent.
    pub corpo_inset: (f32, f32),
    pub corpo_cut: f32,
    pub corpo_line: f32,
    pub corpo_veil: [f32; 5],
    pub corpo_press: f32,
    /// Neon's tube switching on: its brightness through the one-shot accent, flickering twice before it holds.
    pub flicker: Keys,
    /// The unlit edge of each family toward its colour; the marks flashing toward the text; Neon's inner glow; Holo's
    /// sheen: the light's half width and how far it runs.
    pub edge_mix: f32,
    pub flash: f32,
    pub neon_glow: f32,
    pub sheen: (f32, f32),
    pub sheen_light: f32,
    /// Holo's iridescent edge over the caption.
    pub iridescent: f32,
    /// A light below this share is off: nothing drawn.
    pub unlit: f32,
    /// The symbols: their size, the maximized glyph's offset, Corpo's cut on its square.
    pub symbol: f32,
    pub symbol_offset: f32,
    pub symbol_cut: f32,
}

impl Look {
    pub fn frame(&self) -> FrameDims {
        let s = |n| self.space(n);
        let f = self.family;
        let col = |c: [f32; 4]| self.col(c);
        let marks = |gap: f32, all: bool| Some(FrameMarks { w: 1.0, gap, len: s(5) + s(1), all });
        FrameDims {
            bar: self.get(Tok::FrameBar),
            button: self.get(Tok::FrameButton),
            cut: if f == Family::Corpo { self.tokens.bar } else { 0.0 },
            round: matches!(f, Family::NeonStreet | Family::Holo),
            marks: match f {
                Family::Corpo => marks(3.0, false),
                Family::Netrunner => marks(2.0, true),
                _ => None,
            },
            dwm_small: 4.0,
            dwm_round: 8.0,
            sweep_ms: self.ms(Tok::Lift),
            fade_ms: self.ms(Tok::Gone),
            wake_ms: col([220.0, 300.0, 420.0, 900.0]) / self.speed,
            grip: 5.0,
            grip_corner: 16.0,
            sys_corner: 14.0,
            edge_tube: 4.0,
            edge_heavy: 2.0,
            edge: 1.0,
            dots: (7.0, 4.0),
            dots_mix: 0.45,
            holo_rule: 0.1,
            neon_rule: 0.6,
            mark_x: col([14.0, 12.0, 16.0, 16.0]),
            mark: self.col([(2.0, 14.0), (7.0, 7.0), (16.0, 3.0), (7.0, 7.0)]),
            mark_gap: col([12.0, 10.0, 12.0, 12.0]),
            neon_pitch: 6.0,
            neon_rise: 4.0,
            title_room: s(5),
            type_steps: 14.0,
            neon_title: 0.35,
            off_text: 0.1,
            off_dim: 0.45,
            glyph: col([0.35, 0.55, 0.7, 0.35]),
            rest: 0.8,
            net_inset: (4.0, 5.0),
            net_veil: [0.05, 0.12, 0.24],
            net_shown: 0.45,
            net_bracket: (8.0, 7.0),
            net_close: (4.0, 2.0),
            net_arm: 4.0,
            neon_inset: (5.0, 6.0),
            neon_cut: 8.0,
            neon_stroke: 3.0,
            neon_line: 2.0,
            neon_shown: 0.35,
            holo_inset: 16.0,
            holo_rise: 5.0,
            holo_line: 2.0,
            holo_disc: 26.0,
            holo_veil: [0.07, 0.07, 0.07, 0.22],
            holo_danger: 0.7,
            corpo_inset: (2.0, 3.0),
            corpo_cut: 5.0,
            corpo_line: 2.0,
            corpo_veil: [0.07, 0.08, 0.16, 0.14, 0.22],
            corpo_press: 0.3,
            flicker: &[(0.0, 0.15), (0.10, 1.0), (0.18, 0.3), (0.26, 1.0), (0.44, 0.6), (0.52, 1.0), (1.0, 1.0)],
            edge_mix: col([0.25, 0.3, 0.3, 0.14]),
            flash: 0.6,
            neon_glow: 0.3,
            sheen: (0.08, 0.84),
            sheen_light: 0.7,
            iridescent: 0.7,
            unlit: 0.01,
            symbol: 10.0,
            symbol_offset: 2.0,
            symbol_cut: 3.0,
        }
    }
}


/// The other programs' windows opening, closing, minimized and maximized, played over them: DIP, shares of the time,
/// lights.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct WinFxDims {
    /// How many times its slot's step each takes: opening, closing, minimizing, maximizing.
    pub slow: [f32; 4],
    /// At most this many start within this many ms; the others play nothing.
    pub burst: (u32, f32),
    /// A window narrower or lower than this (px) plays nothing.
    pub least: f32,
    /// The room the effects take around the windows.
    pub room: f32,
    /// The accent line, the beam, its white core, the glow above it and its light.
    pub line: f32,
    pub beam: f32,
    pub core: f32,
    pub glow: (f32, f32),
    /// The corner brackets: arm, thickness, cut, how far outside the edge they lock and how far they come from; when
    /// they lock and when they start to go.
    pub arm: f32,
    pub bracket: f32,
    pub chamfer: f32,
    pub out: f32,
    pub far: f32,
    pub lock: (f32, f32),
    /// Bands: how many, when the first goes, the gap to the next, how long each takes.
    pub bands: usize,
    pub band_from: f32,
    pub band_lag: f32,
    pub band_len: f32,
    /// The scan: when the beam leaves the top and reaches the bottom; the data lines, how long against the width at
    /// least and at most, their light.
    pub scan: (f32, f32),
    pub data: usize,
    pub data_long: (f32, f32),
    pub data_light: f32,
    /// The glitch: slices, the least weight of one, how far they stray in shares of the width opening and closing, when
    /// they drop, the fringes' shift and light, when its last step comes.
    pub slices: usize,
    pub slice_least: f32,
    pub stray: (f32, f32),
    pub drop: (f32, f32),
    pub split: f32,
    pub fringe: f32,
    pub last: f32,
    /// The projection: the plate's light, the tint's, the interlace's pitch, when the wire is drawn, when it melts.
    pub holo: f32,
    pub tint: f32,
    pub pitch: f32,
    pub wire: f32,
    pub melt: (f32, f32),
    /// Closing: when it is a line, when the line is a dot, the dot, how small the projection gets.
    pub crt: (f32, f32),
    pub dot: f32,
    pub shrink: f32,
    /// Flying to the tile: when it lands, its light there; the echoes, their lag and light; when the scan's ghost is a
    /// line; the glitch's steps and jumps; the data packets and their size; how far the flash grows.
    pub fly: f32,
    pub landed: f32,
    pub echoes: usize,
    pub echo_lag: f32,
    pub echo_light: f32,
    pub squash: f32,
    pub steps: usize,
    pub jump: f32,
    pub packets: usize,
    pub packet: f32,
    pub land: f32,
    /// Maximizing: when the frame takes the old window and when it reached the new one, the old outline's light, when
    /// the sweep starts.
    pub morph: (f32, f32),
    pub after: f32,
    pub sweep: f32,
    /// On the real window: the light of the trail a band leaves and of the echo a torn slice leaves, the scan's smear (px) and its length against the height,
    /// the light of the picture ahead of the scan, the projection's overshoot and shimmer, the light of the flash around a
    /// maximized window.
    pub trail: f32,
    pub echo: f32,
    pub smear: f32,
    pub smear_long: f32,
    pub ahead: f32,
    pub overshoot: f32,
    pub shimmer: f32,
    pub flash_light: f32,
}

impl Look {
    pub fn winfx(&self) -> WinFxDims {
        WinFxDims {
            slow: [0.5, 0.42, 0.6, 0.42],
            burst: (2, 400.0),
            least: 64.0,
            room: 32.0,
            line: 2.0,
            beam: 3.0,
            core: 1.0,
            glow: (18.0, 0.35),
            arm: 22.0,
            bracket: 3.0,
            chamfer: self.col([7.0, 4.0, 0.0, 3.0]),
            out: 6.0,
            far: 16.0,
            lock: (0.3, 0.72),
            bands: 8,
            band_from: 0.04,
            band_lag: 0.06,
            band_len: 0.32,
            scan: (0.04, 0.86),
            data: 9,
            data_long: (0.2, 0.7),
            data_light: 0.55,
            slices: 9,
            slice_least: 0.35,
            stray: (0.06, 0.16),
            drop: (0.25, 0.8),
            split: 4.0,
            fringe: 0.5,
            last: 0.82,
            holo: 0.9,
            tint: 0.22,
            pitch: 3.0,
            wire: 0.35,
            melt: (0.3, 0.85),
            crt: (0.45, 0.8),
            dot: 6.0,
            shrink: 0.35,
            fly: 0.82,
            landed: 0.85,
            echoes: 3,
            echo_lag: 0.05,
            echo_light: 0.6,
            squash: 0.3,
            steps: 5,
            jump: 0.08,
            packets: 4,
            packet: 6.0,
            land: 10.0,
            morph: (0.12, 0.7),
            after: 0.5,
            sweep: 0.55,
            trail: 0.35,
            echo: 0.4,
            smear: 3.0,
            smear_long: 0.08,
            ahead: 0.18,
            overshoot: self.col([0.04, 0.0, 0.06, 0.08]),
            shimmer: 0.3,
            flash_light: 0.45,
        }
    }
}
