//! The gauges' and the quick actions' derived values.
use super::{Look, Tok, def};

/// The gauges' sizes (DIP), text sizes and opacities, from the spacing and type scales.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GaugeDims {
    /// The column, the gap between gauges, the room between them and their card's edge.
    pub width: f32,
    pub gap: f32,
    pub card: f32,
    /// A redraw reaches this far past the column, and down at least this share of the screen.
    pub reach: f32,
    pub reach_down: f32,
    /// The family's own segments (length, gap), `None` for a continuous line; the segments the previous theme drew.
    pub seg: Option<(f32, f32)>,
    pub segments: (f32, f32),
    /// A bar's height against `track`, a disk's track, and whether the bar glows.
    pub bar_h: f32,
    pub track: f32,
    pub disk_track: f32,
    pub glow: bool,
    /// The glow: its opacity against the bar's, and how far it reaches left and right, up, down, in bar heights.
    pub glow_alpha: f32,
    pub glow_out: [f32; 3],
    /// A gauge's flash on a new reading: its opacity.
    pub flash_alpha: f32,
    /// How far what leads a gauge filling by steps stands out of its bar, above and below; the flash twice as far.
    pub lead: f32,
    /// Corpo's rule, then the room under it; the room over a row without it.
    pub rule_gap: f32,
    pub row_top: f32,
    /// A figure's least room, the room around the detail, where the texts sit against the figure, under the row.
    pub figure_min: f32,
    pub text_gap: f32,
    pub baseline: f32,
    pub row_bottom: f32,
    /// The cores under the CPU, the gap between their bars, the bars' height, Netrunner's cell and step.
    pub cores_top: f32,
    pub cores_gap: f32,
    pub cores_h: f32,
    pub cell: f32,
    pub cell_step: f32,
    /// A cold core's light.
    pub cell_alpha: f32,
    /// The disks: between two, between a name and its track.
    pub disk_gap: f32,
    pub disk_room: f32,
    /// The network's chart height and the room before its peak.
    pub chart: f32,
    pub chart_room: f32,
    /// Neon's tube: under its figure, its width and height, its halo and edge, under it.
    pub tube_gap: f32,
    pub tube: (f32, f32),
    pub tube_halo: f32,
    pub tube_edge: f32,
    pub column_gap: f32,
    /// Holo's ring: radius, width, the room inside it the figure keeps clear of.
    pub ring: f32,
    pub ring_w: f32,
    pub ring_room: f32,
    /// Under a column's name, and the room a column's detail keeps from its neighbours.
    pub name_gap: f32,
    pub detail_room: f32,
    /// The texts: name, figure and its spacing, a column's figure, detail, small and peak texts.
    pub label: f32,
    pub value: f32,
    pub value_track: f32,
    pub big: f32,
    pub body: f32,
    pub small: f32,
    pub peak: f32,
    /// Device pixels around a word's picture, for its shadow.
    pub word_pad: f32,
    /// The inks: soft, the words' shadow, Corpo's rule, the empty track, the upload, the halo.
    pub soft_alpha: f32,
    pub shade_alpha: f32,
    pub line_alpha: f32,
    pub empty_alpha: f32,
    pub up_alpha: f32,
    pub halo_alpha: f32,
}

/// The quick actions' sizes (DIP) and opacities.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ActionDims {
    pub height: f32,
    /// Under the buttons against the layout's gap, when something stands past them.
    pub below: f32,
    /// The icon, the wallpaper's, and their stroke.
    pub icon: f32,
    pub wall_icon: f32,
    pub stroke: f32,
    /// Between two buttons, before the layout's factor.
    pub step: f32,
    pub text: f32,
    pub text_track: f32,
    /// A named button's room besides its text, with and without an icon; the icon's lead and its gap to the text.
    pub room_icon: f32,
    pub room: f32,
    pub lead: f32,
    pub icon_gap: f32,
    /// A redraw's margin, and its room for the confirmation.
    pub margin: f32,
    pub grow: f32,
    /// The edge, fill and hovered fill's opacities, an armed button's fill.
    pub edge_alpha: f32,
    pub fill_alpha: f32,
    pub hot_alpha: f32,
    pub armed_alpha: f32,
    /// Corpo's underline under a hovered button, at least.
    pub underline: f32,
}

impl Look {
    pub fn gauges(&self) -> GaugeDims {
        let s = |n| self.space(n);
        let (title, body) = (self.get(Tok::TypeTitle) / def(Tok::TypeTitle), self.get(Tok::TypeBody) / def(Tok::TypeBody));
        GaugeDims {
            width: 420.0,
            gap: s(6) + s(1),
            card: (s(7) - s(1)).max(0.0),
            reach: s(8) * 2.0 + s(6),
            reach_down: 0.6,
            seg: self.col([None, Some((6.0, 2.0)), None, None]),
            segments: (14.0, 3.0),
            bar_h: self.col([0.5, 2.0, 1.5, 0.75]),
            track: s(2),
            disk_track: 3.0,
            glow: self.col([false, false, true, true]),
            glow_alpha: 0.22,
            glow_out: [0.6, 0.8, 1.8],
            flash_alpha: 0.9,
            lead: s(2),
            rule_gap: s(5),
            row_top: s(1),
            figure_min: 62.0,
            text_gap: s(5),
            baseline: 0.18,
            row_bottom: s(3),
            cores_top: 9.0,
            cores_gap: 3.0,
            cores_h: 14.0,
            cell: s(5),
            cell_step: 14.0,
            cell_alpha: 0.08,
            disk_gap: 7.0,
            disk_room: s(5),
            chart: 26.0,
            chart_room: s(4) + s(1),
            tube_gap: s(4),
            tube: (26.0, 150.0),
            tube_halo: s(3),
            tube_edge: 1.5,
            column_gap: s(5),
            ring: 52.0,
            ring_w: 5.0,
            ring_room: s(4) + s(1),
            name_gap: s(1),
            detail_room: s(4),
            label: 13.0 * title,
            value: 22.0 * title,
            value_track: 0.02,
            big: 28.0 * title,
            body: 14.0 * body,
            small: 12.0 * body,
            peak: 11.0 * body,
            word_pad: 4.0,
            soft_alpha: 0.72,
            shade_alpha: self.col([0.3, 0.3, 0.85, 0.3]),
            line_alpha: 0.09,
            empty_alpha: self.col([0.2, 0.2, 0.2, 0.12]),
            up_alpha: 0.7,
            halo_alpha: 0.35,
        }
    }

    pub fn actions(&self) -> ActionDims {
        let s = |n| self.space(n);
        ActionDims {
            height: self.col([40.0, 40.0, 44.0, 44.0]),
            below: 0.7,
            icon: 20.0,
            wall_icon: s(7),
            stroke: 1.8,
            step: s(4) + s(1),
            text: 15.0 * self.get(Tok::TypeTitle) / def(Tok::TypeTitle),
            text_track: 0.12,
            room_icon: 46.0,
            room: 36.0,
            lead: 18.0,
            icon_gap: s(4) + s(1),
            margin: s(2),
            grow: 200.0,
            edge_alpha: self.col([0.0, 0.35, 0.18, 0.16]),
            fill_alpha: self.col([0.0, 0.7, 0.6, 0.3]),
            hot_alpha: self.col([0.0, 0.14, 0.18, 0.2]),
            armed_alpha: 0.3,
            underline: 0.3,
        }
    }
}
