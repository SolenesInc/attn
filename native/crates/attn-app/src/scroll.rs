use std::cell::Cell;
use std::rc::Rc;

use rune::{ElementInfo, ScrollPos, Tx};

/// A heading within this many points of the viewport's top counts as reached.
const REACHED: f32 = 2.0;

/// Moves the viewport `view` by `dy` points, down for positive.
pub(crate) fn by(view: &str, dy: f32, tx: &mut Tx) {
    tx.scroll_by_f64(view, None, Some(f64::from(dy)));
}

/// Moves the viewport `view` by `share` of its own height, down for positive.
pub(crate) fn by_share(view: &str, share: f32, tx: &mut Tx) {
    let key = view.to_owned();
    tx.read_scroll_offset_erased(view, move |_, at, tx| {
        if let Some(at) = at {
            by(&key, at.viewport[1] * share, tx);
        }
    });
}

/// Lands the nearest element of `keys`, each a key or `scope/key`, below the top of the viewport
/// `view`, or above it, on that top. With none past it the viewport stays.
pub(crate) fn to_adjacent(view: &str, keys: Vec<String>, forward: bool, tx: &mut Tx) {
    let view = view.to_owned();
    tx.read_elements_erased(move |_, elements, tx| {
        let Some(top) = named(elements, &view).map(|viewport| viewport.rect[1]) else {
            return;
        };
        let past = keys.iter().filter_map(|key| {
            let heading = match key.split_once('/') {
                Some((scope, key)) => within(elements, scope, key),
                None => named(elements, key),
            }?;
            let below = heading.rect[1] - top;
            let past = if forward { below } else { -below };
            (past > REACHED).then_some((past, heading))
        });
        if let Some((_, heading)) = past.min_by(|(a, _), (b, _)| a.total_cmp(b)) {
            tx.scroll_key_to(heading.path.as_str(), 0.0);
        }
    });
}

/// Shows the row `key` that the user picked inside `scope`: a row taller than its viewport from
/// its start, and one that fits by the least movement.
pub(crate) fn row_into_view(scope: impl Into<String>, key: impl Into<String>, tx: &mut Tx) {
    let (scope, key) = (scope.into(), key.into());
    let viewport: Rc<Cell<Option<ScrollPos>>> = Rc::default();
    let seen = viewport.clone();
    tx.read_scroll_offset_erased(scope.as_str(), move |_, at, _| seen.set(at));
    tx.read_elements_erased(move |_, elements, tx| {
        let room = viewport.get().map(|at| at.viewport[1]);
        match within(elements, &scope, &key) {
            Some(row) if room.is_some_and(|room| row.rect[3] > room) => {
                tx.scroll_key_to(row.path.as_str(), 0.0);
            }
            Some(_) => tx.scroll_into_view_in(scope, key),
            None => {
                tx.scroll_into_view_in(scope.as_str(), key.as_str());
                tx.read_elements_erased(move |_, elements, tx| {
                    let row = within(elements, &scope, &key);
                    if let Some(row) = row.filter(|row| room.is_some_and(|room| row.rect[3] > room))
                    {
                        tx.scroll_key_to(row.path.as_str(), 0.0);
                    }
                });
            }
        }
    });
}

/// Holds the control with focus where the last frame drew it, when it drew the control whole.
pub(crate) fn keep_focus_in_place(tx: &mut Tx) {
    let Some(focused) = tx.focused_path().map(str::to_owned) else {
        return;
    };
    tx.read_elements_erased(move |_, elements, tx| {
        let whole = elements
            .iter()
            .any(|e| !e.exiting && e.path == focused && e.visible == e.rect);
        if whole {
            tx.keep_on_screen(focused);
        }
    });
}

fn named<'a>(elements: &'a [ElementInfo], key: &str) -> Option<&'a ElementInfo> {
    elements
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
}

fn within<'a>(elements: &'a [ElementInfo], scope: &str, key: &str) -> Option<&'a ElementInfo> {
    let scope = named(elements, scope)?.path.as_str();
    elements.iter().find(|e| {
        !e.exiting
            && e.key.as_deref() == Some(key)
            && (e.path.strip_prefix(scope)).is_some_and(|rest| rest.starts_with('/'))
    })
}
