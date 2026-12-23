use rune::El;

use super::{AgentState, MonogramSize, agent_title, monogram};
use crate::Tokens;
use crate::system::{DotShape, DotSize, ListRow, Type, dot, words};

/// A bot's row in a list: its monogram, its name over one quiet line, and the dot of its state.
pub struct BotRow<'a> {
    pub key: String,
    pub name: &'a str,
    /// The line under its name, such as the last thing it said.
    pub subtitle: Option<&'a str>,
    pub state: AgentState,
    /// It said something the person has not seen.
    pub unread: bool,
    /// Its chat is the one on screen.
    pub in_view: bool,
    /// The list's keyboard cursor is on it.
    pub at_cursor: bool,
    /// It is a row of a list that holds the keyboard itself.
    pub in_list: bool,
}

impl BotRow<'_> {
    /// The row, whose press is the caller's.
    pub fn build(self, t: &Tokens) -> El {
        let BotRow { state, unread, .. } = self;
        let (kind, ink) = agent_title(state, unread, self.in_view, false, t.text_secondary, t);
        let subtitle_ink = match kind {
            Type::Name => t.text_secondary,
            _ => t.text_tertiary,
        };
        let mark = rune::el()
            .key(format!("{}.state", self.key))
            .role("img")
            .label(state.spoken())
            .a11y_value(state.wire())
            .child(dot(state.ink(t), DotShape::Filled, DotSize::Small));
        let mut line = ListRow::new(self.key, format!("Open {}", self.name))
            .role("listitem")
            .lead(monogram(self.name, MonogramSize::Small, t))
            .title_el(
                words(self.name.to_owned(), kind, ink)
                    .single_line()
                    .truncate()
                    .shrink(),
            )
            .aside(mark)
            .in_view(self.in_view)
            .cursor(self.at_cursor);
        if self.in_list {
            line = line.unfocusable();
        }
        if let Some(said) = self.subtitle {
            line = line.subtitle_el(
                words(said.to_owned(), Type::Small, subtitle_ink)
                    .single_line()
                    .truncate()
                    .shrink(),
            );
        }
        let value = match (self.in_view, unread) {
            (true, _) => format!("selected, {}", state.wire()),
            (false, true) => format!("unread, {}", state.wire()),
            (false, false) => state.wire().to_owned(),
        };
        line.build(t).a11y_value(value)
    }
}
