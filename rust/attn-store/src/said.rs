//! What the user and the agents said, in a database of its own that no backup copies. A home makes it with the first
//! message, and a fenced home neither reads nor writes it, because the file is on its way to another machine.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_protocol::{
    ProfileID, SaidConversation, SaidMessage, SessionID, SessionSearchResult, TextMark,
};
use attn_rt::files::Fs;
use attn_rt::{Database, files, golang};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::error::{Kind, Result, StoreError};
use crate::session_ledger::SessionLedgerScope;
use crate::sql::Sql;
use crate::store::{Shared, Store, home_setting};
use crate::timestamps::parse_store_time;

const SAID_DIR: &str = "said";

const SAID_DB_FILE_NAME: &str = "said.db";

const USER: &str = "user";

const AGENT: &str = "agent";

/// The last message of an agent before it stops.
const FINAL: &str = "final";

const SCHEMA_VERSION: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE said_sessions (
	session_id TEXT PRIMARY KEY,
	profile_id TEXT NOT NULL,
	forgotten_at TEXT
);
CREATE TABLE said (
	id INTEGER PRIMARY KEY,
	session_id TEXT NOT NULL,
	cursor TEXT NOT NULL,
	at TEXT NOT NULL,
	who TEXT NOT NULL,
	text TEXT NOT NULL,
	UNIQUE (session_id, cursor)
);
CREATE VIRTUAL TABLE said_text USING fts5(text, content='said', content_rowid='id', tokenize='porter unicode61');
CREATE TRIGGER said_added AFTER INSERT ON said BEGIN
	INSERT INTO said_text (rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER said_deleted AFTER DELETE ON said BEGIN
	INSERT INTO said_text (said_text, rowid, text) VALUES ('delete', old.id, old.text);
END;
PRAGMA user_version = 1;
";

/// The best messages are those of the user, and then the last ones of a run.
const WEIGHT: &str = "CASE said.who WHEN 'user' THEN 2.5 WHEN 'final' THEN 2.0 ELSE 1.0 END";

/// bm25 works in no grouped query, so the ranks come first.
const HAVING_EVERY_WORD: &str = "WITH hit AS MATERIALIZED (
		SELECT rowid AS id, bm25(said_text) AS rank FROM said_text WHERE said_text MATCH ?1
	)";

const HAVING_MOST_WORDS: &str = "WITH matched AS MATERIALIZED (
		SELECT said_text.rowid AS id, COUNT(*) AS words
		FROM json_each(?4) AS word CROSS JOIN said_text WHERE said_text MATCH word.value GROUP BY said_text.rowid
	), within AS MATERIALIZED (
		SELECT matched.id, matched.words FROM matched JOIN said ON said.id = matched.id
		JOIN said_sessions USING (session_id)
		WHERE said_sessions.profile_id = ?2 AND said.session_id IN (SELECT value FROM json_each(?3))
	), ranked AS MATERIALIZED (
		SELECT rowid AS id, bm25(said_text) AS rank FROM said_text WHERE said_text MATCH ?1
	), hit AS (
		SELECT ranked.id, ranked.rank FROM ranked JOIN within ON within.id = ranked.id
		WHERE within.words = (SELECT MAX(words) FROM within)
	)";

/// Each conversation with its best message: SQLite takes `said.id` from the row that has the minimum.
const BY_CONVERSATION: &str =
    "SELECT said.session_id, said.id, COUNT(*), MIN(hit.rank * {weight}) AS best
	FROM hit JOIN said ON said.id = hit.id JOIN said_sessions USING (session_id)
	WHERE said_sessions.profile_id = ?2 AND said.session_id IN (SELECT value FROM json_each(?3))
	GROUP BY said.session_id ORDER BY best, said.id DESC";

const MARK_START: char = '\u{2}';

const MARK_END: char = '\u{3}';

/// The most that FTS5 takes, in words.
const EXCERPT_WORDS: i64 = 64;

const DAY: Duration = Duration::from_hours(24);

/// A message as the event brings it. `who` is "user" or "agent".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewlySaid {
    pub session_id: SessionID,
    pub profile_id: ProfileID,
    pub cursor: String,
    pub at: String,
    pub who: String,
    pub text: String,
}

/// How much of the best message of a conversation an answer holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BestText {
    /// The part with the most words of the search, [`EXCERPT_WORDS`] long.
    #[default]
    Excerpt,
    Whole,
}

#[derive(Debug, Clone, Default)]
pub struct SaidQuery {
    /// Each is one word, or several that follow each other.
    pub terms: Vec<String>,
    pub profile_id: ProfileID,
    pub scope: SessionLedgerScope,
    /// Empty for every repository.
    pub repository: String,
    pub since: Option<SystemTime>,
    /// This moment is not in the window.
    pub until: Option<SystemTime>,
    /// The folder that the sessions ran in, or one above it. Empty for every folder.
    pub directory: String,
    /// How many conversations to answer with.
    pub limit: usize,
    pub best: BestText,
}

#[derive(Default)]
pub(crate) struct SaidFile(tokio::sync::Mutex<Option<Arc<Database>>>);

#[derive(Clone)]
pub struct Said(Arc<Shared>);

struct Group {
    session: String,
    best: i64,
    matches: i64,
}

fn bring_to_schema(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: i64 = tx.value("PRAGMA user_version", [])?;
    match version {
        0 => tx.execute_batch(SCHEMA)?,
        SCHEMA_VERSION => {}
        newer => {
            return Err(StoreError::new(format!(
                "{SAID_DB_FILE_NAME} has schema {newer}, and this attn reads {SCHEMA_VERSION}"
            )));
        }
    }
    Ok(tx.commit()?)
}

fn open(fs: &Fs, path: &Path) -> Result<Database> {
    if let Some(dir) = path.parent() {
        fs.create_dir_all(dir, 0o700)?;
    }
    Ok(Database::open(fs, path, 1, home_setting)?)
}

fn quoted(term: &str) -> String {
    format!("\"{}\"", term.replace('"', "\"\""))
}

fn marked(excerpt: &str) -> (String, Vec<TextMark>) {
    let mut text = String::with_capacity(excerpt.len());
    let (mut marks, mut at, mut start) = (Vec::new(), 0, None);
    for c in excerpt.chars() {
        match c {
            MARK_START => start = Some(at),
            MARK_END => marks.extend(start.take().map(|start| TextMark { start, end: at })),
            c => {
                text.push(c);
                at += 1;
            }
        }
    }
    (text, marks)
}

fn save(tx: &Transaction, said: &NewlySaid) -> Result<()> {
    let forgotten: Option<String> = tx
        .value(
            "SELECT forgotten_at FROM said_sessions WHERE session_id = ?",
            [said.session_id.as_str()],
        )
        .optional()?
        .flatten();
    if let Some(forgotten) = forgotten
        && parse_store_time(&said.at) <= parse_store_time(&forgotten)
    {
        return Ok(());
    }
    let last: Option<i64> = tx.value(
        "SELECT MAX(id) FROM said WHERE session_id = ?",
        [said.session_id.as_str()],
    )?;
    let of_user = said.who == USER;
    let added = tx.exec(
        "INSERT OR IGNORE INTO said (session_id, cursor, at, who, text) VALUES (?, ?, ?, ?, ?)",
        params![
            said.session_id.as_str(),
            said.cursor,
            said.at,
            if of_user { USER } else { FINAL },
            said.text
        ],
    )?;
    if added == 0 {
        return Ok(());
    }
    if !of_user {
        tx.exec(
            "UPDATE said SET who = ? WHERE id = ? AND who = ?",
            params![AGENT, last, FINAL],
        )?;
    }
    tx.exec(
        "INSERT OR IGNORE INTO said_sessions (session_id, profile_id) VALUES (?, ?)",
        [said.session_id.as_str(), said.profile_id.as_str()],
    )?;
    Ok(())
}

fn groups(
    tx: &Transaction,
    query: &SaidQuery,
    sessions: &str,
    every_word: bool,
) -> Result<Vec<Group>> {
    let by_conversation = BY_CONVERSATION.replace("{weight}", WEIGHT);
    let read = |row: &crate::sql::Row| {
        Ok(Group {
            session: row.get(0)?,
            best: row.get(1)?,
            matches: row.get(2)?,
        })
    };
    let (words, profile) = (
        expression(&query.terms, every_word),
        query.profile_id.as_str(),
    );
    Ok(match every_word {
        true => tx.all(
            &format!("{HAVING_EVERY_WORD} {by_conversation}"),
            params![words, profile, sessions],
            read,
        )?,
        false => {
            let each: Vec<String> = query.terms.iter().map(|term| quoted(term)).collect();
            tx.all(
                &format!("{HAVING_MOST_WORDS} {by_conversation}"),
                params![words, profile, sessions, golang::json(&each)?],
                read,
            )?
        }
    })
}

fn expression(terms: &[String], every_word: bool) -> String {
    let terms: Vec<String> = terms.iter().map(|term| quoted(term)).collect();
    terms.join(if every_word { " AND " } else { " OR " })
}

/// Past the longest start that tells who wrote a message, "The user changed the authorization".
const OPENING_CHARS: i64 = 80;

fn best_message(
    tx: &Transaction,
    words: &str,
    id: i64,
    best: BestText,
) -> Result<(SaidMessage, String)> {
    let part = match best {
        BestText::Excerpt => format!("snippet(said_text, 0, ?1, ?2, '…', {EXCERPT_WORDS})"),
        BestText::Whole => "highlight(said_text, 0, ?1, ?2)".into(),
    };
    let found: String = tx.value(
        &format!("SELECT {part} FROM said_text WHERE said_text MATCH ?3 AND rowid = ?4"),
        params![MARK_START.to_string(), MARK_END.to_string(), words, id],
    )?;
    let (text, marks) = marked(&found);
    Ok(tx.one(
        "SELECT cursor, at, who, substr(text, 1, ?) FROM said WHERE id = ?",
        [OPENING_CHARS, id],
        |row| {
            let message = SaidMessage {
                cursor: row.get(0)?,
                at: row.get(1)?,
                who: row.get(2)?,
                text,
                marks,
            };
            Ok((message, row.get(3)?))
        },
    )?)
}

/// The messages of a session that match, by id.
const MATCHES_OF_SESSION: &str = "FROM said_text CROSS JOIN said ON said.id = said_text.rowid
	WHERE said_text MATCH ?1 AND said_text.rowid BETWEEN ?2 AND ?3 AND said.session_id = ?4";

type Marked = (String, Vec<TextMark>);

fn marked_messages(
    tx: &Transaction,
    session: &str,
    (first, last): (i64, i64),
    terms: &[String],
) -> Result<HashMap<i64, Marked>> {
    let having = |words: &str| -> Result<Vec<i64>> {
        Ok(tx.column(
            &format!("SELECT said.id {MATCHES_OF_SESSION}"),
            params![words, first, last, session],
        )?)
    };
    let (mut words, mut found) = (expression(terms, true), HashSet::new());
    if !terms.is_empty() {
        found.extend(having(&words)?);
    }
    if found.is_empty() && terms.len() > 1 {
        words = expression(terms, false);
        let mut counted: HashMap<i64, usize> = HashMap::new();
        for term in terms {
            for id in having(&quoted(term))? {
                *counted.entry(id).or_default() += 1;
            }
        }
        let most = counted.values().max().copied();
        let best = counted.iter().filter(|(_, count)| Some(**count) == most);
        found.extend(best.map(|(id, _)| *id));
    }
    if found.is_empty() {
        return Ok(HashMap::new());
    }
    let all: Vec<(i64, String)> = tx.all(
        &format!("SELECT said.id, highlight(said_text, 0, ?5, ?6) {MATCHES_OF_SESSION}"),
        params![
            words,
            first,
            last,
            session,
            MARK_START.to_string(),
            MARK_END.to_string()
        ],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let of_found = all.into_iter().filter(|(id, _)| found.contains(id));
    Ok(of_found.map(|(id, text)| (id, marked(&text))).collect())
}

fn conversation(
    tx: &Transaction,
    session: &str,
    profile: &str,
    terms: &[String],
) -> Result<Vec<SaidMessage>> {
    let mut messages: Vec<(i64, SaidMessage)> = tx.all(
        "SELECT said.id, cursor, at, who, text FROM said JOIN said_sessions USING (session_id)
		WHERE session_id = ? AND profile_id = ? ORDER BY said.id",
        [session, profile],
        |row| {
            let message = SaidMessage {
                cursor: row.get(1)?,
                at: row.get(2)?,
                who: row.get(3)?,
                text: row.get(4)?,
                ..SaidMessage::default()
            };
            Ok((row.get(0)?, message))
        },
    )?;
    let (Some((first, _)), Some((last, _))) = (messages.first(), messages.last()) else {
        return Ok(Vec::new());
    };
    let mut found = marked_messages(tx, session, (*first, *last), terms)?;
    for (id, message) in &mut messages {
        if let Some((text, marks)) = found.remove(id) {
            message.text = text;
            message.marks = marks;
        }
    }
    Ok(messages.into_iter().map(|(_, message)| message).collect())
}

/// The matches without their ledger entries, which home.db has.
fn find(
    tx: &Transaction,
    query: &SaidQuery,
    sessions: &str,
) -> Result<(SessionSearchResult, Vec<String>)> {
    let mut has_every_word = true;
    let mut found = groups(tx, query, sessions, true)?;
    if found.is_empty() && query.terms.len() > 1 {
        has_every_word = false;
        found = groups(tx, query, sessions, false)?;
    }
    let words = expression(&query.terms, has_every_word);
    let mut ids = Vec::new();
    let mut conversations = Vec::new();
    for group in found.iter().take(query.limit) {
        ids.push(group.session.clone());
        let (best, opening) = best_message(tx, &words, group.best, query.best)?;
        conversations.push(SaidConversation {
            matches: group.matches,
            best,
            opening,
            ..SaidConversation::default()
        });
    }
    let result = SessionSearchResult {
        conversations,
        total_conversations: i64::try_from(found.len()).unwrap_or(i64::MAX),
        total_messages: found.iter().map(|group| group.matches).sum(),
        has_every_word,
    };
    Ok((result, ids))
}

impl Said {
    fn path(&self) -> PathBuf {
        let home = self.0.home_path();
        home.with_file_name(SAID_DIR).join(SAID_DB_FILE_NAME)
    }

    async fn file(&self) -> Result<Arc<Database>> {
        let mut file = self.0.said.0.lock().await;
        if self.0.writes.fenced() {
            return Err(StoreError::of(
                Kind::Fenced,
                "the home is moving to another machine",
            ));
        }
        if let Some(open) = &*file {
            return Ok(open.clone());
        }
        let path = self.path();
        let opened = Arc::new(files::run(move |fs| open(fs, &path)).await?);
        opened.with_writer(bring_to_schema).await?;
        *file = Some(opened.clone());
        Ok(opened)
    }

    pub async fn exists(&self) -> bool {
        let path = self.path();
        files::run(move |fs| fs.metadata(&path).is_ok()).await
    }

    /// A message that is saved already changes nothing, and one from before its conversation was forgotten is dropped.
    pub async fn save(&self, said: NewlySaid) -> Result<()> {
        self.file().await?.write(move |tx| save(tx, &said)).await
    }

    /// The conversations of the ledger that have a message with every word, the best first. When none has, those with the
    /// most words.
    pub async fn search(&self, query: SaidQuery) -> Result<SessionSearchResult> {
        let store = Store(self.0.clone());
        let sessions = store.ledger_session_ids(&query).await?;
        let sessions = golang::json(&sessions)?;
        let profile = query.profile_id.clone();
        let (mut result, ids) = self
            .file()
            .await?
            .snapshot(move |tx| find(tx, &query, &sessions))
            .await?;
        let ledger = store.for_profile(profile.as_str());
        let mut conversations = Vec::new();
        for (id, mut conversation) in ids.iter().zip(result.conversations) {
            if let Some(entry) = ledger.session_ledger_entry(id).await {
                conversation.session = entry;
                conversations.push(conversation);
            }
        }
        result.conversations = conversations;
        Ok(result)
    }

    /// Everything that was said in a session, the oldest first. The messages with every term have marks, or those with the
    /// most when none has every one.
    pub async fn conversation(
        &self,
        session: SessionID,
        profile: ProfileID,
        terms: Vec<String>,
    ) -> Result<Vec<SaidMessage>> {
        let read =
            move |tx: &Transaction| conversation(tx, session.as_str(), profile.as_str(), &terms);
        self.file().await?.snapshot(read).await
    }

    /// Deletes what was said in the sessions until now. The answer is how many messages went.
    pub async fn forget(
        &self,
        sessions: Vec<(SessionID, ProfileID)>,
        now: SystemTime,
    ) -> Result<usize> {
        let now = golang::rfc3339_nano(now);
        let forget = move |tx: &Transaction| {
            let mut deleted = 0;
            for (session, profile) in &sessions {
                deleted += tx.exec("DELETE FROM said WHERE session_id = ?", [session.as_str()])?;
                tx.exec(
                    "INSERT INTO said_sessions (session_id, profile_id, forgotten_at) VALUES (?, ?, ?)
		ON CONFLICT (session_id) DO UPDATE SET forgotten_at = excluded.forgotten_at",
                    [session.as_str(), profile.as_str(), &now],
                )?;
            }
            Ok(deleted)
        };
        self.file().await?.write(forget).await
    }

    /// Deletes the words of the sessions that closed more than `days` ago, left the ledger, or were of a profile that is
    /// deleted.
    pub async fn delete_old(&self, now: SystemTime, days: u32) -> Result<()> {
        if !self.exists().await {
            return Ok(());
        }
        let file = self.file().await?;
        let saved: Vec<String> = file
            .snapshot(|tx| {
                Ok::<_, StoreError>(tx.column("SELECT session_id FROM said_sessions", [])?)
            })
            .await?;
        let ids = golang::json(&saved)?;
        let kept = self
            .0
            .unlocked_read(move |home| {
                let query = "SELECT s.id, s.closed_at FROM json_each(?) AS saved JOIN sessions s ON s.id = saved.value
		JOIN profiles p ON p.id = s.profile_id AND p.deleted_at = ''";
                Ok(home.all(query, [ids], |row| {
                    Ok((row.get::<String>(0)?, row.filled(1)?))
                })?)
            })
            .await?;
        let oldest = now.checked_sub(DAY * days);
        let is_old = |closed_at: &Option<String>| {
            closed_at
                .as_deref()
                .and_then(parse_store_time)
                .is_some_and(|at| Some(at) < oldest)
        };
        let old: Vec<&String> = kept
            .iter()
            .filter(|(_, closed_at)| is_old(closed_at))
            .map(|(id, _)| id)
            .collect();
        let (old, known) = (
            golang::json(&old)?,
            golang::json(&kept.iter().map(|(id, _)| id).collect::<Vec<_>>())?,
        );
        let saved = golang::json(&saved)?;
        file.write(move |tx| {
            tx.exec(
                "DELETE FROM said WHERE session_id IN (SELECT value FROM json_each(?))",
                [&old],
            )?;
            tx.exec(
                "DELETE FROM said_sessions WHERE forgotten_at IS NULL AND session_id IN (SELECT value FROM json_each(?))",
                [&old],
            )?;
            for table in ["said", "said_sessions"] {
                tx.exec(
                    &format!("DELETE FROM {table} WHERE session_id IN (SELECT value FROM json_each(?) EXCEPT SELECT value FROM json_each(?))"),
                    [&saved, &known],
                )?;
            }
            Ok(())
        })
        .await
    }

    /// Ends what runs and leaves one whole file. The next call opens it again, unless the home is fenced.
    pub async fn close(&self) -> Result<()> {
        let mut file = self.0.said.0.lock().await;
        let Some(open) = file.take() else {
            return Ok(());
        };
        open.close().await;
        let path = self.path();
        Ok(files::run(move |fs| attn_schema::sqlite::checkpoint(fs, &path)).await?)
    }
}

impl Store {
    pub fn said(&self) -> Said {
        Said(self.0.clone())
    }
}
