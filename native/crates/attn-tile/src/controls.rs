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
    pub(crate) overlays: Vec<Overlay>,
    /// The names of its fields.
    pub(crate) fields: BTreeSet<String>,
}

/// A menu or a popover that an entry holds open.
pub(crate) struct Overlay {
    /// The key of what stands in its place in the drawing.
    pub(crate) at: String,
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

impl Controls {
    /// Whether the part drawn under `key` is one of its fields or `ui.keys`.
    pub(crate) fn hold(&self, key: &str) -> bool {
        self.keys.iter().any(|keys| &*keys.at == key)
            || self.escapes.iter().any(|field| &*field.at == key)
    }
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

/// Opens `popover`, and gives what it draws in its place: nothing. In an entry that has a new key
/// each build, so the window draws the layers again as it comes and goes.
pub(crate) fn opened(
    popover: Popover,
    modal: bool,
    menu: Option<(String, i64)>,
    doors: &SharedDoors,
) -> El {
    let mut d = doors.borrow_mut();
    let in_entry = d.entry.is_some();
    let place = match in_entry {
        true => {
            d.opened += 1;
            format!("\u{1}opened:{}", d.opened)
        }
        false => format!("\u{1}over:{}", d.popovers.len()),
    };
    let at = d.own_keys(&place);
    let in_place = el().key(at.clone()).absolute(0.0, 0.0);
    let overlay = Overlay {
        at,
        modal,
        menu,
        popover: popover.into(),
    };
    match d.entry.as_mut() {
        Some(entry) => entry.overlays.push(overlay),
        None => {
            d.menus.extend(overlay.menu.clone());
            d.popovers.push(overlay);
        }
    }
    match in_entry {
        true => in_place.on_mount_any(|_| {}).on_unmount_any(|_| {}),
        false => in_place,
    }
}
