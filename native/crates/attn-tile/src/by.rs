use std::rc::Rc;

use rune::input_tag;

/// Who is behind what a screen asks for, such as a command that its script runs. What carries it out
/// decides by this what it may do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum By {
    /// The person: the one command of their own press, key or drop, or a write to the module's data
    /// from the same handler.
    Person,
    /// An agent: all that input it sent to the screen leads to, at once or later. `request` is the
    /// home's id for that input, which the host tags it with, and `pressed` says whether this is what
    /// a person's own press would have given to [`By::Person`].
    Agent { request: Rc<str>, pressed: bool },
    /// The screen itself, such as from a timer or on motion, and what a handler asks for after the
    /// one command of its press.
    Screen,
}

impl By {
    /// Who runs the script now, where `pressed` says whether a press, key or drop is what it answers.
    pub(crate) fn now(pressed: bool) -> By {
        match (input_tag::current(), pressed) {
            (Some(request), pressed) => By::Agent { request, pressed },
            (None, true) => By::Person,
            (None, false) => By::Screen,
        }
    }

    /// Holds that what runs until this is dropped is theirs, so that a script which carrying out one
    /// screen's command runs, such as the sidebar's `action`, acts for the same one.
    pub fn scope(&self) -> input_tag::Scope {
        input_tag::scope(match self {
            By::Agent { request, .. } => Some(request.clone()),
            By::Person | By::Screen => None,
        })
    }

    /// The home's id for the input of an agent's that led to it.
    pub fn agents_request(&self) -> Option<&str> {
        match self {
            By::Agent { request, .. } => Some(request),
            By::Person | By::Screen => None,
        }
    }

    /// Whether a press, key or drop is behind it, the person's or an agent's.
    pub fn pressed(&self) -> bool {
        match self {
            By::Person => true,
            By::Agent { pressed, .. } => *pressed,
            By::Screen => false,
        }
    }
}
