use rune::{Color, El, IconSource, row};

use super::{MarkFace, MemberState, state_mark};
use crate::system::{self, DotSize, IconSize, Type};
use crate::{Glyph, Tokens};

/// What an agent is doing, as the daemon's sessions say it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AgentState {
    Launching,
    Working,
    WaitingInput,
    PendingApproval,
    Scheduled,
    Idle,
    Recoverable,
    /// At rest after a run that failed.
    Failed,
    Unknown,
}

impl AgentState {
    /// The state a session's wire word names, when it names one.
    pub fn named(wire: &str) -> Option<AgentState> {
        Some(match wire {
            "launching" => AgentState::Launching,
            "working" => AgentState::Working,
            "waiting_input" => AgentState::WaitingInput,
            "pending_approval" => AgentState::PendingApproval,
            "scheduled" => AgentState::Scheduled,
            "idle" => AgentState::Idle,
            "recoverable" => AgentState::Recoverable,
            "failed" => AgentState::Failed,
            "unknown" => AgentState::Unknown,
            _ => return None,
        })
    }

    /// [`Self::named`], with a word it does not know as an unknown state.
    pub fn parse(wire: &str) -> AgentState {
        AgentState::named(wire).unwrap_or(AgentState::Unknown)
    }

    pub fn wire(self) -> &'static str {
        match self {
            AgentState::Launching => "launching",
            AgentState::Working => "working",
            AgentState::WaitingInput => "waiting_input",
            AgentState::PendingApproval => "pending_approval",
            AgentState::Scheduled => "scheduled",
            AgentState::Idle => "idle",
            AgentState::Recoverable => "recoverable",
            AgentState::Failed => "failed",
            AgentState::Unknown => "unknown",
        }
    }

    pub fn spoken(self) -> &'static str {
        match self {
            AgentState::WaitingInput => "waiting input",
            AgentState::PendingApproval => "pending approval",
            other => other.wire(),
        }
    }

    /// The state an agent's mark is drawn in, or none for an agent that is still launching.
    pub fn ring(self) -> Option<MemberState> {
        Some(match self {
            AgentState::Launching => return None,
            AgentState::Working => MemberState::Working,
            AgentState::WaitingInput => MemberState::Waiting,
            AgentState::PendingApproval => MemberState::Approval,
            AgentState::Scheduled => MemberState::Scheduled,
            AgentState::Idle | AgentState::Recoverable => MemberState::Idle,
            AgentState::Failed => MemberState::Failed,
            AgentState::Unknown => MemberState::Unknown,
        })
    }

    /// The state to show while `asks` of the agent's asks wait for the person: an idle agent waits
    /// for them too.
    pub fn asking(self, asks: usize) -> AgentState {
        match self {
            AgentState::Idle if asks > 0 => AgentState::WaitingInput,
            state => state,
        }
    }

    /// The ink of the state's dot.
    pub fn ink(self, t: &Tokens) -> Color {
        self.ring().map_or(t.text_tertiary, |state| state.ink(t))
    }
}

/// The faces an agent wears while it launches, before its harness has a state to ring.
pub const SESSION_EMOJIS: [&str; 70] = [
    "🛠️", "🚀", "🧪", "🔭", "🧠", "🛰️", "🧩", "🧵", "🔧", "🗺️", "📡", "🧭", "⚙️", "📦", "🧬", "🪄",
    "🦾", "🧱", "🧯", "🪛", "🪜", "🪐", "🌈", "🔥", "🌊", "🌪️", "☄️", "🌟", "🍀", "🌻", "🦊", "🦉",
    "🦄", "🐙", "🐝", "🦖", "🐢", "🦜", "🦩", "🐬", "🎯", "🎲", "🎨", "🎸", "🎹", "🎮", "🎬", "📚",
    "📝", "🗞️", "🧶", "🪡", "🪢", "💡", "🔮", "🧿", "🗿", "🪁", "🏁", "📍", "🕹️", "⌛", "⏱️", "🌋",
    "🗻", "🏝️", "🏔️", "🛶", "🚲", "🛼",
];

/// The face `id`'s agent wears while it launches: always the same one for the same session.
pub fn launching_face(id: &str) -> &'static str {
    if id.is_empty() {
        return SESSION_EMOJIS[0];
    }
    let hash = id.encode_utf16().fold(0x811c_9dc5_u32, |hash, unit| {
        (hash ^ u32::from(unit)).wrapping_mul(0x0100_0193)
    });
    SESSION_EMOJIS[hash as usize % SESSION_EMOJIS.len()]
}

/// How an agent's name is set in a list: `Name` while it needs the person or is in view, and
/// fainter the less it asks of them. `calls` says that something of its own waits for the person,
/// such as an ask or a turn they have not read. An agent that `owes` a turn keeps the strongest
/// ink, and one that wants nothing takes `resting`.
pub fn agent_title(
    state: AgentState,
    calls: bool,
    in_view: bool,
    owes: bool,
    resting: Color,
    t: &Tokens,
) -> (Type, Color) {
    let needs_you = calls
        || matches!(
            state,
            AgentState::WaitingInput | AgentState::PendingApproval | AgentState::Failed
        );
    if in_view || needs_you {
        (Type::Name, t.text_primary)
    } else if owes || state == AgentState::Working {
        (Type::Body, t.text_primary)
    } else {
        (Type::Body, resting)
    }
}

/// What stands for an agent in its lead.
pub enum AgentFace<'a> {
    /// Its harness's logo in the ink and ring of its state, or its launching face.
    Logo(IconSource),
    /// A mark of its own, such as a crew member's, in the ink and ring of its state.
    Own(&'a Glyph),
    /// The dot of its state, while harness logos are off.
    Dot,
}

/// An agent's mark at the start of its line: its face, its state and the desktop it is on.
pub struct AgentLead<'a> {
    /// The key of the row or pill it leads, which keys its parts.
    pub key: Option<&'a str>,
    /// The session, which picks its launching face.
    pub id: Option<&'a str>,
    pub face: AgentFace<'a>,
    pub state: Option<AgentState>,
    /// Whether its machine is out of reach.
    pub offline: bool,
    /// Whether its state draws a ring: a plain terminal has none.
    pub ringed: bool,
    /// What it reads as, or `None` where the words beside it already say it.
    pub said: Option<String>,
    /// The number of the desktop it is on.
    pub slot: Option<&'a str>,
}

/// The room a lead has, a regular icon's.
const LEAD: f32 = 16.0;
/// How far the desktop's slot hangs past its lead's corner.
const SLOT_OVERHANG: f32 = 4.0;

impl AgentLead<'_> {
    /// The lead on `ground`.
    pub fn build(self, ground: Color, t: &Tokens) -> El {
        let row_key = self.key;
        let keyed = |e: El, part: &str| match row_key {
            Some(row_key) => e.key(format!("{row_key}.{part}")),
            None => e,
        };
        let slot = self.slot.map(|slot| {
            system::slot_badge(row_key.map(|key| format!("{key}.slot")), slot, ground, t).pin(
                None,
                None,
                Some(-SLOT_OVERHANG),
                Some(-SLOT_OVERHANG),
            )
        });
        let ring = (self.state)
            .and_then(AgentState::ring)
            .filter(|_| self.ringed);
        let starting = self
            .id
            .filter(|_| self.state == Some(AgentState::Launching) && !self.offline);
        let ink = self.state.map_or(t.text_tertiary, |state| state.ink(t));
        let marked = |face: MarkFace<'_>| state_mark(face, ring, ground, t);
        let dotted = matches!(self.face, AgentFace::Dot);
        let face = match (self.face, starting) {
            (AgentFace::Dot, _) => system::state_dot(ink, self.offline, DotSize::Regular, t),
            (AgentFace::Own(own), _) => marked(own.into()),
            (AgentFace::Logo(_), Some(id)) => keyed(
                system::glyph(launching_face(id), IconSize::Regular, t.text_primary),
                "emoji",
            ),
            (AgentFace::Logo(logo), None) => marked(logo.into()),
        };
        let mark = keyed(row().center().child(face), "state");
        let mark = match self.said {
            Some(said) => {
                let mark = mark.role("img").label(said);
                match self.state {
                    Some(state) => mark.a11y_value(state.wire()),
                    None => mark,
                }
            }
            None => mark.role("none"),
        };
        let lead = row().items_center().child(mark);
        match slot {
            Some(slot) if dotted => lead.w(LEAD).h(LEAD).child(slot),
            slot => lead.justify_center().children(slot),
        }
    }
}
