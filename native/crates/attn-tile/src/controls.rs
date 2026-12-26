//! The fields, shortcuts, menus and popovers drawn in the rows and heads of a screen's lists. An
//! entry kept between renders runs no node again, so the controls of its last build stand together
//! for as long as the entry is mounted, and leave with it.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use rune::{El, el};

use crate::doors::{Popover, SharedDoors};
use crate::nodes::{FieldEscape, TileKeys};

/// What a row or a head has drawn so far while it is built, innermost first.
#[derive(Default)]
pub(crate) struct Entry {
    pub(crate) keys: Vec<TileKeys>,
    pub(crate) escapes: Vec<FieldEscape>,
    overlays: Vec<Overlay>,
    /// The names of its fields.
    pub(crate) fields: BTreeSet<String>,
}

/// A menu or a popover that an entry holds open.
pub(crate) struct Overlay {
    pub(crate) modal: bool,
    /// The name of a menu, and when it opened.
    pub(crate) menu: Option<(String, i64)>,
    pub(crate) popover: RefCell<Popover>,
}

/// The controls of an entry's last build.
#[derive(Clone)]
pub(crate) struct Controls {
    pub(crate) keys: Rc<[TileKeys]>,
    pub(crate) escapes: Rc<[FieldEscape]>,
    pub(crate) overlays: Rc<[Overlay]>,
}

/// `drawn`, what `entry` built and the list draws under the key `drawn_as`, with its controls
/// standing in `doors` while it is mounted. An entry built again where it stands mounts nothing, so
/// its controls take the place of the ones before at once.
pub(crate) fn standing(drawn: El, entry: Entry, drawn_as: &str, doors: &SharedDoors) -> El {
    let root = drawn.key_ref().map(str::to_owned);
    let at = |at: Rc<str>| match root.as_deref() == Some(&*at) {
        true => Rc::from(drawn_as),
        false => at,
    };
    let keys = entry.keys.into_iter().map(|mut keys| {
        keys.at = at(keys.at);
        keys
    });
    let escapes = entry.escapes.into_iter().map(|mut field| {
        field.at = at(field.at);
        field
    });
    let controls = Controls {
        keys: keys.collect(),
        escapes: escapes.collect(),
        overlays: entry.overlays.into(),
    };
    if let Some(before) = doors.borrow_mut().standing.get_mut(drawn_as) {
        *before = controls.clone();
    }
    let (mounted, unmounted) = (doors.clone(), doors.clone());
    let (comes, goes) = (drawn_as.to_owned(), drawn_as.to_owned());
    drawn
        .on_mount_any(move |tx| {
            (mounted.borrow_mut().standing).insert(comes.clone(), controls.clone());
            tx.live_only();
        })
        .on_unmount_any(move |tx| {
            unmounted.borrow_mut().standing.remove(&goes);
            tx.live_only();
        })
}

/// What an open menu or popover draws in its place: nothing. In an entry it has a new key each
/// build, so the window draws its layers again as it comes and goes.
pub(crate) fn opened(overlay: Overlay, doors: &SharedDoors) -> El {
    let in_place = el().absolute(0.0, 0.0);
    let mut d = doors.borrow_mut();
    let Some(entry) = d.entry.as_mut() else {
        d.modal |= overlay.modal;
        d.menus.extend(overlay.menu);
        d.popovers.push(overlay.popover.into_inner());
        return in_place;
    };
    entry.overlays.push(overlay);
    d.opened += 1;
    let key = d.part(&format!("\u{1}opened:{}", d.opened));
    d.key_owners.insert(key.clone());
    in_place
        .key(key)
        .on_mount_any(|_| {})
        .on_unmount_any(|_| {})
}
