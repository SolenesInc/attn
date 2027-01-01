use std::rc::Rc;

use rune::{Mods, PointerPress, PopupItem, PopupMenu, Tx};

use super::{Subject, copied};
use crate::State;
use crate::files::place::From;
use crate::markdown::ids;

/// What a reference shows at the place a person acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    /// An id of the thing the reader is already in, which has nowhere to open.
    CopyOnly,
    Id,
    /// The mark or the words that name the thing, which open it.
    Name,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Input {
    Press(Mods),
    Secondary(PointerPress),
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Action {
    Copy,
    Open,
    Menu(PointerPress),
}

#[derive(Clone, Debug)]
pub(crate) struct Hit {
    pub(crate) target: Subject,
    pub(crate) part: Part,
    /// The visible line of the reference that was acted on, in the window.
    pub(crate) words: [f32; 4],
    pub(crate) drawn: Drawn,
}

/// What draws the reference. Feedback goes once that is no longer drawn at the words of its hit.
#[derive(Clone, Debug)]
pub(crate) enum Drawn {
    Link(String),
    Element(String),
    /// Cells of a terminal, which move inside its one element.
    Terminal(String),
}

/// Where a host sends a person who opens a reference, when it has a way of its own.
pub(crate) type Opens = Rc<dyn Fn(&mut State, &Hit, &mut Tx)>;

impl Hit {
    pub(crate) fn action(&self, input: Input) -> Option<Action> {
        let copies = self.target.short().is_some();
        let opens = self.part != Part::CopyOnly;
        match input {
            Input::Secondary(at) => (copies || opens).then_some(Action::Menu(at)),
            Input::Press(mods) => match self.part {
                Part::CopyOnly => copies.then_some(Action::Copy),
                Part::Id if copies && !crate::terminal::accelerator(mods) => Some(Action::Copy),
                Part::Id | Part::Name => Some(Action::Open),
            },
        }
    }
}

/// Does `action` on what was hit. Without `opens` the thing opens as a mention in `from` does.
pub(crate) fn perform(
    state: &mut State,
    hit: Hit,
    action: Action,
    from: From,
    opens: Option<Opens>,
    tx: &mut Tx,
) {
    match action {
        Action::Copy => {
            if let Some(short) = hit.target.short() {
                copied::copy(state, hit, short, tx);
            }
        }
        Action::Open => match opens {
            Some(opens) => opens(state, &hit, tx),
            None => {
                let href = super::href(&hit.target);
                ids::open_at(state, &href, hit.target, hit.words, from, tx);
            }
        },
        Action::Menu(at) => menu(hit, at, from, opens, tx),
    }
}

/// The menu of what can be done with `hit`, which a host can add its own items to.
pub(crate) fn choices(hit: &Hit) -> PopupMenu {
    let mut popup = PopupMenu::new();
    if let Some(short) = hit.target.short() {
        popup = popup
            .item(PopupItem::new("id", short).enabled(false))
            .item(PopupItem::new(COPY, "Copy ID"));
    }
    if hit.part != Part::CopyOnly {
        popup = popup.item(PopupItem::new(OPEN, hit.target.opening()));
    }
    popup
}

pub(crate) fn chosen(picked: &str) -> Option<Action> {
    match picked {
        COPY => Some(Action::Copy),
        OPEN => Some(Action::Open),
        _ => None,
    }
}

const COPY: &str = "reference.copy";
const OPEN: &str = "reference.open";

fn menu(hit: Hit, at: PointerPress, from: From, opens: Option<Opens>, tx: &mut Tx) {
    let popup = choices(&hit);
    tx.popup_menu(popup, (at.x, at.y), move |state: &mut State, picked, tx| {
        if let Some(action) = picked.and_then(chosen) {
            perform(state, hit, action, from, opens, tx);
        }
    });
}
