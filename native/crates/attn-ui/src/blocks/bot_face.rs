use rune::{El, el, row};

use super::{AgentState, AtWork, MonogramSize, PictureOn, monogram, monogram_at_work};
use crate::Tokens;
use crate::system::{
    DotShape, DotSize, MarkSize, Radius, Space, door, dot, hover_layer, round_mark,
};

/// What a bot is doing and what it has for the person, wherever attn shows the bot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BotSigns {
    pub state: AgentState,
    /// How many workers and routines are running for it.
    pub running: usize,
    /// How many asks that it brought wait for the person.
    pub asks: usize,
    /// How many of its messages the person has not seen.
    pub unread: usize,
}

/// What of a bot waits for the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BotCalls {
    /// It asked, or its chat waits for the person's words.
    Question,
    /// This many messages that the person has not seen.
    Unread(usize),
}

impl BotCalls {
    /// The "?" or the number, for the end of a row.
    pub fn mark(self, t: &Tokens) -> El {
        self.sized(MarkSize::Regular, t)
    }

    fn sized(self, size: MarkSize, t: &Tokens) -> El {
        match self {
            BotCalls::Question => round_mark("?", size, t.state_waiting, t),
            BotCalls::Unread(count) => round_mark(count.to_string(), size, t.unread, t),
        }
    }
}

impl BotSigns {
    pub fn at_work(self) -> AtWork {
        AtWork {
            busy: self.state == AgentState::Working,
            running: self.running > 0,
        }
    }

    pub fn calls(self) -> Option<BotCalls> {
        if self.asks > 0 || self.state == AgentState::WaitingInput {
            return Some(BotCalls::Question);
        }
        (self.unread > 0).then_some(BotCalls::Unread(self.unread))
    }

    /// The dot of a state that neither its picture nor what waits for the person says, such as a
    /// tool call that needs approval.
    pub fn state_mark(self, t: &Tokens) -> Option<El> {
        self.has_state_mark()
            .then(|| dot(self.state.ink(t), DotShape::Filled, DotSize::Small))
    }

    pub fn has_state_mark(self) -> bool {
        !matches!(
            self.state,
            AgentState::Idle | AgentState::Working | AgentState::WaitingInput
        )
    }

    /// What a screen reader says after the bot's name.
    pub fn spoken(self) -> String {
        let waits = match self.calls() {
            Some(BotCalls::Question) if self.asks > 0 => Some("a question for you".to_owned()),
            Some(BotCalls::Unread(1)) => Some("1 unread message".to_owned()),
            Some(BotCalls::Unread(many)) => Some(format!("{many} unread messages")),
            Some(BotCalls::Question) | None => None,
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
        let said: Vec<String> = [work, state, waits].into_iter().flatten().collect();
        if said.is_empty() {
            return AgentState::Idle.spoken().to_owned();
        }
        said.join(", ")
    }
}

/// A bot as attn draws it outside its own list.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BotFace {
    pub name: String,
    pub signs: BotSigns,
}

/// The gap round the mark on a picture's corner, in the colour the picture lies on.
const GAP: f32 = 1.5;
/// How far the dot of a state reaches past the picture's corner.
const DOT_REACH: f32 = 2.0;

impl BotFace {
    /// Its picture alone.
    pub fn plain(&self, size: MonogramSize, t: &Tokens) -> El {
        monogram(&self.name, size, t)
    }

    /// Its picture with whether it works, at the start of a row that shows what waits at its end,
    /// in the room of the dot that another row has there. When `icons` stand between the dots and
    /// the names, the picture reaches into the empty place of its own. `on` is the row.
    pub fn leading(&self, icons: bool, on: PictureOn, t: &Tokens) -> El {
        let size = MonogramSize::Small;
        let picture = self.at_work(size, on, t);
        let room = DotSize::Regular.side();
        let middle = (room - size.side()) / 2.0;
        let start = if icons { Space::S4.pt() } else { middle };
        placed(room, (start, middle), picture)
    }

    fn at_work(&self, size: MonogramSize, on: PictureOn, t: &Tokens) -> El {
        monogram_at_work(&self.name, size, self.signs.at_work(), on, t)
    }

    /// Its picture with whether it works, and over the upper right corner what waits for the
    /// person. It is as large as the plain picture.
    pub fn signed(&self, size: MonogramSize, on: PictureOn, t: &Tokens) -> El {
        self.signed_below(size, f32::INFINITY, on, t)
    }

    /// [`signed`](Self::signed) in a line that shows nothing past `above` points over the picture.
    pub(super) fn signed_below(
        &self,
        size: MonogramSize,
        above: f32,
        on: PictureOn,
        t: &Tokens,
    ) -> El {
        let picture = self.at_work(size, on, t);
        let (words, reach): (_, f32) = match size {
            MonogramSize::Mark | MonogramSize::Small | MonogramSize::Header => {
                (MarkSize::Small, 6.0)
            }
            MonogramSize::Regular | MonogramSize::Large => (MarkSize::Regular, 8.0),
        };
        let (mark, reach) = match (self.signs.calls(), self.signs.state_mark(t)) {
            (Some(calls), _) => (calls.sized(words, t), reach),
            (None, Some(state)) => (state, DOT_REACH),
            (None, None) => return picture,
        };
        let up = reach.min(above - GAP);
        let (PictureOn::Row(ground) | PictureOn::Surface(ground)) = on;
        let lit = matches!(on, PictureOn::Row(_)).then(|| {
            door::corner(el(), Radius::Round)
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(hover_layer(ground, t))
                .group_opacity(0.0, 1.0)
        });
        let mark = door::corner(door::padded(row(), GAP), Radius::Round)
            .fill(ground)
            .children(lit)
            .child(mark)
            .pin(None, Some(-up - GAP), Some(-reach - GAP), None);
        let side = size.side();
        el().size(side, side)
            .min_w(side)
            .min_h(side)
            .child(picture)
            .child(mark)
    }
}

/// A bot's `picture` of `size` in the middle of a square of `room` points, which it reaches past
/// on every side when it is larger, so a line keeps the room that an icon takes there.
pub(super) fn in_room(room: f32, size: MonogramSize, picture: El) -> El {
    let past = (room - size.side()) / 2.0;
    placed(room, (past, past), picture)
}

fn placed(room: f32, (x, y): (f32, f32), picture: El) -> El {
    el().size(room, room)
        .min_w(room)
        .a11y_hidden()
        .child(el().absolute(x, y).child(picture))
}
