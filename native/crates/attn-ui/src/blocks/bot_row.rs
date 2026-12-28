use rune::El;

use super::{AgentState, MarkIn, MentionMark, MonogramSize, agent_title, asks_marker, monogram};
use crate::Tokens;
use crate::system::{DotShape, DotSize, ListRow, Type, dot, words};

/// A bot's row in a list: its monogram, its name over one quiet line, and the dot of its state.
pub struct BotRow<'a> {
    pub key: String,
    pub name: &'a str,
    /// The line under its name, such as the last thing it said.
    pub subtitle: Option<&'a str>,
    /// The state of each thing that line names, with the byte of the line its name starts at. A
    /// place that is none in the line draws no mark.
    pub mentions: Vec<(i64, MentionMark)>,
    pub state: AgentState,
    /// How many asks that it brought wait for the person.
    pub asks: usize,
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
        let BotRow { asks, unread, .. } = self;
        let state = self.state.asking(asks);
        let asks = (asks > 0).then(|| asks_marker(format!("{}.ask", self.key), asks, t));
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
        let line = ListRow::new(self.key, format!("Open {}", self.name));
        let line = asks.into_iter().fold(line, ListRow::aside);
        let mut line = line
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
            let said = words(said.to_owned(), Type::Small, subtitle_ink)
                .single_line()
                .truncate()
                .shrink();
            let marked = self
                .mentions
                .iter()
                .fold(said, |said, (at, mark)| match usize::try_from(*at) {
                    Ok(at) => said.inline_icon(at, mark.icon(MarkIn::Row, t)),
                    Err(_) => said,
                });
            line = line.subtitle_el(marked);
        }
        let value = match (self.in_view, unread) {
            (true, _) => format!("selected, {}", state.wire()),
            (false, true) => format!("unread, {}", state.wire()),
            (false, false) => state.wire().to_owned(),
        };
        line.build(t).a11y_value(value)
    }
}
