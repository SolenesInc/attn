use std::time::SystemTime;

use attn_machine::analytics::Record;
use attn_protocol::{AnalyticsBuild, SessionID, VentContext, VentKind};
use attn_rt::bus::Event;
use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, ToSql, params, params_from_iter};

use crate::analytics::append_stream_record;
use crate::bus::{append, append_facts_for_ids};
use crate::error::{Doing, Kind, Result, StoreError};
use crate::sql::{Row, Sql};
use crate::store::Store;
use crate::timestamps::parse_store_time;

#[derive(Debug, Clone, Default)]
pub struct Vent {
    pub id: String,
    pub profile_id: String,
    pub session_id: SessionID,
    pub kind: VentKind,
    pub turn: String,
    pub text: String,
    pub context: VentContext,
    pub created_at: Option<SystemTime>,
    pub withdrawn_at: Option<SystemTime>,
    pub dismissed_at: Option<SystemTime>,
    pub planted_seed_id: String,
    pub queued: bool,
    pub sent_at: Option<SystemTime>,
}

/// Why a vent was not added.
#[derive(Debug)]
pub enum AddVentError {
    /// The turn already has the vent with this id.
    TurnTaken(String),
    Store(StoreError),
}

impl std::fmt::Display for AddVentError {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AddVentError::TurnTaken(id) => write!(to, "this turn already has vent {id}"),
            AddVentError::Store(err) => err.fmt(to),
        }
    }
}

impl std::error::Error for AddVentError {}

impl From<StoreError> for AddVentError {
    fn from(err: StoreError) -> AddVentError {
        AddVentError::Store(err)
    }
}

pub(crate) const VENT_COLUMNS: &str = "id, profile_id, session_id, kind, turn, text, context, created_at, withdrawn_at, dismissed_at, planted_seed_id, sent_at, EXISTS (SELECT 1 FROM analytics_outbox WHERE stream = 'vent' AND seq = vents.outbox_seq AND sent_at IS NULL)";
const VENT_STREAM: &str = "vent";
const DELETE_UNSENT_RECORD: &str = "DELETE FROM analytics_outbox WHERE stream = ? AND sent_at IS NULL AND seq = (SELECT outbox_seq FROM vents WHERE id = ?)";

fn not_found() -> StoreError {
    StoreError::of(Kind::VentNotFound, "no such vent")
}

fn already_sent() -> StoreError {
    StoreError::of(Kind::VentSent, "the vent was already sent")
}

fn vent_row(row: &Row) -> rusqlite::Result<(Vent, String)> {
    let time = |column| -> rusqlite::Result<Option<SystemTime>> {
        let text: Option<String> = row.get(column)?;
        Ok(parse_store_time(&text.unwrap_or_default()))
    };
    let vent = Vent {
        id: row.get(0)?,
        profile_id: row.get(1)?,
        session_id: row.scalar(2)?,
        kind: VentKind::from_wire(row.get::<String>(3)?),
        turn: row.get(4)?,
        text: row.get(5)?,
        context: VentContext::default(),
        created_at: parse_store_time(&row.get::<String>(7)?),
        withdrawn_at: time(8)?,
        dismissed_at: time(9)?,
        planted_seed_id: row.get::<Option<String>>(10)?.unwrap_or_default(),
        sent_at: time(11)?,
        queued: row.get(12)?,
    };
    Ok((vent, row.get(6)?))
}

fn read_context((mut vent, context): (Vent, String)) -> Result<Vent> {
    let read = serde_json::from_str::<Option<VentContext>>(&context)
        .doing(|| format!("vent {} context", vent.id))?;
    vent.context = read.unwrap_or_default();
    Ok(vent)
}

pub(crate) fn vents_of(conn: &Connection, query: &str, args: &[&dyn ToSql]) -> Result<Vec<Vent>> {
    let rows = conn.all(query, params_from_iter(args), vent_row)?;
    rows.into_iter().map(read_context).collect()
}

impl Store {
    pub async fn add_vent(
        &self,
        vent: Vent,
        facts: Vec<Event>,
    ) -> std::result::Result<(), AddVentError> {
        let context = golang::json(&vent.context).map_err(StoreError::from)?;
        let taken = self
            .0
            .locked(move |files| {
                let tx = files.begin()?;
                let created = vent.created_at.unwrap_or_else(golang::zero_time);
                let taken: String = tx.value(
                    "INSERT INTO vents (id, profile_id, session_id, kind, turn, text, context, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (session_id, turn) WHERE withdrawn_at IS NULL DO UPDATE SET id = id RETURNING id",
                    params![vent.id, vent.profile_id, vent.session_id.as_str(), vent.kind.as_str(), vent.turn, vent.text, context, golang::sortable(created)],
                )?;
                if taken != vent.id {
                    return Ok(Some(taken));
                }
                let now = vent.created_at.unwrap_or_else(|| files.store.clock.wall());
                append(&tx, &facts, now)?;
                tx.commit()?;
                Ok(None)
            })
            .await?;
        taken.map_or(Ok(()), |id| Err(AddVentError::TurnTaken(id)))
    }

    pub async fn withdraw_vent(
        &self,
        session: &SessionID,
        id: &str,
        at: SystemTime,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let (session, id) = (session.to_string(), id.to_string());
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let withdrawn = tx.exec(
                    "UPDATE vents SET withdrawn_at = ? WHERE id = ? AND session_id = ? AND withdrawn_at IS NULL",
                    params![golang::sortable(at), id, session],
                )?;
                if withdrawn == 0 {
                    return Ok(false);
                }
                tx.exec(DELETE_UNSENT_RECORD, params![VENT_STREAM, id])?;
                append(&tx, &facts, at)?;
                tx.commit()?;
                Ok(true)
            })
            .await
    }

    pub(crate) async fn set_vent_dismissed(
        &self,
        id: &str,
        dismissed: bool,
        at: SystemTime,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let id = id.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let changed = if dismissed {
                    tx.exec(
                        "UPDATE vents SET dismissed_at = ? WHERE id = ? AND dismissed_at IS NULL",
                        params![golang::sortable(at), id],
                    )?
                } else {
                    tx.exec(
                        "UPDATE vents SET dismissed_at = NULL WHERE id = ? AND dismissed_at IS NOT NULL",
                        [id],
                    )?
                };
                if changed > 0 {
                    append(&tx, &facts, at)?;
                }
                tx.commit()?;
                Ok(changed > 0)
            })
            .await
    }

    pub(crate) async fn set_vent_kind(
        &self,
        id: &str,
        kind: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let (id, kind) = (id.to_string(), kind.to_string());
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let sent: Option<String> = tx
                    .value("SELECT sent_at FROM vents WHERE id = ?", [&id])
                    .optional()?
                    .ok_or_else(not_found)?;
                if sent.is_some() && kind != VentKind::Attn.as_str() {
                    return Err(already_sent());
                }
                if kind != VentKind::Attn.as_str() {
                    tx.exec(DELETE_UNSENT_RECORD, params![VENT_STREAM, id])?;
                    tx.exec("UPDATE vents SET outbox_seq = NULL WHERE id = ?", [&id])?;
                }
                let changed = tx.exec(
                    "UPDATE vents SET kind = ? WHERE id = ? AND kind <> ?",
                    params![kind, id, kind],
                )?;
                if changed > 0 {
                    append(&tx, &facts, files.store.clock.wall())?;
                }
                tx.commit()?;
                Ok(changed > 0)
            })
            .await
    }

    pub(crate) async fn set_vent_planted(
        &self,
        id: &str,
        seed: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let query = "UPDATE vents SET planted_seed_id = ? WHERE id = ? AND planted_seed_id IS NULL AND withdrawn_at IS NULL";
        self.change_vent(query, [seed, id], facts).await
    }

    pub(crate) async fn clear_vent_planted(
        &self,
        id: &str,
        seed: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let query = "UPDATE vents SET planted_seed_id = NULL WHERE id = ? AND planted_seed_id = ?";
        self.change_vent(query, [id, seed], facts).await
    }

    async fn change_vent(
        &self,
        query: &'static str,
        args: [&str; 2],
        facts: Vec<Event>,
    ) -> Result<bool> {
        let args = args.map(str::to_string);
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let changed = tx.exec(query, params_from_iter(args))?;
                if changed > 0 {
                    append(&tx, &facts, files.store.clock.wall())?;
                }
                tx.commit()?;
                Ok(changed > 0)
            })
            .await
    }

    pub(crate) async fn vent(&self, id: &str) -> Result<Vent> {
        let id = id.to_string();
        self.0
            .read(move |files| {
                let query = format!("SELECT {VENT_COLUMNS} FROM vents WHERE id = ?");
                let row = files.home().one(&query, [id], vent_row).optional()?;
                read_context(row.ok_or_else(not_found)?)
            })
            .await
    }

    pub async fn vents(&self, profile: &str) -> Result<Vec<Vent>> {
        let profile = profile.to_string();
        self.0
            .read(move |files| {
                let query = format!(
                    "SELECT {VENT_COLUMNS} FROM vents WHERE profile_id = ? ORDER BY created_at DESC, id DESC"
                );
                vents_of(files.home(), &query, &[&profile])
            })
            .await
    }

    pub async fn prune_vents(&self, before: SystemTime, changed_fact: &str) -> Result<Vec<Vent>> {
        let cutoff = golang::sortable(before);
        let condition = "withdrawn_at < ? OR dismissed_at < ?";
        self.delete_vents(changed_fact, condition, vec![cutoff.clone(), cutoff])
            .await
    }

    pub(crate) async fn delete_dismissed_vents(
        &self,
        profile: &str,
        changed_fact: &str,
    ) -> Result<Vec<Vent>> {
        let condition = "profile_id = ? AND dismissed_at IS NOT NULL";
        self.delete_vents(changed_fact, condition, vec![profile.to_string()])
            .await
    }

    async fn delete_vents(
        &self,
        changed_fact: &str,
        condition: &'static str,
        args: Vec<String>,
    ) -> Result<Vec<Vent>> {
        let fact = changed_fact.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let query = format!("DELETE FROM vents WHERE {condition} RETURNING {VENT_COLUMNS}");
                let args: Vec<&dyn ToSql> = args.iter().map(|arg| arg as &dyn ToSql).collect();
                let vents = vents_of(&tx, &query, &args)?;
                let ids: Vec<String> = vents.iter().map(|vent| vent.id.clone()).collect();
                append_facts_for_ids(&tx, &fact, &ids, files.store.clock.wall())?;
                tx.commit()?;
                Ok(vents)
            })
            .await
    }

    /// Puts the vent's analytics record in the outbox. False when the vent is not one that waits for a record.
    pub async fn queue_vent_record(
        &self,
        id: &str,
        record: Record,
        build: AnalyticsBuild,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let id = id.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let sent: Option<Option<String>> = tx
                    .value(
                        "SELECT sent_at FROM vents WHERE id = ? AND kind = ? AND withdrawn_at IS NULL AND NOT EXISTS (
		SELECT 1 FROM analytics_outbox WHERE stream = ? AND seq = vents.outbox_seq AND sent_at IS NULL)",
                        params![id, VentKind::Attn.as_str(), VENT_STREAM],
                    )
                    .optional()?;
                match sent {
                    None => return Ok(false),
                    Some(Some(_)) => return Err(already_sent()),
                    Some(None) => {}
                }
                let seq = append_stream_record(&tx, record, &build)?;
                tx.exec("UPDATE vents SET outbox_seq = ? WHERE id = ?", params![seq, id])?;
                append(&tx, &facts, files.store.clock.wall())?;
                tx.commit()?;
                Ok(true)
            })
            .await
    }

    pub async fn unqueue_vent_record(&self, id: &str, facts: Vec<Event>) -> Result<bool> {
        let id = id.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let sent: Option<Option<String>> = tx
                    .value("SELECT sent_at FROM vents WHERE id = ?", [&id])
                    .optional()?;
                match sent {
                    None => return Ok(false),
                    Some(Some(_)) => return Err(already_sent()),
                    Some(None) => {}
                }
                let removed = tx.exec(DELETE_UNSENT_RECORD, params![VENT_STREAM, id])?;
                tx.exec("UPDATE vents SET outbox_seq = NULL WHERE id = ?", [&id])?;
                if removed > 0 {
                    append(&tx, &facts, files.store.clock.wall())?;
                }
                tx.commit()?;
                Ok(removed > 0)
            })
            .await
    }
}
