//! The status bar's inside, the menus and the notes (OSD, toasts): derived values.
use super::{Keys, Look, Tok, def};

/// What every popup and bar skin shares (DIP, opacities, keyframes as shares of a duration).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SkinDims {
    /// Fields and inset boxes over the background, toward the text.
    pub field: f32,
    /// A frame's inside: the room off a square or chamfered edge, and off a round one as a share of its corner plus
    /// a little.
    pub inset: f32,
    pub round_share: f32,
    pub round_pad: f32,
    /// Netrunner's brackets around a chosen row.
    pub chosen_arm: f32,
    /// The line skin's room at each end.
    pub line_inset: f32,
    /// How much longer a menu takes to leave any other way than a fade.
    pub leave_slow: f32,
    /// A tube striking on.
    pub strike: Keys,
    /// A hologram settling in, a focus edge lighting in hard steps, a glitch cutting out, a focus edge pulsing.
    pub holo: Keys,
    pub data: Keys,
    pub glitch: Keys,
    /// How far a glitch throws what it cuts, in shares of its width.
    pub jolt: Keys,
    pub pulse: Keys,
    /// The ring around the window that takes the focus: its light as corners, when those run along the sides and when they
    /// meet, its light as outlines, the tube as it takes (when, its light, its share of the width), the outline's parts
    /// on a side, when the last one is lit and the first one goes; how many times the edge's own fade it lasts, its arms
    /// and its line, how far from its place it starts.
    pub ring_show: Keys,
    pub ring_runs: (f32, f32),
    pub ring_pulse: Keys,
    pub ring_strike: &'static [(f32, f32, f32)],
    pub ring_cells: usize,
    pub ring_drawn: (f32, f32),
    pub ring_slow: f32,
    pub ring_arm: f32,
    pub ring_line: f32,
    pub ring_far: f32,
    /// The gas under the tube: its height and its light.
    pub ring_gas: (f32, f32),
    /// A menu's rows coming in: how far they slide (near and far), how far they rise, all DIP.
    pub rows_slide: (f32, f32),
    pub rows_rise: f32,
}

impl Look {
    pub fn skin(&self) -> SkinDims {
        let s = |n| self.space(n);
        SkinDims {
            field: 0.03,
            inset: 3.0,
            round_share: 0.3,
            round_pad: 2.0,
            chosen_arm: s(3),
            line_inset: s(5),
            ring_show: &[(0.0, 0.0), (0.25, 1.0), (0.7, 1.0), (1.0, 0.0)],
            ring_runs: (0.25, 0.6),
            ring_strike: &[(0.0, 1.0, 0.15), (0.12, 0.3, 0.15), (0.2, 1.0, 0.45), (0.3, 0.4, 0.45), (0.36, 1.0, 1.0), (0.8, 0.4, 1.0), (1.0, 0.0, 1.0)],
            ring_cells: 4,
            ring_drawn: (0.4, 0.6),
            ring_pulse: &[(0.0, 0.0), (0.2, 1.0), (0.45, 0.25), (0.7, 1.0), (1.0, 0.0)],
            ring_slow: 4.0,
            ring_arm: s(8),
            ring_line: s(2),
            ring_far: s(8),
            ring_gas: (s(5), 0.3),
            leave_slow: 2.0,
            strike: &[(0.0, 0.0), (0.12, 0.8), (0.2, 0.1), (0.36, 0.9), (0.46, 0.35), (1.0, 1.0)],
            holo: &[(0.0, 0.0), (0.25, 0.55), (0.4, 0.2), (0.6, 0.75), (0.75, 0.5), (1.0, 1.0)],
            data: &[(0.0, 0.0), (0.2, 0.25), (0.4, 0.5), (0.6, 0.75), (0.8, 1.0), (1.0, 1.0)],
            glitch: &[(0.0, 1.0), (0.55, 0.6), (0.8, 0.35), (1.0, 0.0)],
            jolt: &[(0.0, 0.0), (0.1, -0.3), (0.3, 0.25), (0.45, -0.15), (0.6, 0.4), (0.8, -0.5)],
            pulse: &[(0.0, 0.0), (0.25, 1.0), (0.5, 0.2), (0.75, 1.0), (1.0, 1.0)],
            rows_slide: (24.0, 120.0),
            rows_rise: 40.0,
        }
    }
}

/// The status bar's cells and clock (DIP at its default height), from the spacing and type scales.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct StatusDims {
    /// The glyphs and their stroke, the gap between cells, the room before the first.
    pub glyph: f32,
    pub glyph_line: f32,
    pub gap: f32,
    pub lead: f32,
    /// The language's text and the room it takes besides it.
    pub lang: f32,
    pub lang_room: f32,
    /// The time and the date as Corpo sets them, their rows against the text, their tracking.
    pub time: f32,
    pub date: f32,
    pub row: f32,
    pub time_track: f32,
    pub date_track: f32,
    /// The clock's room besides its text across the bar, and down a side.
    pub clock_room: f32,
    pub clock_end: f32,
    /// The rule before the clock: room before it and after it, half its length.
    pub rule_gap: f32,
    pub rule_after: f32,
    pub rule_half: f32,
    pub rule_alpha: f32,
    /// The tiles skin's rim, Neon's unlit tubes' fill on a dark palette.
    pub rim_alpha: f32,
    pub tube_fill: f32,
    /// A held and a hovered cell's tint, its opacity.
    pub held_tint: f32,
    pub hot_tint: f32,
    pub hot_alpha: f32,
    /// The mark of a bar away from the main screen: its length.
    pub second: f32,
}

/// A right-click menu's sizes (DIP).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct MenuDims {
    pub width_max: f32,
    pub width_min: f32,
    pub title: f32,
    pub row: f32,
    /// The rows' inset, where the texts start, the title's top and the room under it.
    pub inset: f32,
    pub text_x: f32,
    pub title_y: f32,
    pub title_gap: f32,
    /// Between two rows, a row's room besides its text, the room besides the widest text.
    pub row_gap: f32,
    pub row_pad: f32,
    pub room: f32,
    /// How much of the text a warning row's danger keeps.
    pub warn_mix: f32,
}

/// The volume OSD's and the toasts' sizes (DIP) and opacities.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct NoteDims {
    pub glyph: f32,
    pub glyph_line: f32,
    /// The level, the app's name, the note's text, the widest the note runs.
    pub number: f32,
    pub app: f32,
    pub text: f32,
    pub text_w: f32,
    /// The OSD's size.
    pub width: f32,
    pub height: f32,
    /// Before the glyph, between it and the text, after the number; between app and text, above and under them.
    pub lead: f32,
    pub glyph_gap: f32,
    pub end: f32,
    pub head_gap: f32,
    pub pad: f32,
    /// The pointer's length.
    pub pointer: f32,
    /// The round families' track height; the others' segments: length, pitch, height. The track's empty ink.
    pub track: f32,
    pub seg: [f32; 3],
    pub rest_alpha: f32,
}

/// The rename prompt's sizes (DIP), in the menus' look.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PromptDims {
    pub width: f32,
    pub height: f32,
    /// The longest name it takes, in characters.
    pub max: usize,
    /// The title, its letter spacing (DIP), the name, the warning.
    pub title: f32,
    pub title_track: f32,
    pub name: f32,
    pub warn: f32,
    /// Where the title and the warning start, the title's and the warning's top.
    pub x: f32,
    pub title_y: f32,
    pub warn_y: f32,
    /// The field: from the sides, its top and height, the text's inset, the caret's room at the end.
    pub field_x: f32,
    pub field_y: f32,
    pub field_h: f32,
    pub text_x: f32,
    pub caret_room: f32,
    pub select_alpha: f32,
}

impl Look {
    pub fn status(&self) -> StatusDims {
        let s = |n| self.space(n);
        StatusDims {
            glyph: 22.0,
            glyph_line: 1.8,
            gap: s(2),
            lead: s(4),
            lang: def(Tok::TypeBody),
            lang_room: s(6),
            time: 16.0,
            date: 11.0,
            row: 1.15,
            time_track: 0.12,
            date_track: 0.14,
            clock_room: s(6) + s(2),
            clock_end: s(6),
            rule_gap: s(2),
            rule_after: s(2) + self.get(Tok::Hair),
            rule_half: s(6),
            rule_alpha: 0.2,
            rim_alpha: 0.45,
            tube_fill: 0.35,
            held_tint: 0.26,
            hot_tint: 0.14,
            hot_alpha: 0.92,
            second: s(4) + s(1),
        }
    }

    pub fn menu(&self) -> MenuDims {
        let s = |n| self.space(n);
        MenuDims {
            width_max: 420.0,
            width_min: 230.0,
            title: def(Tok::TypeLabel),
            row: def(Tok::TypeBody),
            inset: s(4),
            text_x: s(6) + s(1),
            title_y: s(4) + s(1),
            title_gap: s(3),
            row_gap: s(1),
            row_pad: s(6),
            room: s(6) + s(2),
            warn_mix: 0.3,
        }
    }

    pub fn prompt(&self) -> PromptDims {
        let s = |n| self.space(n);
        // title, field and warning stand one under the other: a wider spacing moves them all
        let (title_y, field_h, warn) = (s(6), 38.0, 13.0);
        let field_y = title_y + s(7) + s(2);
        let warn_y = field_y + field_h + s(4);
        PromptDims {
            width: 380.0,
            height: warn_y + 2.0 * warn,
            max: 120,
            title: 13.0,
            title_track: 2.5,
            name: 16.0,
            warn,
            x: s(6) + s(2),
            title_y,
            warn_y,
            field_x: s(6) + s(1),
            field_y,
            field_h,
            text_x: s(4) + s(1),
            caret_room: 3.0,
            select_alpha: 0.35,
        }
    }

    pub fn note(&self) -> NoteDims {
        let s = |n| self.space(n);
        let status = self.status();
        NoteDims {
            glyph: status.glyph,
            glyph_line: status.glyph_line,
            number: 19.0,
            app: 10.0,
            text: def(Tok::TypeTitle),
            text_w: 340.0,
            width: 260.0,
            height: 52.0,
            lead: s(6),
            glyph_gap: s(5) + s(1),
            end: s(6) + s(1),
            head_gap: s(1),
            pad: s(5),
            pointer: s(7),
            track: s(3),
            seg: self.col([[5.0, 7.0, 8.0], [3.0, 5.0, 10.0], [5.0, 7.0, 8.0], [5.0, 7.0, 8.0]]),
            rest_alpha: 0.16,
        }
    }
}
