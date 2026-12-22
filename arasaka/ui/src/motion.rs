//! The motion curves every part of the shell moves with, so one gesture moves the same wherever it plays. The
//! durations are the motion scale's steps, read from each element's look (`winrust_common::theme`); the neon strike,
//! held keys rather than a curve, is the shell's `anim::STRIKE`.
pub use winrust_common::theme::Bezier;
use winrust_common::theme::Curve;

/// Coming into view or to rest: fast, then settling.
pub const ARRIVE: Bezier = Curve::Arrive.bezier().unwrap();
/// Going away: slow to start, gone at speed.
pub const LEAVE: Bezier = Curve::Leave.bezier().unwrap();
/// A little past the mark, then back to it.
pub const SETTLE: Bezier = Curve::Settle.bezier().unwrap();

/// Where `curve` is at `t`, 0 to 1, of its time.
pub fn ease(curve: Bezier, t: f32) -> f32 {
    // the solver lands a hair off the ends, which would leave a faded element a hair visible
    match t {
        ..=0.0 => 0.0,
        1.0.. => 1.0,
        _ => crate::bezier(curve, t).0,
    }
}

/// Where what left `from` and goes through `legs`, each `(s, place reached, curve)`, is after `t` s.
pub fn reached(mut from: (f32, f32), legs: &[(f32, (f32, f32), Bezier)], mut t: f32) -> (f32, f32) {
    for &(long, to, curve) in legs {
        if t < long {
            let p = ease(curve, t / long);
            return (from.0 + (to.0 - from.0) * p, from.1 + (to.1 - from.1) * p);
        }
        (from, t) = (to, t - long);
    }
    from
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SMOOTH;

    #[test]
    fn every_curve_runs_from_rest_to_its_end() {
        for c in [ARRIVE, LEAVE, SETTLE] {
            assert!(ease(c, 0.0).abs() < 1e-3 && (ease(c, 1.0) - 1.0).abs() < 1e-3);
        }
        assert!(ease(ARRIVE, 0.3) > 0.6 && ease(LEAVE, 0.3) < 0.2);
        assert!((0..=100).map(|i| ease(SETTLE, i as f32 / 100.0)).any(|y| y > 1.0));
    }

    #[test]
    fn what_is_on_its_way_is_between_its_legs() {
        let legs = [(1.0, (10.0, 0.0), SMOOTH), (1.0, (10.0, 4.0), SMOOTH)];
        let at = |t: f32| reached((0.0, 0.0), &legs, t);
        assert_eq!((at(0.0), at(1.0), at(9.0)), ((0.0, 0.0), (10.0, 0.0), (10.0, 4.0)));
        let (x, y) = at(1.5);
        assert!(x == 10.0 && (y - 2.0).abs() < 1e-2);
    }
}
