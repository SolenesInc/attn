//! Every session that is open or was, and how one closes and opens again.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::SystemTime;

use attn_foundation::who::{Actor, or_nobody};
use attn_foundation::{faultpoint, sessionref};
use attn_protocol::{
    ProfileID, SavedPath, SessionID, SessionLedgerEntry, SessionLedgerFacet, SessionLedgerFacets,
    SessionLedgerProfileFacet,
};
use attn_rt::golang;
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use crate::asks::close_session_asks;
use crate::bots::remove_session_bot;
use crate::bus;
use crate::error::{Doing, Kind, Result, StoreError};
use crate::files::Files;
use crate::launch_desktops::stamp_empty_desktops;
use crate::profiles::{load_live_profile, remove_session_placement};
use crate::said::SaidQuery;
use crate::session_labels::SessionLabels;
use crate::session_monitor_cost::{
    ON_RUNTIME_COST_CONFLICT, UPSERT_RUNTIME_COST, decode_session_monitor_cost,
    finalize_session_cost,
};
use crate::sql::{Row, Sql};
use crate::store::Store;
use crate::timestamps::parse_store_time;
use crate::turn::settle_owed_turns;

/// Go's ErrSessionClosed.
pub(crate) fn session_is_closed() -> StoreError {
    StoreError::of(Kind::SessionClosed, "session is closed")
}

const SESSION_LEDGER_DEFAULT_LIMIT: i64 = 20;
const SESSION_LEDGER_MAX_LIMIT: i64 = 1000;

/// When a session was used last, which orders the ledger.
pub(crate) const LEDGER_AT: &str = "CASE WHEN closed_at <> '' THEN closed_at ELSE last_seen END";

const LEDGER: &str = "SELECT member_key, COALESCE((SELECT name FROM crew_members WHERE crew_members.member_key = sessions.member_key), ''), id, user_label, harness_title, agent, kind, directory, profile_id, priority,
	COALESCE((SELECT name FROM profiles WHERE profiles.id = sessions.profile_id), ''),
	COALESCE((SELECT deleted_at FROM profiles WHERE profiles.id = sessions.profile_id), ''),
	branch, is_worktree, main_repo, repository, state, last_seen, closed_at, closed_by, close_reason, turn_snoozed_until, host,
 COALESCE((SELECT pinned_at FROM kept_conversation_pins p WHERE p.agent=sessions.agent AND p.resume_id=sessions.resume_session_id), '')";

const COPIED_LEDGER: &str = "SELECT member_key, '', id, user_label, harness_title, agent, kind, directory, profile_id, priority,
	'', '',
	branch, is_worktree, main_repo, repository, state, last_seen, closed_at, closed_by, close_reason, turn_snoozed_until, host,
	''";

const FROM_SESSIONS: &str = "FROM sessions_with_runtime AS sessions";
const VISIBLE: &str = "command_terminal = 0";
const ONLY_LIVE_SHELLS: &str = "(sessions.agent <> 'shell' OR sessions.closed_at = '')";
const ONE_ROW_PER_MEMBER: &str = "(sessions.member_key = '' OR sessions.closed_at = '' OR sessions.id = (SELECT latest_session FROM crew_members WHERE crew_members.member_key = sessions.member_key))";
const COPIED_ONE_ROW_PER_MEMBER: &str = "(sessions.member_key = '' OR sessions.closed_at = '')";

/// Who closes a session, and why.
#[derive(Debug, Clone, Default)]
pub struct SessionClose {
    /// The user when it is None.
    pub by: Option<Actor>,
    pub reason: String,
    /// The label that a shell without one keeps.
    pub fallback_label: String,
    /// The event for a bot that goes with its session, or empty for none.
    pub bot_removed: String,
    /// The delegation that started the session ends by itself, with a better reason than that the agent was closed.
    pub delegation_knows_why: bool,
    /// The log of the chat that closes stays, so that the chat can go on for a while.
    pub keeps_log: bool,
    /// The bot that may still write to that chat, and whose removal ends the log too. Empty for none.
    pub keeps_log_for: String,
    /// The bot of the worker that closes is on its way out, so nobody tells it.
    pub with_its_bot: bool,
}

impl SessionClose {
    pub fn by_user(&self) -> bool {
        self.by.as_ref().is_none_or(|by| *by == Actor::USER)
    }
}

/// What went with a session that closed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionClosure {
    pub asks: Vec<String>,
    /// The conversation that no open session has any more, or empty.
    pub released_conversation: String,
    pub keeps_log: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SessionLedgerScope {
    #[default]
    Live,
    Closed,
    All,
}

#[derive(Debug, Clone, Default)]
pub struct SessionLedgerQuery {
    pub scope: SessionLedgerScope,
    /// 20 when it is not positive.
    pub limit: i64,
    /// The last id of the page before, or empty.
    pub before: String,
    /// Empty for every profile.
    pub profile_id: ProfileID,
    /// Empty for every repository.
    pub repository: String,
    pub since: Option<SystemTime>,
    /// This moment is not in the window.
    pub until: Option<SystemTime>,
    pub facets: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SessionLedgerPage {
    pub entries: Vec<SessionLedgerEntry>,
    /// How many older entries match.
    pub omitted: i64,
    /// What to ask the next page with, or empty after the last one.
    pub next_before: String,
    pub facets: Option<SessionLedgerFacets>,
}

/// Where sessions of one profile were on one machine, and when last.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionDirectoryUse {
    pub directory: SavedPath,
    pub host: String,
    pub profile: String,
    pub last_at: Option<SystemTime>,
}

#[derive(Clone, Default)]
struct Selection {
    conditions: Vec<String>,
    args: Vec<Value>,
}

impl Selection {
    fn and(&mut self, condition: impl Into<String>, args: impl IntoIterator<Item = String>) {
        self.conditions.push(condition.into());
        self.args.extend(args.into_iter().map(Value::from));
    }

    fn and_equal(&mut self, column: &str, value: &str) {
        let value = value.trim();
        if !value.is_empty() {
            self.and(format!("{column} = ?"), [value.to_string()]);
        }
    }

    fn and_scope(&mut self, scope: SessionLedgerScope) {
        match scope {
            SessionLedgerScope::Live => self.and("closed_at = ''", []),
            SessionLedgerScope::Closed => self.and("closed_at <> ''", []),
            SessionLedgerScope::All => {}
        }
    }

    fn and_window(&mut self, since: Option<SystemTime>, until: Option<SystemTime>) {
        if let Some(since) = since {
            self.and(format!("{LEDGER_AT} >= ?"), [golang::rfc3339_nano(since)]);
        }
        if let Some(until) = until {
            self.and(format!("{LEDGER_AT} < ?"), [golang::rfc3339_nano(until)]);
        }
    }

    fn sql(&self) -> String {
        format!("{FROM_SESSIONS} WHERE {}", self.conditions.join(" AND "))
    }
}

impl SessionLedgerQuery {
    /// What the facets count. `copies` is for mirror.db, which has no crew.
    fn window(&self, copies: bool) -> Selection {
        let mut window = Selection::default();
        let one_row_per_member = match copies {
            true => COPIED_ONE_ROW_PER_MEMBER,
            false => ONE_ROW_PER_MEMBER,
        };
        for condition in [VISIBLE, ONLY_LIVE_SHELLS, one_row_per_member] {
            window.and(condition, []);
        }
        window.and_scope(self.scope);
        window.and_window(self.since, self.until);
        window.and_equal("profile_id", self.profile_id.as_str());
        window
    }

    fn selection(&self, copies: bool) -> Selection {
        let mut selection = self.window(copies);
        selection.and_equal("repository", &self.repository);
        selection
    }
}

impl Store {
    /// The sessions whose words may be found. A crew member has one row in the ledger, and here each of its sessions.
    pub(crate) async fn ledger_session_ids(&self, asked: &SaidQuery) -> Result<Vec<String>> {
        let mut selection = Selection::default();
        selection.and(VISIBLE, []);
        selection.and_scope(asked.scope);
        selection.and_window(asked.since, asked.until);
        selection.and("profile_id = ?", [asked.profile_id.to_string()]);
        selection.and_equal("repository", &asked.repository);
        let read = move |files: &Files| {
            let query = format!("SELECT id, directory {}", selection.sql());
            let of = |row: &Row| Ok((row.get::<String>(0)?, SavedPath::new(row.get::<String>(1)?)));
            Ok(files
                .home()
                .all(&query, params_from_iter(&selection.args), of)?)
        };
        let sessions = self.0.read(read).await?.into_iter();
        let within = sessions.filter(|(_, directory)| directory.is_within(&asked.directory));
        Ok(within.map(|(id, _)| id).collect())
    }
}

fn instant(entry: &SessionLedgerEntry) -> &str {
    entry.closed_at.as_deref().unwrap_or(&entry.last_seen)
}

fn closed_by_wire(by: Option<Actor>) -> String {
    let Some(by) = by else {
        return String::new();
    };
    let session = by
        .party()
        .and_then(|party| party.as_session().map(String::from));
    session.unwrap_or_else(|| by.to_string())
}

fn count_by(conn: &Connection, column: &str, window: &Selection) -> Result<BTreeMap<String, i64>> {
    let query = format!(
        "SELECT {column}, COUNT(*) {} GROUP BY {column} ORDER BY {column}",
        window.sql()
    );
    let counts = conn
        .all(&query, params_from_iter(&window.args), |row| {
            Ok((row.filled(0)?, row.get(1)?))
        })
        .doing(|| format!("count ledger {column}"))?;
    let named = |(value, count): (Option<String>, i64)| Some((value?, count));
    Ok(counts.into_iter().filter_map(named).collect())
}

fn count_profiles(conn: &Connection, window: &Selection) -> Result<Vec<SessionLedgerProfileFacet>> {
    let query = format!(
        "SELECT counted.profile_id, COALESCE(p.name, ''), COALESCE(p.deleted_at, ''), counted.total
		FROM (SELECT profile_id, COUNT(*) AS total {} GROUP BY profile_id) counted
		LEFT JOIN profiles p ON p.id = counted.profile_id
		WHERE counted.profile_id <> ''
		ORDER BY COALESCE(p.name, ''), counted.profile_id",
        window.sql()
    );
    conn.all(&query, params_from_iter(&window.args), |row| {
        Ok(SessionLedgerProfileFacet {
            profile_id: row.scalar(0)?,
            name: row.get(1)?,
            deleted: row.filled(2)?.map(|_| true),
            count: row.get(3)?,
        })
    })
    .doing(|| "count ledger profiles")
}

fn directory_uses(conn: &Connection) -> Result<Vec<SessionDirectoryUse>> {
    let query = "SELECT directory, host, profile_id, MAX(last_seen), MAX(closed_at), MAX(activity_at) FROM sessions_with_runtime GROUP BY directory, host, profile_id";
    let used = |row: &Row| {
        let mut last_at = None;
        for column in 3..6 {
            let at = row.filled(column)?.and_then(|at| parse_store_time(&at));
            last_at = last_at.max(at);
        }
        Ok(SessionDirectoryUse {
            directory: SavedPath::new(row.get::<String>(0)?),
            host: row.get(1)?,
            profile: row.get(2)?,
            last_at,
        })
    };
    Ok(conn.all(query, [], used)?)
}

pub(crate) fn session_closed_in(conn: &Connection, id: &str) -> bool {
    let query = "SELECT closed_at FROM sessions WHERE id = ?";
    conn.value(query, [id])
        .is_ok_and(|closed_at: String| !closed_at.is_empty())
}

pub(crate) fn finalize_session_cost_in(tx: &Connection, id: &str) -> Result<()> {
    let raw: String = tx.value(
        "SELECT session_cost_json FROM sessions_with_runtime AS sessions WHERE id = ?",
        [id],
    )?;
    let mut state = decode_session_monitor_cost(&raw)?;
    if finalize_session_cost(&mut state) {
        tx.exec(
            &format!("{UPSERT_RUNTIME_COST}{ON_RUNTIME_COST_CONFLICT}"),
            params![id, golang::json(&state)?, id],
        )?;
    }
    Ok(())
}

fn conversation_released_by(tx: &Connection, id: &str) -> Result<String> {
    let released: Option<String> = tx
        .one(
            "SELECT closed.resume_session_id FROM sessions AS closed
		WHERE closed.id = ? AND TRIM(closed.resume_session_id) != ''
		AND NOT EXISTS (SELECT 1 FROM sessions AS other WHERE other.resume_session_id = closed.resume_session_id AND other.host = closed.host AND other.agent = closed.agent AND other.closed_at = '' AND other.id != closed.id)",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(released.unwrap_or_default().trim().to_string())
}

impl Files<'_> {
    fn ledger_entry(&self, row: &Row) -> Result<SessionLedgerEntry> {
        let labels = SessionLabels {
            user_label: row.get(3)?,
            harness_title: row.get(4)?,
        };
        let (id, agent, directory): (String, String, String) =
            (row.get(2)?, row.get(5)?, row.get(7)?);
        let member_key = row.filled(0)?;
        let closed_at = row.filled(18)?;
        let closed_by = or_nobody(row.filled(19)?.as_deref(), Actor::parse)?;
        let snoozed_until = golang::parse_rfc3339(&row.get::<String>(21)?)
            .filter(|until| *until > self.store.clock.wall() && closed_at.is_none());
        Ok(SessionLedgerEntry {
            label: labels.shown(&id, &directory, &agent),
            id: SessionID::new(id),
            agent,
            directory: directory.into(),
            member_name: match member_key {
                Some(_) => Some(row.get(1)?),
                None => None,
            },
            member_key,
            kind: attn_protocol::SessionKind::from_wire(row.get::<String>(6)?),
            profile_id: row.scalar(8)?,
            priority: (row.get::<i64>(9)? != 0).then_some(true),
            profile_name: row.get(10)?,
            profile_deleted: row.filled(11)?.map(|_| true),
            branch: row.filled(12)?,
            is_worktree: (row.get::<i64>(13)? == 1).then_some(true),
            main_repo: row.filled(14)?,
            repository: row.filled(15)?,
            state: attn_protocol::SessionState::from_wire(row.get::<String>(16)?),
            last_seen: row.get(17)?,
            closed_by: closed_at.is_some().then(|| closed_by_wire(closed_by)),
            close_reason: row.filled(20)?.filter(|_| closed_at.is_some()),
            closed_at,
            turn_snoozed_until: snoozed_until.map(golang::rfc3339_nano),
            host: Some(self.wire_host(row.get(22)?)).filter(|host| !host.is_empty()),
            conversation_pinned_at: row.filled(23)?,
            ..SessionLedgerEntry::default()
        })
    }

    /// The newest entries that are selected, and how many there are in all.
    fn ledger_entries(
        &self,
        conn: &Connection,
        columns: &str,
        selection: &Selection,
        limit: i64,
    ) -> Result<(Vec<SessionLedgerEntry>, i64)> {
        let sql = selection.sql();
        let matching: i64 = conn
            .value(
                &format!("SELECT COUNT(*) {sql}"),
                params_from_iter(&selection.args),
            )
            .doing(|| "count ledger rows")?;
        if matching == 0 {
            return Ok((Vec::new(), 0));
        }
        let limit = Value::from(limit);
        let entries = conn
            .all(
                &format!("{columns} {sql} ORDER BY {LEDGER_AT} DESC, id DESC LIMIT ?"),
                params_from_iter(selection.args.iter().chain([&limit])),
                |row| Ok(self.ledger_entry(row)),
            )
            .doing(|| "read ledger rows")?;
        let entries: Result<Vec<_>> = entries.into_iter().collect();
        Ok((entries.doing(|| "read ledger row")?, matching))
    }

    /// The moment of the entry that a page starts after.
    fn ledger_cursor(&self, cursor: &str, profile_id: &str) -> Result<String> {
        let mut entry = Selection::default();
        entry.and_equal("id", cursor);
        entry.and_equal("profile_id", profile_id);
        let query = format!("SELECT {LEDGER_AT} {}", entry.sql());
        for conn in self.all() {
            let at = conn
                .value(&query, params_from_iter(&entry.args))
                .optional()
                .doing(|| format!("read ledger cursor {cursor}"))?;
            if let Some(at) = at {
                return Ok(at);
            }
        }
        let unknown = format!(
            "no session {} in the ledger to page from",
            golang::quote(cursor)
        );
        Err(StoreError::of(Kind::UnknownLedgerCursor, unknown))
    }

    fn ledger_page(&self, query: &SessionLedgerQuery, limit: i64) -> Result<SessionLedgerPage> {
        let (mut own, mut copied) = (query.selection(false), query.selection(true));
        let cursor = query.before.trim();
        if !cursor.is_empty() {
            let at = self.ledger_cursor(cursor, query.profile_id.as_str())?;
            for selection in [&mut own, &mut copied] {
                selection.and(
                    format!("({LEDGER_AT} < ? OR ({LEDGER_AT} = ? AND id < ?))"),
                    [at.clone(), at.clone(), cursor.to_string()],
                );
            }
        }
        let (mut entries, mut matching) = self.ledger_entries(self.home(), LEDGER, &own, limit)?;
        if let Some(mirror) = self.mirror() {
            let (copies, copies_matching) =
                self.ledger_entries(mirror, COPIED_LEDGER, &copied, limit)?;
            matching += copies_matching;
            let own: HashSet<SessionID> = entries.iter().map(|entry| entry.id.clone()).collect();
            entries.extend(copies.into_iter().filter(|copy| !own.contains(&copy.id)));
            entries.sort_by(|a, b| (instant(b), &b.id).cmp(&(instant(a), &a.id)));
            entries.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
        }
        let omitted = matching - i64::try_from(entries.len()).unwrap_or(i64::MAX);
        let last = entries.last().filter(|_| omitted > 0);
        Ok(SessionLedgerPage {
            next_before: last
                .map(|last| last.id.as_str().to_owned())
                .unwrap_or_default(),
            omitted,
            facets: match query.facets {
                true => Some(self.ledger_facets(query)?),
                false => None,
            },
            entries,
        })
    }

    fn ledger_facets(&self, query: &SessionLedgerQuery) -> Result<SessionLedgerFacets> {
        let window = query.window(false);
        let mut repositories = count_by(self.home(), "repository", &window)?;
        let mut profiles = count_profiles(self.home(), &window)?;
        if let Some(mirror) = self.mirror() {
            let window = query.window(true);
            for (repository, count) in count_by(mirror, "repository", &window)? {
                *repositories.entry(repository).or_default() += count;
            }
            for (profile_id, count) in count_by(mirror, "profile_id", &window)? {
                match profiles
                    .iter_mut()
                    .find(|own| own.profile_id.as_str() == profile_id)
                {
                    Some(own) => own.count += count,
                    None => profiles.push(SessionLedgerProfileFacet {
                        profile_id: ProfileID::new(profile_id),
                        count,
                        ..SessionLedgerProfileFacet::default()
                    }),
                }
            }
            profiles.sort_by(|a, b| (&a.name, &a.profile_id).cmp(&(&b.name, &b.profile_id)));
        }
        let facet = |(value, count)| SessionLedgerFacet { value, count };
        Ok(SessionLedgerFacets {
            repositories: repositories.into_iter().map(facet).collect(),
            profiles,
        })
    }

    /// Closes the session in a transaction. None when it is not open. The answer are the asks that went with it, and
    /// whether a desktop became empty.
    pub(crate) fn close_session_in(
        &self,
        tx: &Connection,
        id: &str,
        closed: &SessionClose,
        at: &str,
        closed_ask_fact: &str,
    ) -> Result<Option<(Vec<String>, bool)>> {
        let closing = || format!("close session {id}");
        let part = |part: &'static str| move || format!("close session {id} {part}");
        let changed = tx
            .exec(
                "UPDATE sessions SET closed_at = ?, closed_by = ?, close_reason = ?, memory_limit = '',
		user_label = CASE WHEN agent = 'shell' AND user_label = '' THEN ? ELSE user_label END
		WHERE id = ? AND closed_at = ''",
                params![
                    at,
                    closed.by.as_ref().unwrap_or(&Actor::USER),
                    closed.reason.trim(),
                    closed.fallback_label,
                    id
                ],
            )
            .doing(closing)?;
        if changed != 1 {
            return Ok(None);
        }
        self.save_unsaved_session_cost(tx, id).doing(closing)?;
        finalize_session_cost_in(tx, id).doing(closing)?;
        let clock = &self.store.clock;
        let unplaced_at = golang::sortable(clock.wall());
        self.unplace_closing_session(tx, &unplaced_at, id)
            .doing(closing)?;
        settle_owed_turns(tx, &unplaced_at, "?1", &[&id]).doing(part("turn"))?;
        for (what, query) in [
            (
                "runtime live",
                "UPDATE session_runtime SET live = 0 WHERE session_id = ?",
            ),
            (
                "terminal bindings",
                "DELETE FROM terminal_bindings WHERE session_id = ?",
            ),
            (
                "phone push bells",
                "DELETE FROM phone_push_bells WHERE session_id = ?",
            ),
            (
                "approval rules",
                "DELETE FROM approval_rules WHERE scope = 'session' AND made_in = ?",
            ),
        ] {
            tx.exec(query, [id]).doing(part(what))?;
        }
        let asks = close_session_asks(tx, id, closed.by_user()).doing(part("asks"))?;
        bus::append_facts_for_ids(tx, closed_ask_fact, &asks, clock.wall())
            .doing(part("ask facts"))?;
        remove_session_bot(tx, id, &closed.bot_removed, clock.wall()).doing(part("bot"))?;
        if closed.keeps_log {
            tx.exec(
                "INSERT OR REPLACE INTO kept_chat_logs (session_id, bot_id) VALUES (?, ?)",
                [id, &closed.keeps_log_for],
            )
            .doing(part("kept log"))?;
        }
        let emptied = stamp_empty_desktops(tx, &unplaced_at).doing(closing)?;
        Ok(Some((asks, emptied)))
    }

    /// A session closes also when its tile cannot be removed.
    fn unplace_closing_session(
        &self,
        tx: &Connection,
        now: &str,
        id: &str,
    ) -> rusqlite::Result<()> {
        tx.exec("SAVEPOINT unplace_closing_session", [])?;
        if let Err(err) = remove_session_placement(tx, now, id) {
            self.store.log(format!(
                "close session {id}: its pane stays on the desktop because removing it failed: {err}"
            ));
            return tx.exec("ROLLBACK TO unplace_closing_session", []).map(drop);
        }
        tx.exec("RELEASE unplace_closing_session", []).map(drop)
    }
}

impl Store {
    /// None when the session is not open.
    pub async fn close_session(
        &self,
        id: &str,
        closed: SessionClose,
        now: SystemTime,
        closed_ask_fact: &str,
    ) -> Result<Option<SessionClosure>> {
        let (id, fact) = (id.to_string(), closed_ask_fact.to_string());
        let close = move |files: &mut Files| {
            let closing = || format!("close session {id}");
            let tx = files.begin().doing(closing)?;
            let at = golang::rfc3339_nano(now);
            let Some((asks, emptied)) = files.close_session_in(&tx, &id, &closed, &at, &fact)?
            else {
                return Ok(None);
            };
            let released_conversation = conversation_released_by(&tx, &id).doing(closing)?;
            tx.commit().doing(closing)?;
            files.announce_terminal_bindings();
            if emptied {
                files.store.profiles.announce_empty_desktop(now);
            }
            files.forget_session_cost(&id);
            Ok(Some(SessionClosure {
                asks,
                released_conversation,
                keeps_log: closed.keeps_log,
            }))
        };
        self.0.locked(close).await
    }

    /// Does nothing for a session that is not closed.
    pub async fn reopen_session(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        let reopen = move |files: &mut Files| {
            let reopening = || format!("reopen session {id}");
            let tx = files.begin().doing(reopening)?;
            let profile_id: Option<String> = tx
                .value(
                    "SELECT profile_id FROM sessions WHERE id = ? AND closed_at <> ''",
                    [&id],
                )
                .optional()
                .doing(reopening)?;
            let Some(profile_id) = profile_id else {
                return Ok(());
            };
            if !profile_id.is_empty() {
                load_live_profile(&tx, &profile_id).doing(reopening)?;
            }
            tx.exec(
                "UPDATE sessions SET closed_at = '', closed_by = '', close_reason = '' WHERE id = ?",
                [&id],
            )
            .doing(reopening)?;
            tx.exec(
                "UPDATE session_runtime SET live = 0 WHERE session_id = ?",
                [&id],
            )
            .doing(|| format!("reopen session {id} runtime live"))?;
            tx.commit().doing(reopening)
        };
        self.0.locked(reopen).await
    }

    /// The closed chats whose kept log nobody can use any more: their bot is gone, or they closed before that time.
    pub async fn spent_chat_logs(&self, before: SystemTime) -> Result<Vec<SessionID>> {
        let before = golang::rfc3339_nano(before);
        let read = move |files: &Files| {
            files
                .home()
                .scalar_column(
                    "SELECT k.session_id FROM kept_chat_logs k JOIN sessions s ON s.id = k.session_id
		WHERE s.closed_at <> '' AND (s.closed_at < ?
			OR k.bot_id <> '' AND NOT EXISTS (SELECT 1 FROM bots b WHERE b.id = k.bot_id))",
                    [&before],
                )
                .doing(|| "read the kept chat logs")
        };
        self.0.read(read).await
    }

    pub async fn chat_log_is_kept(&self, id: &str) -> Result<bool> {
        let id = id.to_string();
        let read = move |files: &Files| {
            let sql = "SELECT session_id FROM kept_chat_logs WHERE session_id = ?";
            let kept: Vec<String> = files
                .home()
                .column(sql, [&id])
                .doing(|| format!("read whether the log of chat {id} is kept"))?;
            Ok(!kept.is_empty())
        };
        self.0.read(read).await
    }

    pub async fn forget_kept_chat_log(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        let forget = move |files: &mut Files| {
            files
                .home()
                .exec("DELETE FROM kept_chat_logs WHERE session_id = ?", [&id])
                .doing(|| format!("forget the kept log of chat {id}"))?;
            Ok(())
        };
        self.0.locked(forget).await
    }

    /// False for a session that nobody knows.
    pub async fn session_closed(&self, id: &str) -> bool {
        let id = id.to_string();
        let read = move |files: &Files| Ok(session_closed_in(files.of_session(&id).0, &id));
        self.0.read(read).await.unwrap_or_default()
    }

    /// The session, open or closed, unless it is a command's terminal.
    pub(crate) async fn session_ledger_entry(&self, id: &str) -> Option<SessionLedgerEntry> {
        let id = id.to_string();
        let read = move |files: &Files| {
            let (conn, copied) = files.of_session(&id);
            let columns = if copied { COPIED_LEDGER } else { LEDGER };
            let query = format!("{columns} {FROM_SESSIONS} WHERE {VISIBLE} AND id = ?");
            conn.one(&query, [&id], |row| Ok(files.ledger_entry(row)))?
        };
        self.0.read(read).await.ok()
    }

    /// Up to `limit` closed sessions of this home that a reference means, which is the start of an id or its short form.
    pub(crate) async fn closed_sessions_named(
        &self,
        reference: &str,
        profile_id: &str,
        limit: usize,
    ) -> Result<Vec<SessionLedgerEntry>> {
        let (reference, profile_id) = (reference.to_string(), profile_id.to_string());
        let read = move |files: &Files| {
            let matching = || format!("read closed sessions matching {reference}");
            let query = format!(
                "{LEDGER} {FROM_SESSIONS} WHERE {VISIBLE} AND closed_at <> '' AND id >= ?1 AND id < ?1 || char(0x10FFFF) AND (?2 = '' OR profile_id = ?2)"
            );
            let mut closed = files.home().prepare_cached(&query).doing(matching)?;
            let mut rows = closed
                .query([&sessionref::id_prefix(&reference), &profile_id])
                .doing(matching)?;
            let mut named = Vec::new();
            while named.len() < limit
                && let Some(row) = rows.next().doing(matching)?
            {
                let entry = files.ledger_entry(&Row::of(row)).doing(matching)?;
                if sessionref::names(&reference, entry.id.as_str()) {
                    named.push(entry);
                }
            }
            Ok(named)
        };
        self.0.read(read).await
    }

    /// One page of the sessions of this home and those copied to it, the newest first.
    pub(crate) async fn session_ledger(
        &self,
        query: SessionLedgerQuery,
    ) -> Result<SessionLedgerPage> {
        let limit = match query.limit {
            ..=0 => SESSION_LEDGER_DEFAULT_LIMIT,
            limit => limit,
        };
        if limit > SESSION_LEDGER_MAX_LIMIT {
            let max = SESSION_LEDGER_MAX_LIMIT;
            return Err(StoreError::of(
                Kind::LedgerLimitTooLarge,
                format!(
                    "asked for {limit} rows but one page holds at most {max}; ask for {max} or fewer and paginate with the last row's id"
                ),
            ));
        }
        self.0
            .read(move |files| files.ledger_page(&query, limit))
            .await
    }

    pub async fn session_directory_uses(&self) -> Result<Vec<SessionDirectoryUse>> {
        let read = |files: &Files| {
            if faultpoint::on(faultpoint::SESSION_DIRECTORY_READS) {
                return Err(StoreError::new("session directory read refused"));
            }
            let mut uses = directory_uses(files.home())?;
            let Some(mirror) = files.mirror() else {
                return Ok(uses);
            };
            let key = |of: &SessionDirectoryUse| {
                (of.directory.clone(), of.host.clone(), of.profile.clone())
            };
            let own: HashMap<_, _> = uses.iter().map(key).zip(0..).collect();
            for copy in directory_uses(mirror)? {
                match own.get(&key(&copy)) {
                    Some(at) => uses[*at].last_at = uses[*at].last_at.max(copy.last_at),
                    None => uses.push(copy),
                }
            }
            Ok(uses)
        };
        self.0.read(read).await
    }
}
