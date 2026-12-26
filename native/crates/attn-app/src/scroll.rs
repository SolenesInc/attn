use crate::reads::Reads as _;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use rune::{ElementInfo, ScrollGlide, ScrollPos, Spring, Tx};

/// A heading within this many points of the viewport's top counts as reached.
const REACHED: f32 = 2.0;

/// Moves the viewport `view` by `dy` points, down for positive.
pub(crate) fn by(view: &str, dy: f32, tx: &mut Tx) {
    tx.scroll_by_f64(view, None, Some(f64::from(dy)));
}

/// Moves the viewport `view` by `share` of its own height, down for positive.
pub(crate) fn by_share(view: &str, share: f32, tx: &mut Tx) {
    let key = view.to_owned();
    tx.scrolled_to(view, move |at, tx| {
        if let Some(at) = at {
            by(&key, at.viewport[1] * share, tx);
        }
    });
}

/// The heading a viewport goes to in the next frame, by the viewport's key and the heading's path.
/// Until that frame, what is read of the elements says where the last one drew them.
#[derive(Clone, Default)]
pub(crate) struct Landing(Rc<RefCell<Option<(String, String)>>>);

impl Landing {
    pub(crate) fn drawn(&self) {
        self.0.take();
    }

    fn of(&self, view: &str) -> Option<String> {
        let landing = self.0.borrow();
        (landing.as_ref().filter(|(at, _)| at == view)).map(|(_, heading)| heading.clone())
    }
}

/// Lands the nearest element of `keys`, each a key or `scope/key`, below the top of the viewport
/// `view`, or above it, on that top. With none past it the viewport stays.
pub(crate) fn to_adjacent(
    landing: &Landing,
    view: &str,
    keys: Vec<String>,
    forward: bool,
    tx: &mut Tx,
) {
    let (landing, view) = (landing.clone(), view.to_owned());
    tx.elements_alone(move |elements, tx| {
        let undrawn = (landing.of(&view))
            .and_then(|path| elements.iter().find(|e| !e.exiting && e.path == path));
        let Some(from) = undrawn
            .or_else(|| named(elements, &view))
            .map(|e| e.rect[1])
        else {
            return;
        };
        let past = keys.iter().filter_map(|key| {
            let heading = match key.split_once('/') {
                Some((scope, key)) => within(elements, scope, key),
                None => named(elements, key),
            }?;
            let below = heading.rect[1] - from;
            let past = if forward { below } else { -below };
            (past > REACHED).then_some((past, heading))
        });
        if let Some((_, heading)) = past.min_by(|(a, _), (b, _)| a.total_cmp(b)) {
            landing.0.replace(Some((view, heading.path.to_string())));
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
    tx.scrolled_to(scope.as_str(), move |at, _| seen.set(at));
    tx.elements_alone(move |elements, tx| {
        let room = viewport.get().map(|at| at.viewport[1]);
        match within(elements, &scope, &key) {
            Some(row) if room.is_some_and(|room| row.rect[3] > room) => {
                tx.scroll_key_to(row.path.as_str(), 0.0);
            }
            Some(_) => tx.scroll_into_view_in(scope, key),
            None => {
                tx.scroll_into_view_in(scope.as_str(), key.as_str());
                tx.elements_alone(move |elements, tx| {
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

/// Goes to the end of the viewport `view` as its rows from `from` on fold into the row `into`. What
/// shows of them gives its height up on the fold's `spring`, which brings the end into view by
/// itself. Only an end that settles below the viewport needs a glide.
pub(crate) fn to_end_as_rows_fold(
    view: String,
    (from, into): (String, String),
    spring: Spring,
    tx: &mut Tx,
) {
    tx.elements_alone(move |before, tx| {
        let from = within(before, &view, &from).filter(|row| row.visible[3] > 0.0);
        let Some(top) = from.map(|row| row.rect[1]) else {
            tx.scroll_to_bottom(view);
            return;
        };
        tx.elements_alone(move |after, tx| {
            let Some(folding) = within(after, &view, &into).map(|row| row.rect[1] - top) else {
                return;
            };
            tx.scrolled_to(view.clone(), move |at, tx| {
                let end = at.map(|at| (at.max[1] - folding, at.offset[1]));
                if let Some((end, _)) = end.filter(|(end, offset)| end > offset) {
                    tx.animated();
                    tx.scroll_to_glide(view, 0.0, end, ScrollGlide::new().spring(spring));
                }
            });
        });
    });
}

/// Holds the control with focus where the last frame drew it, when it drew the control whole.
pub(crate) fn keep_focus_in_place(tx: &mut Tx) {
    let Some(focused) = tx.focused_path().map(str::to_owned) else {
        return;
    };
    tx.elements_alone(move |elements, tx| {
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
