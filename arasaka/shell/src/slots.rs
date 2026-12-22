//! How each animation slot plays: look.txt's pick (`theme::motion`) laid onto the shell's motion primitives. Every
//! variant names the closest primitive the shell has; an element that gives a variant a motion of its own matches on
//! `Play::variant` before falling back to `Play::prim`.
use arasaka_ui::Opening;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use winrust_common::theme::{self, Curve, Element, Slot, Tok};

/// The shell's motion primitives.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Prim {
    /// `Gpu::fade`.
    Fade,
    /// Up the last few pixels while it fades in.
    Rise,
    /// In from the side, whole.
    Slide,
    /// Up past its place and settling there, over the light it rides on.
    Float,
    /// Down and smaller while it fades out.
    Sink,
    /// Back into the bar, whole.
    Retract,
    /// Struck by an arc: dark, lit, dark once more, then on, in hard states.
    Strike,
    /// From further and out of focus, then sharp from its middle to its edges.
    Holo,
    /// Planes before and behind it meeting into one.
    Planes,
    /// Read band by band behind cursors.
    Scan,
    /// Out of a wire drawn along its side.
    Wire,
    /// Filled from its left end behind a lit front.
    Fill,
    /// Squares lighting outward, each turning into its part of it.
    Grid,
    /// Squares landing out of order.
    Packets,
    /// Its lines crossing from both sides.
    Comb,
    /// Thrown in from the side, past its place and back.
    Throw,
    /// Dropped onto its place.
    Drop,
    /// Cut out in glitch slices.
    Glitch,
    /// Flickering out.
    Flickout,
    /// Shut by a blade onto the edge it opened from.
    Fold,
    /// `Gpu::unfold`, opening this way, its rows coming in after it when the bool says so.
    Unfold(Opening, bool),
    /// `Gpu::rows_in`, as the style says.
    Rows(RowStyle),
    /// In whole steps.
    Steps,
    /// Played by its element from the variant's name alone: the start-up, a wake, a wallpaper transition, a hover sweep, a tile's
    /// motion, the curtain, the focus edge.
    Named,
}

/// How a menu's rows come in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RowStyle {
    /// Sliding the last few pixels from the left.
    Near,
    /// From further, one after the other more slowly.
    Far,
    /// Typed on: each lit in hard steps.
    Type,
    /// Each striking like a tube.
    Strike,
    /// Rising from below.
    Rise,
}

/// One slot as it plays now.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Play {
    pub variant: &'static str,
    pub prim: Prim,
    /// With the user's speed and the slot's own factor.
    pub ms: f32,
    pub curve: Curve,
}

/// The primitive that plays `variant` of `slot`: two variants of a slot never play the same.
fn prim(slot: Slot, variant: &str) -> Prim {
    use Prim::*;
    use Slot::*;
    match (slot, variant) {
        (Boot | Wake | WinOpen | WinClose | WinMinimize | WinMaximize, _) => Named,
        (MenuOpen, "edge") => Unfold(Opening::Edge, true),
        (StartOpen, "edgeRows") => Unfold(Opening::Outline, true),
        (StartOpen, "edge") | (AltOpen, "unfold") => Unfold(Opening::Edge, false),
        (MenuOpen, "wipe") => Unfold(Opening::Wipe, true),
        (MenuOpen, "fade") => Unfold(Opening::Fade, true),
        (MenuOpen, "split") => Unfold(Opening::Split, true),
        (Slot::Rows, "slide20") => Prim::Rows(RowStyle::Near),
        (Slot::Rows, "slide30") => Prim::Rows(RowStyle::Far),
        (Slot::Rows, "typeon") => Prim::Rows(RowStyle::Type),
        (Slot::Rows, "strikeRows") => Prim::Rows(RowStyle::Strike),
        (Slot::Rows, _) => Prim::Rows(RowStyle::Rise),
        (_, "scan" | "scanType" | "scanin") => Scan,
        (_, "wire") => Wire,
        (_, "riseFill") => Fill,
        (_, "strike") => Strike,
        (_, "lens" | "projection") => Holo,
        (_, "grid") => Grid,
        (_, "transmission") => Packets,
        (_, "segs") => Comb,
        (DockReveal | ToastIn | Osd, "rise") => Rise,
        (AltOpen, "zoom") => Planes,
        (DockReveal, "slide") => Slide,
        (ToastIn, "slide") => Throw,
        (Osd, "settle") => Drop,
        (DockReveal, "float") => Float,
        (_, "cut") => Glitch,
        (_, "flickout") => Flickout,
        (_, "sink") => Sink,
        (_, "retract") => Retract,
        (_, "fold") => Fold,
        (MenuClose | AltClose | ToastOut, _) => Fade,
        (Gauge, "steps" | "steps8") => Steps,
        _ => Named,
    }
}

/// How long `slot` takes at speed 1, in ms: a step of its element's motion scale.
fn base_ms(slot: Slot, a: &theme::Animations, l: &theme::Look) -> f32 {
    match (slot, slot.step()) {
        (Slot::Wake, _) => a.wake_ms as f32,
        (Slot::DockReveal, _) => a.reveal_ms as f32,
        // too short to read at their own step
        (Slot::AltOpen | Slot::AltClose | Slot::ToastIn | Slot::ToastOut | Slot::Osd, Some(t)) => 2.0 * l.get(t),
        (_, t) => t.map_or(0.0, |t| l.get(t)),
    }
}

/// How many times the slot's base `variant` takes: a start-up or an idle staged as a scene has more to show.
fn length(slot: Slot, variant: &str) -> f32 {
    match slot {
        Slot::Boot => theme::boot_length(variant),
        Slot::Idle => theme::doze_length(variant),
        Slot::DockReveal => theme::reveal_length(variant),
        _ => 1.0,
    }
}

/// `m` laid onto the shell: with Windows' animations off, a fade out in `GONE_MS`.
fn laid(slot: Slot, m: theme::Motion, a: &theme::Animations) -> Play {
    let l = theme::of(slot.element());
    let t = l.timing(m.set);
    if m.fade_only {
        return Play { variant: m.variant, prim: Prim::Fade, ms: l.get(Tok::Gone), curve: t.leave };
    }
    Play { variant: m.variant, prim: prim(slot, m.variant), ms: base_ms(slot, a, &l) * length(slot, m.variant) * m.dur, curve: if slot.leaves() { t.leave } else { t.ease } }
}

/// The slots that do not play for now, a bit each.
static STILL: AtomicU32 = AtomicU32::new(0);

/// Runs `f` with `slots` not playing: the settings window shows the motion asked for, without the one before it.
pub fn still<T>(slots: &[Slot], f: impl FnOnce() -> T) -> T {
    STILL.store(slots.iter().fold(0, |b, &s| b | 1 << s as u32), Relaxed);
    let done = f();
    STILL.store(0, Relaxed);
    done
}

/// How `slot` plays on `e`, `None` when it does not.
pub fn play(e: Element, slot: Slot) -> Option<Play> {
    if STILL.load(Relaxed) & (1 << slot as u32) != 0 {
        return None;
    }
    theme::motion(e, slot).map(|m| laid(slot, m, &theme::setup().anim))
}

/// How `slot` plays where it plays by default.
pub fn of(slot: Slot) -> Option<Play> {
    play(slot.element(), slot)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use winrust_common::theme::{Family, Motion};

    /// What `p` shows at nine moments of its time, as `Skin::arrive`, `Skin::leave`, `Skin::rows_in` and
    /// `Gpu::unfold` play it, `None` when it plays in pieces (`shards`): opacity, travel across and along, the share shown, the accent lines and the rows.
    fn frames(p: Prim, d: &theme::SkinDims) -> Option<Vec<[f32; 6]>> {
        let o = theme::global().opening();
        let held = |keys: theme::Keys, t: f32| keys.iter().rev().find(|k| k.0 <= t).map_or(0.0, |k| k.1);
        (1..10).map(|i| i as f32 / 10.0).map(|t| {
            let unfold = |lines: f32, reveal: f32, rows: bool| [1.0, 0.0, 0.0, reveal, lines, f32::from(u8::from(rows))];
            Some(match p {
                Prim::Fade | Prim::Named => [t, 0.0, 0.0, 1.0, 0.0, 0.0],
                Prim::Rise => [t, 0.0, 1.0 - t, 1.0, 0.0, 0.0],
                Prim::Slide => [1.0, 1.0 - t, 0.0, 1.0, 0.0, 0.0],
                Prim::Strike => [1.0 - held(o.dark, t), 0.0, 0.0, 1.0, held(o.lit, t), 0.0],
                Prim::Holo => [crate::anim::along(o.lens, t), 0.0, 0.0, o.lens_from + (1.0 - o.lens_from) * t, o.fringe * (1.0 - t), 0.0],
                Prim::Unfold(Opening::Edge, rows) => unfold(4.0, if t < 0.38 { 0.0 } else { t }, rows),
                Prim::Unfold(Opening::Outline, rows) => unfold(5.0, if t < 0.38 { 0.0 } else { 1.0 }, rows),
                Prim::Unfold(Opening::Split, rows) => unfold(2.0, if t < 0.38 { 0.0 } else { t }, rows),
                Prim::Unfold(Opening::Wipe, rows) => unfold(1.0, t, rows),
                Prim::Unfold(Opening::Fade, rows) => [t, 0.0, 1.0 - t, 1.0, 0.0, f32::from(u8::from(rows))],
                Prim::Rows(style) => match style {
                    RowStyle::Near => [t, d.rows_slide.0 * (1.0 - t), 0.0, 1.0, 0.0, 1.0],
                    RowStyle::Far => [t, d.rows_slide.1 * (1.0 - t), 0.0, 1.0, 0.0, 2.0],
                    RowStyle::Type => [held(d.data, t), 0.0, 0.0, 1.0, 0.0, 2.0],
                    RowStyle::Strike => [held(d.strike, t), 0.0, 0.0, 1.0, 0.0, 1.0],
                    RowStyle::Rise => [t, 0.0, d.rows_rise * (1.0 - t), 1.0, 0.0, 1.0],
                },
                _ => return None,
            })
        }).collect()
    }

    #[test]
    fn two_choices_of_an_animation_never_play_the_same() {
        let d = theme::of(Element::Menus).skin();
        use Slot::*;
        // their elements draw them from the variant's name, and their own tests tell them apart
        let by_name = [Boot, Wake, Idle, DockHover, DockPress, DockLaunch, DockAttention, AltMove, Wallpaper, Gauge, HoverSweep, Focus, WinOpen, WinClose, WinMinimize, WinMaximize];
        for &slot in Slot::ALL.iter().filter(|s| !by_name.contains(s)) {
            let played: Vec<(&str, Prim)> = slot.variants().iter().map(|&v| (v, prim(slot, v))).collect();
            for (i, (a, pa)) in played.iter().enumerate() {
                for (b, pb) in &played[i + 1..] {
                    assert!(pa != pb && (frames(*pa, &d) != frames(*pb, &d) || frames(*pa, &d).is_none()), "{slot:?}: {a} and {b} play the same");
                }
            }
        }
        assert_eq!(prim(MenuOpen, "split"), Prim::Unfold(Opening::Split, true));
        assert_eq!(prim(StartOpen, "edge"), Prim::Unfold(Opening::Edge, false));
        assert_eq!(prim(Wallpaper, "crt"), Prim::Named);
    }

    #[test]
    fn speed_and_windows_settings_reach_the_play() {
        let a = theme::Animations::default();
        let m = Motion { set: Family::Netrunner, variant: "edge", dur: 0.5, fade_only: false };
        let p = laid(Slot::MenuOpen, m, &a);
        assert_eq!((p.prim, p.ms, p.curve), (Prim::Unfold(Opening::Edge, true), theme::def(Tok::Deploy) * 0.5, Curve::Steps(3)));
        let gone = laid(Slot::MenuClose, Motion { fade_only: true, variant: "sink", ..m }, &a);
        assert_eq!((gone.prim, gone.ms, gone.curve), (Prim::Fade, 120.0, Curve::Leave));
        assert_eq!(laid(Slot::DockReveal, Motion { dur: 1.0, ..m }, &a).ms, 320.0);
        assert_eq!(laid(Slot::Wake, Motion { dur: 2.0, ..m }, &a).ms, 2200.0);
    }

    /// Held by the tests that write look.txt (the sandbox's) and by those that read what it picks.
    pub(crate) fn writing() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `key=v` written to look.txt as the settings window writes it, then read as after its broadcast.
    pub(crate) fn written(key: &str, v: Option<&str>) {
        theme::set(key, v).unwrap();
        winrust_common::style::reload();
        let line = v.map(|v| format!("{key}={v}"));
        let file = std::fs::read_to_string(winrust_common::env_dir("ProgramData").unwrap().join("WinRust").join("look.txt")).unwrap();
        assert_eq!(file.lines().find(|l| l.starts_with(&format!("{key}="))).map(str::to_string), line);
    }

    #[test]
    fn every_pick_the_settings_write_is_what_plays() {
        use winrust_common::theme::SlotPick;
        let _w = writing();
        // the animations play whatever Windows' own setting on this machine
        written("anim.windows", Some("off"));
        for &slot in Slot::ALL {
            let key = format!("anim.{}", slot.name());
            for &v in slot.variants() {
                for dur in [None, Some(2.0)] {
                    written(&key, Some(&SlotPick { variant: Some(v), dur, off: false }.text()));
                    let p = of(slot).unwrap_or_else(|| panic!("{slot:?} {v}: plays nothing"));
                    assert_eq!((p.variant, p.prim), (v, prim(slot, v)), "{slot:?} {v}");
                    assert_eq!(p.ms, base_ms(slot, &theme::setup().anim, &theme::of(slot.element())) * length(slot, v) * dur.unwrap_or(1.0), "{slot:?} {v}");
                }
            }
            written(&key, Some("off"));
            assert_eq!(of(slot), None, "{slot:?} off");
            written(&key, None);
        }
        written("anim.windows", None);
    }

    #[test]
    fn every_wake_pick_wakes_its_own_way() {
        use crate::anim::{self, Part};
        let _w = writing();
        // the animations play whatever Windows' own setting on this machine
        written("anim.windows", Some("off"));
        let parts = [Part::Tray, Part::Clock, Part::Button(3), Part::Gauge(2), Part::Acts, Part::Player];
        let seen: Vec<_> = Slot::Wake.variants().iter().map(|&v| {
            written("anim.wake", Some(&format!(":{v}:")));
            let curve = |delay: f32| (0..=24).map(|i| anim::strike(i as f32 * 100.0, delay, 900.0)).collect::<Vec<_>>();
            (v, anim::wake_reboots(), curve(0.0), parts.iter().map(|p| anim::wake_flicker(p, (0.0, 0.0))).collect::<Vec<_>>())
        }).collect();
        written("anim.wake", None);
        written("anim.windows", None);
        for (i, a) in seen.iter().enumerate() {
            for b in &seen[i + 1..] {
                assert_ne!((a.1, &a.2, &a.3), (b.1, &b.2, &b.3), "{} and {} wake the same", a.0, b.0);
            }
        }
        assert_eq!(seen.iter().filter(|s| s.1).map(|s| s.0).collect::<Vec<_>>(), ["strikeCur"], "only the long wake reboots the picture");
    }
}
