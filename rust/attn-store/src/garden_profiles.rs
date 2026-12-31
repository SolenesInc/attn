use std::collections::HashMap;

use attn_garden::garden::{self, Seed};
use attn_protocol::SessionID;
use attn_rt::docstore::{self, Collection};
use attn_rt::golang::{self, quote};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::error::{Result, StoreError};
use crate::files::Files;
use crate::profiles::{load_live_profile, load_profile};
use crate::sql::Sql;
use crate::store::Store;

/// The states of a delegation whose session is not there yet.
const PENDING: [&str; 2] = ["accepted", "preparing"];

impl Store {
    /// A session that is only being prepared has the profile that its delegation asks for. One nobody knows is left out.
    pub async fn garden_session_profile_ids(
        &self,
        session_ids: Vec<SessionID>,
    ) -> Result<HashMap<SessionID, String>> {
        let read = move |files: &Files| {
            let ids = golang::json(&session_ids)?;
            let [accepted, preparing] = PENDING;
            let found: Vec<(SessionID, String)> = files.home().all(
                "SELECT id, profile_id, 0 AS delegated FROM sessions_with_runtime WHERE id IN (SELECT value FROM json_each(?1))
		UNION ALL SELECT session_id, coalesce(json_extract(request_json, '$.profile_id'), ''), 1 FROM delegation_operations
		WHERE session_id IN (SELECT value FROM json_each(?1)) AND state IN (?2, ?3)
		ORDER BY delegated",
                [&ids[..], accepted, preparing],
                |row| Ok((row.scalar(0)?, row.get(1)?)),
            )?;
            let mut profiles = HashMap::with_capacity(session_ids.len());
            for (id, profile_id) in found {
                profiles.entry(id).or_insert(profile_id);
            }
            Ok(profiles)
        };
        self.0.read(read).await
    }
}

pub(crate) fn count_open_profile_seeds(tx: &Connection, profile_id: &str) -> Result<i64> {
    let seeds = docstore::collection_in(tx, garden::NAMESPACE, garden::COLLECTION_SEEDS)?;
    let Some(seeds) = seeds else {
        return Ok(0);
    };
    let query = format!(
        "SELECT count(*) FROM {} WHERE json_extract(body, '$.profile_id') = ? AND json_extract(body, '$.status') IN ('planted', 'growing', 'parked')",
        seeds.table()
    );
    Ok(tx.value(&query, [profile_id])?)
}

pub(crate) fn count_pending_profile_delegations(tx: &Connection, profile_id: &str) -> Result<i64> {
    let [accepted, preparing] = PENDING;
    let count = tx.value(
        "SELECT count(*) FROM delegation_operations
		WHERE json_extract(request_json, '$.profile_id') = ? AND state IN (?, ?)",
        [profile_id, accepted, preparing],
    )?;
    Ok(count)
}

/// The rule of the store's documents: a seed belongs to one profile for life, and so does all that it names.
pub(crate) fn check_seed_profile_write(
    tx: &Transaction,
    into: &Collection,
    id: &str,
    body: &str,
) -> docstore::Result<()> {
    let schema = &into.schema;
    if schema.namespace != garden::NAMESPACE || schema.collection != garden::COLLECTION_SEEDS {
        return Ok(());
    }
    Ok(check_seed_profile(tx, into.table(), id, body)?)
}

fn check_seed_profile(tx: &Connection, table: &str, id: &str, body: &str) -> Result<()> {
    let seed = Seed::decode(body.as_bytes())?;
    if seed.profile_id.is_empty() {
        return Err(StoreError::new(format!(
            "seed {id} needs profile_id: every seed belongs to one profile"
        )));
    }
    let owner = load_live_profile(tx, &seed.profile_id)?;
    let previous: Option<(String, String)> = tx
        .one(
            &format!("SELECT json_extract(body, '$.profile_id'), coalesce(json_extract(body, '$.tender'), '') FROM {table} WHERE id = ?"),
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((previous, _)) = &previous
        && *previous != seed.profile_id
    {
        return Err(StoreError::new(format!(
            "seed {id} belongs to profile {previous} for life; cannot move it to profile {}",
            quote(&owner.name)
        )));
    }
    let of_the_same = |query: &str, named: &str, what: &str| -> Result<()> {
        let found: Option<String> = tx.value(query, params![named]).optional()?;
        let Some(found) = found.filter(|found| *found != seed.profile_id) else {
            return Ok(());
        };
        let other = load_profile(tx, &found)?;
        Err(StoreError::new(format!(
            "seed {id} belongs to profile {}; {what} {named} belongs to profile {}",
            quote(&owner.name),
            quote(&other.name)
        )))
    };
    if let Some(session) = seed.tender.as_ref().and_then(|tender| tender.as_session()) {
        let query = "SELECT profile_id FROM sessions WHERE id = ?";
        of_the_same(query, session, "tender")?;
    }
    if let Some(tender) = &seed.tender
        && let Some(key) = tender.as_member()
        && previous.is_none_or(|(_, previous)| previous != tender.to_string())
    {
        let query = "SELECT profile_id FROM crew_members WHERE member_key = ?";
        of_the_same(query, key.as_str(), "crew member")?;
    }
    let query = format!("SELECT json_extract(body, '$.profile_id') FROM {table} WHERE id = ?");
    for edge in &seed.edges {
        of_the_same(&query, &edge.to, "edge target")?;
    }
    Ok(())
}
