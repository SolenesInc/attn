//! `ui.ask`: an ask that the host draws from the id a script gives. The host draws it from its
//! own state, which a part cannot reach. So each build of a render, or of a list's row, starts
//! with the asks that its last build named already drawn, and runs once more when it names
//! another.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use rune::{El, el};
use rune_luau::{Data, HostNode};

use crate::doors::SharedDoors;
use crate::drawn_by::HostDrawn;
use crate::nodes::attn_part;
use crate::screen::Screen;

/// A script's `ui.ask`: the screen it is in, the ask it names, what the keys of its elements start
/// with, and the subject its screen was opened for.
pub struct AskPart<'a, K = String> {
    pub screen: &'a K,
    pub key: &'a str,
    pub ask: &'a str,
    pub subject: &'a Data,
    pub dark: bool,
}

/// How a host draws an [`AskPart`], none when the screen may not show that ask, and `reads`,
/// which moves when what the host draws an ask from does.
pub struct AsksOf<S, K = String> {
    pub draw: fn(&S, &AskPart<K>) -> Option<HostDrawn>,
    pub reads: fn(&S) -> u64,
}

impl<S, K> Clone for AsksOf<S, K> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S, K> Copy for AsksOf<S, K> {}

type Draw<S> = Rc<dyn Fn(&S, &Named, &Data, bool) -> Option<HostDrawn>>;

/// A screen's [`AsksOf`], bound to where the screen is drawn now.
pub(crate) struct AsksAt<S> {
    draw: Draw<S>,
    reads: Rc<dyn Fn(&S) -> u64>,
}

impl<S> Clone for AsksAt<S> {
    fn clone(&self) -> Self {
        AsksAt {
            draw: self.draw.clone(),
            reads: self.reads.clone(),
        }
    }
}

impl<S: 'static> AsksAt<S> {
    pub(crate) fn new<K: Hash + 'static>(of: AsksOf<S, K>, at: &Rc<RefCell<K>>) -> AsksAt<S> {
        let (drawn_at, read_at) = (at.clone(), at.clone());
        AsksAt {
            draw: Rc::new(move |state, (key, ask), subject, dark| {
                let part = AskPart {
                    screen: &*drawn_at.borrow(),
                    key,
                    ask,
                    subject,
                    dark,
                };
                (of.draw)(state, &part)
            }),
            reads: Rc::new(move |state| {
                let mut h = DefaultHasher::new();
                (&*read_at.borrow(), (of.reads)(state)).hash(&mut h);
                h.finish()
            }),
        }
    }
}

/// The host's [`AsksAt`] a screen with the state it draws from.
pub(crate) type Given<'a, S> = Option<(&'a AsksAt<S>, &'a S)>;

type Named = (String, String);

#[derive(Default)]
pub(crate) struct Asks {
    named: RefCell<HashMap<String, BTreeSet<Named>>>,
    naming: RefCell<BTreeSet<Named>>,
    drawn: RefCell<HashMap<Named, El>>,
    given: Cell<bool>,
}

impl Asks {
    /// What moves when an ask that the last build of `place` named would be drawn otherwise.
    pub(crate) fn reads<S>(&self, place: &str, given: Given<S>) -> Option<u64> {
        given
            .filter(|_| self.names_at(place))
            .map(|(of, state)| (of.reads)(state))
    }

    pub(crate) fn names_at(&self, place: &str) -> bool {
        self.named.borrow().contains_key(place)
    }

    pub(crate) fn named(&self) -> BTreeSet<String> {
        (self.named.borrow().values().flatten())
            .map(|(_, ask)| ask.clone())
            .collect()
    }

    pub(crate) fn forget(&self) {
        self.named.borrow_mut().clear();
    }

    pub(crate) fn build<S>(
        &self,
        place: &str,
        given: Given<S>,
        (subject, dark): (&Data, bool),
        build: impl Fn() -> El,
    ) -> El {
        self.given.set(given.is_some());
        let last = (self.named.borrow_mut().remove(place)).unwrap_or_default();
        let draw = |named: &BTreeSet<Named>| {
            *self.drawn.borrow_mut() = drawn(given, named, subject, dark);
        };
        draw(&last);
        let mut built = build();
        let mut named = self.naming.take();
        if !named.is_subset(&last) {
            draw(&named);
            built = build();
            named = self.naming.take();
        }
        self.drawn.borrow_mut().clear();
        if !named.is_empty() {
            self.named.borrow_mut().insert(place.to_owned(), named);
        }
        built
    }

    fn take(&self, named: Named) -> Option<El> {
        let drawn = self.drawn.borrow_mut().remove(&named);
        self.naming.borrow_mut().insert(named);
        drawn
    }
}

fn drawn<S>(
    given: Given<S>,
    named: &BTreeSet<Named>,
    subject: &Data,
    dark: bool,
) -> HashMap<Named, El> {
    let Some((of, state)) = given else {
        return HashMap::new();
    };
    (named.iter())
        .filter_map(|ask| Some((ask.clone(), (of.draw)(state, ask, subject, dark)?.into_el())))
        .collect()
}

/// A script's `ui.ask({ key, ask })`: the ask with the id `ask`, for the person to answer in
/// place, or nothing when the host does not draw that ask in this screen.
pub(crate) fn node(screen: Rc<Screen>, doors: SharedDoors) -> HostNode {
    attn_part("ask", &[], move |args| {
        let ask = (args.string("ask"))
            .ok_or("ui.ask needs ask = the id of an ask")?
            .to_owned();
        if !screen.asks().given.get() {
            return Err("ui.ask draws only where attn gives screens its asks".to_owned());
        }
        let key = doors.borrow().part(args.string("key").unwrap_or("ask"));
        Ok((screen.asks().take((key, ask))).unwrap_or_else(el))
    })
    .props(|name| name == "ask")
}
