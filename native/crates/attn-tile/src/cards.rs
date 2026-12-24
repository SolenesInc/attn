//! attn's own card of an agent, which the chain mark of a `ui.agentRow` opens when the script does
//! not handle the mark itself. The host draws the card. A screen keeps which agents its last builds
//! drew rows of, so that the host can tell whether the row under its card is still drawn, and so
//! that only the rows whose look the card changes are built again.

use std::rc::Rc;

use rune::Tx;

/// A row of an agent that a screen drew: the key of the row's element, and the agent's id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AgentAt {
    pub row: String,
    pub agent: String,
}

/// What the pointer did to a row whose chain mark opens the host's card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardCall {
    Over,
    Left,
    Pressed,
}

/// Opens, pins and closes the host's card for a row of the screen drawn at `K`.
pub type CardsOf<S, K> = fn(&mut S, &K, &AgentAt, CardCall, &mut Tx);

/// A screen's [`CardsOf`], bound to where the screen is drawn now.
pub(crate) type Cards<S> = Rc<dyn Fn(&mut S, &AgentAt, CardCall, &mut Tx)>;

/// The agent whose card the host shows, and the agent picked in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CardShown {
    pub opened: Option<String>,
    pub picked: Option<String>,
}

/// How the card shown marks the rows of one agent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CardLook {
    pub(crate) opened: bool,
    pub(crate) picked: bool,
}

impl CardShown {
    pub(crate) fn look(&self, agent: &str) -> CardLook {
        CardLook {
            opened: self.opened.as_deref() == Some(agent),
            picked: self.picked.as_deref() == Some(agent),
        }
    }
}
