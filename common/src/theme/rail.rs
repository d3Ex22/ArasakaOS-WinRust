//! The group rail's derived values.
use super::{Look, Tok};

/// The rail's sizes (DIP), times (ms), text sizes and opacities, from the spacing, type and motion scales.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RailDims {
    /// Where the rail starts, the line of the focused button, a place's step along the carousel.
    pub top: f32,
    /// The screen height, logical px, `top` and `line` are set for: a shorter one brings them up.
    pub screen: f32,
    pub line: f32,
    pub step: f32,
    /// The buttons: width, the most they widen to for a long name, height, the room besides their name.
    pub width: f32,
    pub width_max: f32,
    pub height: f32,
    pub room: f32,
    /// The padding inside a button, the gap before its count, a group's icon and the gap after it.
    pub pad: f32,
    pub count_gap: f32,
    pub icon: f32,
    pub icon_gap: f32,
    /// How a button reveals from the screen's edge: past its width, and the clip's slack.
    pub reveal: f32,
    pub reveal_slack: f32,
    /// A long name fades out over this much where the button cuts it, while it stands still.
    pub name_fade: f32,
    /// The compact style's size.
    pub compact: f32,
    /// The texts: a button's count, its name and its spacing, the menu's heading, count, entries and initials.
    pub count: f32,
    pub name: f32,
    pub name_track: f32,
    pub head: f32,
    pub head_track: f32,
    pub entries: f32,
    pub entries_track: f32,
    pub entry: f32,
    pub initial: f32,
    /// Corpo's and Netrunner's straight list: its step against `step`, how much fainter each place, the faintest.
    pub list: (f32, f32, f32),
    /// Neon's plates stepping aside: the scale past the next one, the opacity of the next and of those past it, the
    /// inset of each place.
    pub aside: (f32, f32, f32, f32),
    /// Holo's arc: the angle of each place and the widest, its radius, how much it shrinks and fades, its inset.
    pub arc: (f32, f32, f32, f32, f32, f32),
    /// The smallest a button shrinks to toward the ends, and how much smaller each place makes it.
    pub shrink: (f32, f32),
    /// A pointer this far from the focus line turns the carousel, in steps.
    pub reach: f32,
    /// The menu: padding at the top, the sides and the bottom; gaps between rows and columns; an entry's padding, the
    /// room besides its name and between its icon and its name; under the heading; the most its grid takes in height
    /// and the menu in width; its room past the heading; its gap to the buttons.
    pub menu_pad: (f32, f32, f32),
    pub row_gap: f32,
    pub col_gap: f32,
    pub item_pad: f32,
    pub item_room: f32,
    pub item_gap: f32,
    pub head_gap: f32,
    pub grid_max: f32,
    pub menu_max: f32,
    pub head_room: f32,
    pub menu_gap: f32,
    /// An initial's plate corner, a hovered entry's reach past its cell.
    pub plate_cut: f32,
    pub hover_out: f32,
    /// The room around an app following the pointer, and its opacity when it is a group.
    pub ghost_pad: f32,
    pub ghost_alpha: f32,
    /// A press moves this far before it drags.
    pub drag: f32,
    /// A long name scrolls at this speed (px/s), comes again after this gap, rests this long (s) at each end.
    pub scroll: f32,
    pub loop_gap: f32,
    pub rest: f32,
    /// The carousel's turn, the others making way for a drag, the rest before a menu opens and closes, a drag's turn
    /// at an end.
    pub glide_ms: f32,
    pub slide_ms: f32,
    pub open_ms: f32,
    pub close_ms: f32,
    pub edge_ms: f32,
    /// The colour of an entry without an icon: saturation and lightness, and the lightness step it takes until its
    /// initial reads.
    pub hue: (f32, f32),
    pub hue_step: f32,
    /// The buttons' edge, fill, hovered edge and fill opacities; the menu's rules and names.
    pub edge_alpha: f32,
    pub fill_alpha: f32,
    pub hot_edge_alpha: f32,
    pub hot_fill_alpha: f32,
    pub rule_alpha: f32,
    pub names_alpha: f32,
}

impl Look {
    pub fn rail(&self) -> RailDims {
        let (s, ts) = (|n| self.space(n), self.get(Tok::TypeScale));
        RailDims {
            top: 400.0,
            screen: 1440.0,
            line: 290.0,
            step: 74.0,
            width: 252.0,
            width_max: 330.0,
            height: 60.0,
            room: 2.0 * (s(6) + s(2)) + s(4) + s(1),
            pad: s(6) + s(2),
            count_gap: s(4) + s(1),
            icon: 22.0,
            icon_gap: s(4) + s(1),
            reveal: s(4),
            reveal_slack: s(2),
            name_fade: s(5),
            compact: 0.8,
            count: 16.0 * ts,
            name: 20.0 * ts,
            name_track: 4.4 * ts,
            head: 20.0 * ts,
            head_track: 6.0 * ts,
            entries: 16.0 * ts,
            entries_track: 1.6 * ts,
            entry: 22.0 * ts,
            initial: 16.0 * ts,
            list: self.col([(0.85, 0.2, 0.4), (0.75, 0.17, 0.4), (0.85, 0.2, 0.4), (0.85, 0.2, 0.4)]),
            aside: (0.9, 0.55, 0.3, 12.0),
            arc: (0.38, 1.3, 230.0, 0.9, 0.26, 160.0),
            shrink: (0.7, 0.08),
            reach: 1.5,
            menu_pad: (30.0, 34.0, 34.0),
            row_gap: s(2),
            col_gap: s(7) + s(2),
            item_pad: 11.0,
            item_room: 14.0,
            item_gap: 14.0,
            head_gap: s(6),
            grid_max: 616.0,
            menu_max: 780.0,
            head_room: 40.0,
            menu_gap: s(4),
            plate_cut: s(3),
            hover_out: s(3),
            ghost_pad: s(4) + s(1),
            ghost_alpha: 0.92,
            drag: s(4),
            scroll: 40.0,
            loop_gap: 56.0,
            rest: 1.6,
            glide_ms: self.get(Tok::Deploy),
            slide_ms: 160.0,
            open_ms: 55.0,
            close_ms: 260.0,
            edge_ms: 420.0,
            hue: (0.42, 0.30),
            hue_step: 0.02,
            edge_alpha: self.col([0.18, 0.3, 0.18, 0.16]),
            fill_alpha: self.col([0.6, 0.7, 0.6, 0.3]),
            hot_edge_alpha: self.col([0.35, 1.0, 1.0, 0.6]),
            hot_fill_alpha: self.col([0.1, 0.14, 0.2, 0.2]),
            rule_alpha: 0.1,
            names_alpha: 0.86,
        }
    }
}
