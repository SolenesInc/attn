//! `ui.screen`: what the host draws at one of its places inside a screen, such as the title bar's
//! shelf. The host draws it from its own state, which a part cannot reach. So a render starts with
//! the place that its last build named already drawn, and runs once more when it names one anew.

use std::cell::{Cell, RefCell};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use rune::El;
use rune_luau::HostNode;

use crate::bar::nothing;
use crate::doors::SharedDoors;
use crate::drawn_by::HostDrawn;
use crate::give_way::Frees;
use crate::nodes::attn_part;
use crate::screen::Screen;

/// What the host has at a place for a screen that draws it.
pub struct Placed {
    /// The drawing, under a key of its own: none while the place shows nothing.
    pub drawn: Option<HostDrawn>,
    /// The step of the title bar that takes the drawing away.
    pub goes_at: u32,
    /// Moves when the drawing would be another.
    pub version: u64,
}

/// A script's `ui.screen`: the screen it is in, and the place it names.
pub struct PlacePart<'a, K> {
    pub screen: &'a K,
    pub place: &'a str,
    pub dark: bool,
}

/// What the host draws for a [`PlacePart`], or why its screen cannot draw that place.
pub type PlacesOf<S, K> = fn(&S, &PlacePart<K>) -> Result<Placed, String>;

/// The host's [`PlacesOf`] with the state it draws from, the screen it draws for, and whether that
/// is dark.
pub(crate) type Given<'a, S, K> = Option<(PlacesOf<S, K>, &'a S, &'a K, bool)>;

type Drawn = Result<Placed, String>;

#[derive(Default)]
pub(crate) struct Places {
    named: RefCell<Option<String>>,
    naming: RefCell<Option<String>>,
    drawn: RefCell<Option<Drawn>>,
    building: Cell<bool>,
}

fn drawn_by<S, K>(given: Given<S, K>, place: &str) -> Drawn {
    match given {
        Some((of, state, screen, dark)) => {
            let part = PlacePart {
                screen,
                place,
                dark,
            };
            of(state, &part)
        }
        None => Err("only a title-bar screen with at = \"middle\" can draw the shelf".to_owned()),
    }
}

impl Places {
    /// Draws the place that the last build named, and gives what moves when its drawing does.
    pub(crate) fn draw<S, K>(&self, given: Given<S, K>) -> Option<u64> {
        let drawn = drawn_by(given, self.named.borrow().as_deref()?);
        let mut h = DefaultHasher::new();
        (drawn.as_ref().map(|placed| placed.version)).hash(&mut h);
        *self.drawn.borrow_mut() = Some(drawn);
        Some(h.finish())
    }

    pub(crate) fn names_one(&self) -> bool {
        self.named.borrow().is_some()
    }

    pub(crate) fn forget(&self) {
        self.named.take();
        self.drawn.take();
    }

    pub(crate) fn build<S, K>(&self, given: Given<S, K>, build: impl Fn() -> El) -> El {
        let last = self.named.take();
        if let Some(place) = &last
            && self.drawn.borrow().is_none()
        {
            self.drawn.replace(Some(drawn_by(given, place)));
        }
        self.building.set(true);
        let mut built = build();
        let mut named = self.naming.take();
        if let Some(place) = named.as_ref().filter(|_| named != last) {
            self.drawn.replace(Some(drawn_by(given, place)));
            built = build();
            named = self.naming.take();
        }
        self.building.set(false);
        self.drawn.take();
        *self.named.borrow_mut() = named;
        built
    }

    fn take(&self, place: &str) -> Result<Option<Placed>, String> {
        if !self.building.get() {
            return Err("only what render returns can draw the shelf".to_owned());
        }
        if self.naming.borrow().is_some() {
            return Err("a window draws one shelf, and this is the screen's second".to_owned());
        }
        self.naming.replace(Some(place.to_owned()));
        self.drawn.take().transpose()
    }
}

/// A script's `ui.screen({ key, place })`: what the host draws at `place`, which takes no room and
/// no gap while that is nothing.
pub(crate) fn node(screen: Rc<Screen>, doors: SharedDoors) -> HostNode {
    attn_part("screen", &[], move |args| {
        args.string("key").ok_or("it needs a key")?;
        let place = (args.string("place")).ok_or("it needs place = \"shelf\"")?;
        let Some(placed) = screen.places().take(place)? else {
            return Ok(nothing());
        };
        let Some(drawn) = placed.drawn.map(HostDrawn::into_el) else {
            return Ok(nothing());
        };
        if let Some(key) = drawn.key_ref() {
            (doors.borrow_mut()).before(placed.goes_at, Frees::Part(key.to_owned()));
        }
        Ok(drawn)
    })
    .props(|name| name == "place")
}
