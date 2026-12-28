//! rust-explorer --bin: the open window follows the bin. What is deleted, restored or emptied elsewhere shows up without F5.

use super::{paint::sort, ui::{apply, drop_big_icon, selected}, *};
use crate::{put, SORT_ASC, SORT_COL};
use std::collections::HashSet;
use windows_sys::Win32::UI::{Controls::*, WindowsAndMessaging::PostMessageW};

pub(super) const WM_BIN_CHANGED: u32 = WM_APP + 51; // watcher -> UI: a bin folder was written to
pub(super) const WM_BIN_NEWS: u32 = WM_APP + 52; // worker -> UI: wp = generation, lp = Box<News>

/// The `$I` files there are now, and the items of those the window did not know.
pub(super) struct News { there: HashSet<PathBuf>, new: Vec<Item> }

/// Hears of every change of the drives' bins; a drive can still be ejected. A minimised window follows too.
pub(super) fn watch(h: HWND) {
    let hw = h as usize;
    winrust_common::recycle::watch(move || unsafe { PostMessageW(hw as HWND, WM_BIN_CHANGED, 0, 0); });
}

/// Reads only what is new, on a worker thread: a full bin has tens of thousands of `$I` files. A scan under way reads it
/// all, but may be past the folder that changed: it is asked again when it is done (`MISSED`).
pub(super) unsafe fn refresh(h: HWND) {
    if LOADING.get() { MISSED.set(true); return; }
    let era = GEN.get().wrapping_add(1);
    GEN.set(era);
    let known: HashSet<PathBuf> = ALL.with_borrow(|v| v.iter().map(|it| it.info.clone()).collect());
    let hw = h as usize;
    std::thread::spawn(move || {
        let Some(sid) = user_sid() else { return };
        let found: Vec<Found> = winrust_common::recycle::drives().iter().flat_map(|root| collect_root(root, &sid)).collect();
        let there = found.iter().map(|f| f.info.clone()).collect();
        let new = read_items(found.into_iter().filter(|f| !known.contains(&f.info)).collect(), None, false);
        let p = Box::into_raw(Box::new(News { there, new }));
        if PostMessageW(hw as HWND, WM_BIN_NEWS, era as usize, p as isize) == 0 { drop(Box::from_raw(p)); }
    });
}

/// false: the list shows this already, as after a command of this window.
fn merge(all: &mut Vec<Item>, news: News) -> bool {
    let before = all.len();
    all.retain(|it| news.there.contains(&it.info));
    let changed = all.len() != before || !news.new.is_empty();
    all.extend(news.new);
    changed
}

/// Shows the news. The selection stays, and so do the rows in view unless the list is at its top.
pub(super) unsafe fn show(h: HWND, news: News) {
    if !ALL.with_borrow_mut(|v| merge(v, news)) { return; }
    let list = LIST.get();
    let at = |i: isize| ITEMS.with_borrow(|v| v.get(i as usize).map(|it| it.info.clone()));
    let old_top = put(list, LVM_GETTOPINDEX, 0, 0);
    let (top, focus) = (at(old_top), at(put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize)));
    let picked: HashSet<PathBuf> = selected().into_iter().filter_map(|i| at(i as isize)).collect();
    ALL.with_borrow_mut(|v| sort(v, SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed)));
    drop_big_icon(); // full / empty may have changed
    apply(h);
    let rows: Vec<PathBuf> = ITEMS.with_borrow(|v| v.iter().map(|it| it.info.clone()).collect());
    for (i, info) in rows.iter().enumerate() {
        let state = if picked.contains(info) { LVIS_SELECTED } else { 0 } | if focus.as_ref() == Some(info) { LVIS_FOCUSED } else { 0 };
        if state != 0 {
            let item = LVITEMW { stateMask: state, state, ..std::mem::zeroed() };
            put(list, LVM_SETITEMSTATE, i, &item as *const _ as isize);
        }
    }
    let mut r = RECT { left: LVIR_BOUNDS as i32, ..std::mem::zeroed() };
    if old_top > 0 && let Some(i) = rows.iter().position(|p| top.as_ref() == Some(p)) && put(list, LVM_GETITEMRECT, 0, &mut r as *mut _ as isize) != 0 {
        put(list, LVM_SCROLL, 0, (i as isize - put(list, LVM_GETTOPINDEX, 0, 0)) * (r.bottom - r.top) as isize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_real_change_counts() {
        let it = |n: &str| Item { info: n.into(), data: "d".into(), orig: "o".into(), size: 1, deleted: 1, dir: false, icon: 3 };
        let news = |there: &[&str], new: &[&str]| News { there: there.iter().map(PathBuf::from).collect(), new: new.iter().map(|n| it(n)).collect() };
        let names = |v: &[Item]| v.iter().map(|i| i.info.display().to_string()).collect::<Vec<_>>();
        let mut v = vec![it("a"), it("b")];
        assert!(!merge(&mut v, news(&["a", "b"], &[])));
        assert!(!merge(&mut v, news(&["a", "b", "damaged"], &[])), "a $I that cannot be read");
        assert!(merge(&mut v, news(&["a", "b", "c"], &["c"])));
        assert_eq!(names(&v), ["a", "b", "c"]);
        assert!(merge(&mut v, news(&["b", "d"], &["d"])));
        assert_eq!(names(&v), ["b", "d"]);
        assert!(merge(&mut v, news(&[], &[])) && v.is_empty(), "emptied elsewhere");
    }
}
