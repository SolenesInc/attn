//! The parts of a screen that open something of attn's own: the chain mark of a `ui.agentRow` its
//! agent's card, and the pill, the chip and the notice of a title bar attn's lists and its
//! notifications. The host opens and draws what they open. A screen keeps which of these parts its
//! last builds drew, so that the host can tell whether the part under what it opened is still
//! drawn, and so that only the rows whose look a card changes are built again.

use std::rc::Rc;

use rune::Tx;

/// What a part opens of the host's.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Opens {
    /// The card of the agent with this id.
    AgentCard(String),
    WaitingList,
    RunsList,
    Notifications,
}

/// A part that a screen drew and that opens something of the host's, by its element's key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PartAt {
    pub key: String,
    pub opens: Opens,
}

/// What the person did on a part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartCall {
    Over,
    Left,
    Pressed,
    /// Pressed it, and the script did what its press does.
    PressedForScript,
}

/// Does what the host does for a call on a part of the screen drawn at `K`.
pub type PartsOf<S, K> = fn(&mut S, &K, &PartAt, PartCall, &mut Tx);

/// A screen's [`PartsOf`], bound to where the screen is drawn now.
pub(crate) type Parts<S> = Rc<dyn Fn(&mut S, &PartAt, PartCall, &mut Tx)>;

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
