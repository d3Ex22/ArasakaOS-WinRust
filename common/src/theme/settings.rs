//! The settings window's derived values: its sizes on the spacing and type scales, the tints of its surfaces, the
//! accents it offers and the live preview's sketch of a desktop.
use super::{Look, Tok};
use crate::style::rgb;

/// The settings window's sizes (DIP), type sizes and tints. What is not a step of the spacing scale is a sum of steps,
/// or the window's own size.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SettingsDims {
    /// The window as it opens, and the smallest it may be dragged to.
    pub width: f32,
    pub height: f32,
    pub min_w: f32,
    pub min_h: f32,
    /// The section list: its narrowest, its first row's top, a row's pitch, the rows' inset from its sides.
    pub side_w: f32,
    pub nav_top: f32,
    pub nav_h: f32,
    pub nav_pad: f32,
    /// A section's glyph: from the row's left, its width; where the name starts.
    pub glyph_x: f32,
    pub glyph_w: f32,
    pub text_x: f32,
    /// The search field: its glyph's width, where the text starts.
    pub search_glyph: f32,
    pub search_text: f32,
    /// The page: its side margins, the title's top and height, the subtitle's top and height, the accent rule under
    /// them, where the first row starts.
    pub margin: f32,
    pub title_y: f32,
    pub title_h: f32,
    pub sub_y: f32,
    pub sub_h: f32,
    pub rule_y: f32,
    pub rule_w: f32,
    pub rule_h: f32,
    pub top: f32,
    /// A row, a caption's band in it, a sub-section's row, and the inset of what a row holds.
    pub row: f32,
    pub head: f32,
    pub sub: f32,
    pub pad: f32,
    /// A small round or glyph button, a section caption's button height.
    pub tap: f32,
    pub head_btn: f32,
    /// Around a button's text.
    pub btn_pad: f32,
    /// A swatch dot, a radio, the room either takes before the label.
    pub dot: f32,
    pub dot_room: f32,
    /// A toggle's width and height.
    pub toggle_w: f32,
    pub toggle_h: f32,
    /// A chip: around its text, its narrowest, its height, the room of a picture in it.
    pub chip_pad: f32,
    pub chip_min: f32,
    pub chip_h: f32,
    pub chip_pic: f32,
    /// A slider's track: its width, its height's half; a value written beside it takes at least `value_w`.
    pub track: f32,
    pub track_half: f32,
    pub value_w: f32,
    /// A typed field: around its text, its narrowest and widest.
    pub field_pad: f32,
    pub field_min: f32,
    pub field_max: f32,
    /// A colour swatch to pick.
    pub swatch: f32,
    /// A fold's chevron, as wide as the glyph, and the room it takes.
    pub chevron: f32,
    pub fold_room: f32,
    /// A picture before a label or in a chip.
    pub pic: f32,
    /// Under the last row, and around a row brought into view.
    pub end: f32,
    pub keep: f32,
    /// Tile grids: the gap, the inner padding, the sub's top under the picture, the name's line, the text's room when
    /// subs are shown, the check mark.
    pub tile_gap: f32,
    pub tile_pad: f32,
    pub tile_under: f32,
    pub tile_line: f32,
    pub tile_text: f32,
    pub tile_check: f32,
    /// Tile heights: a family, a palette, a layout preset, an accent; the preview's and the colour wheel's rows.
    pub family_tile: f32,
    /// Columns of the palette grid, of an element's palette grid, of the layout presets.
    pub palette_cols: usize,
    pub accent_cols: usize,
    pub preset_cols: usize,
    pub palette_tile: f32,
    pub preset_tile: f32,
    pub accent_tile: f32,
    pub preview: f32,
    pub wheel_row: f32,
    /// The colour wheel: its widest, its hue ring, the gap to the square, the knob, the before/after strip's width
    /// and height, a line under it.
    pub wheel: f32,
    pub ring: f32,
    pub knob: f32,
    pub compare_w: f32,
    pub compare_h: f32,
    pub line_h: f32,
    /// Body, title, small, caption and glyph sizes.
    pub body: f32,
    pub title: f32,
    pub small: f32,
    pub caption: f32,
    pub glyph: f32,
    /// What the text and the background lay over the window's ground: the card, the section list, a hairline, a
    /// chip at rest and hovered, a slider's and a toggle's track, a radio's ring, a field's ground.
    pub card_tint: f32,
    pub side_tint: f32,
    pub line_tint: f32,
    pub chip_tint: f32,
    pub chip_hot: f32,
    pub track_tint: f32,
    pub ring_tint: f32,
    pub field_tint: f32,
    /// A hovered field or a hovered tile's accent, a hovered button's accent.
    pub hot_tint: f32,
    pub tile_hot: f32,
    pub btn_hot: f32,
    /// A tile at rest, a tile's picture ground.
    pub tile_tint: f32,
    pub tile_ground: f32,
}

impl Look {
    /// The eight steps of the spacing scale, from the smallest; the last one, used only by the largest layouts, follows
    /// from the two before it.
    pub fn spaces(&self) -> [f32; 8] {
        let [s1, s2, s3, s4, s5, s6, s7] = [Tok::Space1, Tok::Space2, Tok::Space3, Tok::Space4, Tok::Space5, Tok::Space6, Tok::Space7].map(|t| self.get(t));
        [s1, s2, s3, s4, s5, s6, s7, s7 + s4]
    }

    pub fn settings(&self) -> SettingsDims {
        let [s1, s2, s3, s4, s5, s6, s7, s8] = self.spaces();
        let g = |t: Tok| self.get(t);
        let (nav_pad, glyph_x, glyph_w, search_glyph) = (s4 + s1, s5, s7, s6 + s2);
        let (title_y, sub_y, rule_w) = (s5 + s1, s5 + s1 + s8, s8 + s7);
        let rule_y = sub_y + s6 + s3;
        let tap = s7 + s2;
        // the glyph's own width: a box narrower than a large face's chevron ellipsizes it
        let chevron = g(Tok::TypeTitle).max(s6);
        let hover = self.hover();
        SettingsDims {
            width: 960.0,
            height: 720.0,
            min_w: 760.0,
            min_h: 520.0,
            side_w: 236.0,
            nav_top: s5,
            nav_h: s8 + s4,
            nav_pad,
            glyph_x,
            glyph_w,
            text_x: glyph_x + glyph_w + nav_pad,
            search_glyph,
            search_text: nav_pad + search_glyph + s4,
            margin: s7 + s2,
            title_y,
            title_h: s8 + s1,
            sub_y,
            sub_h: s6 + s2,
            rule_y,
            rule_w,
            rule_h: g(Tok::Rule),
            top: rule_y + s4,
            row: s8 + s5,
            head: s7 + s3,
            sub: s8,
            pad: s6,
            tap,
            head_btn: s7 + s1,
            btn_pad: s6 + s2,
            dot: s6 + s1,
            dot_room: s6 + s1 + s5,
            toggle_w: s8 + s4,
            toggle_h: s6 + s3,
            chip_pad: s6 + s3,
            chip_min: s8 + s6,
            chip_h: tap,
            chip_pic: s7,
            track: 220.0,
            track_half: s4 + s1,
            value_w: rule_w,
            field_pad: s7,
            field_min: 84.0,
            field_max: 240.0,
            swatch: s6 + s2,
            chevron,
            fold_room: chevron + s4 + s1,
            pic: s6 + s2,
            end: s7,
            keep: s5,
            tile_gap: s4,
            tile_pad: s3,
            tile_under: 17.0,
            tile_line: 18.0,
            tile_text: s8,
            tile_check: s6 + s3,
            family_tile: 104.0,
            palette_cols: 5,
            accent_cols: 8,
            preset_cols: 3,
            palette_tile: 62.0,
            preset_tile: 96.0,
            accent_tile: 40.0,
            preview: 232.0,
            wheel_row: 236.0,
            wheel: 212.0,
            ring: s6 + s1,
            knob: s3 + 1.0,
            compare_w: 240.0,
            compare_h: s8,
            line_h: s6 + s3,
            body: g(Tok::TypeBody),
            title: g(Tok::TypeDisplay) + s1,
            small: g(Tok::TypeLabel),
            caption: g(Tok::TypeLabel) + 1.0,
            glyph: g(Tok::TypeTitle),
            card_tint: hover,
            side_tint: hover / 2.0,
            line_tint: 0.1,
            chip_tint: hover,
            chip_hot: 2.0 * hover,
            track_tint: 0.2,
            ring_tint: 0.35,
            field_tint: 0.6,
            hot_tint: 0.08,
            tile_hot: 0.3,
            btn_hot: g(Tok::Veil),
            tile_tint: 0.08,
            tile_ground: 0.5,
        }
    }
}

/// The accents offered first, from the palettes.
pub const ACCENTS: [u32; 8] = [rgb(0xE0, 0x14, 0x2F), rgb(0xFF, 0x2D, 0x2D), rgb(0xFF, 0x1F, 0x5A), rgb(0xA9, 0x5C, 0xFF), rgb(0x3D, 0x8E, 0xFF), rgb(0x20, 0xD6, 0xF0), rgb(0x2C, 0xF5, 0x8C), rgb(0xFC, 0xEE, 0x0A)];

/// An animation's duration multipliers: slow, normal, fast.
pub const SLOT_PACES: [f32; 3] = [1.5, 1.0, 0.667];

/// A screen's sketch in the live preview and the layout tiles, each size a share of the screen: the margin's divisor,
/// the bars' depth across and along, then each element's width and height.
pub struct Sketch {
    pub margin: i32,
    pub bar_h: f32,
    pub bar_v: f32,
    pub dock_h: f32,
    pub status_h: f32,
    pub dock_v: f32,
    pub status_v: f32,
    pub clock: [f32; 2],
    pub gauges: [f32; 2],
    pub rail: [f32; 3],
    pub player: [f32; 2],
    pub actions: [f32; 2],
    /// A window: left, top, width, height in the free area; its caption's height in the screen.
    pub frame: [f32; 4],
    pub caption: f32,
    /// A menu: from the window's right, top, width, height.
    pub menu: [f32; 4],
    pub toast: [f32; 3],
    pub start: [f32; 2],
    pub flyout: [f32; 2],
    pub osd: [f32; 2],
    pub alt_tab: [f32; 4],
    pub second: [f32; 3],
    /// The gauges' fills, a tile's share of its bar, the list rows' pitch and length step.
    pub gauge_fills: [f32; 3],
    pub tile: f32,
    pub list_long: f32,
    /// The status bar's line, the player's artist line, a window's title.
    pub bar_line: f32,
    pub player_line: f32,
    pub frame_line: f32,
    pub list_step: f32,
    pub tile_n: i32,
    /// Tints: the wall under a family tile's panel, Neon's halo and rim, Holo's face and rim, Neon's time; the
    /// preview's wall and its two bands, a window's lines, the dim ink, a chosen row, the clock block in a layout tile.
    pub wall: f32,
    pub neon_halo: [f32; 2],
    pub holo_face: f32,
    pub holo_rim: f32,
    pub neon_time: f32,
    pub preview_wall: f32,
    pub bands: [f32; 2],
    pub lines: f32,
    pub dim: f32,
    pub chosen: f32,
    pub tile_tint: f32,
    pub mini_wall: f32,
    pub mini_clock: f32,
    pub mini_widget: f32,
    /// The preview's bands, top to bottom.
    pub band_n: i32,
    pub action_n: i32,
    pub list_n: i32,
}

pub const SKETCH: Sketch = Sketch {
    margin: 30,
    bar_h: 0.08,
    bar_v: 0.04,
    dock_h: 0.34,
    status_h: 0.16,
    dock_v: 0.44,
    status_v: 0.2,
    clock: [0.15, 0.12],
    gauges: [0.17, 0.2],
    rail: [0.06, 0.3, 0.4],
    player: [0.18, 0.11],
    actions: [0.14, 0.07],
    frame: [0.28, 0.22, 0.36, 0.52],
    caption: 0.07,
    menu: [0.07, 0.14, 0.13, 0.26],
    toast: [0.2, 0.4, 0.1],
    start: [0.24, 0.6],
    flyout: [0.22, 0.46],
    osd: [0.16, 0.06],
    alt_tab: [0.2, 0.38, 0.6, 0.24],
    second: [0.7, 0.28, 0.04],
    gauge_fills: [0.62, 0.38, 0.8],
    tile: 0.55,
    list_long: 0.75,
    bar_line: 0.6,
    player_line: 0.7,
    frame_line: 0.4,
    list_step: 0.08,
    tile_n: 6,
    wall: 0.12,
    neon_halo: [0.18, 0.45],
    holo_face: 0.35,
    holo_rim: 0.4,
    neon_time: 0.4,
    preview_wall: 0.08,
    bands: [0.16, 0.08],
    lines: 0.25,
    dim: 0.3,
    chosen: 0.22,
    tile_tint: 0.12,
    mini_wall: 0.06,
    mini_clock: 0.55,
    mini_widget: 0.28,
    band_n: 16,
    action_n: 3,
    list_n: 6,
};

/// `f` of `v`, rounded down as `v * percent / 100` would be.
pub fn share(v: i32, f: f32) -> i32 {
    (v as f32 * f + 0.001).floor() as i32
}

/// How much of the wall a glass panel of strength `g` lets through in the preview's sketch.
pub fn frost_sketch(g: u8) -> f32 {
    (g as f32 / 100.0 * 1.6).min(0.8)
}

/// The animation timings' sliders: from, to, step, in ms; the dock's reveal hint in percent of its length.
pub const WAKE_MS: (i32, i32, i32) = (300, 3000, 100);
pub const REVEAL_DELAY_MS: (i32, i32, i32) = (0, 3000, 100);
pub const REVEAL_MS: (i32, i32, i32) = (100, 1000, 20);
pub const REVEAL_HINT: (i32, i32, i32) = (10, 100, 5);
