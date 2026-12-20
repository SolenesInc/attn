//! The pictures module screens draw with `ui.image`: what the host gives a screen, and what each
//! of its drawings showed.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use rune::Image;

/// The pictures a host gives the screens of one module, by the `src` a screen names: the image
/// once it is there, `None` when the host cannot show it. A `src` the map lacks is still coming.
pub type Pictures = Rc<HashMap<String, Option<Image>>>;

/// The pictures one drawing showed, each with the widest it drew it, in points.
pub type Drawn = BTreeMap<String, f32>;

/// What `ui.image` shows for its `src`.
pub(crate) enum Shown {
    Coming,
    Missing,
    Image(Image),
}

pub(crate) fn shown(pictures: Option<&Pictures>, src: &str) -> Shown {
    match pictures.map(|p| p.get(src)) {
        None | Some(Some(None)) => Shown::Missing,
        Some(None) => Shown::Coming,
        Some(Some(Some(image))) => Shown::Image(image.clone()),
    }
}

/// Whether `src` shows something else with `now` than with `before`.
pub(crate) fn moved(before: Option<&Pictures>, now: Option<&Pictures>, src: &str) -> bool {
    let state = |pictures| match shown(pictures, src) {
        Shown::Coming => (0, None),
        Shown::Missing => (1, None),
        Shown::Image(image) => (2, Some(image.id())),
    };
    state(before) != state(now)
}

pub(crate) fn draw(drawn: &mut Drawn, src: &str, w: f32) {
    let widest = drawn.entry(src.to_owned()).or_insert(w);
    *widest = widest.max(w);
}
