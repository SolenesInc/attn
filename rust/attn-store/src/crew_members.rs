use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use attn_foundation::crashpoint;
use attn_foundation::who::{MemberKey, Party};
use attn_garden::crew::{CHIEF_NAME, name_from_key, unused_name, validate_name};
use attn_machine::jobs::NewJob;
use attn_protocol::SessionID;
use attn_rt::bus::Event;
use attn_rt::docstore::{self, DocError, Write, Written};
use attn_rt::golang::{self, quote, text::to_lower};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::asks::close_asks_to;
use crate::bus::{append, append_facts_for_ids};
use crate::error::{Doing, Result, StoreError};
use crate::files::Files;
use crate::job_store::enqueue_in;
use crate::launch_desktops::{rename_ephemeral_launch_desktop, start_on_own_desktop};
use crate::profiles::{Arranging, load_live_profile};
use crate::sql::Sql;
use crate::store::Store;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrewIdentity {
    pub key: String,
    pub profile_id: String,
    pub name: String,
    pub retired: bool,
    pub chief: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrewRetirement {
    pub already_retired: bool,
    pub removed_watches: usize,
    pub closed_asks: Vec<String>,
}

/// The names of the facts that a retirement tells of. An empty one tells nothing.
#[derive(Debug, Clone, Default)]
pub struct CrewRetireFacts {
    pub updated: String,
    pub ask_closed: String,
}

/// A member's home at another path, with the documents that name it.
#[derive(Debug, Clone, Default)]
pub struct CrewHomeMove {
    pub documents: Vec<Write>,
    pub from: String,
    pub to: String,
}

const CREW_MEMBER_IDENTIFIED: &str = "crew-member-identified";
const HOME_SESSIONS_IN_DIRECTORY: &str =
    "host = ? AND (directory = ? OR substr(directory, 1, length(?) + 1) = ? || '/')";
const INSERT_MEMBER: &str =
    "INSERT INTO crew_members(member_key, profile_id, name) VALUES (?, ?, ?)";

fn rename_crew_member(tx: &Connection, key: &str, name: &str) -> Result<String> {
    let (profile, previous): (String, String) = tx
        .one(
            "SELECT profile_id, name FROM crew_members WHERE member_key = ?",
            [key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| StoreError::new(format!("crew member {key} has no identity record")))?;
    let holder: Option<String> = tx
        .value(
            "SELECT name FROM crew_members WHERE profile_id = ? AND name = ? COLLATE NOCASE AND member_key != ?",
            params![profile, name, key],
        )
        .optional()?;
    if let Some(holder) = holder {
        return Err(StoreError::new(format!(
            "the name {} is already taken by {holder} in this profile",
            quote(name)
        )));
    }
    tx.exec(
        "UPDATE crew_members SET name = ? WHERE member_key = ?",
        params![name, key],
    )?;
    rename_ephemeral_launch_desktop(tx, "crew", key, name)?;
    Ok(previous)
}

fn follow_sessions(tx: &Connection, home: &CrewHomeMove, machine: &str) -> Result<bool> {
    let CrewHomeMove { from, to, .. } = home;
    let query = format!(
        "UPDATE sessions SET directory = ? || substr(directory, length(?) + 1) WHERE {HOME_SESSIONS_IN_DIRECTORY}"
    );
    let moved = tx
        .exec(&query, params![to, from, machine, from, from, from])
        .doing(|| format!("move saved session directories from {from} to {to}"))?;
    Ok(moved != 0)
}

pub(crate) fn record_member_session(tx: &Connection, key: &str, id: &str) -> Result<()> {
    let stored: String = tx
        .value("SELECT member_key FROM sessions WHERE id = ?", [id])
        .doing(|| format!("record session {id} for crew member {key}"))?;
    if !stored.is_empty() && stored != key {
        return Err(StoreError::new(format!(
            "session {id} already belongs to crew member {stored}"
        )));
    }
    tx.exec(
        "UPDATE sessions SET member_key = ? WHERE id = ?",
        params![key, id],
    )?;
    tx.exec(
        "UPDATE crew_members SET latest_session = ? WHERE member_key = ?",
        params![id, key],
    )?;
    Ok(())
}

/// The home's documents, sessions and events of a move, in one transaction of its own.
fn move_home(
    files: &Files,
    home: &CrewHomeMove,
    extra: &[Event],
    now: SystemTime,
) -> docstore::Result<Vec<Written>> {
    let first = &home.documents[0];
    let tx = files.begin().map_err(|err| {
        DocError::Other(format!(
            "store: writing {}/{}/{}: {err}",
            first.namespace, first.collection, first.id
        ))
    })?;
    let writing = files.store.documents.writing();
    let written = writing.commit(&tx, &home.documents, now)?;
    let followed = follow_sessions(&tx, home, &files.store.machine_id).map_err(doc_error)?;
    if !followed && !written.iter().any(|written| written.changed) {
        return Ok(written);
    }
    for event in extra {
        let event = Event {
            created_at: None,
            ..event.clone()
        };
        append(&tx, std::slice::from_ref(&event), now).map_err(|err| {
            DocError::Other(format!(
                "store: appending semantic event {} for {}: {err}",
                event.name, event.subject
            ))
        })?;
    }
    tx.commit().map_err(|err| {
        DocError::Other(format!(
            "store: committing {} document writes: {err}",
            home.documents.len()
        ))
    })?;
    Ok(written)
}

fn doc_error(err: StoreError) -> DocError {
    DocError::Other(err.to_string())
}

impl Store {
    async fn crew_write<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Transaction, &str) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.0.profiles_tx(move |at| work(at.tx, at.now)).await
    }

    pub async fn crew_identities(&self) -> Result<HashMap<String, CrewIdentity>> {
        self.0
            .read(move |files| {
                let query = "SELECT m.member_key, m.profile_id, m.name, m.retired_at != '', COALESCE(p.chief_member = m.member_key, 0)
		FROM crew_members m LEFT JOIN profiles p ON p.id = m.profile_id";
                let members = files.home().all(query, [], |row| {
                    Ok(CrewIdentity {
                        key: row.get(0)?,
                        profile_id: row.get(1)?,
                        name: row.get(2)?,
                        retired: row.get(3)?,
                        chief: row.get(4)?,
                    })
                })?;
                Ok(members
                    .into_iter()
                    .map(|member| (member.key.clone(), member))
                    .collect())
            })
            .await
    }

    /// Empty when no member has the key.
    pub async fn crew_profile(&self, key: &str) -> Result<String> {
        let key = key.to_string();
        self.0
            .read(move |files| {
                let query = "SELECT profile_id FROM crew_members WHERE member_key = ?";
                let profile = files.home().value(query, [key]).optional()?;
                Ok(profile.unwrap_or_default())
            })
            .await
    }

    pub async fn ensure_crew_member(&self, key: &str, profile: &str) -> Result<CrewIdentity> {
        let (key, profile) = (key.to_string(), profile.to_string());
        self.crew_write(move |tx, _| {
            let mut identity = CrewIdentity {
                key: key.clone(),
                ..CrewIdentity::default()
            };
            let known: Option<(String, String)> = tx
                .one(
                    "SELECT profile_id, name FROM crew_members WHERE member_key = ?",
                    [&key],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            if let Some(known) = known {
                (identity.profile_id, identity.name) = known;
                return Ok(identity);
            }
            load_live_profile(tx, &profile)?;
            let names: HashSet<String> = tx
                .column(
                    "SELECT lower(name) FROM crew_members WHERE profile_id = ?",
                    [&profile],
                )?
                .into_iter()
                .collect();
            identity.name =
                unused_name(&name_from_key(&key), |name| names.contains(&to_lower(name)));
            tx.exec(INSERT_MEMBER, params![key, profile, identity.name])?;
            identity.profile_id = profile;
            start_on_own_desktop(tx, "crew", &key)?;
            Ok(identity)
        })
        .await
    }

    /// Saves the member's identity and its record together, so that neither is there without the other.
    pub(crate) async fn create_crew_member(
        &self,
        identity: CrewIdentity,
        record: Vec<Write>,
        now: SystemTime,
        facts: Vec<Event>,
    ) -> Result<()> {
        validate_name(&identity.name)?;
        self.0
            .profiles_tx(move |at| {
                let tx = at.tx;
                load_live_profile(tx, &identity.profile_id)?;
                tx.exec(
                    INSERT_MEMBER,
                    params![identity.key, identity.profile_id, identity.name],
                )?;
                start_on_own_desktop(tx, "crew", &identity.key)?;
                crashpoint::at_blocking(CREW_MEMBER_IDENTIFIED);
                if !record.is_empty() {
                    at.store.documents.writing().commit(tx, &record, now)?;
                }
                append(tx, &facts, now)?;
                Ok(())
            })
            .await
    }

    /// The key of each live profile's Chief, empty for a profile that has none.
    pub async fn profile_chief_members(&self) -> Result<HashMap<String, String>> {
        self.crew_write(|tx, _| {
            let query = "SELECT id, chief_member FROM profiles WHERE deleted_at = ''";
            let chiefs = tx.all(query, [], |row| Ok((row.get(0)?, row.get(1)?)))?;
            Ok(chiefs.into_iter().collect())
        })
        .await
    }

    pub async fn create_chief_member(&self, profile: &str, key: &str) -> Result<()> {
        let (profile, key) = (profile.to_string(), key.to_string());
        self.crew_write(move |tx, _| {
            load_live_profile(tx, &profile)?;
            let changed = tx.exec(
                "UPDATE profiles SET chief_member = ? WHERE id = ? AND chief_member = ''",
                params![key, profile],
            )?;
            if changed == 0 {
                return Err(StoreError::new(format!(
                    "profile {profile} already has a Chief"
                )));
            }
            tx.exec(INSERT_MEMBER, params![key, profile, CHIEF_NAME])?;
            start_on_own_desktop(tx, "crew", &key)
        })
        .await
    }

    pub async fn start_chief_on_own_desktop(&self, key: &str) -> Result<()> {
        let key = key.to_string();
        self.crew_write(move |tx, _| start_on_own_desktop(tx, "crew", &key))
            .await
    }

    pub async fn retire_crew_member(
        &self,
        key: &MemberKey,
        at: SystemTime,
        facts: Option<CrewRetireFacts>,
        following: Option<NewJob>,
    ) -> Result<CrewRetirement> {
        let due = self.0.clock.now();
        let key = key.clone();
        self.crew_write(move |tx, _| {
            let changed = tx.exec(
                "UPDATE crew_members SET retired_at = ? WHERE member_key = ? AND retired_at = ''",
                params![golang::rfc3339_nano(at), key.as_str()],
            )?;
            let member = Party::member(key.clone());
            let removed_watches = tx.exec(
                "DELETE FROM garden_seed_watches WHERE watcher = ?",
                params![member],
            )?;
            let closed_asks = close_asks_to(tx, &member.address().to_string())?;
            if let Some(facts) = facts {
                if !facts.updated.is_empty() {
                    append(tx, &[Event::new(&facts.updated, key.as_str())], at)?;
                }
                append_facts_for_ids(tx, &facts.ask_closed, &closed_asks, at)?;
            }
            if let Some(job) = following {
                enqueue_in(tx, job, due)?;
            }
            Ok(CrewRetirement {
                already_retired: changed == 0,
                removed_watches,
                closed_asks,
            })
        })
        .await
    }

    pub async fn restore_crew_member(&self, key: &str, facts: Vec<Event>) -> Result<bool> {
        let (key, clock) = (key.to_string(), self.0.clock.clone());
        self.crew_write(move |tx, _| {
            let restored = tx.exec(
                "UPDATE crew_members SET retired_at = '' WHERE member_key = ? AND retired_at != ''",
                [&key],
            )? != 0;
            if restored {
                append(tx, &facts, clock.wall())?;
            }
            Ok(restored)
        })
        .await
    }

    /// The name that the member had.
    pub async fn rename_crew_member(
        &self,
        key: &str,
        name: &str,
        facts: Vec<Event>,
    ) -> Result<String> {
        let (key, name) = (key.to_string(), name.to_string());
        let clock = self.0.clock.clone();
        self.crew_write(move |tx, _| {
            let previous = rename_crew_member(tx, &key, &name)?;
            append(tx, &facts, clock.wall())?;
            Ok(previous)
        })
        .await
    }

    pub async fn home_sessions_in_directory(&self, directory: &str) -> Result<Vec<SessionID>> {
        let directory = directory.to_string();
        self.0
            .read(move |files| {
                let query = format!("SELECT id FROM sessions WHERE {HOME_SESSIONS_IN_DIRECTORY}");
                let machine = &files.store.machine_id;
                let args = params![machine, directory, directory, directory];
                Ok(files.home().scalar_column(&query, args)?)
            })
            .await
    }

    pub async fn move_crew_home(
        &self,
        home: CrewHomeMove,
        now: SystemTime,
        extra: Vec<Event>,
    ) -> docstore::Result<Vec<Written>> {
        if home.documents.is_empty() {
            return Ok(Vec::new());
        }
        self.0
            .locked(move |files| Ok(move_home(files, &home, &extra, now)))
            .await
            .map_err(doc_error)?
    }

    /// The name that the member had, and what was written.
    pub async fn rename_crew_member_moving_home(
        &self,
        key: &str,
        name: &str,
        home: CrewHomeMove,
        now: SystemTime,
        extra: Vec<Event>,
    ) -> docstore::Result<(String, Vec<Written>)> {
        let (key, name) = (key.to_string(), name.to_string());
        self.0
            .locked(move |files| {
                let machine = files.store.machine_id.clone();
                let files_writing = files.store.documents.writing();
                let work = |at: &Arranging| {
                    let tx = at.tx;
                    let previous = rename_crew_member(tx, &key, &name).map_err(doc_error)?;
                    let written = match home.documents.as_slice() {
                        [] => Vec::new(),
                        documents => files_writing.commit(tx, documents, now)?,
                    };
                    follow_sessions(tx, &home, &machine).map_err(doc_error)?;
                    append(tx, &extra, now).map_err(doc_error)?;
                    Ok((previous, written))
                };
                files.arrange(|_| None, work)
            })
            .await
            .map_err(doc_error)?
    }

    pub async fn member_latest_session(&self, key: &str) -> Result<SessionID> {
        let key = key.to_string();
        self.0
            .unlocked_read(move |home| {
                let query = "SELECT latest_session FROM crew_members WHERE member_key = ?";
                let session = home.scalar_value(query, [key]).optional()?;
                Ok(session.unwrap_or_default())
            })
            .await
    }

    pub async fn record_member_session(&self, key: &str, session: &SessionID) -> Result<()> {
        let (key, session) = (key.to_string(), session.to_string());
        self.crew_write(move |tx, _| record_member_session(tx, &key, &session))
            .await
    }

    pub async fn session_member_key(&self, session: &SessionID) -> Result<String> {
        let session = session.to_string();
        self.0
            .unlocked_read(move |home| {
                let query = "SELECT member_key FROM sessions WHERE id = ?";
                let key = home.value(query, [session]).optional()?;
                Ok(key.unwrap_or_default())
            })
            .await
    }
}
