use std::rc::Rc;

use rune::{El, Tx};

use super::header_pop::{self, Place};
use crate::State;
use crate::files::place::From;
use crate::reads::Reads as _;
use crate::references::{Action, Drawn, Hit, Input, Mark, Opens, Part, perform};
use crate::shell::Holder;
use crate::terminal::{Reference, in_window, slot_key};

/// The terminal a reference is in, and where the window draws its slot.
pub(super) struct On {
    pub(super) runtime: String,
    pub(super) reader: String,
    pub(super) slot: [f32; 2],
}

/// A reference in a terminal, which opens from its own cells.
pub(super) struct InTerminal {
    pub(super) hit: Hit,
    place: Place,
    mark: Mark,
}

impl On {
    pub(super) fn hit(self, Reference { mark, part }: Reference) -> InTerminal {
        let [x, y] = self.slot;
        InTerminal {
            hit: Hit {
                target: mark.target.clone(),
                part,
                words: in_window(mark.at.map(f32::from_bits), [x, y, 0.0, 0.0]),
                drawn: Drawn::Terminal(self.runtime.clone()),
            },
            place: Place::Terminal {
                runtime: self.runtime,
                reader: self.reader,
            },
            mark,
        }
    }
}

impl InTerminal {
    pub(super) fn acts(self, state: &mut State, input: Input, from: From, tx: &mut Tx) {
        if let Some(action) = self.hit.action(input) {
            self.does(state, action, from, tx);
        }
    }

    pub(super) fn does(self, state: &mut State, action: Action, from: From, tx: &mut Tx) {
        let InTerminal { hit, place, mark } = self;
        let here = from.clone();
        let opens: Opens = Rc::new(move |state: &mut State, _: &str, tx: &mut Tx| {
            header_pop::open_mark(state, place.clone(), mark.clone(), here.clone(), tx);
        });
        perform(state, hit, action, from, Some(opens), tx);
    }
}

/// Does `action` on a mark of a terminal that no pointer is on.
pub(crate) fn act(
    runtime: String,
    reader: String,
    mark: Mark,
    action: Action,
    from: From,
    tx: &mut Tx,
) {
    tx.layout_of(slot_key(&runtime), move |state: &mut State, slot, tx| {
        let Some([x, y, ..]) = slot else {
            return;
        };
        let on = On {
            runtime,
            reader,
            slot: [x, y],
        };
        let part = Part::Name;
        on.hit(Reference { mark, part })
            .does(state, action, from, tx);
    });
}

/// Lets a screen reader act on what the terminal refers to, which is no stop for the keyboard.
pub(super) fn spoken(
    slot: El,
    state: &State,
    (runtime, reader): (&str, &str),
    tile: &Holder,
) -> El {
    let acts = |action: Action, target: &crate::references::Subject| {
        let (runtime, reader) = (runtime.to_owned(), reader.to_owned());
        let (target, tile) = (target.clone(), tile.clone());
        move |state: &mut State, tx: &mut Tx| {
            let marks = state.terminals.marks_on_screen(&runtime);
            if let Some(mark) = marks.into_iter().find(|mark| mark.target == target) {
                let from = From::terminal(state, &tile, &reader);
                act(runtime.clone(), reader.clone(), mark, action, from, tx);
            }
        }
    };
    let references = state.terminals.read_references(runtime);
    references.iter().fold(slot, |slot, target| {
        let slot = match target.short() {
            Some(short) => slot.a11y_action(
                format!("copy.{short}"),
                format!("Copy {short}"),
                acts(Action::Copy, target),
            ),
            None => slot,
        };
        match crate::hints::name_of(state, target) {
            Some(name) => slot.a11y_action(
                format!("open.{}", target.id()),
                format!("Open {name}"),
                acts(Action::Open, target),
            ),
            None => slot,
        }
    })
}
