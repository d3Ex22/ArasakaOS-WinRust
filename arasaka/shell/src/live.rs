//! A new look without a new start. On the settings window's broadcast the shell compares each element's
//! `theme::paint_key` and `theme::shape_key` with those it drew with, and hands what changed to the element's owner:
//! new colours are a repaint, a new family, glass or layout a rebuild.
use arasaka_ui::Gpu;
use winrust_common::theme::{self, ELEMENTS, Element};
use windows::core::Result;

/// How far a new look reaches into an element, least first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Change {
    /// New colours or glass strength: new brushes, then a repaint.
    Paint,
    /// A new family, glass turned on or off, a new layout: built again, then painted.
    Shape,
}

/// What each element has to do, by `Element as usize`; `None`: nothing changed for it.
pub type Todo = [Option<Change>; ELEMENTS];

/// What owns an element's surfaces takes a new look.
pub trait Restyle {
    /// Takes the new look (`theme::of(e)`, `theme::tokens`, `theme::layout()`) for the elements of `todo` it owns, each
    /// as far as its `Change` says.
    fn restyle(&mut self, gpu: &Gpu, todo: &Todo) -> Result<()>;
}

/// Each element's paint and shape keys, as drawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Keys([(u64, u64); ELEMENTS]);

impl Keys {
    pub fn now() -> Keys {
        Keys(std::array::from_fn(|i| (theme::paint_key(Element::ALL[i]), theme::shape_key(Element::ALL[i]))))
    }

    /// What going from `self` to `now` asks of each element.
    pub fn todo(&self, now: &Keys) -> Todo {
        std::array::from_fn(|i| {
            let ((p0, s0), (p1, s1)) = (self.0[i], now.0[i]);
            if s0 != s1 {
                Some(Change::Shape)
            } else {
                (p0 != p1).then_some(Change::Paint)
            }
        })
    }
}

/// The most any of `elements` has to do.
pub fn most(todo: &Todo, elements: &[Element]) -> Option<Change> {
    elements.iter().filter_map(|&e| todo[e as usize]).max()
}

/// Runs `owner`'s restyle when `todo` touches one of its `elements`.
pub fn apply(owner: &mut impl Restyle, gpu: &Gpu, todo: &Todo, elements: &[Element]) -> Result<()> {
    if most(todo, elements).is_none() {
        return Ok(());
    }
    owner.restyle(gpu, todo)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(f: impl Fn(Element) -> (u64, u64)) -> Keys {
        Keys(std::array::from_fn(|i| f(Element::ALL[i])))
    }

    #[test]
    fn a_shape_change_outranks_a_paint_one() {
        let was = keys(|_| (1, 1));
        let now = keys(|e| match e {
            Element::Dock => (2, 1),
            Element::Clock => (2, 2),
            Element::Start => (1, 2),
            _ => (1, 1),
        });
        let todo = was.todo(&now);
        assert_eq!(todo[Element::Dock as usize], Some(Change::Paint));
        assert_eq!(todo[Element::Clock as usize], Some(Change::Shape));
        assert_eq!(todo[Element::Start as usize], Some(Change::Shape));
        assert_eq!(todo.iter().flatten().count(), 3);
        assert_eq!(was.todo(&was), [None; ELEMENTS]);
        assert_eq!(most(&todo, &[Element::Dock, Element::Clock]), Some(Change::Shape));
        assert_eq!(most(&todo, &[Element::Dock, Element::Osd]), Some(Change::Paint));
        assert_eq!(most(&todo, &[Element::Osd]), None);
    }
}
