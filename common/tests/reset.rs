//! "Reset everything" on an install whose bars came from the files before look.txt. A process of its own: the look is
//! one per process.
#![cfg(feature = "test-sandbox")]
use winrust_common::{style, theme::{self, Element, Tok}};

fn bars() -> [f32; 4] {
    let dock = theme::of(Element::Dock);
    [Tok::DockTile, Tok::DockLift, Tok::DockPlace, Tok::BarHeight].map(|t| dock.get(t))
}

#[test]
fn reset_puts_back_what_the_old_files_had_moved() {
    let fresh = theme::Setup::default().look(Some(Element::Dock));
    let fresh = [Tok::DockTile, Tok::DockLift, Tok::DockPlace, Tok::BarHeight].map(|t| fresh.get(t));
    let dir = style::data_dir().unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    for (name, v) in [("bar-size", "2"), ("tray-size", "3"), ("dock-lift", "3"), ("dock-place", "2")] {
        std::fs::write(dir.join(format!("{name}.txt")), v).unwrap();
    }
    let moved = bars();
    assert!(moved.iter().zip(fresh).all(|(m, f)| *m != f), "the old files are read once: {moved:?}");
    style::reset_all().unwrap();
    style::reload();
    assert_eq!(bars(), fresh);
    assert_eq!(style::bar_size(), 1);
}
