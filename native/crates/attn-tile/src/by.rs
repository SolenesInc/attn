use std::rc::Rc;

use rune::input_tag;

/// Who is behind what a screen asks for, such as a command that its script runs. What carries it out
/// decides by this what it may do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum By {
    /// The person: the one command of their own press, key or drop, or a write to the module's data
    /// from the same handler.
    Person,
    /// An agent: all that input it sent to the screen leads to, at once or later. `name` is
    /// what the home calls it, which the host tags that input with, empty for one with no name, and
    /// `pressed` says whether this is what a person's own press would have given to [`By::Person`].
    Agent { name: Rc<str>, pressed: bool },
    /// The screen itself, such as from a timer or on motion, and what a handler asks for after the
    /// one command of its press.
    Screen,
}

impl By {
    /// Who runs the script now, where `pressed` says whether a press, key or drop is what it answers.
    pub(crate) fn now(pressed: bool) -> By {
        match (input_tag::current(), pressed) {
            (Some(name), pressed) => By::Agent { name, pressed },
            (None, true) => By::Person,
            (None, false) => By::Screen,
        }
    }

    /// The name of the agent whose input led to it, empty for one with no name.
    pub fn agent(&self) -> Option<&str> {
        match self {
            By::Agent { name, .. } => Some(name),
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
