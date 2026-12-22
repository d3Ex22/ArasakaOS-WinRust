//! Start's derived values.
use super::{Look, Tok, def};

/// Start's sizes (DIP), counts and opacities, from the spacing and type scales.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct StartDims {
    /// The full menu, and the search the dock's button opens, as tall as its results up to its height.
    pub width: f32,
    pub height: f32,
    pub search_width: f32,
    pub search_height: f32,
    /// Around the panel's content, between its blocks, the room kept from the screen's edge.
    pub pad: f32,
    pub gap: f32,
    pub margin: f32,
    /// A row, a letter or head row, the search field, a foot button, the switch between home and list.
    pub row: f32,
    pub letter: f32,
    pub field: f32,
    pub foot: f32,
    pub nav: f32,
    /// The home's grid: columns, rows, a row's height; the most launched apps under it.
    pub pin_cols: usize,
    pub pin_rows: usize,
    pub pin_h: f32,
    pub most: usize,
    /// The texts: title, count and labels, the setting tag, the query, a letter, an item, a pin's name and initial.
    pub title: f32,
    pub label: f32,
    pub tag: f32,
    pub query: f32,
    pub letter_text: f32,
    pub item: f32,
    pub pin_name: f32,
    pub initial: f32,
    /// The glyphs and their stroke: search, gear, folder, chevron, foot.
    pub glyph_line: f32,
    pub search: f32,
    pub gear: f32,
    pub folder: f32,
    pub chevron: f32,
    pub foot_glyph: f32,
    /// A row: its texts' inset, a folder's indent, the picture and the name's start, the room at the end.
    pub inset: f32,
    pub indent: f32,
    pub picture: f32,
    pub name_x: f32,
    pub tag_room: f32,
    pub chevron_room: f32,
    pub chevron_x: f32,
    /// Under a letter and a head, the room besides the switch's and the settings button's text, a foot's gap.
    pub letter_gap: f32,
    pub head_gap: f32,
    pub nav_room: f32,
    pub foot_room: f32,
    pub foot_gap: f32,
    /// The search field: its glyph's inset, the text's start; the caret's gap, half height, width and lead.
    pub search_x: f32,
    pub text_x: f32,
    pub caret_gap: f32,
    pub caret_half: f32,
    pub caret_w: f32,
    pub caret_lead: f32,
    /// A pin: its icon, from the cell's top, the name's gap under it.
    pub pin_icon: f32,
    pub pin_top: f32,
    pub pin_gap: f32,
    pub scrollbar_min: f32,
    /// The scrolled list's glide, a time constant.
    pub glide_ms: f32,
    /// The chosen and hovered fills, the field's edge empty and typed in, the switch's edge, the foot's rule, the
    /// scrollbar.
    pub sel_alpha: f32,
    pub hover_alpha: f32,
    pub edge_alpha: [f32; 2],
    pub nav_alpha: f32,
    pub rule_alpha: f32,
    pub bar_alpha: f32,
}

impl Look {
    pub fn start(&self) -> StartDims {
        let s = |n| self.space(n);
        StartDims {
            width: 600.0,
            height: 700.0,
            search_width: 440.0,
            search_height: 460.0,
            pad: s(6) + s(2),
            gap: s(5) + s(1),
            margin: s(4),
            row: 44.0,
            letter: 30.0,
            // as tall as the typed text asks, at the default size or larger
            field: 44.0 * (self.get(Tok::TypeLarge) / def(Tok::TypeLarge)).max(1.0),
            foot: 40.0,
            nav: 30.0,
            pin_cols: 6,
            pin_rows: 2,
            pin_h: 78.0,
            most: 3,
            title: def(Tok::TypeTitle),
            label: 11.0,
            tag: 10.0,
            query: self.get(Tok::TypeLarge),
            letter_text: 13.0,
            item: def(Tok::TypeTitle),
            pin_name: def(Tok::TypeLabel),
            initial: 18.0,
            glyph_line: 1.6,
            search: 18.0,
            gear: 22.0,
            folder: 24.0,
            chevron: 16.0,
            foot_glyph: 20.0,
            inset: s(4) + s(1),
            indent: 22.0,
            picture: 28.0,
            name_x: 48.0,
            tag_room: s(7),
            chevron_room: 40.0,
            chevron_x: 28.0,
            letter_gap: s(2),
            head_gap: s(3),
            nav_room: 28.0,
            foot_room: s(6),
            foot_gap: s(3),
            search_x: s(5) + s(1),
            text_x: 44.0,
            caret_gap: s(1),
            caret_half: s(4) + s(1),
            caret_w: 1.5,
            caret_lead: 3.0,
            pin_icon: 36.0,
            pin_top: s(4) + s(1),
            pin_gap: s(3),
            scrollbar_min: s(7),
            glide_ms: 70.0,
            sel_alpha: 0.16,
            hover_alpha: 0.05,
            edge_alpha: [0.35, 0.8],
            nav_alpha: 0.2,
            rule_alpha: 0.25,
            bar_alpha: 0.5,
        }
    }
}
