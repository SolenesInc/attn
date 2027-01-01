mod message;
mod passage;
mod view;

use std::rc::Rc;

use attn_protocol::{
    ConversationScope, ConversationSearchMessage, ConversationSearchResultMessage,
    SaidConversation, SessionID, SessionLedgerEntry, SessionSearchResult,
};
use attn_ui::blocks::Passage;
use rune::Tx;

use crate::State;
use crate::requests::{Answer, Scope, SlotKey};

pub(crate) use message::{SHORT, Speaker, found_in_name, mark_ranges, speaker};
use message::{after_attns_words, joined};
pub(crate) use view::{heading, note, status, told};

const SETTING: &str = "conversation_search_enabled";

/// How long the keyboard rests before the words go out.
const PAUSE_S: f64 = 0.120;

/// How long the first unanswered key waits before the screen says that it searches.
pub(crate) const SLOW_S: f64 = 0.150;

/// The shortest text that is searched for, in characters.
const SHORTEST: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub(crate) query: String,
    pub(crate) scope: ConversationScope,
    pub(crate) repository: String,
    pub(crate) directory: String,
    pub(crate) since: Option<String>,
    pub(crate) until: Option<String>,
    pub(crate) limit: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Request {
    #[default]
    None,
    Due(f64),
    Sent,
    /// The daemon went away before it answered.
    Lost,
}

/// A search for what was said, and the newest answer to it.
#[derive(Default)]
pub(crate) struct Search {
    wanted: Option<Wanted>,
    request: Request,
    waits_since: Option<f64>,
    slow: bool,
    found: Option<Found>,
}

pub(crate) struct Found {
    pub(crate) query: String,
    pub(crate) result: Result<Answered, String>,
}

pub(crate) struct Answered {
    pub(crate) conversations: Vec<Rc<Conversation>>,
    /// How many there are, past those the answer holds.
    pub(crate) total: i64,
    pub(crate) has_every_word: bool,
}

/// A conversation that was found, with the part of its best message that has the words.
pub(crate) struct Conversation {
    pub(crate) session: SessionLedgerEntry,
    pub(crate) matches: i64,
    /// The cursor of the best message.
    pub(crate) best: String,
    pub(crate) at: String,
    pub(crate) speaker: Speaker,
    pub(crate) passage: Passage,
}

impl Conversation {
    fn of(found: SaidConversation, query: &str) -> Conversation {
        let best = found.best;
        let from = after_attns_words(&best.text);
        let marks = mark_ranges(&best.text, &best.marks).into_iter();
        let marks: Vec<_> = marks
            .filter(|mark| mark.start >= from)
            .map(|mark| mark.start - from..mark.end - from)
            .collect();
        Conversation {
            passage: passage::passage(&best.text[from..], &marks, query),
            session: found.session,
            matches: found.matches,
            at: best.at,
            speaker: speaker(&best.who, &found.opening),
            best: best.cursor,
        }
    }
}

impl Answered {
    fn of(result: SessionSearchResult, query: &str) -> Answered {
        let conversations = result.conversations.into_iter();
        Answered {
            conversations: conversations
                .map(|found| Rc::new(Conversation::of(found, query)))
                .collect(),
            total: result.total_conversations,
            has_every_word: result.has_every_word,
        }
    }
}

impl Search {
    pub(crate) fn is_wanted(&self) -> bool {
        self.wanted.is_some()
    }

    pub(crate) fn is_settled(&self) -> bool {
        self.request == Request::None
    }

    pub(crate) fn is_slow(&self) -> bool {
        self.slow
    }

    /// The newest answer, which is for older words while a request is on its way.
    pub(crate) fn found(&self) -> Option<&Found> {
        self.found.as_ref()
    }

    /// Whether the newest answer is the one to what is `wanted`.
    pub(crate) fn has_answered(&self, wanted: &Wanted) -> bool {
        self.is_settled() && self.wanted.as_ref() == Some(wanted)
    }

    pub(crate) fn conversations(&self) -> &[Rc<Conversation>] {
        let result = self.found.as_ref().and_then(|f| f.result.as_ref().ok());
        result.map_or(&[], |result| &result.conversations)
    }

    pub(crate) fn holds(&self, session: &SessionID) -> bool {
        self.conversations()
            .iter()
            .any(|c| &c.session.id == session)
    }

    fn answered(&mut self) {
        self.request = Request::None;
        self.waits_since = None;
        self.slow = false;
    }
}

pub(crate) fn is_on(state: &State) -> bool {
    crate::setting::on(&state.facts.settings, SETTING)
}

pub(crate) fn is_searchable(query: &str) -> bool {
    query.trim().chars().count() >= SHORTEST
}

/// Searches for what is wanted now: a pause after the last key when something typed changed, and at once when only a filter did.
pub(crate) fn want(state: &mut State, wanted: Option<Wanted>, tx: &mut Tx) {
    let now = tx.clock();
    let search = &mut state.window.profile.said;
    let Some(wanted) = wanted else {
        if search.wanted.is_some() {
            *search = Search::default();
            state.requests.cancel_slot(&SlotKey::ConversationSearch);
        }
        return;
    };
    if search.wanted.as_ref() == Some(&wanted) {
        return;
    }
    let typed = |w: &Wanted| (w.query.clone(), w.directory.clone());
    let typed = search.wanted.as_ref().map(typed) != Some(typed(&wanted));
    search.wanted = Some(wanted);
    send_after(state, now, if typed { PAUSE_S } else { 0.0 }, tx);
}

/// Asks for the same again, such as after a message was deleted.
pub(crate) fn again(state: &mut State, tx: &mut Tx) {
    if state.window.profile.said.wanted.is_some() {
        send_after(state, tx.clock(), 0.0, tx);
    }
}

fn send_after(state: &mut State, now: f64, pause: f64, tx: &mut Tx) {
    state.requests.cancel_slot(&SlotKey::ConversationSearch);
    let search = &mut state.window.profile.said;
    let since = *search.waits_since.get_or_insert(now);
    search.request = Request::Due(now + pause);
    tx.wake_at(now + pause);
    if !search.slow {
        tx.wake_at(since + SLOW_S);
    }
}

/// Sends what is due, and tells when the wait has grown long enough to say so.
pub(crate) fn poll(
    state: &mut State,
    now: f64,
    then: fn(&mut State, &mut Tx),
    tx: &mut Tx,
) -> bool {
    let connected = state.facts.connection == attn_client::Connection::Connected;
    let search = &mut state.window.profile.said;
    if search.request == Request::Lost && connected {
        send_after(state, now, 0.0, tx);
    }
    let search = &mut state.window.profile.said;
    if matches!(search.request, Request::Due(due) if due <= now) {
        send(state, then, tx);
    }
    let search = &mut state.window.profile.said;
    let slow = search
        .waits_since
        .is_some_and(|since| since + SLOW_S <= now);
    let grew_slow = slow && !search.slow;
    search.slow |= slow;
    grew_slow
}

fn send(state: &mut State, then: fn(&mut State, &mut Tx), tx: &mut Tx) {
    let search = &mut state.window.profile.said;
    let Some(wanted) = search.wanted.clone() else {
        return;
    };
    search.request = Request::Sent;
    let scope = Scope {
        profile: Some(state.current_profile_gen()),
        slot: Some(SlotKey::ConversationSearch),
    };
    let query = wanted.query.clone();
    let text = |s: String| (!s.is_empty()).then_some(s);
    state.ask_scoped(
        scope,
        |request_id| ConversationSearchMessage {
            request_id,
            query: wanted.query,
            scope: wanted.scope,
            repository: text(wanted.repository),
            directory: text(wanted.directory),
            since: wanted.since,
            until: wanted.until,
            limit: wanted.limit,
            ..ConversationSearchMessage::new()
        },
        move |state, answer, tx| {
            let search = &mut state.window.profile.said;
            search.answered();
            if matches!(answer, Answer::NotSent | Answer::Dropped) {
                search.request = Request::Lost;
                return;
            }
            let reply = answer.parse::<ConversationSearchResultMessage>();
            let result = match reply.and_then(|r| r.result) {
                Some(result) => Ok(Answered::of(result, &query)),
                None => Err(answer.outcome().err().unwrap_or_default()),
            };
            search.found = Some(Found { query, result });
            then(state, tx);
        },
        tx,
    );
}
