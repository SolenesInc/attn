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

/// The text a mark stands in, which decides how large it is and its room before the words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkIn {
    /// Reading text, 15 high.
    Reading,
    /// The quiet line of a row, 12 high.
    Row,
}

impl MarkIn {
    const fn dot(self) -> (f32, f32) {
        match self {
            MarkIn::Reading => (8.0, 5.0),
            MarkIn::Row => (6.0, 4.0),
        }
    }

    const fn drawing(self) -> (f32, f32) {
        match self {
            MarkIn::Reading => (17.0, 3.0),
            MarkIn::Row => (13.6, 2.4),
        }
    }
}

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

    /// How large the mark is in `text`, and its room before the mention's first word.
    pub const fn size_and_gap(&self, text: MarkIn) -> (f32, f32) {
        match self {
            MentionMark::Seed(_) => text.drawing(),
            MentionMark::Live(_) | MentionMark::Offline(_) | MentionMark::Closed => text.dot(),
        }
    }

    /// The mark as an icon in a line of text, right before the mention's first word.
    pub fn icon(&self, text: MarkIn, t: &Tokens) -> InlineIcon {
        let glyph = match self {
            MentionMark::Seed(status) => icon::seed(status),
            MentionMark::Live(_) => &icon::STATE_DOT,
            MentionMark::Offline(_) => &icon::STATE_STRUCK,
            MentionMark::Closed => &icon::STATE_RING,
        };
        let (size, gap) = self.size_and_gap(text);
        door::inline_icon(glyph, size, gap)
            .color(self.ink(t))
            .label(self.spoken())
    }
}
