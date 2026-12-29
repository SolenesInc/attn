use rune::El;

use super::{AgentState, AtWork, MonogramSize, PictureOn, monogram_at_work};
use crate::Tokens;
use crate::system::{DotShape, DotSize, ListRow, Type, dot, round_mark, words};

/// A bot's row in a list: its picture, which shows whether it works or something runs for it, its
/// name and the time of its last message over that message, and what waits for the person at the
/// end.
pub struct BotRow<'a> {
    pub key: String,
    pub name: &'a str,
    /// The line under its name, such as the last thing it said.
    pub subtitle: Option<&'a str>,
    /// When it said that, as the row writes it.
    pub time: Option<String>,
    pub state: AgentState,
    /// How many workers and routines are running for it.
    pub running: usize,
    /// How many asks that it brought wait for the person.
    pub asks: usize,
    /// How many of its messages the person has not seen.
    pub unread: usize,
    /// Its chat is the one on screen.
    pub in_view: bool,
    /// The list's keyboard cursor is on it.
    pub at_cursor: bool,
    /// It is a row of a list that holds the keyboard itself.
    pub in_list: bool,
}

impl BotRow<'_> {
    fn at_work(&self) -> AtWork {
        AtWork {
            busy: self.state == AgentState::Working,
            running: self.running > 0,
        }
    }

    /// Whether it needs an answer: it asked, or its chat waits for the person's words.
    fn calls_for_answer(&self) -> bool {
        self.asks > 0 || self.state == AgentState::WaitingInput
    }

    /// What a screen reader says after the row's name.
    fn spoken(&self) -> String {
        let waits = match self.unread {
            _ if self.asks > 0 => Some("a question for you".to_owned()),
            _ if self.calls_for_answer() => None,
            0 => None,
            1 => Some("1 unread message".to_owned()),
            many => Some(format!("{many} unread messages")),
        };
        let state = match self.state {
            AgentState::Working | AgentState::Idle => None,
            other => Some(other.spoken().to_owned()),
        };
        let work = match self.at_work() {
            AtWork { busy: true, .. } => Some("busy".to_owned()),
            AtWork { running: true, .. } => Some(AtWork::RUNNING.to_owned()),
            _ => None,
        };
        let mut said: Vec<String> = [work, state, waits].into_iter().flatten().collect();
        if said.is_empty() {
            said.push(AgentState::Idle.spoken().to_owned());
        }
        if self.in_view {
            said.insert(0, "selected".to_owned());
        }
        said.join(", ")
    }

    /// The row, whose press is the caller's.
    pub fn build(self, t: &Tokens) -> El {
        let (at_work, spoken) = (self.at_work(), self.spoken());
        let asks = self.calls_for_answer();
        let calls = asks || self.unread > 0;
        let (kind, subtitle_ink) = match calls {
            true => (Type::Name, t.text_secondary),
            false => (Type::Body, t.text_tertiary),
        };
        let one_line = |said: String, kind, ink| words(said, kind, ink).single_line().truncate();
        let mut line = ListRow::new(self.key.as_str(), format!("Open {}", self.name))
            .role("listitem")
            .title_el(one_line(self.name.to_owned(), kind, t.text_primary).shrink())
            .in_view(self.in_view)
            .cursor(self.at_cursor);
        if self.in_list {
            line = line.unfocusable();
        }
        let size = MonogramSize::Regular;
        let picture = monogram_at_work(self.name, size, at_work, PictureOn::Row(line.ground(t)), t);
        line = line.picture(picture);
        if let Some(time) = self.time {
            let time = words(time, Type::Small, t.text_tertiary).single_line();
            line = line.aside(time.key(format!("{}.time", self.key)));
        }
        line = line.subtitle_el(one_line(
            self.subtitle.unwrap_or_default().to_owned(),
            Type::Small,
            subtitle_ink,
        ));
        if !matches!(
            self.state,
            AgentState::Idle | AgentState::Working | AgentState::WaitingInput
        ) {
            let mark = dot(self.state.ink(t), DotShape::Filled, DotSize::Small);
            line = line.subtitle_aside(mark.key(format!("{}.state", self.key)));
        }
        if asks {
            line = line.subtitle_aside(round_mark("?", t.state_waiting, t));
        } else if self.unread > 0 {
            line = line.subtitle_aside(round_mark(self.unread.to_string(), t.unread, t));
        }
        line.build(t).a11y_value(spoken)
    }
}
