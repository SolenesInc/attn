mod view;

use std::ops::Range;
use std::rc::Rc;

use attn_protocol::{
    ConversationReadMessage, ConversationReadResultMessage, ConversationScope,
    KeptConversationForgetMessage, KeptConversationForgetResultEvent, KeptConversationListMessage,
    KeptConversationListResultEvent, KeptConversationRow, SaidMessage, SessionID,
    SessionLedgerEntry,
};
use rune::Tx;

use super::query::{self, Filters, Parsed, Window};
use super::{Row, Scope, Verb};
use crate::State;
use crate::requests::{Answer, SlotKey};
use crate::said::{self, Conversation, Found, SLOW_S, Speaker, Wanted};

pub(super) use view::{
    footer, go_label, group, more_conversations, more_names, names_head, reader,
};

/// Conversations per page, as in the prototype.
const PAGE: i64 = 60;

/// How many sessions found by name stand above the conversations.
const NAMES: usize = 3;

pub(super) const READER: &str = "ledger.reader";

/// How faint the last answer shows while a slow search for newer words runs, as in the prototype.
pub(super) const OLD: f32 = 0.45;

const MATCH: &str = "ledger.reader.match";

#[derive(Default)]
pub(super) struct Shown {
    query: String,
    more_pages: i64,
    all_names: bool,
    reader: Option<Reader>,
    readings: u64,
    forgetting: Option<Forgetting>,
}

struct Reader {
    session: SessionID,
    query: String,
    /// The best match and the number of them that the search found, which change when more is said.
    found: (String, i64),
    /// The cursor of the message to start on.
    start: String,
    waits_since: Option<f64>,
    slow: bool,
    read: Option<Result<Reading, String>>,
}

impl Reader {
    fn cursor(&self) -> Option<&str> {
        let reading = self.read.as_ref()?.as_ref().ok()?;
        Some(&reading.messages[reading.current()?].cursor)
    }
}

struct Reading {
    /// Which answer this is, as two of them can have a message at one place with other marks.
    nth: u64,
    messages: Rc<[Message]>,
    /// The messages with a match, by their place in the conversation.
    matches: Vec<usize>,
    at: usize,
}

struct Message {
    cursor: String,
    speaker: Speaker,
    at_ms: i64,
    text: String,
    marks: Vec<Range<usize>>,
}

struct Forgetting {
    session: SessionID,
    stage: Stage,
}

enum Stage {
    Reading,
    /// The question stands, about what attn kept of the conversation besides its words.
    Asking(Option<Box<KeptConversationRow>>),
    Sending,
}

impl Message {
    fn of(said: SaidMessage) -> Message {
        let marks = said::mark_ranges(&said.text, &said.marks);
        let (text, marks) = match said.who.as_str() {
            "user" => with_line_breaks(said.text.clone(), &marks),
            _ => (said.text.clone(), marks),
        };
        Message {
            speaker: said::speaker(&said.who, &said.text),
            cursor: said.cursor,
            at_ms: crate::sidebar::queue::epoch_ms(&said.at).unwrap_or_default(),
            text,
            marks,
        }
    }
}

const START: char = '\u{2}';

const END: char = '\u{3}';

/// The text with each line on a line of its own, as the user typed it, and where its marks are then.
fn with_line_breaks(mut text: String, marks: &[Range<usize>]) -> (String, Vec<Range<usize>>) {
    for mark in marks.iter().rev() {
        text.insert(mark.end, END);
        text.insert(mark.start, START);
    }
    let (mut shown, mut moved, mut start) = (String::new(), Vec::new(), 0);
    for c in crate::garden::line_breaks(&text).chars() {
        match c {
            START => start = shown.len(),
            END => moved.push(start..shown.len()),
            c => shown.push(c),
        }
    }
    (shown, moved)
}

impl Reading {
    fn of(nth: u64, messages: Vec<SaidMessage>, start: &str) -> Reading {
        let start = messages.iter().position(|m| m.cursor == start);
        let messages: Rc<[Message]> = messages.into_iter().map(Message::of).collect();
        let marked = messages.iter().enumerate();
        let matches: Vec<usize> = marked
            .filter(|(_, message)| !message.marks.is_empty())
            .map(|(at, _)| at)
            .collect();
        let at = matches.iter().position(|at| Some(*at) == start);
        Reading {
            nth,
            messages,
            matches,
            at: at.unwrap_or(0),
        }
    }

    fn current(&self) -> Option<usize> {
        self.matches.get(self.at).copied()
    }
}

/// Whether the field searches for messages too.
pub(super) fn is_on(state: &State) -> bool {
    said::is_on(state)
}

fn typed(state: &State) -> String {
    let ledger = &state.window.ledger;
    query::parse(&ledger.query.text, None, &[], "", true).said
}

/// The parts of `title` that the words in the field found.
pub(super) fn in_title(state: &State, title: &str) -> Vec<Range<usize>> {
    match is_searching(state) {
        true => said::found_in_name(title, &typed(state)),
        false => Vec::new(),
    }
}

pub(super) fn is_searching(state: &State) -> bool {
    is_on(state) && said::is_searchable(&typed(state))
}

/// The filter names another profile, and a search never leaves the one the window shows.
fn is_elsewhere(state: &State) -> bool {
    let profile = &state.window.ledger.filters.profile_id;
    !profile.is_empty() && *profile != state.facts.profiles.selected
}

fn wanted(state: &State) -> Option<Wanted> {
    if !super::shows_sessions(state) || !is_on(state) || is_elsewhere(state) {
        return None;
    }
    let ledger = &state.window.ledger;
    let parsed = query::parse(&ledger.query.text, None, &[], "", true);
    let limit = PAGE * (1 + ledger.found.more_pages);
    wanted_of(parsed, &ledger.filters, ledger.window.clone()?, limit)
}

fn wanted_of(parsed: Parsed, filters: &Filters, window: Window, limit: i64) -> Option<Wanted> {
    said::is_searchable(&parsed.said).then(|| Wanted {
        query: parsed.said,
        scope: match filters.scope {
            Scope::Live => ConversationScope::Live,
            Scope::Closed => ConversationScope::Closed,
            Scope::All => ConversationScope::All,
        },
        repository: filters.repository.clone(),
        directory: parsed.dir,
        since: window.since,
        until: window.until,
        limit,
    })
}

/// What Sessions searches for once [`super::open_search`] opens it with `query`.
pub(crate) fn wanted_for(query: &str, now_ms: i64, limit: i64) -> Option<Wanted> {
    let parsed = query::parse(query, None, &[], "", true);
    let filters = parsed.filters.clone();
    wanted_of(parsed, &filters, filters.window(now_ms).ok()?, limit)
}

/// Brings the search, the chosen row and the conversation beside it in line with the field and its filters.
pub(super) fn follow(state: &mut State, tx: &mut Tx) {
    let query = typed(state);
    let shown = &mut state.window.ledger.found;
    if shown.query != query {
        shown.query = query;
        shown.more_pages = 0;
        shown.all_names = false;
        shown.forgetting = None;
    }
    let wanted = wanted(state);
    said::want(state, wanted, tx);
    super::keep_selection(state);
    follow_reader(state, tx);
}

pub(super) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let searched = said::poll(state, now, follow, tx);
    let Some(reader) = &mut state.window.ledger.found.reader else {
        return searched;
    };
    let slow = reader.waits_since.is_some_and(|at| at + SLOW_S <= now);
    let grew_slow = slow && !reader.slow;
    reader.slow = slow;
    searched || grew_slow
}

pub(super) fn show_more(state: &mut State, tx: &mut Tx) {
    state.window.ledger.found.more_pages += 1;
    follow(state, tx);
}

pub(super) fn show_all_names(state: &mut State) {
    state.window.ledger.found.all_names = true;
}

/// The sessions found by name, and only the first few above the conversations.
pub(super) fn names<'a>(state: &State, mut rows: Vec<Row<'a>>) -> Vec<Row<'a>> {
    if is_searching(state) && !state.window.ledger.found.all_names {
        rows.truncate(NAMES);
    }
    rows
}

pub(super) fn is_slow(state: &State) -> bool {
    state.window.profile.said.is_slow()
}

fn found(state: &State) -> Option<&Found> {
    let search = &state.window.profile.said;
    search.found().filter(|_| search.is_wanted())
}

pub(super) fn conversations(state: &State) -> Vec<Row<'_>> {
    let conversations = state.window.profile.said.conversations();
    conversations.iter().map(|of| row_of(state, of)).collect()
}

pub(super) fn row_of<'a>(state: &State, of: &'a Conversation) -> Row<'a> {
    let mut row = super::row(state, &of.session);
    row.verbs.push(Verb::Forget);
    row.said = Some(of);
    row
}

pub(super) fn entries(state: &State) -> impl Iterator<Item = &SessionLedgerEntry> {
    let conversations = state.window.profile.said.conversations();
    conversations.iter().map(|of| &of.session)
}

/// Reads the chosen conversation, unless it is the one that is read already.
pub(super) fn follow_reader(state: &mut State, tx: &mut Tx) {
    let chosen = {
        let rows = super::shown(state);
        let row = super::selected(state, &rows);
        row.and_then(|row| Some((row.entry.id.clone(), row.said?)))
            .map(|(session, of)| (session, (of.best.clone(), of.matches)))
    };
    let query = found(state).map(|found| found.query.clone());
    let (Some((session, found)), Some(query)) = (chosen, query) else {
        if state.window.ledger.found.reader.take().is_some() {
            state.requests.cancel_slot(&SlotKey::ConversationRead);
        }
        return;
    };
    let shown = &mut state.window.ledger.found;
    if (shown.forgetting.as_ref()).is_some_and(|forgetting| forgetting.session != session) {
        shown.forgetting = None;
    }
    let before = shown.reader.take();
    if let Some(reader) = &before
        && reader.session == session
        && reader.query == query
        && reader.found == found
    {
        shown.reader = before;
        return;
    }
    let same_session = before.filter(|reader| reader.session == session);
    let same_words = same_session.as_ref().filter(|reader| reader.query == query);
    let start = same_words
        .and_then(Reader::cursor)
        .unwrap_or(&found.0)
        .to_owned();
    let now = tx.clock();
    shown.reader = Some(Reader {
        session: session.clone(),
        query: query.clone(),
        found,
        start,
        waits_since: Some(now),
        slow: false,
        read: same_session.and_then(|reader| reader.read),
    });
    tx.wake_at(now + SLOW_S);
    let scope = crate::requests::Scope {
        profile: Some(state.current_profile_gen()),
        slot: Some(SlotKey::ConversationRead),
    };
    state.ask_scoped(
        scope,
        |request_id| ConversationReadMessage {
            request_id,
            session_id: session,
            query: Some(query),
            ..ConversationReadMessage::new()
        },
        take_conversation,
        tx,
    );
}

fn take_conversation(state: &mut State, answer: Answer, tx: &mut Tx) {
    let shown = &mut state.window.ledger.found;
    if matches!(answer, Answer::NotSent | Answer::Dropped) {
        shown.reader = None;
        return;
    }
    let Some(reader) = &mut shown.reader else {
        return;
    };
    shown.readings += 1;
    reader.waits_since = None;
    reader.slow = false;
    let read = answer.parse::<ConversationReadResultMessage>();
    reader.read = Some(match read.filter(|read| read.success) {
        Some(read) => Ok(Reading::of(shown.readings, read.messages, &reader.start)),
        None => Err(super::answer_error(&answer, "the daemon could not read it")),
    });
    show_match(state, tx);
}

fn message_key(at: usize) -> String {
    format!("{READER}.message.{at}")
}

fn show_match(state: &State, tx: &mut Tx) {
    let reader = state.window.ledger.found.reader.as_ref();
    let Some(Ok(reading)) = reader.and_then(|reader| reader.read.as_ref()) else {
        return;
    };
    if let Some(at) = reading.current() {
        tx.scroll_center_highlight_in_instant(READER, message_key(at), MATCH);
    }
}

/// Goes to the next match, and after the last one to the next conversation.
pub(super) fn next_match(state: &mut State, tx: &mut Tx) {
    let reader = state.window.ledger.found.reader.as_mut();
    let Some(Ok(reading)) = reader.and_then(|reader| reader.read.as_mut()) else {
        return;
    };
    if reading.at + 1 < reading.matches.len() {
        reading.at += 1;
        show_match(state, tx);
    } else {
        super::step(state, 1, tx);
    }
}

pub(super) fn previous_match(state: &mut State, tx: &mut Tx) {
    let reader = state.window.ledger.found.reader.as_mut();
    let Some(Ok(reading)) = reader.and_then(|reader| reader.read.as_mut()) else {
        return;
    };
    if reading.at > 0 {
        reading.at -= 1;
        show_match(state, tx);
    }
}

/// Finds what attn kept of the conversation besides its words, which the question names.
pub(super) fn ask_to_forget(state: &mut State, session: SessionID, tx: &mut Tx) {
    state.window.ledger.found.forgetting = Some(Forgetting {
        session: session.clone(),
        stage: Stage::Reading,
    });
    state.ask(
        |request_id| KeptConversationListMessage {
            request_id: Some(request_id),
            ..KeptConversationListMessage::new()
        },
        move |state, answer, tx| {
            let listed = answer
                .parse::<KeptConversationListResultEvent>()
                .filter(|listed| listed.success)
                .and_then(|listed| listed.kept_conversation_list_result);
            let Some(forgetting) = forgetting_of(state, &session) else {
                return;
            };
            match listed {
                Some(listed) => {
                    let mut rows = listed.rows.into_iter();
                    let kept = rows.find(|row| row.session_ids.contains(&session));
                    forgetting.stage =
                        Stage::Asking(kept.filter(|row| row.kept.is_some()).map(Box::new));
                    tx.scroll_into_view(view::QUESTION);
                }
                None => {
                    state.window.ledger.found.forgetting = None;
                    state.window.ledger.told = answer.outcome().err();
                }
            }
        },
        tx,
    );
}

fn forgetting_of<'a>(state: &'a mut State, session: &SessionID) -> Option<&'a mut Forgetting> {
    let forgetting = state.window.ledger.found.forgetting.as_mut();
    forgetting.filter(|forgetting| &forgetting.session == session)
}

pub(super) fn keep_after_all(state: &mut State) -> bool {
    state.window.ledger.found.forgetting.take().is_some()
}

pub(super) fn forget(state: &mut State, tx: &mut Tx) {
    let Some(forgetting) = &mut state.window.ledger.found.forgetting else {
        return;
    };
    let Stage::Asking(kept) = &forgetting.stage else {
        return;
    };
    let letters = kept.as_ref().and_then(|row| row.crew_letters.as_ref());
    let unlink = letters.is_some_and(|letters| !letters.is_empty());
    forgetting.stage = Stage::Sending;
    let session = forgetting.session.clone();
    let session_id = format!("session:{session}");
    state.ask(
        |request_id| KeptConversationForgetMessage {
            request_id: Some(request_id),
            session_id,
            unlink_crew_letters: Some(unlink),
            ..KeptConversationForgetMessage::new()
        },
        move |state, answer, tx| {
            if forgetting_of(state, &session).is_some() {
                state.window.ledger.found.forgetting = None;
            }
            tell_forgotten(state, &answer);
            said::again(state, tx);
        },
        tx,
    );
}

/// Says what a Forget deleted. A refusal can still have deleted the words, and says so itself.
pub(super) fn tell_forgotten(state: &mut State, answer: &Answer) {
    let result = answer
        .parse::<KeptConversationForgetResultEvent>()
        .filter(|event| event.success)
        .and_then(|event| event.kept_conversation_forget_result);
    state.window.ledger.told = match result {
        Some(result) => Some(view::forgotten(&result)),
        None => Some(super::answer_error(answer, "Forgetting failed")),
    };
}
