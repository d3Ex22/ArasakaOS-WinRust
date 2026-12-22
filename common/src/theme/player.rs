//! The media player's derived values.
use super::{Look, Tok, def};

/// The player's sizes (DIP) and opacities, from the spacing and type scales.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PlayerDims {
    pub width: f32,
    /// The compact style's width against the full one.
    pub compact: f32,
    pub cover: f32,
    pub cover_cut: f32,
    /// The note on a cover the track has none of.
    pub note: f32,
    pub button: f32,
    pub button_gap: f32,
    pub glyph: f32,
    /// From the top and from the sides to what is inside.
    pub pad: f32,
    pub side: f32,
    /// Between the texts and the buttons, the title and the artist.
    pub text_gap: f32,
    pub line_gap: f32,
    /// Under the cover to the track, its height, under it to the times, under the times.
    pub track_gap: f32,
    pub track: f32,
    pub time_gap: f32,
    pub bottom: f32,
    pub title: f32,
    pub title_track: f32,
    pub artist: f32,
    pub time: f32,
    /// The plain cover's gradient, as shares of the tint.
    pub placeholder: [f32; 2],
    /// The track's empty part, a hovered button's edge, its fill as a tint and that tint's opacity.
    pub empty_alpha: f32,
    pub edge_alpha: f32,
    pub hot_tint: f32,
    pub hot_alpha: f32,
}

impl Look {
    pub fn player(&self) -> PlayerDims {
        let (s, ts) = (|n| self.space(n), self.get(Tok::TypeScale));
        // the title and the artist follow the family's title and body sizes, a step larger
        let (title, body) = (self.get(Tok::TypeTitle) / def(Tok::TypeTitle), self.get(Tok::TypeBody) / def(Tok::TypeBody));
        let (cover, button, button_gap, pad, side, text_gap) = (58.0, 36.0, s(2), s(6), s(6) + s(2), s(4));
        // the title keeps its room: a wider spacing widens the player
        let room = 182.0;
        PlayerDims {
            width: 2.0 * side + pad + cover + text_gap + 3.0 * button + 2.0 * button_gap + room,
            compact: 0.8,
            cover,
            cover_cut: s(4) + s(1),
            note: 22.0 * ts,
            button,
            button_gap,
            glyph: 18.0,
            pad,
            side,
            text_gap,
            line_gap: s(1),
            track_gap: s(4) + s(1),
            track: 4.0,
            time_gap: s(3),
            bottom: 14.0,
            title: 17.0 * title,
            title_track: 0.1,
            artist: 15.0 * body,
            time: 13.0 * ts,
            placeholder: [0.52, 0.08],
            empty_alpha: 0.2,
            edge_alpha: 0.35,
            hot_tint: 0.12,
            hot_alpha: 0.9,
        }
    }
}
