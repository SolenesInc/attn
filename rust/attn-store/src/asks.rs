use std::collections::HashMap;
use std::time::SystemTime;

use attn_foundation::who::Address;
use attn_garden::garden;
use attn_garden::inbox::Item;
use attn_protocol::go_values::{STATUS_GROWING, STATUS_PARKED, STATUS_PLANTED};
use attn_protocol::{
    AskAnswer, AskReference, AskReply, AskThread, AttachmentOwner, SavedPath, SessionID,
};
use attn_rt::bus::Event;
use attn_rt::docstore::{self, DocError, Write, Written};
use attn_rt::golang;
use rusqlite::{
    Connection, OptionalExtension, Params, ToSql, Transaction, params, params_from_iter,
};

use crate::attachments::commit_attachments;
use crate::bus::{append, append_facts_for_ids};
use crate::error::{Doing, Kind, Result, StoreError};
use crate::files::Files;
use crate::inbox::put_inbox;
use crate::sql::{Row, Sql};
use crate::store::Store;
use crate::timestamps::turn_stamp;

#[derive(Debug, Clone)]
pub struct Ask {
    pub id: String,
    pub session_id: SessionID,
    pub to: Address,
    pub subject: String,
    pub markdown: String,
    pub base_dir: String,
    pub host: String,
    pub cwd: SavedPath,
    pub created_at: String,
    pub re: Option<AskThread>,
    pub amendments: Vec<AskAmendment>,
    pub references: Vec<AskReference>,
    pub reply: Option<AskReply>,
    /// The bot whose worker asked, or empty.
    pub bot: String,
    /// When the worker's question reached the user, or empty.
    pub passed_at: String,
}

impl Ask {
    /// Whether it is, or was until its answer, between a worker and its bot alone.
    pub fn is_kept_from_user(&self) -> bool {
        !self.bot.is_empty() && self.passed_at.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct AskAmendment {
    pub markdown: String,
    pub amended_at: SystemTime,
    pub references: Vec<AskReference>,
}

/// A reply or an item that commits with a note of the seed. A conflict is `Kind::Conflict`.
#[derive(Debug, Clone)]
pub struct NoteBeside {
    pub note: Write,
    pub events: Vec<Event>,
    pub now: SystemTime,
}

macro_rules! asked_columns {
    () => {
        "id, session_id, address, subject, markdown, base_dir, host, cwd, created_at, re_ask_id, re_subject, re_answer, re_answered_at, re_answered_by"
    };
}
const ASKED_COLUMNS: &str = asked_columns!();
const ASK_COLUMNS: &str = concat!(
    asked_columns!(),
    ", answered_at, answers, note, dismissed, answered_by, bot_id, passed_at, reason"
);

pub(crate) const OPEN_ASK: &str = "answered_at = ''";

/// The ids that a statement with RETURNING id changed.
pub(crate) fn changed_asks(
    tx: &Connection,
    query: &str,
    params: impl Params,
) -> Result<Vec<String>> {
    Ok(tx.column(query, params)?)
}

/// Deletes the asks to the session, its questions that its bot still holds, and the answered ones that it or its workers
/// asked when it is a bot's chat. `with_passed` also takes the questions of a bot's worker that wait on the user.
pub(crate) fn close_session_asks(
    tx: &Connection,
    session_id: &str,
    with_passed: bool,
) -> Result<Vec<String>> {
    let query = format!(
        "DELETE FROM asks WHERE address = ?1 OR (session_id = ?2 AND {OPEN_ASK} AND bot_id != '' AND (passed_at = '' OR ?3)) OR (NOT {OPEN_ASK} AND EXISTS (SELECT 1 FROM bots WHERE bots.session_id = ?2 AND (bots.session_id = asks.session_id OR bots.id = asks.bot_id))) RETURNING id"
    );
    let address = Address::session(session_id).to_string();
    changed_asks(tx, &query, params![address, session_id, with_passed])
}

pub(crate) fn close_asks_to(tx: &Connection, to: &str) -> Result<Vec<String>> {
    changed_asks(tx, "DELETE FROM asks WHERE address = ? RETURNING id", [to])
}

/// For a write that only an open ask lets change a row.
pub(crate) fn expect_open_ask(changed: rusqlite::Result<usize>) -> Result<()> {
    match changed? {
        0 => Err(StoreError::of(Kind::AskNotOpen, "the ask is not open")),
        _ => Ok(()),
    }
}
const HELD_BY_BOT: &str = "bot_id != '' AND passed_at = ''";
const SHOWN_ASK: &str = "put_away = 0";
const ASKED_OF_A_BOT: &str =
    "(bot_id IN (SELECT id FROM bots) OR session_id IN (SELECT session_id FROM bots))";

const SORTABLE_LAYOUT: &str = "2006-01-02T15:04:05.000000000Z07:00";

fn not_open() -> StoreError {
    StoreError::of(Kind::AskNotOpen, "the ask is not open")
}

fn gone() -> StoreError {
    StoreError::of(Kind::AskGone, "the ask is gone")
}

fn seed_closed() -> StoreError {
    StoreError::of(
        Kind::AskSeedClosed,
        "the seed the ask is about is no longer open",
    )
}

pub(crate) fn no_time(text: &str, layout: &str) -> StoreError {
    let (text, layout) = (golang::quote(text), golang::quote(layout));
    StoreError::new(format!(
        "parsing time {text} as {layout}: cannot parse {text} as \"2006\""
    ))
}

pub(crate) fn parse_sortable(text: &str) -> Option<SystemTime> {
    let fraction = text.get(19..29)?;
    let nine = fraction.starts_with('.') && fraction[1..].bytes().all(|b| b.is_ascii_digit());
    golang::parse_rfc3339(text).filter(|_| nine)
}

fn non_empty(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

fn scan_ask(row: &Row) -> Result<Ask> {
    let (re_ask_id, re_subject): (String, String) = (row.get(9)?, row.get(10)?);
    let (re_answer, re_answered_at): (String, String) = (row.get(11)?, row.get(12)?);
    let re_answered_by: String = row.get(13)?;
    let (answered_at, answers): (String, String) = (row.get(14)?, row.get(15)?);
    let (note, dismissed): (String, bool) = (row.get(16)?, row.get(17)?);
    let answered_by: String = row.get(18)?;
    let reason: String = row.get(21)?;
    let id: String = row.get(0)?;
    let address: String = row.get(2)?;
    let re = (!re_ask_id.is_empty()).then(|| AskThread {
        ask_id: re_ask_id,
        subject: non_empty(re_subject),
        answer: non_empty(re_answer),
        answered_at: non_empty(re_answered_at),
        answered_by: non_empty(re_answered_by),
    });
    let mut ask = Ask {
        session_id: row.scalar(1)?,
        to: Address::parse(&address).map_err(StoreError::new)?,
        subject: row.get(3)?,
        markdown: row.get(4)?,
        base_dir: row.get(5)?,
        host: row.get(6)?,
        cwd: SavedPath::new(row.get::<String>(7)?),
        created_at: row.get(8)?,
        re,
        amendments: Vec::new(),
        references: Vec::new(),
        reply: None,
        bot: row.get(19)?,
        passed_at: row.get(20)?,
        id,
    };
    if answered_at.is_empty() {
        return Ok(ask);
    }
    let answers: Option<Vec<Option<AskAnswer>>> =
        attn_rt::gojson::parse(answers.as_bytes()).doing(|| format!("ask {} reply", ask.id))?;
    let answers = answers.into_iter().flatten().map(Option::unwrap_or_default);
    ask.reply = Some(AskReply {
        answered_at,
        answered_by: non_empty(answered_by),
        answers: answers.collect(),
        attachments: None,
        dismissed: dismissed.then_some(true),
        note: non_empty(note),
        reason: non_empty(reason),
    });
    Ok(ask)
}

fn asks_of(conn: &Connection, query: &str, args: &[String]) -> Result<Vec<Ask>> {
    let mut asks = Vec::new();
    {
        let mut statement = conn.prepare_cached(query)?;
        let mut rows = statement.query(params_from_iter(args))?;
        while let Some(row) = rows.next()? {
            asks.push(scan_ask(&Row::of(row))?);
        }
    }
    for ask in &mut asks {
        read_afterward(conn, ask)?;
    }
    Ok(asks)
}

fn ask_of(conn: &Connection, id: &str, condition: &str) -> Result<Ask> {
    let query = format!("SELECT {ASK_COLUMNS} FROM asks WHERE id = ?{condition}");
    let mut ask = {
        let mut statement = conn.prepare_cached(&query)?;
        let mut rows = statement.query([id])?;
        scan_ask(&Row::of(rows.next()?.ok_or_else(gone)?))?
    };
    read_afterward(conn, &mut ask)?;
    Ok(ask)
}

fn read_afterward(conn: &Connection, ask: &mut Ask) -> Result<()> {
    let mut references = references_of(conn, &ask.id)?;
    ask.amendments = amendments_of(conn, &ask.id, &mut references)?;
    ask.references = references.remove(&0).unwrap_or_default();
    Ok(())
}

fn add_references(
    tx: &Connection,
    ask_id: &str,
    amendment: i64,
    references: &[AskReference],
) -> Result<()> {
    for (seq, r) in references.iter().enumerate() {
        let host = r.host.as_deref().unwrap_or_default();
        tx.exec(
            "INSERT INTO ask_references (ask_id, amendment, seq, kind, text, host, path, line) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            params![ask_id, amendment, seq as i64, r.kind.as_str(), r.text, host, r.path, r.line],
        )
        .doing(|| format!("ask {ask_id} reference {}", golang::quote(&r.text)))?;
    }
    Ok(())
}

fn references_of(conn: &Connection, ask_id: &str) -> Result<HashMap<i64, Vec<AskReference>>> {
    let rows = conn.all(
        "SELECT amendment, kind, text, host, path, line FROM ask_references WHERE ask_id = ? ORDER BY amendment, seq",
        [ask_id],
        |row| {
            let reference = AskReference {
                kind: attn_protocol::AskReferenceKind::from_wire(row.get::<String>(1)?),
                text: row.get(2)?,
                host: Some(row.get(3)?),
                path: row.get(4)?,
                line: row.get(5)?,
            };
            Ok((row.get::<i64>(0)?, reference))
        },
    )?;
    let mut references: HashMap<i64, Vec<AskReference>> = HashMap::new();
    for (amendment, reference) in rows {
        references.entry(amendment).or_default().push(reference);
    }
    Ok(references)
}

fn amendments_of(
    conn: &Connection,
    ask_id: &str,
    references: &mut HashMap<i64, Vec<AskReference>>,
) -> Result<Vec<AskAmendment>> {
    let rows = conn.all(
        "SELECT seq, markdown, amended_at FROM ask_amendments WHERE ask_id = ? ORDER BY seq",
        [ask_id],
        |row| Ok((row.get::<i64>(0)?, row.get(1)?, row.get::<String>(2)?)),
    )?;
    let amendment = |(seq, markdown, at): (i64, String, String)| {
        let amended_at = parse_sortable(&at)
            .ok_or_else(|| no_time(&at, SORTABLE_LAYOUT))
            .doing(|| format!("ask {ask_id} amendment time"))?;
        Ok(AskAmendment {
            markdown,
            amended_at,
            references: references.get(&seq).cloned().unwrap_or_default(),
        })
    };
    rows.into_iter().map(amendment).collect()
}

fn expect_open(changed: usize) -> Result<()> {
    match changed {
        0 => Err(not_open()),
        _ => Ok(()),
    }
}

fn reply_to(
    tx: &Transaction,
    profile: &str,
    id: &str,
    reply: &AskReply,
    answer: Option<&Item>,
    at: SystemTime,
) -> Result<()> {
    let answers = golang::json(&as_go_writes(&reply.answers))?;
    expect_open(tx.exec(
        &format!("UPDATE asks SET answered_at = ?, answers = ?, note = ?, dismissed = ?, answered_by = ?, reason = ? WHERE id = ? AND {OPEN_ASK}"),
        params![
            golang::sortable(at),
            answers,
            reply.note.as_deref().unwrap_or_default(),
            reply.dismissed.unwrap_or_default(),
            reply.answered_by.as_deref().unwrap_or_default(),
            reply.reason.as_deref().unwrap_or_default(),
            id
        ],
    )?)?;
    let files = reply.attachments.iter().flatten();
    let ids: Vec<String> = files.map(|file| file.id.clone()).collect();
    let owner = AttachmentOwner {
        kind: attn_protocol::AttachmentOwnerKind::Ask,
        id: id.into(),
    };
    commit_attachments(tx, profile, &owner, &ids)?;
    tx.exec(
        "UPDATE attachments SET state = 'discarded' WHERE profile_id = ? AND owner_kind = 'ask' AND owner_id = ? AND state IN ('staged', 'ready')",
        [profile, id],
    )?;
    match answer {
        Some(answer) => put_inbox(tx, answer, at),
        None => Ok(()),
    }
}

pub(crate) fn as_go_writes(answers: &[AskAnswer]) -> Vec<AskAnswer> {
    let mut answers = answers.to_vec();
    for answer in &mut answers {
        answer.attachments.take_if(|files| files.is_empty());
    }
    answers
}

pub(crate) fn commit_note(
    files: &Files,
    beside: NoteBeside,
    rows: impl FnOnce(&Transaction) -> Result<()>,
) -> Result<(Written, Vec<i64>)> {
    let NoteBeside { note, events, now } = beside;
    let address = format!("{}/{}/{}", note.namespace, note.collection, note.id);
    let tx = files
        .begin()
        .doing(|| format!("store: writing {address}"))?;
    let writing = files.store.documents.writing();
    let written = writing.commit(&tx, &[note], now).map_err(document_error)?;
    rows(&tx)?;
    let events: Vec<Event> = events
        .into_iter()
        .map(|event| Event {
            created_at: None,
            ..event
        })
        .collect();
    let mut seqs = Vec::with_capacity(events.len());
    for event in &events {
        let seq = append(&tx, std::slice::from_ref(event), now).doing(|| {
            format!(
                "store: appending semantic event {} for {}",
                event.name, event.subject
            )
        })?;
        seqs.extend(seq);
    }
    tx.commit()
        .doing(|| format!("store: committing the write to {address}"))?;
    Ok((written.into_iter().next().unwrap_or_default(), seqs))
}

pub(crate) fn document_error(err: DocError) -> StoreError {
    let kind = match err {
        DocError::Conflict(_) => Kind::Conflict,
        _ => Kind::Other,
    };
    StoreError::of(kind, err.to_string())
}

impl Store {
    /// An ask to the tender of a seed needs that the seed is open, and every ask that the asking session is.
    pub async fn add_ask(
        &self,
        ask: Ask,
        default_due_at: Option<SystemTime>,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.0
            .locked(move |files| {
                let due_at = turn_stamp(default_due_at);
                let re = ask.re.clone().unwrap_or_default();
                let mut query = format!("INSERT INTO asks ({ASKED_COLUMNS}, default_due_at, bot_id) SELECT ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ? WHERE EXISTS (SELECT 1 FROM sessions WHERE id = ? AND closed_at = '')");
                let address = ask.to.to_string();
                let re_subject = re.subject.unwrap_or_default();
                let re_answer = re.answer.unwrap_or_default();
                let re_answered_at = re.answered_at.unwrap_or_default();
                let re_answered_by = re.answered_by.unwrap_or_default();
                let cwd = ask.cwd.as_unverified_str();
                let session_id = ask.session_id.as_str();
                let mut args: Vec<&dyn ToSql> = vec![
                    &ask.id, &session_id, &address, &ask.subject, &ask.markdown, &ask.base_dir,
                    &ask.host, &cwd, &ask.created_at, &re.ask_id, &re_subject, &re_answer,
                    &re_answered_at, &re_answered_by, &due_at, &ask.bot, &session_id,
                ];
                let seed = ask.to.as_tender_of();
                if let Some(seed) = &seed {
                    let seeds = docstore::collection_in(files.home(), garden::NAMESPACE, garden::COLLECTION_SEEDS)
                        .map_err(document_error)?
                        .ok_or_else(seed_closed)?;
                    query += &format!(
                        " AND EXISTS (SELECT 1 FROM {} WHERE id = ? AND json_extract(body, '$.status') IN (?, ?, ?))",
                        seeds.table()
                    );
                    args.extend([seed as &dyn ToSql, &STATUS_PLANTED, &STATUS_GROWING, &STATUS_PARKED]);
                }
                let tx = files.begin()?;
                if tx.exec(&query, args.as_slice())? > 0 {
                    add_references(&tx, &ask.id, 0, &ask.references)?;
                    append(&tx, &facts, files.store.clock.wall())?;
                    return Ok(tx.commit()?);
                }
                let live: i64 = tx.value(
                    "SELECT count(*) FROM sessions WHERE id = ? AND closed_at = ''",
                    [ask.session_id.as_str()],
                )?;
                if live == 0 {
                    return Err(StoreError::of(
                        Kind::AskerGone,
                        "the asking session is not live",
                    ));
                }
                Err(seed_closed())
            })
            .await
    }

    /// The asks that lists show, the open ones first.
    pub async fn asks(&self) -> Result<Vec<Ask>> {
        let query = format!(
            "SELECT {ASK_COLUMNS} FROM asks WHERE {SHOWN_ASK} ORDER BY answered_at != '', created_at, id"
        );
        self.query_asks(query, Vec::new()).await
    }

    pub async fn has_asks(&self) -> Result<bool> {
        let query = format!("SELECT EXISTS(SELECT 1 FROM asks WHERE {SHOWN_ASK})");
        self.ask_exists(query, Vec::new()).await
    }

    pub async fn has_asks_to(&self, to: &Address) -> Result<bool> {
        let query = format!("SELECT EXISTS(SELECT 1 FROM asks WHERE address = ? AND {SHOWN_ASK})");
        self.ask_exists(query, vec![to.to_string()]).await
    }

    async fn ask_exists(&self, query: String, args: Vec<String>) -> Result<bool> {
        self.0
            .read(move |files| Ok(files.home().value(&query, params_from_iter(args))?))
            .await
    }

    pub async fn asks_to(&self, to: &Address) -> Result<Vec<Ask>> {
        let query =
            format!("SELECT {ASK_COLUMNS} FROM asks WHERE address = ? ORDER BY created_at, id");
        self.query_asks(query, vec![to.to_string()]).await
    }

    pub async fn open_asks(&self) -> Result<Vec<Ask>> {
        let query =
            format!("SELECT {ASK_COLUMNS} FROM asks WHERE {OPEN_ASK} ORDER BY created_at, id");
        self.query_asks(query, Vec::new()).await
    }

    pub async fn open_asks_to(&self, to: &Address) -> Result<Vec<Ask>> {
        let query = format!(
            "SELECT {ASK_COLUMNS} FROM asks WHERE address = ? AND {OPEN_ASK} ORDER BY created_at, id"
        );
        self.query_asks(query, vec![to.to_string()]).await
    }

    pub(crate) async fn open_asks_from(&self, session: &SessionID) -> Result<Vec<Ask>> {
        let query = format!(
            "SELECT {ASK_COLUMNS} FROM asks WHERE session_id = ? AND {OPEN_ASK} ORDER BY created_at, id"
        );
        self.query_asks(query, vec![session.to_string()]).await
    }

    pub async fn has_open_ask_from(&self, session: &SessionID) -> Result<bool> {
        let session = session.to_string();
        self.0
            .read(move |files| {
                let query = format!(
                    "SELECT EXISTS(SELECT 1 FROM asks WHERE session_id = ? AND {OPEN_ASK})"
                );
                Ok(files.home().value(&query, [session])?)
            })
            .await
    }

    async fn query_asks(&self, query: String, args: Vec<String>) -> Result<Vec<Ask>> {
        self.0
            .read(move |files| asks_of(files.home(), &query, &args))
            .await
    }

    pub(crate) async fn amend_ask(
        &self,
        id: &str,
        amendment: AskAmendment,
        facts: Vec<Event>,
    ) -> Result<()> {
        let id = id.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let query = format!("INSERT INTO ask_amendments (ask_id, seq, markdown, amended_at) SELECT id, (SELECT count(*) FROM ask_amendments WHERE ask_id = asks.id) + 1, ?, ? FROM asks WHERE id = ? AND {OPEN_ASK} RETURNING seq");
                let amended_at = golang::sortable(amendment.amended_at);
                let seq: i64 = tx
                    .value(&query, params![amendment.markdown, amended_at, id])
                    .optional()?
                    .ok_or_else(not_open)?;
                add_references(&tx, &id, seq, &amendment.references)?;
                append(&tx, &facts, files.store.clock.wall())?;
                Ok(tx.commit()?)
            })
            .await
    }

    pub(crate) async fn get_open_ask(&self, id: &str) -> Result<Ask> {
        let condition = format!(" AND {OPEN_ASK}");
        let ask = self.ask_where(id, condition).await;
        ask.map_err(|err| match err.is(Kind::AskGone) {
            true => not_open(),
            false => err,
        })
    }

    pub(crate) async fn get_ask(&self, id: &str) -> Result<Ask> {
        self.ask_where(id, String::new()).await
    }

    async fn ask_where(&self, id: &str, condition: String) -> Result<Ask> {
        let id = id.to_string();
        self.0
            .read(move |files| ask_of(files.home(), &id, &condition))
            .await
    }

    /// The questions of bots' workers that are open or were answered of late.
    pub async fn asks_of_workers(&self) -> Result<Vec<Ask>> {
        let query = format!(
            "SELECT {ASK_COLUMNS} FROM asks WHERE bot_id != '' AND {SHOWN_ASK} ORDER BY created_at, id"
        );
        self.query_asks(query, Vec::new()).await
    }

    /// What the user answered to the sessions and to the bot's workers, newest first.
    pub async fn asks_answered(&self, sessions: [&SessionID; 2], bot: &str) -> Result<Vec<Ask>> {
        let query = format!(
            "SELECT {ASK_COLUMNS} FROM asks WHERE answered_at != '' AND answered_by = '' AND ((bot_id = '' AND session_id IN (?, ?)) OR (bot_id = ? AND passed_at != '')) ORDER BY answered_at DESC, id"
        );
        let [chat, asker] = sessions.map(ToString::to_string);
        self.query_asks(query, vec![chat, asker, bot.into()]).await
    }

    /// Lets a worker's question reach the user. False when it has already, or is open no more.
    pub async fn pass_ask(
        &self,
        id: &str,
        at: SystemTime,
        default_due_at: Option<SystemTime>,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let (id, due_at) = (id.to_string(), turn_stamp(default_due_at));
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let query = format!("UPDATE asks SET passed_at = ?, default_due_at = ? WHERE id = ? AND {HELD_BY_BOT} AND {OPEN_ASK}");
                if tx.exec(&query, params![golang::sortable(at), due_at, id])? == 0 {
                    return Ok(false);
                }
                append(&tx, &facts, files.store.clock.wall())?;
                tx.commit()?;
                Ok(true)
            })
            .await
    }

    /// Takes back an ask that has no reply.
    pub(crate) async fn close_ask(&self, id: &str, facts: Vec<Event>) -> Result<()> {
        let id = id.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let query = format!("DELETE FROM asks WHERE id = ? AND {OPEN_ASK}");
                expect_open(tx.exec(&query, [&id])?)?;
                append(&tx, &facts, files.store.clock.wall())?;
                Ok(tx.commit()?)
            })
            .await
    }

    pub(crate) async fn reply_to_ask(
        &self,
        profile: &str,
        id: &str,
        reply: AskReply,
        answer: Option<Item>,
        at: SystemTime,
        facts: Vec<Event>,
    ) -> Result<()> {
        let (profile, id) = (profile.to_string(), id.to_string());
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                reply_to(&tx, &profile, &id, &reply, answer.as_ref(), at)?;
                append(&tx, &facts, at)?;
                Ok(tx.commit()?)
            })
            .await
    }

    /// A reply that the seed's log keeps as a note. The note, the reply and every event commit together.
    pub(crate) async fn reply_to_ask_with_note(
        &self,
        profile: &str,
        id: &str,
        reply: AskReply,
        answer: Option<Item>,
        note: NoteBeside,
        extra: Vec<Event>,
    ) -> Result<(Written, Vec<i64>)> {
        let (profile, id) = (profile.to_string(), id.to_string());
        self.0
            .locked(move |files| {
                let now = note.now;
                commit_note(files, note, |tx| {
                    reply_to(tx, &profile, &id, &reply, answer.as_ref(), now)?;
                    append(tx, &extra, now)?;
                    Ok(())
                })
            })
            .await
    }

    pub async fn asks_with_default_due(&self, now: SystemTime) -> Result<Vec<Ask>> {
        let query = format!(
            "SELECT {ASK_COLUMNS} FROM asks WHERE default_due_at != '' AND default_due_at <= ? AND {OPEN_ASK} ORDER BY default_due_at, id"
        );
        self.query_asks(query, vec![golang::sortable(now)]).await
    }

    /// Tells once that the default of an ask is due. False when the ask has none left.
    pub async fn fire_ask_default(&self, id: &str, notice: Item, now: SystemTime) -> Result<bool> {
        let id = id.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let query = format!("UPDATE asks SET default_due_at = '' WHERE id = ? AND default_due_at != '' AND default_due_at <= ? AND {OPEN_ASK}");
                if tx.exec(&query, params![id, golang::sortable(now)])? == 0 {
                    return Ok(false);
                }
                put_inbox(&tx, &notice, now)?;
                tx.commit()?;
                Ok(true)
            })
            .await
    }

    /// Deletes the asks answered before `cutoff` and returns their ids. It puts away those a bot or its workers asked
    /// instead: they leave every list, and stay readable by id until the bot is removed.
    pub async fn forget_replies_before(
        &self,
        cutoff: SystemTime,
        closed_fact: &str,
    ) -> Result<Vec<String>> {
        let closed_fact = closed_fact.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let answered_before =
                    format!("answered_at != '' AND answered_at < ? AND {SHOWN_ASK}");
                let before = golang::sortable(cutoff);
                let put_away: Vec<String> = tx.column(
                    &format!("UPDATE asks SET put_away = 1 WHERE {answered_before} AND {ASKED_OF_A_BOT} RETURNING id"),
                    [&before],
                )?;
                let forgotten: Vec<String> = tx.column(
                    &format!("DELETE FROM asks WHERE {answered_before} RETURNING id"),
                    [&before],
                )?;
                let closed = [put_away, forgotten.clone()].concat();
                append_facts_for_ids(&tx, &closed_fact, &closed, files.store.clock.wall())?;
                tx.commit()?;
                Ok(forgotten)
            })
            .await
    }

    pub async fn close_asks(&self, ids: Vec<String>, closed_fact: &str) -> Result<()> {
        let closed_fact = closed_fact.to_string();
        self.0
            .locked(move |files| {
                if ids.is_empty() {
                    return Ok(());
                }
                let tx = files.begin()?;
                for id in &ids {
                    tx.exec("DELETE FROM asks WHERE id = ?", [id])?;
                }
                append_facts_for_ids(&tx, &closed_fact, &ids, files.store.clock.wall())?;
                Ok(tx.commit()?)
            })
            .await
    }
}
