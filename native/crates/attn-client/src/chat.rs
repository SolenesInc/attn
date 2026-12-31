use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use attn_protocol::{ChatRowsMessage, ChatWatchMessage, CourierAckMessage, CourierCloseMessage};
use serde::Serialize;
use serde_json::Value;

use crate::courier::{Arrival, Courier};

/// The rows the first read of older rows asks for: the home's own page (`chat_rows`'s default
/// limit), past the 23 rows a chat's window shows (scroll spike, seed s-84dp0k). Each read after
/// asks for twice the one before, so the 2,386 rows of a 301-run history are whole in 6 reads.
const FIRST_READ: i64 = 40;

/// What the request id of a read of older rows starts with.
pub(crate) const READ_PREFIX: &str = "chat_rows:";

/// A row's kind, as a chat's timeline tags it (`internal/protocol/schema/main.tsp`'s `Chat*Row`
/// models).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    User,
    Attn,
    Assistant,
    Reasoning,
    Call,
    Work,
    Notice,
    End,
    Card,
}

impl RowKind {
    fn of(tag: &str) -> Option<RowKind> {
        Some(match tag {
            "user" => RowKind::User,
            "attn" => RowKind::Attn,
            "assistant" => RowKind::Assistant,
            "reasoning" => RowKind::Reasoning,
            "call" => RowKind::Call,
            "work" => RowKind::Work,
            "notice" => RowKind::Notice,
            "end" => RowKind::End,
            "card" => RowKind::Card,
            _ => return None,
        })
    }
}

/// One row of a chat, as its timeline has it: its kind is read, the rest is left for the tile to
/// read the fields it draws.
#[derive(Clone, Debug)]
pub struct Row {
    kind: Option<RowKind>,
    value: Value,
}

impl Row {
    fn new(value: Value) -> Row {
        Row {
            kind: value
                .get("_tag")
                .and_then(Value::as_str)
                .and_then(RowKind::of),
            value,
        }
    }

    /// `None` for a kind this build does not know, which [`Chat::rows`] leaves out.
    pub fn kind(&self) -> Option<RowKind> {
        self.kind
    }

    pub fn id(&self) -> &str {
        self.value
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    pub fn value(&self) -> &Value {
        &self.value
    }

    /// Whether the row is a call whose agent waits on the person's answer before it runs it.
    pub fn waits(&self) -> bool {
        self.kind == Some(RowKind::Call)
            && self
                .value
                .pointer("/approval/state")
                .and_then(Value::as_str)
                == Some("waiting")
    }

    /// Whether calls inside this row, a subagent's, wait on the person's answer.
    pub fn holds_waiting(&self) -> bool {
        self.value.get("waiting").and_then(Value::as_i64) > Some(0)
    }

    /// Whether the row stands for rows that unfolding it reads: a work row, or the call that
    /// started a subagent, which holds the subagent's calls.
    pub fn holds_rows(&self) -> bool {
        match self.kind {
            Some(RowKind::Work) => true,
            Some(RowKind::Call) => self.value.get("calls").is_some(),
            _ => false,
        }
    }

    /// The oldest entry the row stands for: a work row's `from`, any other row's `entry`.
    fn first_entry(&self) -> Option<i64> {
        let field = if self.kind == Some(RowKind::Work) {
            "from"
        } else {
            "entry"
        };
        self.value.get(field).and_then(Value::as_i64)
    }

    /// The newest entry the row stands for: a work row's or a subagent's call's `to`, any other
    /// row's `entry`.
    fn last_entry(&self) -> Option<i64> {
        let field = if self.holds_rows() { "to" } else { "entry" };
        self.value.get(field).and_then(Value::as_i64)
    }
}

/// Whether the screen shows the chat and its courier carries it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Live {
    Watching,
    /// The screen stopped showing it; what it held stays.
    Closed,
    /// The owner ended the courier, for this reason; opening the chat again watches again.
    Ended(String),
    /// The outpost the chat runs on, by this id, became unreachable while the screen showed it;
    /// the chat watches again from the last message applied once that outpost is reachable.
    Away(String),
}

/// The timeline of a chat as one screen holds it: the window its courier carries, and the
/// older rows read before it. It lasts as long as the app runs.
#[derive(Clone, Debug)]
pub struct Chat {
    session: String,
    courier: Courier,
    live: Live,
    window: Option<Window>,
    state_revision: u64,
    behind: Behind,
    asked: Option<Asked>,
    reads: u64,
    unfolded: BTreeMap<String, Unfolded>,
    looked: Option<Looked>,
}

/// The branch the person looks at, up to the end of one of its places, while the chat stays where
/// it is.
#[derive(Clone, Debug)]
pub struct Looked {
    place: i64,
    /// Oldest first. Until the first page arrives, the rows the screen showed before.
    rows: VecDeque<Arc<Row>>,
    unread: Option<Unread>,
    asked: Option<String>,
    arrived: bool,
    failed: bool,
}

/// The older rows of a looked-at branch that are still to read: those through `to`, or from the
/// branch's end.
#[derive(Clone, Copy, Debug)]
struct Unread {
    to: Option<i64>,
    limit: i64,
}

impl Looked {
    pub fn place(&self) -> i64 {
        self.place
    }

    /// Whether the rows shown are the place's own, and not those shown before it.
    pub fn arrived(&self) -> bool {
        self.arrived
    }

    /// Whether the last read failed; looking again, or the next connection, asks again.
    pub fn failed(&self) -> bool {
        self.failed
    }

    fn take(&mut self, page: Page) {
        let limit = self.unread.map_or(FIRST_READ, |unread| unread.limit);
        match std::mem::replace(&mut self.arrived, true) {
            true => {
                self.rows.reserve(page.rows.len());
                for row in page.rows.into_iter().rev() {
                    self.rows.push_front(row);
                }
            }
            false => self.rows = page.rows.into(),
        }
        self.unread = page.before.map(|to| Unread {
            to: Some(to),
            limit: limit * 2,
        });
    }
}

/// The rows a row stands for, as the screen read them to unfold it: a work row's calls and
/// thoughts, or a subagent's calls.
#[derive(Clone, Debug)]
pub struct Unfolded {
    /// The read still in flight, by its request id.
    reading: Option<String>,
    /// The last read failed; opening the work row again, or the next connection, asks again.
    failed: bool,
    rows: Vec<Arc<Row>>,
    /// The row as it was when the last read was asked: a subagent's call grows as it runs.
    of: Arc<Row>,
}

impl Unfolded {
    /// Whether the read is still in flight.
    pub fn reading(&self) -> bool {
        self.reading.is_some()
    }

    /// Whether the last read failed.
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// The rows read, oldest first, without the kinds this build does not know.
    pub fn rows(&self) -> impl Iterator<Item = &Arc<Row>> {
        self.rows.iter().filter(|row| row.kind.is_some())
    }
}

/// What a courier carries for a chat: its `ChatTimeline`.
#[derive(Clone, Debug)]
struct Window {
    conversation: String,
    rows: Vec<Arc<Row>>,
    before: Option<i64>,
    state: Value,
}

/// What the screen holds of the chat before its window.
#[derive(Clone, Debug, Default)]
struct Behind {
    /// Oldest first: read back through `chat_rows`, and those the window let go as it moved on.
    older: VecDeque<Arc<Row>>,
    history: History,
    hole: Option<Hole>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum History {
    /// No window yet, so nothing says where the older rows end.
    #[default]
    Unknown,
    /// The rows of entries through `to` are still to read.
    Older {
        to: i64,
        limit: i64,
    },
    Whole,
}

/// Entries `from` through `to`, to read again: the `replaces` older rows from `at` are what
/// the screen last saw of them, before it stopped watching, and are shown until the read
/// answers.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Hole {
    at: usize,
    replaces: usize,
    from: i64,
    to: i64,
}

/// The read in flight, by its request id.
#[derive(Clone, Debug)]
struct Asked {
    request: String,
    reads: Reading,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reading {
    Hole,
    Older,
}

/// What a chat sends the daemon.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum Command {
    Watch(ChatWatchMessage),
    Ack(CourierAckMessage),
    Close(CourierCloseMessage),
    Read(ChatRowsMessage),
}

/// A message the screen cannot apply to what it holds.
#[derive(Debug)]
struct Unapplied;

impl Chat {
    pub(crate) fn new(session: String, courier: String) -> Chat {
        Chat {
            session,
            courier: Courier::new(courier),
            live: Live::Closed,
            window: None,
            state_revision: 0,
            behind: Behind::default(),
            asked: None,
            reads: 0,
            unfolded: BTreeMap::new(),
            looked: None,
        }
    }

    pub fn session(&self) -> &str {
        &self.session
    }

    pub fn live(&self) -> &Live {
        &self.live
    }

    /// Whether the chat has had a timeline to show.
    pub fn held(&self) -> bool {
        self.window.is_some()
    }

    /// Whether the screen holds every row of the chat, the oldest included.
    pub fn whole(&self) -> bool {
        self.behind.history == History::Whole && self.behind.hole.is_none()
    }

    pub fn conversation(&self) -> Option<&str> {
        self.window.as_ref().map(|w| w.conversation.as_str())
    }

    pub fn state_revision(&self) -> u64 {
        self.state_revision
    }

    /// The rows the screen holds, oldest first, without the kinds this build does not know.
    pub fn rows(&self) -> impl DoubleEndedIterator<Item = &Arc<Row>> + Clone {
        let window = self.window.iter().flat_map(|w| &w.rows);
        self.behind
            .older
            .iter()
            .chain(window)
            .filter(|row| row.kind.is_some())
    }

    /// The branch the person looks at instead of the chat's own.
    pub fn looked(&self) -> Option<&Looked> {
        self.looked.as_ref()
    }

    /// Every row on the screen's branch, oldest first, including turn-end markers (`_tag: "turn"`).
    pub fn shown_raw(&self) -> impl DoubleEndedIterator<Item = &Arc<Row>> + Clone {
        let (older, newer): (&VecDeque<Arc<Row>>, &[Arc<Row>]) = match &self.looked {
            Some(looked) => (&looked.rows, &[]),
            None => (
                &self.behind.older,
                self.window.as_ref().map_or(&[], |w| &w.rows),
            ),
        };
        older.iter().chain(newer)
    }

    /// The rows on the screen, oldest first: those of the looked-at branch, or else the chat's own.
    pub fn shown(&self) -> impl DoubleEndedIterator<Item = &Arc<Row>> + Clone {
        self.shown_raw().filter(|row| row.kind.is_some())
    }

    /// Whether the screen holds every row of what it shows, the oldest included.
    pub fn shown_whole(&self) -> bool {
        match &self.looked {
            Some(looked) => looked.arrived && looked.unread.is_none(),
            None => self.whole(),
        }
    }

    /// Looks at the branch that ends with `place`, or, for `None`, at the chat's own again.
    pub(crate) fn look(&mut self, place: Option<i64>) -> Vec<Command> {
        let Some(place) = place else {
            self.looked = None;
            return Vec::new();
        };
        match &mut self.looked {
            Some(looked) if looked.place == place => looked.failed = false,
            _ => {
                self.looked = Some(Looked {
                    place,
                    rows: self.shown().cloned().collect(),
                    unread: Some(Unread {
                        to: None,
                        limit: FIRST_READ,
                    }),
                    asked: None,
                    arrived: false,
                    failed: false,
                });
            }
        }
        self.read_looked().into_iter().collect()
    }

    fn read_looked(&mut self) -> Option<Command> {
        let request = format!("{READ_PREFIX}{}:{}", self.session, self.reads + 1);
        let looked = self.looked.as_mut()?;
        if self.live != Live::Watching || looked.asked.is_some() || looked.failed {
            return None;
        }
        let Unread { to, limit } = looked.unread?;
        self.reads += 1;
        looked.asked = Some(request.clone());
        Some(Command::Read(ChatRowsMessage {
            session_id: attn_protocol::SessionID::new(&self.session),
            request_id: Some(request),
            place: Some(looked.place),
            to,
            limit: Some(limit),
            ..ChatRowsMessage::new()
        }))
    }

    /// What the screen holds of the calls work row `work` stands for: none until it unfolds it.
    pub fn unfolded(&self, work: &str) -> Option<&Unfolded> {
        self.unfolded.get(work)
    }

    /// Whether the calls `row` holds were read while it was otherwise, and so are read again.
    pub fn outdated(&self, row: &Row) -> bool {
        self.unfolded.get(row.id()).is_some_and(|unfolded| {
            !unfolded.reading() && !unfolded.failed && unfolded.of.value != row.value
        })
    }

    /// The row `id` that holds rows, and the looked-at place whose branch it is on when the
    /// screen shows it there.
    fn folded(&self, id: &str) -> Option<(Arc<Row>, Option<i64>)> {
        let holds = |row: &&Arc<Row>| row.holds_rows() && row.id() == id;
        if let Some(looked) = self.looked.as_ref().filter(|looked| looked.arrived)
            && let Some(row) = looked.rows.iter().find(holds)
        {
            return Some((row.clone(), Some(looked.place)));
        }
        Some((self.rows().find(holds)?.clone(), None))
    }

    /// Reads the rows that row `work` holds: none when they are being read, or were read while the
    /// row was as it is now, or the chat holds no such row. Until the answer, the screen keeps
    /// what it read before.
    pub(crate) fn unfold(&mut self, work: &str) -> Option<Command> {
        let (row, place) = self.folded(work)?;
        let held = self.unfolded.get(work);
        if held.is_some_and(|unfolded| !unfolded.failed) && !self.outdated(&row) {
            return None;
        }
        let (from, to) = (row.first_entry()?, row.last_entry()?);
        self.reads += 1;
        let request = format!("{READ_PREFIX}{}:{}", self.session, self.reads);
        let unfolded = Unfolded {
            reading: Some(request.clone()),
            failed: false,
            rows: (self.unfolded.remove(work))
                .map(|unfolded| unfolded.rows)
                .unwrap_or_default(),
            of: row,
        };
        self.unfolded.insert(work.to_owned(), unfolded);
        Some(Command::Read(ChatRowsMessage {
            session_id: attn_protocol::SessionID::new(&self.session),
            request_id: Some(request),
            from: Some(from),
            to: Some(to),
            work: Some(work.to_owned()),
            place,
            ..ChatRowsMessage::new()
        }))
    }

    /// The timeline's `ChatState`: what is true of the conversation now.
    pub fn state(&self) -> Option<&Value> {
        self.window.as_ref().map(|w| &w.state)
    }

    pub(crate) fn courier_id(&self) -> &str {
        self.courier.id()
    }

    pub(crate) fn open(&mut self) -> Vec<Command> {
        if matches!(self.live, Live::Watching | Live::Away(_)) {
            return Vec::new();
        }
        self.live = Live::Watching;
        self.courier.start_over();
        self.forget_reads();
        let mut out = vec![self.watch()];
        out.extend(self.read_looked());
        out.extend(self.unfold_again());
        out
    }

    pub(crate) fn close(&mut self) -> Vec<Command> {
        let commands = match self.live {
            Live::Watching => vec![Command::Close(self.courier.close())],
            Live::Away(_) => Vec::new(),
            Live::Closed | Live::Ended(_) => return Vec::new(),
        };
        self.live = Live::Closed;
        commands
    }

    pub(crate) fn ended(&mut self, reason: String, outpost: Option<String>) {
        if self.live == Live::Watching {
            self.live = match outpost {
                Some(outpost) => Live::Away(outpost),
                None => Live::Ended(reason),
            };
        }
    }

    /// On a new connection: watch again from the last message applied, and read on.
    pub(crate) fn reconnected(&mut self) -> Vec<Command> {
        if !matches!(self.live, Live::Watching | Live::Away(_)) {
            return Vec::new();
        }
        self.watch_again()
    }

    /// Whether the chat is away with one of the `reachable` outposts, and so watches again.
    pub(crate) fn returns_with(&self, reachable: &[String]) -> bool {
        matches!(&self.live, Live::Away(outpost) if reachable.contains(outpost))
    }

    /// Watches again from the last message applied, and reads on.
    pub(crate) fn watch_again(&mut self) -> Vec<Command> {
        self.live = Live::Watching;
        self.courier.reconnected();
        self.forget_reads();
        let mut out = vec![self.watch()];
        out.extend(self.read_next());
        out.extend(self.read_looked());
        out.extend(self.unfold_again());
        out
    }

    /// Asks again for the work rows whose read failed or went with a connection or a courier
    /// that ended.
    fn unfold_again(&mut self) -> Vec<Command> {
        let unread: Vec<String> = (self.unfolded.iter())
            .filter(|(_, unfolded)| unfolded.reading() || unfolded.failed)
            .map(|(work, _)| work.clone())
            .collect();
        unread
            .into_iter()
            .filter_map(|work| {
                self.unfolded.remove(&work);
                self.unfold(&work)
            })
            .collect()
    }

    /// Message `n` of the chat's courier, as the next part of its deflate stream.
    pub(crate) fn deliver(&mut self, n: i64, fresh: bool, deflated: &[u8]) -> Vec<Command> {
        if self.live != Live::Watching {
            return Vec::new();
        }
        match self.courier.arrive(n, fresh) {
            Arrival::Skip => Vec::new(),
            Arrival::AskAgain => vec![self.watch()],
            Arrival::Apply => match self
                .courier
                .inflate(deflated, fresh)
                .and_then(|load| serde_json::from_slice(&load).ok())
                .ok_or(Unapplied)
                .and_then(|load| self.apply(load))
            {
                Ok(()) => {
                    let mut out = vec![Command::Ack(self.courier.applied(n))];
                    out.extend(self.read_next());
                    out
                }
                Err(Unapplied) => {
                    self.courier.start_over();
                    vec![self.watch()]
                }
            },
        }
    }

    pub(crate) fn asked(&self, request: &str) -> bool {
        let unfolding = |unfolded: &Unfolded| unfolded.reading.as_deref() == Some(request);
        self.asked
            .as_ref()
            .is_some_and(|asked| asked.request == request)
            || self.reads_looked(request)
            || self.unfolded.values().any(unfolding)
    }

    /// The answer to the read named `request`: the page deflated whole, or `None` for a read
    /// that failed. A failed read of older rows is asked again with the next message applied or
    /// on the next connection; a failed unfold, when its work row is opened again.
    pub(crate) fn read(&mut self, request: &str, deflated: Option<&[u8]>) -> Vec<Command> {
        if let Some(unfolded) = (self.unfolded.values_mut())
            .find(|unfolded| unfolded.reading.as_deref() == Some(request))
        {
            unfolded.reading = None;
            match Page::inflate(deflated) {
                Some(page) => unfolded.rows = page.rows,
                None => unfolded.failed = true,
            }
            return Vec::new();
        }
        if self.reads_looked(request) {
            if let Some(looked) = &mut self.looked {
                looked.asked = None;
                match Page::inflate(deflated) {
                    Some(page) => looked.take(page),
                    None => looked.failed = true,
                }
            }
            return self.read_looked().into_iter().collect();
        }
        let Some(asked) = self.asked.take_if(|asked| asked.request == request) else {
            return Vec::new();
        };
        let Some(page) = Page::inflate(deflated) else {
            return Vec::new();
        };
        let behind = &mut self.behind;
        match asked.reads {
            Reading::Hole => {
                if let Some(hole) = behind.hole.take() {
                    let tail = behind.older.split_off(hole.at + hole.replaces);
                    behind.older.truncate(hole.at);
                    behind.older.extend(page.rows);
                    behind.older.extend(tail);
                }
            }
            Reading::Older => {
                let History::Older { limit, .. } = behind.history else {
                    return Vec::new();
                };
                if let Some(hole) = &mut behind.hole {
                    hole.at += page.rows.len();
                }
                behind.older.reserve(page.rows.len());
                for row in page.rows.into_iter().rev() {
                    behind.older.push_front(row);
                }
                behind.history = match page.before {
                    Some(to) => History::Older {
                        to,
                        limit: limit * 2,
                    },
                    None => History::Whole,
                };
            }
        }
        self.read_next().into_iter().collect()
    }

    /// The read in flight went with a connection or a courier that ended; its answer, should
    /// one come, is no longer awaited.
    fn forget_read(&mut self) {
        self.asked = None;
    }

    fn forget_reads(&mut self) {
        self.forget_read();
        if let Some(looked) = &mut self.looked {
            looked.asked = None;
            looked.failed = false;
        }
    }

    fn reads_looked(&self, request: &str) -> bool {
        (self.looked.as_ref()).is_some_and(|looked| looked.asked.as_deref() == Some(request))
    }

    fn watch(&self) -> Command {
        Command::Watch(ChatWatchMessage {
            session_id: attn_protocol::SessionID::new(&self.session),
            courier: self.courier.id().to_owned(),
            resume: self.courier.resume(),
            ..ChatWatchMessage::new()
        })
    }

    /// Reads what the screen still lacks, one read at a time: the hole first, as it lies next to
    /// the window, then the older rows.
    fn read_next(&mut self) -> Option<Command> {
        if self.live != Live::Watching || self.asked.is_some() {
            return None;
        }
        let (reads, from, to, limit) = match (&self.behind.hole, &self.behind.history) {
            (Some(hole), _) => (Reading::Hole, Some(hole.from), hole.to, None),
            (None, History::Older { to, limit }) => (Reading::Older, None, *to, Some(*limit)),
            _ => return None,
        };
        self.reads += 1;
        let request = format!("{READ_PREFIX}{}:{}", self.session, self.reads);
        self.asked = Some(Asked {
            request: request.clone(),
            reads,
        });
        Some(Command::Read(ChatRowsMessage {
            session_id: attn_protocol::SessionID::new(&self.session),
            request_id: Some(request),
            from,
            to: Some(to),
            limit,
            ..ChatRowsMessage::new()
        }))
    }

    /// Applies a courier's load, a `ChatTimeline` or `ChatTimelineChange`s, whole or not at all. Rows that come to
    /// lie before the window, as its start moves on or a fresh window starts later, join the
    /// older rows.
    fn apply(&mut self, load: Value) -> Result<(), Unapplied> {
        let Value::Array(items) = load else {
            return Err(Unapplied);
        };
        let mut window = self.window.clone();
        let mut behind = self.behind.clone();
        let mut restarted = false;
        let mut state_changed = false;
        for mut item in items {
            match item.get("_tag").and_then(Value::as_str) {
                Some("timeline") => {
                    let next = Window::parse(item["timeline"].take())?;
                    state_changed |= window.as_ref().is_none_or(|held| held.state != next.state);
                    match (window.take(), next.before) {
                        (Some(held), Some(start)) if held.leads_to(&next) => {
                            restarted |= behind.replace(&held, start);
                        }
                        (Some(held), None) if held.leads_to(&next) => {}
                        _ => restarted |= behind.restart(next.before),
                    }
                    window = Some(next);
                }
                Some("change") => {
                    let Value::Array(ops) = item["ops"].take() else {
                        return Err(Unapplied);
                    };
                    let held = window.as_mut().ok_or(Unapplied)?;
                    let rows = ops.iter().any(moves_the_start).then(|| held.rows.clone());
                    let conversation = held.conversation.clone();
                    for op in ops {
                        state_changed |= held.apply(op)?;
                    }
                    if held.conversation != conversation {
                        restarted |= behind.restart(held.before);
                    } else if let (Some(rows), Some(before)) = (rows, held.before) {
                        restarted |= behind.let_go(&rows, before);
                    }
                }
                _ => {}
            }
        }
        let window = window.ok_or(Unapplied)?;
        if window.before.is_none() {
            behind = Behind {
                history: History::Whole,
                ..Behind::default()
            };
        }
        if self.conversation() != Some(window.conversation.as_str()) {
            self.unfolded.clear();
        }
        self.window = Some(window);
        if state_changed {
            self.state_revision += 1;
        }
        self.behind = behind;
        if restarted {
            self.forget_read();
        }
        Ok(())
    }
}

impl Behind {
    /// The rows at the front of `rows`, current until the window moved on, that lie at or before
    /// `before` join the older rows. A work row that began there and goes on past it leaves, and
    /// the calls it held there are read again: the window shows only those after `before`. True
    /// when that starts the chat over.
    fn let_go(&mut self, rows: &[Arc<Row>], before: i64) -> bool {
        let (left, cut) = leaving(rows, before);
        self.older.extend(left);
        match cut {
            Some(from) => self.open_hole(from, before, 0),
            None => false,
        }
    }

    /// A fresh window that starts after `start` follows `held`, which the screen may have stopped
    /// watching a while ago: the held rows at or before `start` stay shown and are read again,
    /// with the entries after them that the screen never saw. True when that starts the chat over.
    fn replace(&mut self, held: &Window, start: i64) -> bool {
        if held.before == Some(start) {
            return false;
        }
        let Some(from) = held.rows.iter().find_map(|row| row.first_entry()) else {
            return self.restart(Some(start));
        };
        if from > start {
            return false;
        }
        let (left, _) = leaving(&held.rows, start);
        let replaces = left.len();
        self.older.extend(left);
        self.open_hole(from, start, replaces)
    }

    /// Entries `from` through `to` are to read, in place of the last `replaces` older rows. A
    /// second hole starts the chat over, and so returns true.
    fn open_hole(&mut self, from: i64, to: i64, replaces: usize) -> bool {
        if self.hole.is_some() {
            return self.restart(Some(to));
        }
        self.hole = Some(Hole {
            at: self.older.len() - replaces,
            replaces,
            from,
            to,
        });
        false
    }

    /// Nothing held is known to lie before a window that starts after `before`.
    fn restart(&mut self, before: Option<i64>) -> bool {
        *self = Behind {
            history: History::Older {
                to: before.unwrap_or_default(),
                limit: FIRST_READ,
            },
            ..Behind::default()
        };
        true
    }
}

/// The rows at the front of `rows` that lie at or before `before`, and the first entry of the
/// work row after them when it began there too. A row without an entry, such as a thought,
/// stands at the entry of the row after it, the one it led to.
fn leaving(rows: &[Arc<Row>], before: i64) -> (Vec<Arc<Row>>, Option<i64>) {
    let mut next = None;
    let mut entries: Vec<Option<i64>> = rows
        .iter()
        .rev()
        .map(|row| {
            next = row.last_entry().or(next);
            next
        })
        .collect();
    entries.reverse();
    let left = entries
        .iter()
        .take_while(|entry| entry.is_some_and(|entry| entry <= before))
        .count();
    let cut = rows
        .get(left)
        .and_then(|row| row.first_entry())
        .filter(|from| *from <= before);
    (rows[..left].to_vec(), cut)
}

/// The JSON of an answer that came deflated whole.
pub(crate) fn inflated(deflated: &[u8]) -> Option<Value> {
    let page = miniz_oxide::inflate::decompress_to_vec(deflated).ok()?;
    serde_json::from_slice(&page).ok()
}

struct Page {
    rows: Vec<Arc<Row>>,
    before: Option<i64>,
}

impl Page {
    fn inflate(deflated: Option<&[u8]>) -> Option<Page> {
        deflated.and_then(inflated).and_then(Page::parse)
    }

    fn parse(mut page: Value) -> Option<Page> {
        let Value::Array(rows) = page.get_mut("rows")?.take() else {
            return None;
        };
        Some(Page {
            rows: rows
                .into_iter()
                .map(|row| Arc::new(Row::new(row)))
                .collect(),
            before: page.get("before").and_then(Value::as_i64),
        })
    }
}

impl Window {
    fn parse(mut timeline: Value) -> Result<Window, Unapplied> {
        let Value::Array(rows) = timeline.get_mut("rows").ok_or(Unapplied)?.take() else {
            return Err(Unapplied);
        };
        Ok(Window {
            conversation: timeline
                .get("conversation")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            rows: rows
                .into_iter()
                .map(|row| Arc::new(Row::new(row)))
                .collect(),
            before: timeline.get("before").and_then(Value::as_i64),
            state: timeline
                .get_mut("state")
                .map(Value::take)
                .unwrap_or_default(),
        })
    }

    /// Whether `next`, a fresh window, goes on from this one: the same conversation, starting
    /// no earlier.
    fn leads_to(&self, next: &Window) -> bool {
        self.conversation == next.conversation
            && match (self.before, next.before) {
                (Some(before), Some(start)) => before <= start,
                (Some(_), None) => false,
                (None, _) => true,
            }
    }

    fn apply(&mut self, op: Value) -> Result<bool, Unapplied> {
        let Value::Array(mut parts) = op else {
            return Err(Unapplied);
        };
        if parts.len() < 2 {
            return Err(Unapplied);
        }
        let args = parts.split_off(2);
        let Value::Array(path) = parts.pop().ok_or(Unapplied)? else {
            return Err(Unapplied);
        };
        let edit = Edit::parse(parts.pop().as_ref().and_then(Value::as_str), args)?;
        let Some((Value::String(top), rest)) = path.split_first() else {
            return Err(Unapplied);
        };
        match top.as_str() {
            "rows" => {
                self.edit_rows(rest, edit)?;
                Ok(false)
            }
            "state" => {
                edit.apply(&mut self.state, rest)?;
                Ok(true)
            }
            "before" if rest.is_empty() => {
                self.before = match edit {
                    Edit::Set(value) => Some(value.as_i64().ok_or(Unapplied)?),
                    Edit::Delete => None,
                    _ => return Err(Unapplied),
                };
                Ok(false)
            }
            "conversation" if rest.is_empty() => match edit {
                Edit::Set(Value::String(conversation)) => {
                    self.conversation = conversation;
                    Ok(false)
                }
                _ => Err(Unapplied),
            },
            _ => Ok(false),
        }
    }

    fn edit_rows(&mut self, path: &[Value], edit: Edit) -> Result<(), Unapplied> {
        let Some((index, inner)) = path.split_first() else {
            let Edit::Splice { at, delete, items } = edit else {
                return Err(Unapplied);
            };
            let end = at.checked_add(delete).filter(|end| *end <= self.rows.len());
            let end = end.ok_or(Unapplied)?;
            let items = items.into_iter().map(|row| Arc::new(Row::new(row)));
            self.rows.splice(at..end, items);
            return Ok(());
        };
        let index = index_of(index)?;
        if inner.is_empty() {
            return match edit {
                Edit::Set(row) if index < self.rows.len() => {
                    self.rows[index] = Arc::new(Row::new(row));
                    Ok(())
                }
                Edit::Set(row) if index == self.rows.len() => {
                    self.rows.push(Arc::new(Row::new(row)));
                    Ok(())
                }
                Edit::Delete if index < self.rows.len() => {
                    self.rows.remove(index);
                    Ok(())
                }
                _ => Err(Unapplied),
            };
        }
        let row = Arc::make_mut(self.rows.get_mut(index).ok_or(Unapplied)?);
        edit.apply(&mut row.value, inner)?;
        if inner[0] == "_tag" {
            *row = Row::new(std::mem::take(&mut row.value));
        }
        Ok(())
    }
}

/// One of the ops a timeline changes by (`ChatTimelineChange`'s ops): set, delete, append text,
/// and splice. Any other op is a message the screen cannot apply.
enum Edit {
    Set(Value),
    Delete,
    Append(String),
    Splice {
        at: usize,
        delete: usize,
        items: Vec<Value>,
    },
}

impl Edit {
    fn parse(kind: Option<&str>, args: Vec<Value>) -> Result<Edit, Unapplied> {
        let mut args = args.into_iter();
        let mut arg = || args.next().ok_or(Unapplied);
        Ok(match kind.ok_or(Unapplied)? {
            "s" => Edit::Set(arg()?),
            "d" => Edit::Delete,
            "a" => match arg()? {
                Value::String(text) => Edit::Append(text),
                _ => return Err(Unapplied),
            },
            "p" => {
                let at = index_of(&arg()?)?;
                let delete = index_of(&arg()?)?;
                let Value::Array(items) = arg()? else {
                    return Err(Unapplied);
                };
                Edit::Splice { at, delete, items }
            }
            _ => return Err(Unapplied),
        })
    }

    fn apply(self, root: &mut Value, path: &[Value]) -> Result<(), Unapplied> {
        if let Edit::Splice { at, delete, items } = self {
            let Value::Array(array) = walk(root, path)? else {
                return Err(Unapplied);
            };
            let end = at.checked_add(delete).filter(|end| *end <= array.len());
            array.splice(at..end.ok_or(Unapplied)?, items);
            return Ok(());
        }
        let (key, parent) = path.split_last().ok_or(Unapplied)?;
        match walk(root, parent)? {
            Value::Object(fields) => {
                let Value::String(key) = key else {
                    return Err(Unapplied);
                };
                match self {
                    Edit::Set(value) => {
                        fields.insert(key.clone(), value);
                    }
                    Edit::Delete => {
                        fields.remove(key);
                    }
                    Edit::Append(text) => match fields.get_mut(key) {
                        Some(Value::String(held)) => held.push_str(&text),
                        _ => return Err(Unapplied),
                    },
                    Edit::Splice { .. } => return Err(Unapplied),
                }
            }
            Value::Array(items) => {
                let index = index_of(key)?;
                match self {
                    Edit::Set(value) if index < items.len() => items[index] = value,
                    Edit::Set(value) if index == items.len() => items.push(value),
                    Edit::Delete if index < items.len() => {
                        items.remove(index);
                    }
                    Edit::Append(text) => match items.get_mut(index) {
                        Some(Value::String(held)) => held.push_str(&text),
                        _ => return Err(Unapplied),
                    },
                    _ => return Err(Unapplied),
                }
            }
            _ => return Err(Unapplied),
        }
        Ok(())
    }
}

/// Whether `op` sets or deletes the entry the window starts after.
fn moves_the_start(op: &Value) -> bool {
    op.get(1)
        .and_then(Value::as_array)
        .is_some_and(|path| path.len() == 1 && path[0] == "before")
}

fn index_of(segment: &Value) -> Result<usize, Unapplied> {
    segment
        .as_u64()
        .and_then(|index| usize::try_from(index).ok())
        .ok_or(Unapplied)
}

fn walk<'a>(mut at: &'a mut Value, path: &[Value]) -> Result<&'a mut Value, Unapplied> {
    for segment in path {
        at = match (at, segment) {
            (Value::Object(fields), Value::String(key)) => fields.get_mut(key),
            (Value::Array(items), index) => items.get_mut(index_of(index)?),
            _ => None,
        }
        .ok_or(Unapplied)?;
    }
    Ok(at)
}
