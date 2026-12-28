use std::fmt;

use attn_rt::gojson::is_default;
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};

use super::entry::SENT_ALONE;
use super::{
    Applied, Chat, Data, Head, Input, InputState, Kept, Kind, Log, Mark, MovedFiles, Notice,
    NoticeEvent, Result, Store, WentBack, Withdrawn, Writer, applied_in_session, change_session,
    conflict, from_text, in_session, inputs_where, last_seq, of_chat, optional_text, read_head,
    stored_args, text, text_or_empty,
};
use crate::harness;

/// Which rows of a chat a read gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    /// The ones that its agent goes on from.
    Live,
    /// In a chat with a tree, the branch up to the end of that place. In another, what that go-back set aside.
    Aside(i64),
}

/// Starts the id of the entry that shows where the chat went back. The input that did it follows.
const WENT_BACK_ENTRY: &str = "back/";

/// A place in one of the harness's sessions, in the harness's own words.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionRef {
    pub session: String,
    /// Empty for the whole session.
    #[serde(skip_serializing_if = "is_default")]
    pub at: String,
}

/// What an input asks for before an agent gets it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GoBack {
    /// The user's message that the input replaces. For a swap, the entry of the go-back whose turns return. In a chat with a
    /// tree, the place that the input goes on from.
    pub to: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub swap: bool,
    /// What the person's client calls the input.
    pub request_id: String,
    /// What the agent is told about the turns that leave.
    #[serde(skip_serializing_if = "is_default")]
    pub note: String,
    /// The files go back too. A swap moves them when the go-back did.
    #[serde(skip_serializing_if = "is_default")]
    pub files: bool,
    /// Stored before the harness cuts its session, which may have been cut from then on.
    #[serde(skip_serializing_if = "is_default")]
    pub begun: bool,
    /// Where the harness keeps the turns that leave.
    #[serde(skip_serializing_if = "is_default")]
    pub kept: Option<SessionRef>,
    /// The session has the turns again that it goes on from, and the harness kept them there.
    #[serde(skip_serializing_if = "is_default")]
    pub restored: bool,
}

/// Names where in the harness's session an entry ends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    /// The entry's id, or empty for the newest.
    pub entry: String,
    pub at: String,
    /// The instructions went with the prompt after the place, so the session does not have them there.
    pub before_instructions: bool,
}

/// Where the chat's session was when an entry ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionMark {
    pub place: SessionRef,
    pub(super) applied: String,
}

/// Whether a chat can go back to a user's message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Point {
    #[default]
    Unmarked,
    /// Nothing comes before it, so a new session stands for what does.
    First,
    /// A session of this harness was marked right before it.
    Marked(harness::ID),
}

/// What the harness has to do with its sessions before the chat goes on from a place, in this order. Nothing of it when the
/// chat goes on in a session as it is, or in a new one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Way {
    /// The session that changes, which has to be kept for what else goes on in it.
    pub keeps: Option<String>,
    /// The turns up to the place are kept there.
    pub restores: Option<SessionRef>,
    pub cuts: Option<SessionRef>,
}

/// How a branch began, stored with its first message.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BranchStart {
    /// The place that it goes on from.
    pub after: i64,
    /// What the agent is told about the turns that it left.
    #[serde(skip_serializing_if = "is_default")]
    pub note: String,
    #[serde(skip_serializing_if = "is_default")]
    pub files: Option<MovedFiles>,
    /// What the agent is told of the files that those turns had changed.
    #[serde(skip_serializing_if = "is_default")]
    pub told_files: String,
}

impl BranchStart {
    pub(super) fn says_something(&self) -> bool {
        !self.note.is_empty() || self.files.is_some() || !self.told_files.is_empty()
    }
}

/// One of the user's messages that began a run, with what a list tells of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreePlace {
    pub entry: i64,
    /// The place that it follows, 0 for the start of the chat.
    pub after: i64,
    /// How the message begins.
    pub said: String,
    pub pictures: i64,
    pub at: i64,
    /// The lines that its turns changed.
    pub added: i64,
    pub removed: i64,
    pub why_not: Option<CannotGoOn>,
}

/// Where the live branch of a chat with a tree ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeAt {
    pub place: i64,
    /// How many places nothing follows.
    pub branches: i64,
}

/// The turns that would leave if the chat went back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Leaving {
    /// How many of the user's messages are among them.
    pub messages: i64,
    /// What the user wrote in the first of them.
    pub first: String,
}

/// What the caller of a go-back has ready for the chat.
#[derive(Clone, Debug, Default)]
pub struct Ready {
    /// Where the harness opens the chat's next session, or None for a new one.
    pub open: Option<SessionRef>,
    /// The files that moved already.
    pub files: Option<MovedFiles>,
    /// What the agent is told of the files that the turns which leave changed.
    pub told_files: String,
}

/// What a go-back did, for what its caller does after it.
#[derive(Clone, Debug, Default)]
pub struct Turned {
    /// How far the journal of the agent before it was read.
    pub left: Mark,
    pub withdrawn: Vec<Input>,
}

/// The chat cannot do what a go-back asks, for the reason given to the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CannotGoBack(pub &'static str);

impl fmt::Display for CannotGoBack {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(self.0)
    }
}

impl std::error::Error for CannotGoBack {}

/// Why a chat can only show a place and not go on from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CannotGoOn {
    /// Its harness told no place in its session there.
    Unmarked,
    /// This harness ran it, and another one runs the chat.
    Ran(harness::ID),
    /// This harness ran it and has its turns no more.
    Gone(harness::ID),
}

impl fmt::Display for CannotGoOn {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CannotGoOn::Unmarked => to.write_str("no session ends there"),
            CannotGoOn::Ran(by) => write!(to, "{by} ran it"),
            CannotGoOn::Gone(by) => write!(to, "{by} has it no more"),
        }
    }
}

impl std::error::Error for CannotGoOn {}

pub(super) const WORKING: CannotGoBack =
    CannotGoBack("the chat is working: try again once it has answered");
pub(super) const WAITING: CannotGoBack =
    CannotGoBack("a message waits in the chat: try again once the agent has it");
pub(super) const AT_PLACE: CannotGoBack = CannotGoBack("the chat is at that message already");
pub(super) const STILL_GOING_BACK: CannotGoBack =
    CannotGoBack("the chat is still going back: try again once it has");
pub(super) const SWITCHING: CannotGoBack =
    CannotGoBack("the chat is switching to another agent: try again once it has");
pub(super) const NOT_IN_CHAT: CannotGoBack =
    CannotGoBack("that message is not in the chat any more");
const UNMARKED: CannotGoBack = CannotGoBack("the chat cannot go back to that message");
const NOT_KEPT: CannotGoBack = CannotGoBack("those turns cannot be brought back");

/// Puts the entries of one side of a chat where the query says @entry.
pub(super) fn on_side(side: Side, query: &str) -> String {
    let side = match side {
        Side::Live => 0,
        Side::Aside(go_back) => go_back,
    };
    let entries = format!("(SELECT * FROM entry WHERE aside = {side}) AS entry");
    query.replace("@entry", &entries)
}

/// What comes right before a live message of the user: '*' for nothing, the harness of a mark, or '' for a place that no
/// harness marked. A message inside a run has no mark, because the run would stay open. What the bot sent with no run open
/// has none either, and stands between two runs, so it is passed over.
pub(super) fn point() -> String {
    format!(
        "CASE WHEN entry.kind = 'user' AND entry.aside = 0 THEN COALESCE((
    SELECT CASE WHEN before.kind = 'end' THEN COALESCE((SELECT harness FROM session_mark WHERE chat = before.chat AND session_mark.entry = before.seq), '') ELSE '' END
    FROM entry AS before
    WHERE before.chat = entry.chat AND before.seq < entry.seq AND before.aside = 0 AND before.kind IN ('user', 'attn', 'assistant', 'reasoning', 'call', 'end') AND before.id NOT GLOB '{SENT_ALONE}*'
    ORDER BY before.seq DESC LIMIT 1), '*') ELSE '' END"
    )
}

/// The words of a user's message, as a person sees them.
const WORDS: &str = "CASE COALESCE(data ->> 'shown', '') WHEN '' THEN COALESCE(data ->> 'text', '') ELSE data ->> 'shown' END";

/// How much a go-back tells of the message that it replaced: more than one line of the desktop's column of 700 points.
const REPLACED_CHARS: usize = 200;

/// For the entry of a go-back, how the first of the user's messages that stand aside begins. '' for every other entry.
pub(super) fn replaced() -> String {
    let words = WORDS.replace("data", "gone.data");
    format!(
        "CASE WHEN entry.kind = 'notice' AND entry.id GLOB '{WENT_BACK_ENTRY}*' THEN COALESCE((
    SELECT substr({words}, 1, {REPLACED_CHARS}) FROM entry AS gone
    WHERE gone.chat = entry.chat AND gone.seq > entry.seq AND gone.aside = entry.seq AND gone.kind = 'user' ORDER BY gone.seq LIMIT 1), '') ELSE '' END"
    )
}

pub(super) fn point_named(harness: String) -> Point {
    match &harness[..] {
        "" => Point::Unmarked,
        "*" => Point::First,
        _ => Point::Marked(harness),
    }
}

pub(super) fn input_known(tx: &Transaction, chat: &str, id: &str) -> Result<bool> {
    let known = "SELECT EXISTS (SELECT 1 FROM input WHERE chat = ? AND id = ?)";
    Ok(tx.query_row(known, [chat, id], |row| row.get(0))?)
}

/// The input that takes the chat back, until it has.
pub(super) fn going_back(tx: &Transaction, chat: &str) -> Result<Vec<Input>> {
    inputs_where(
        tx,
        "chat = ? AND state = ? AND go_back != ''",
        of_chat(chat, stored_args()),
    )
}

pub(super) fn may_go_back(tx: &Transaction, chat: &str, head: &Head, to: &GoBack) -> Result<()> {
    if !going_back(tx, chat)?.is_empty() {
        return Err(STILL_GOING_BACK.into());
    }
    if head.leaving_for.is_some() {
        return Err(SWITCHING.into());
    }
    if to.swap {
        require_go_back(tx, chat, to.to)?;
        return held_before(tx, chat, to.to, &head.harness)?
            .map(drop)
            .ok_or_else(|| NOT_KEPT.into());
    }
    match point_at(tx, chat, to.to)? {
        Point::First => Ok(()),
        Point::Marked(harness) if harness == head.harness => Ok(()),
        _ => Err(UNMARKED.into()),
    }
}

fn point_at(tx: &Transaction, chat: &str, entry: i64) -> Result<Point> {
    let query = format!(
        "SELECT {} FROM entry WHERE chat = ? AND seq = ? AND aside = 0 AND kind = 'user'",
        point()
    );
    let point = tx
        .query_row(&query, params![chat, entry], |row| text(row, 0))
        .optional()?;
    point.map(point_named).ok_or_else(|| NOT_IN_CHAT.into())
}

fn require_go_back(tx: &Transaction, chat: &str, entry: i64) -> Result<()> {
    let is_live: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM entry WHERE chat = ? AND seq = ? AND aside = 0 AND substr(id, 1, length(?3)) = ?3)",
        params![chat, entry, WENT_BACK_ENTRY],
        |row| row.get(0),
    )?;
    is_live.then_some(()).ok_or_else(|| NOT_KEPT.into())
}

/// Makes room for an entry right before the point and gives its number. The point and all after it get new numbers in the
/// same order, so that an old number never names another entry.
fn make_room_before(tx: &Transaction, chat: &str, point: i64) -> Result<i64> {
    let room = last_seq(tx, chat)? + 1;
    let by = room + 1 - point;
    for (table, column) in [
        ("entry", "seq"),
        ("entry", "aside"),
        ("session_mark", "entry"),
        ("harness_session", "seen"),
        ("aside_session", "go_back"),
        ("aside_session", "seen"),
    ] {
        tx.execute(
            &format!(
                "UPDATE {table} SET {column} = {column} + ?1 WHERE chat = ?2 AND {column} >= ?3"
            ),
            params![by, chat, point],
        )?;
    }
    tx.execute(
        "UPDATE chat SET owed = owed + ?1 WHERE id = ?2 AND owed >= ?3",
        params![by, chat, point],
    )?;
    Ok(room)
}

/// A session that knows turns which left, with what its harness needs to go on in it.
struct AsideSession {
    harness: harness::ID,
    session: String,
    config: String,
    seen: i64,
    applied: String,
    open_from: String,
    held_chat: bool,
}

const ASIDE_SESSION: &str = "harness, session, config, seen, applied, open_from, held_chat";

impl AsideSession {
    fn read(row: &Row) -> rusqlite::Result<AsideSession> {
        Ok(AsideSession {
            harness: text(row, 0)?,
            session: text(row, 1)?,
            config: text(row, 2)?,
            seen: row.get(3)?,
            applied: text(row, 4)?,
            open_from: text(row, 5)?,
            held_chat: row.get(6)?,
        })
    }
}

/// The session that ran the chat when those turns left, if this harness did and still has them.
fn held_before(
    tx: &Transaction,
    chat: &str,
    go_back: i64,
    harness: &str,
) -> Result<Option<AsideSession>> {
    let query = format!(
        "SELECT {ASIDE_SESSION} FROM aside_session WHERE chat = ? AND go_back = ? AND harness = ? AND held_chat"
    );
    let found = tx.query_row(&query, params![chat, go_back, harness], AsideSession::read);
    Ok(found.optional()?)
}

impl Writer<'_> {
    pub(super) fn mark(&self, head: &Head, place: &Place) -> Result<bool> {
        if head.agent_session.is_empty() {
            return Ok(false);
        }
        let mut applied = applied_in_session(head);
        applied.instructed &= !place.before_instructions;
        let applied = text_or_empty(&applied)?;
        let marked = self.execute(
            "INSERT INTO session_mark (chat, entry, harness, session, at, applied)
            SELECT chat, seq, ?3, ?4, ?5, ?6 FROM entry WHERE chat = ?1 AND aside = 0 AND (id = ?2 OR ?2 = '') ORDER BY seq DESC LIMIT 1
            ON CONFLICT (chat, entry) DO UPDATE SET harness = excluded.harness, session = excluded.session, at = excluded.at, applied = excluded.applied",
            &[
                &self.chat,
                &place.entry,
                &head.harness,
                &head.agent_session,
                &place.at,
                &applied,
            ],
        )?;
        Ok(marked > 0)
    }

    /// The harness no longer has the session, so no mark in it can be opened.
    pub(super) fn forget_marks(&self, session: &str) -> Result<()> {
        self.execute(
            "DELETE FROM session_mark WHERE chat = ? AND session = ?",
            &[&self.chat, &session],
        )?;
        Ok(())
    }
}

impl Log {
    /// The turns that a go-back of the chat set aside, as a chat of their own to read. None when it has no such go-back.
    pub async fn deck(&self, chat: &str, go_back: i64) -> Result<Option<Chat>> {
        let chat = self.chat(chat);
        let known = move |tx: &Transaction, chat: &str| {
            let known = "SELECT EXISTS (SELECT 1 FROM entry WHERE chat = ? AND seq = ? AND substr(id, 1, length(?3)) = ?3)";
            Ok(
                tx.query_row(known, params![chat, go_back, WENT_BACK_ENTRY], |row| {
                    row.get(0)
                })?,
            )
        };
        let known = matches!(chat.log.store, Store::Log(_)) && chat.read(known).await?;
        Ok(known.then(|| Chat {
            side: Side::Aside(go_back),
            ..chat
        }))
    }

    /// The branch of the chat up to the end of that place, as a chat of its own to read. None when it has no such place.
    pub async fn branch(&self, chat: &str, place: i64) -> Result<Option<Chat>> {
        let chat = self.chat(chat);
        let Store::Sessions(kernel) = &chat.log.store else {
            return Ok(None);
        };
        let side = async move |kept: &mut Kept| Ok(kept.side_of(place));
        let side = kernel.read(&chat.id, side).await?;
        Ok(side.map(|side| Chat { side, ..chat }))
    }
}

impl Chat {
    /// Whether it reads turns that a go-back set aside.
    pub fn set_aside(&self) -> bool {
        self.side != Side::Live
    }

    /// Whether every branch of the chat stays, so that it can go on from any place.
    pub fn has_tree(&self) -> bool {
        matches!(self.log.store, Store::Sessions(_))
    }

    /// Every place of the chat, the oldest first. None for a chat without a tree.
    pub async fn tree(&self) -> Result<Vec<TreePlace>> {
        in_session!(self, |kept| Ok(kept.tree()));
        Ok(Vec::new())
    }

    /// The place that the live branch ends with.
    pub async fn place(&self) -> Result<i64> {
        in_session!(self, |kept| Ok(kept.tree_at().place));
        Ok(0)
    }

    /// The latest place, when what the checkout holds now is of that place. None also in a chat without branches.
    pub async fn place_of_files(&self) -> Result<Option<i64>> {
        in_session!(self, |kept| Ok(kept.place_of_files()));
        Ok(None)
    }

    /// What the harness has to do before the chat goes on from there.
    pub async fn way(&self, place: i64) -> Result<Way> {
        in_session!(self, |kept| kept.way(place));
        Ok(Way::default())
    }

    /// Refuses a place that the chat cannot go to now.
    pub async fn require_way(&self, place: i64) -> Result<()> {
        in_session!(self, |kept| kept.may_go_back(&GoBack {
            to: place,
            ..GoBack::default()
        }));
        Ok(())
    }

    /// The input that takes the chat back, while it has not yet.
    pub async fn going_back(&self) -> Result<Option<Input>> {
        in_session!(self, |kept| kept.going_back().await);
        let read = |tx: &Transaction, chat: &str| Ok(going_back(tx, chat)?.into_iter().next());
        self.read(read).await
    }

    /// What would leave if the chat went back to that message now, refused as going back is.
    pub async fn leaving(&self, point: i64) -> Result<Leaving> {
        in_session!(self, |kept| kept.leaving(point).await);
        self.read(move |tx, chat| {
            let to = GoBack {
                to: point,
                ..GoBack::default()
            };
            may_go_back(tx, chat, &read_head(tx, chat)?, &to)?;
            let first: String = tx.query_row(
                &format!("SELECT {WORDS} FROM entry WHERE chat = ? AND seq = ?"),
                params![chat, point],
                |row| row.get(0),
            )?;
            let messages = user_messages_after(tx, chat, point - 1)?;
            Ok(Leaving { messages, first })
        })
        .await
    }

    /// The input that was the user's message at a point, refused as going back to it is.
    pub async fn point_input(&self, point: i64) -> Result<String> {
        self.read(move |tx, chat| {
            if let Point::Unmarked = point_at(tx, chat, point)? {
                return Err(UNMARKED.into());
            }
            Ok(tx.query_row(
                "SELECT COALESCE(data ->> 'input', '') FROM entry WHERE chat = ? AND seq = ?",
                params![chat, point],
                |row| text(row, 0),
            )?)
        })
        .await
    }

    /// The notes of the go-backs after which no agent has said anything yet, oldest first. Going back to the message that
    /// carried a note takes the note from the agent again.
    pub async fn untold_notes(&self) -> Result<Vec<String>> {
        in_session!(self, |kept| {
            let notes = kept.untold().await?.into_iter().map(|went| went.note);
            Ok(notes.filter(|note| !note.is_empty()).collect())
        });
        self.read(|tx, chat| {
            let mut untold = tx.prepare_cached(
                "SELECT data ->> '$.went_back.note' FROM entry WHERE chat = ?1 AND aside = 0 AND substr(id, 1, length(?2)) = ?2 AND COALESCE(data ->> '$.went_back.note', '') != ''
                 AND seq > COALESCE((SELECT max(seq) FROM entry WHERE chat = ?1 AND aside = 0 AND kind IN ('assistant', 'reasoning', 'call')), 0) ORDER BY seq",
            )?;
            let notes = untold.query_map(params![chat, WENT_BACK_ENTRY], |row| text(row, 0))?;
            Ok(notes.collect::<rusqlite::Result<_>>()?)
        })
        .await
    }

    /// The files that moved with the turns of that go-back.
    pub async fn moved_files(&self, go_back: i64) -> Result<Option<MovedFiles>> {
        self.read(move |tx, chat| {
            require_go_back(tx, chat, go_back)?;
            let files: String = tx.query_row(
                "SELECT COALESCE(data -> '$.went_back.files', '') FROM entry WHERE chat = ? AND seq = ?",
                params![chat, go_back],
                |row| text(row, 0),
            )?;
            match files.is_empty() {
                true => Ok(None),
                false => Ok(Some(serde_json::from_str(&files)?)),
            }
        })
        .await
    }

    /// What the agent is to be told of the files at the go-backs after which no agent has said anything yet.
    pub async fn untold_files(&self) -> Result<Vec<String>> {
        in_session!(self, |kept| {
            let told = kept.untold().await?.into_iter().map(|went| went.told_files);
            Ok(told.filter(|told| !told.is_empty()).collect())
        });
        self.read(|tx, chat| {
            let mut untold = tx.prepare_cached(
                "SELECT data ->> '$.went_back.told_files' FROM entry WHERE chat = ?1 AND aside = 0 AND substr(id, 1, length(?2)) = ?2 AND COALESCE(data ->> '$.went_back.told_files', '') != ''
                 AND seq > COALESCE((SELECT max(seq) FROM entry WHERE chat = ?1 AND aside = 0 AND kind IN ('assistant', 'reasoning', 'call')), 0) ORDER BY seq",
            )?;
            let told = untold.query_map(params![chat, WENT_BACK_ENTRY], |row| text(row, 0))?;
            Ok(told.collect::<rusqlite::Result<_>>()?)
        })
        .await
    }

    /// The mark right before a user's message. None for the chat's first.
    pub async fn mark_before(&self, point: i64) -> Result<Option<SessionMark>> {
        self.read(move |tx, chat| match point_at(tx, chat, point)? {
            Point::First => Ok(None),
            Point::Unmarked => Err(UNMARKED.into()),
            Point::Marked(_) => Ok(Some(mark_before(tx, chat, point)?)),
        })
        .await
    }

    /// Where the harness kept the turns that a go-back set aside, when they do not simply go on in its session.
    pub async fn kept_turns(&self, go_back: i64, harness: &str) -> Result<Option<SessionRef>> {
        let harness = harness.to_string();
        self.read(move |tx, chat| {
            let held = held_before(tx, chat, go_back, &harness)?;
            let held = held.ok_or(NOT_KEPT)?;
            from_text(&held.open_from, "where a harness kept the turns of a chat")
        })
        .await
    }

    /// Does what the input's go-back asks, once, and gives nothing when it was done before.
    pub async fn turn(
        &self,
        input: &str,
        harness: &str,
        ready: Ready,
        at: i64,
    ) -> Result<Option<Turned>> {
        let (input, harness) = (input.to_string(), harness.to_string());
        change_session!(self, |kept| kept.turn(&input, &harness, ready).await);
        let turn = move |tx: &Transaction, chat: &str| {
            let going = going_back(tx, chat)?.into_iter();
            let Some(input) = going.into_iter().find(|going| going.id == input) else {
                return Ok((None, None));
            };
            let Some(asked) = input.go_back.clone() else {
                return Ok((None, None));
            };
            let head = read_head(tx, chat)?;
            if head.harness != harness {
                return Err(conflict(format!("{harness} does not hold the chat")));
            }
            let go_back = match asked.swap {
                true => {
                    require_go_back(tx, chat, asked.to)?;
                    asked.to
                }
                false => {
                    point_at(tx, chat, asked.to)?;
                    make_room_before(tx, chat, asked.to)?
                }
            };
            let head = read_head(tx, chat)?;
            let turn = Turn {
                tx,
                chat,
                go_back,
                position: head.position + 1,
                at,
                head,
            };
            let turned = turn.run(&input, &asked, ready)?;
            Ok((Some(turned), Some(turn.position)))
        };
        self.change(turn).await
    }
}

fn mark_before(tx: &Transaction, chat: &str, point: i64) -> Result<SessionMark> {
    Ok(tx.query_row(
        "SELECT session, at, applied FROM session_mark JOIN entry ON entry.chat = session_mark.chat AND entry.seq = session_mark.entry AND entry.aside = 0
        WHERE session_mark.chat = ? AND session_mark.entry < ? ORDER BY session_mark.entry DESC LIMIT 1",
        params![chat, point],
        |row| {
            Ok(SessionMark {
                place: SessionRef {
                    session: text(row, 0)?,
                    at: text(row, 1)?,
                },
                applied: text(row, 2)?,
            })
        },
    )?)
}

fn user_messages_after(tx: &Transaction, chat: &str, entry: i64) -> Result<i64> {
    Ok(tx.query_row(
        "SELECT count(*) FROM entry WHERE chat = ? AND aside = 0 AND seq > ? AND kind = 'user'",
        params![chat, entry],
        |row| row.get(0),
    )?)
}

/// One go-back, in its transaction.
struct Turn<'a> {
    tx: &'a Transaction<'a>,
    chat: &'a str,
    /// The entry that shows where the chat went back. All that leaves and all that returns stands after it.
    go_back: i64,
    position: i64,
    at: i64,
    head: Head,
}

/// What the chat's agent opens next.
struct Next {
    session: String,
    open_from: String,
    config: String,
    applied: String,
    owed: Option<i64>,
}

impl Turn<'_> {
    fn run(&self, input: &Input, asked: &GoBack, ready: Ready) -> Result<Turned> {
        let (tx, chat) = (self.tx, self.chat);
        let Ready {
            open,
            files,
            told_files,
        } = ready;
        let withdrawn = self.withdraw_before(input)?;
        let turns = user_messages_after(tx, chat, self.go_back)?;
        let (note, note_aside) = self.notes(asked)?;
        let next = match asked.swap {
            true => None,
            false => Some(self.next_after(open.clone())?),
        };
        if !asked.swap && !self.keeps(asked) {
            self.spend_mark()?;
        }
        let returns = self.exchange_sessions(asked)?;
        self.exchange_entries()?;
        let shown = Notice {
            event: NoticeEvent::WENT_BACK,
            author: Some(input.author.clone()),
            request_id: asked.request_id.clone(),
            withdrawn: withdrawn
                .iter()
                .filter(|input| input.compact.is_empty())
                .map(withdrawn_words)
                .collect(),
            went_back: Some(WentBack {
                turns,
                note,
                note_aside,
                kept_by: match self.keeps(asked) {
                    true => self.head.harness.clone(),
                    false => harness::ID::default(),
                },
                files,
                told_files,
            }),
            at: self.at,
            ..Notice::default()
        };
        self.show(input, asked, shown)?;
        let next = match (next, returns) {
            (Some(next), _) => next,
            (None, Some(held)) => self.next_of(held, open)?,
            (None, None) => return Err(NOT_KEPT.into()),
        };
        self.open(&next)?;
        self.finish(input, asked)?;
        Ok(Turned {
            left: self.head.journal.clone(),
            withdrawn,
        })
    }

    /// What the agent of the side that is live from now on is told, and what that of the other side was.
    fn notes(&self, asked: &GoBack) -> Result<(String, String)> {
        if !asked.swap {
            return Ok((asked.note.clone(), String::new()));
        }
        Ok(self.tx.query_row(
            "SELECT COALESCE(data ->> '$.went_back.note_aside', ''), COALESCE(data ->> '$.went_back.note', '') FROM entry WHERE chat = ? AND seq = ?",
            params![self.chat, self.go_back],
            |row| Ok((text(row, 0)?, text(row, 1)?)),
        )?)
    }

    /// A chat that has had no session yet has lost nothing, so its side can always return.
    fn keeps(&self, asked: &GoBack) -> bool {
        let head = &self.head;
        asked.kept.is_some() || (head.agent_session.is_empty() && head.open_from.is_none())
    }

    /// A session that was cut at a mark for good does not know the mark any more. The next prompt can give the place another.
    fn spend_mark(&self) -> Result<()> {
        self.tx.execute(
            "DELETE FROM session_mark WHERE chat = ?1 AND entry = (SELECT MAX(entry) FROM session_mark JOIN entry ON entry.chat = session_mark.chat AND entry.seq = session_mark.entry AND entry.aside = 0 WHERE session_mark.chat = ?1 AND session_mark.entry < ?2)",
            params![self.chat, self.go_back],
        )?;
        Ok(())
    }

    /// Takes back what the person has waiting from before the go-back. What attn has waiting stays.
    fn withdraw_before(&self, input: &Input) -> Result<Vec<Input>> {
        let waits = "chat = ? AND state = ? AND go_back = '' AND origin = '' AND ring = '' AND seq < (SELECT seq FROM input AS going WHERE going.chat = input.chat AND going.id = ?)";
        let mut args = stored_args();
        args.push(input.id.clone().into());
        let withdrawn = inputs_where(self.tx, waits, of_chat(self.chat, args))?;
        for input in &withdrawn {
            self.tx.execute(
                "UPDATE input SET state = ? WHERE chat = ? AND id = ?",
                params![InputState::WITHDRAWN.as_str(), self.chat, input.id],
            )?;
        }
        Ok(withdrawn)
    }

    fn next_after(&self, open: Option<SessionRef>) -> Result<Next> {
        let applied = match open {
            Some(_) => mark_before(self.tx, self.chat, self.go_back)?.applied,
            None => text_or_empty(&Applied {
                harness: self.head.harness.clone(),
                ..Applied::default()
            })?,
        };
        Ok(Next {
            session: String::new(),
            open_from: optional_text(open.as_ref())?,
            config: self.head.agent_config.clone(),
            applied,
            owed: None,
        })
    }

    /// What comes back to the harness that held the chat goes on where it was. It is told only what the chat has said since.
    fn next_of(&self, held: AsideSession, open: Option<SessionRef>) -> Result<Next> {
        let missed: bool = self.tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM entry WHERE chat = ? AND aside = 0 AND seq > ? AND kind IN ('user', 'attn', 'assistant', 'call'))",
            params![self.chat, held.seen],
            |row| row.get(0),
        )?;
        let (session, open_from) = match open {
            Some(open) => (String::new(), optional_text(Some(&open))?),
            None => (held.session, held.open_from),
        };
        Ok(Next {
            session,
            open_from,
            config: held.config,
            applied: held.applied,
            owed: missed.then_some(held.seen),
        })
    }

    /// Sets aside every session that has seen what leaves, and takes back those of the side that returns, each for the one
    /// its harness has now. Gives the one that held the chat then.
    fn exchange_sessions(&self, asked: &GoBack) -> Result<Option<AsideSession>> {
        let (tx, chat, go_back) = (self.tx, self.chat, self.go_back);
        let returning: Vec<AsideSession> = tx
            .prepare(&format!(
                "SELECT {ASIDE_SESSION} FROM aside_session WHERE chat = ? AND go_back = ?"
            ))?
            .query_map(params![chat, go_back], AsideSession::read)?
            .collect::<rusqlite::Result<_>>()?;
        tx.execute(
            "DELETE FROM aside_session WHERE chat = ? AND go_back = ?",
            params![chat, go_back],
        )?;
        let parked: Vec<harness::ID> = tx
            .prepare("SELECT harness FROM harness_session WHERE chat = ? AND seen > ?")?
            .query_map(params![chat, go_back], |row| text(row, 0))?
            .collect::<rusqlite::Result<_>>()?;
        let leaving = parked
            .iter()
            .chain(returning.iter().map(|session| &session.harness));
        for harness in leaving {
            tx.execute(
                "INSERT INTO aside_session (chat, go_back, harness, session, config, seen, applied, open_from, held_chat)
                SELECT chat, ?, harness, session, config, seen, applied, '', 0 FROM harness_session WHERE chat = ? AND harness = ?",
                params![go_back, chat, harness],
            )?;
            tx.execute(
                "DELETE FROM harness_session WHERE chat = ? AND harness = ?",
                params![chat, harness],
            )?;
        }
        if self.keeps(asked) {
            let head = &self.head;
            let kept = asked.kept.as_ref();
            let elsewhere = kept.filter(|kept| !kept.at.is_empty());
            let seen = match head.owed {
                Some(owed) => owed,
                None => last_seq(tx, chat)?,
            };
            tx.execute(
                "INSERT INTO aside_session (chat, go_back, harness, session, config, seen, applied, open_from, held_chat) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1)",
                params![
                    chat,
                    go_back,
                    head.harness,
                    head.agent_session,
                    head.agent_config,
                    seen,
                    text_or_empty(&applied_in_session(head))?,
                    optional_text(elsewhere.or(head.open_from.as_ref()))?,
                ],
            )?;
        }
        let mut held = None;
        for session in returning {
            if session.held_chat {
                held = Some(session);
                continue;
            }
            tx.execute(
                "INSERT INTO harness_session (chat, harness, session, config, seen, applied) VALUES (?, ?, ?, ?, ?, ?)",
                params![
                    chat,
                    session.harness,
                    session.session,
                    session.config,
                    session.seen,
                    session.applied
                ],
            )?;
        }
        Ok(held)
    }

    fn exchange_entries(&self) -> Result<()> {
        self.tx.execute(
            "UPDATE entry SET aside = CASE aside WHEN 0 THEN ?2 ELSE 0 END WHERE chat = ?1 AND (aside = ?2 OR (aside = 0 AND seq > ?2))",
            params![self.chat, self.go_back],
        )?;
        Ok(())
    }

    fn show(&self, input: &Input, asked: &GoBack, shown: Notice) -> Result<()> {
        let (tx, chat) = (self.tx, self.chat);
        let shown = Data::Notice(shown).text()?;
        if asked.swap {
            tx.execute(
                "UPDATE entry SET data = ?, changed = ? WHERE chat = ? AND seq = ?",
                params![shown, self.position, chat, self.go_back],
            )?;
            return Ok(());
        }
        tx.execute(
            "INSERT INTO entry (chat, seq, id, kind, data, changed) VALUES (?, ?, ?, ?, ?, ?)",
            params![
                chat,
                self.go_back,
                [WENT_BACK_ENTRY, &input.id].concat(),
                Kind::Notice.to_string(),
                shown,
                self.position
            ],
        )?;
        Ok(())
    }

    fn open(&self, next: &Next) -> Result<()> {
        for table in ["outbox", "waiting", "held"] {
            let clear = format!("DELETE FROM {table} WHERE chat = ?");
            self.tx.execute(&clear, [self.chat])?;
        }
        self.tx.execute(
            "UPDATE chat SET position = ?1, turned_at = ?1, agent_session = ?2, open_from = ?3, agent_config = ?4, applied = ?5, owed = ?6, journal_host = '', journal_offset = 0, journal_ended = '', journal_state = X'', background = '' WHERE id = ?7",
            params![
                self.position,
                next.session,
                next.open_from,
                next.config,
                next.applied,
                next.owed,
                self.chat
            ],
        )?;
        Ok(())
    }

    /// The words that replace the point go to the agent before all else that waits. A swap has none.
    fn finish(&self, input: &Input, asked: &GoBack) -> Result<()> {
        let done = match asked.swap {
            true => "UPDATE input SET state = 'sent' WHERE chat = ?1 AND id = ?2",
            false => {
                "UPDATE input SET go_back = '', seq = (SELECT MIN(seq) - 1 FROM input WHERE chat = ?1) WHERE chat = ?1 AND id = ?2"
            }
        };
        self.tx.execute(done, params![self.chat, input.id])?;
        Ok(())
    }
}

fn withdrawn_words(input: &Input) -> Withdrawn {
    Withdrawn {
        input: input.id.clone(),
        author: input.author.clone(),
        text: match input.shown.is_empty() {
            true => input.text.clone(),
            false => input.shown.clone(),
        },
        pictures: input.pictures.clone(),
    }
}
