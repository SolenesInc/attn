use rune::{Color, InlineIcon};

use super::AgentState;
use crate::Tokens;
use crate::icon;
use crate::system::door;

/// The state of the thing a mention in a text names, which the mark before its words draws: a
/// seed's own drawing, a filled dot for a live agent or bot, one struck through while its machine
/// is offline, and a ring for a closed agent.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MentionMark {
    Seed(String),
    Live(AgentState),
    Offline(AgentState),
    Closed,
}

/// How large a mark is beside reading text, and its room before the words.
const DOT: (f32, f32) = (8.0, 5.0);
const DRAWING: (f32, f32) = (17.0, 3.0);

impl MentionMark {
    fn ink(&self, t: &Tokens) -> Color {
        match self {
            MentionMark::Seed(status) => crate::colors::seed_state(status, t),
            MentionMark::Live(state) | MentionMark::Offline(state) => state.ink(t),
            MentionMark::Closed => t.text_tertiary,
        }
    }

    fn spoken(&self) -> String {
        match self {
            MentionMark::Seed(status) => format!("{status} seed"),
            MentionMark::Live(state) => state.spoken().to_owned(),
            MentionMark::Offline(_) => "offline".to_owned(),
            MentionMark::Closed => "closed".to_owned(),
        }
    }

    /// The mark as an icon in a line of text, right before the mention's first word.
    pub fn icon(&self, t: &Tokens) -> InlineIcon {
        let (glyph, (size, gap)) = match self {
            MentionMark::Seed(status) => (icon::seed(status), DRAWING),
            MentionMark::Live(_) => (&icon::STATE_DOT, DOT),
            MentionMark::Offline(_) => (&icon::STATE_STRUCK, DOT),
            MentionMark::Closed => (&icon::STATE_RING, DOT),
        };
        door::inline_icon(glyph, size, gap)
            .color(self.ink(t))
            .label(self.spoken())
    }
}
