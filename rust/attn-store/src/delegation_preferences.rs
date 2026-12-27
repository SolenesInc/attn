use std::time::SystemTime;

use attn_foundation::delegationprefs;
use attn_protocol::DelegationPreferences;
use attn_rt::bus::Event;
use attn_rt::{gojson, golang};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{Doing, Kind, Result, StoreError};
use crate::sql::{Row, Sql};
use crate::store::Store;
use crate::timestamps::parse_store_time;

#[derive(Clone, Debug, Default)]
pub struct DelegationPreferencesNote {
    pub origin: String,
    pub message: String,
}

#[derive(Clone, Debug, Default)]
pub struct DelegationPreferencesRevision {
    pub config: DelegationPreferences,
    pub previous: Option<DelegationPreferences>,
    pub restores: Option<i64>,
    pub note: DelegationPreferencesNote,
    pub created_at: Option<SystemTime>,
}

#[derive(Default)]
struct PreferencesRow {
    revision: DelegationPreferencesRevision,
    parent: Option<i64>,
}

const DELEGATION_PREFERENCES_ROW_COLUMNS: &str =
    "revision, parent, restores, config, origin, message, created_at";

fn conflict() -> StoreError {
    StoreError::of(
        Kind::DelegationPreferencesConflict,
        delegationprefs::CONFLICT,
    )
}

fn decode(raw: &str, revision: i64) -> Result<DelegationPreferences> {
    let mut config = gojson::parse::<Option<DelegationPreferences>>(raw.as_bytes())
        .doing(|| format!("read delegation preferences revision {revision}"))?
        .unwrap_or_default();
    config.revision = revision;
    delegationprefs::validate(&config)
        .doing(|| format!("invalid stored delegation preferences revision {revision}"))?;
    Ok(config)
}

type Scanned = (
    i64,
    Option<i64>,
    Option<i64>,
    String,
    String,
    String,
    String,
);

fn scanned(row: &Row) -> rusqlite::Result<Scanned> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
    ))
}

fn preferences_row(scanned: Scanned) -> Result<PreferencesRow> {
    let (revision, parent, restores, raw, origin, message, created_at) = scanned;
    Ok(PreferencesRow {
        revision: DelegationPreferencesRevision {
            config: decode(&raw, revision)?,
            previous: None,
            restores,
            note: DelegationPreferencesNote { origin, message },
            created_at: parse_store_time(&created_at),
        },
        parent,
    })
}

fn read_live(conn: &Connection) -> Result<PreferencesRow> {
    let query = format!(
        "SELECT {DELEGATION_PREFERENCES_ROW_COLUMNS} FROM delegation_preference_revisions ORDER BY revision DESC LIMIT 1"
    );
    match conn.one(&query, [], scanned).optional()? {
        Some(found) => preferences_row(found),
        None => Ok(PreferencesRow::default()),
    }
}

pub(crate) fn read_delegation_preferences(conn: &Connection) -> Result<DelegationPreferences> {
    Ok(read_live(conn)?.revision.config)
}

fn read_revision(conn: &Connection, revision: i64) -> Result<Option<PreferencesRow>> {
    if revision == 0 {
        return Ok(Some(PreferencesRow::default()));
    }
    let query = format!(
        "SELECT {DELEGATION_PREFERENCES_ROW_COLUMNS} FROM delegation_preference_revisions WHERE revision = ?"
    );
    let found = conn.one(&query, [revision], scanned).optional()?;
    found.map(preferences_row).transpose()
}

/// The config of the next revision, the one it follows and the one it restores.
type Next = (DelegationPreferences, Option<i64>, Option<i64>);

fn rolled_back(conn: &Connection, live: &PreferencesRow, target: Option<i64>) -> Result<Next> {
    let current = live.revision.config.revision;
    let Some(target) = target else {
        let Some(parent) = live.parent else {
            return Err(StoreError::new(format!(
                "revision {current} is where the history starts; there is nothing to roll back to"
            )));
        };
        let Some(restored) = read_revision(conn, parent)? else {
            return Err(StoreError::new(format!(
                "revision {parent} is missing from the history"
            )));
        };
        return Ok((restored.revision.config, restored.parent, Some(parent)));
    };
    if target == current {
        return Err(StoreError::new(format!(
            "revision {current} is already live"
        )));
    }
    let Some(restored) = read_revision(conn, target)? else {
        return Err(StoreError::new(format!(
            "no revision {target}; attn delegate roles history lists them"
        )));
    };
    Ok((restored.revision.config, Some(current), Some(target)))
}

impl Store {
    pub async fn delegation_preferences(&self) -> Result<DelegationPreferences> {
        self.0
            .read(|files| read_delegation_preferences(files.home()))
            .await
    }

    pub async fn save_delegation_preferences(
        &self,
        config: DelegationPreferences,
        note: DelegationPreferencesNote,
        facts: Vec<Event>,
    ) -> Result<DelegationPreferencesRevision> {
        delegationprefs::validate(&config)?;
        let next = move |_: &Connection, live: &PreferencesRow| {
            let current = live.revision.config.revision;
            if config.revision != current {
                return Err(conflict());
            }
            Ok((config, Some(current), None))
        };
        self.append_delegation_preferences(next, note, facts).await
    }

    /// Without a target, the revision that the live one followed comes back.
    pub async fn rollback_delegation_preferences(
        &self,
        target: Option<i64>,
        note: DelegationPreferencesNote,
        facts: Vec<Event>,
    ) -> Result<DelegationPreferencesRevision> {
        let next = move |conn: &Connection, live: &PreferencesRow| rolled_back(conn, live, target);
        self.append_delegation_preferences(next, note, facts).await
    }

    async fn append_delegation_preferences(
        &self,
        next: impl FnOnce(&Connection, &PreferencesRow) -> Result<Next> + Send + 'static,
        note: DelegationPreferencesNote,
        facts: Vec<Event>,
    ) -> Result<DelegationPreferencesRevision> {
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let live = read_live(&tx)?;
                let (mut config, parent, restores) = next(&tx, &live)?;
                let previous = live.revision.config;
                config.revision = previous.revision + 1;
                let raw = golang::json(&config)?;
                let now = files.store.clock.wall();
                tx.exec(
                    &format!("INSERT INTO delegation_preference_revisions ({DELEGATION_PREFERENCES_ROW_COLUMNS}) VALUES (?, ?, ?, ?, ?, ?, ?)"),
                    params![config.revision, parent, restores, raw, note.origin, note.message, golang::sortable(now)],
                )?;
                files.append_home_facts(&facts)?;
                tx.commit()?;
                Ok(DelegationPreferencesRevision {
                    config,
                    previous: Some(previous),
                    restores,
                    note,
                    created_at: Some(now),
                })
            })
            .await
    }

    /// The newest first, at most `limit` of them.
    pub async fn delegation_preferences_history(
        &self,
        limit: i64,
    ) -> Result<Vec<DelegationPreferencesRevision>> {
        self.0
            .read(move |files| {
                let query = format!(
                    "SELECT {DELEGATION_PREFERENCES_ROW_COLUMNS} FROM delegation_preference_revisions ORDER BY revision DESC LIMIT ?"
                );
                let rows = files.home().all(&query, [limit.saturating_add(1)], scanned)?;
                let mut history = Vec::with_capacity(rows.len());
                for row in rows {
                    history.push(preferences_row(row)?.revision);
                }
                for at in 0..history.len() {
                    let revision = history[at].config.revision;
                    let previous = match history.get(at + 1) {
                        _ if revision == 1 => Some(DelegationPreferences::default()),
                        Some(older) if older.config.revision == revision - 1 => {
                            Some(older.config.clone())
                        }
                        _ => None,
                    };
                    history[at].previous = previous;
                }
                history.truncate(usize::try_from(limit).unwrap_or_default());
                Ok(history)
            })
            .await
    }
}
