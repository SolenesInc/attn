use attn_garden::garden;
use attn_garden::profiles::Profile;
use attn_garden::{crew, layouttree};
use attn_protocol::ProfileErrorCode;
use attn_rt::bus::Event;
use attn_rt::docstore::{self, Collection};
use attn_rt::golang::{self, quote};
use rusqlite::{Connection, ToSql, params};

use super::{Arranging, load_live_profile, profile_desktops, refused, require_revision};
use crate::asks::changed_asks;
use crate::automation_versions::AUTOMATION_DEFINITION_TABLES;
use crate::bot_versions::delete_bot_versions;
use crate::bus;
use crate::error::{Result, StoreError};
use crate::garden_profiles::{count_open_profile_seeds, count_pending_profile_delegations};
use crate::home_desktop::ordinary_desktops;
use crate::profile_migration::ensure_no_pending_migration;
use crate::sql::Sql;
use crate::store::Store;

/// The names of the facts that commit with a deleted profile. An empty one is not told.
#[derive(Debug, Clone, Default)]
pub struct DeleteProfileFacts {
    pub ask_closed: String,
    pub phones_changed: String,
    pub profile_deleted: String,
}

const PROFILE_OWNED_TABLES: [&str; 28] = [
    "approval_rules",
    "artifacts",
    "attachments",
    "attndoc_sidecar",
    "attndoc_sidecar_ops",
    "automation_continuity_bindings",
    "automation_runs",
    "bot_messages",
    "bots",
    "clients",
    "command_usage",
    "drafts",
    "file_activity",
    "model_calls",
    "module_command_runs",
    "notice_runs",
    "notifications",
    "phone_pairings",
    "phone_push_bells",
    "plan_reviews",
    "profile_settings",
    "quick_captures",
    "recent_locations",
    "seed_waits",
    "sent_phone_pushes",
    "terminal_views",
    "update_requests",
    "vents",
];

const SESSION_TABLES: [&str; 12] = [
    "session_message_positions",
    "chat_last_reads",
    "session_exit_screens",
    "session_files",
    "session_focus",
    "session_launches",
    "session_pull_requests",
    "session_routings",
    "session_teardown_tombstones",
    "terminal_bindings",
    "kept_conversation_pins",
    "code_nav_setups",
];

/// What rows of other tables say the profile's own things by, each a JSON list.
struct Owned {
    addresses: String,
    seed_ids: String,
    run_ids: String,
}

fn ensure_not_last_profile(tx: &Connection, profile: &Profile) -> Result<()> {
    let live: i64 = tx.value("SELECT COUNT(*) FROM profiles WHERE deleted_at = ''", [])?;
    if live <= 1 {
        let reason = format!(
            "profile {} ({}) is the last profile and cannot be deleted",
            quote(&profile.name),
            profile.id
        );
        return Err(refused(ProfileErrorCode::LastProfile, reason));
    }
    Ok(())
}

fn ensure_empty(tx: &Connection, profile: &Profile, members: i64) -> Result<()> {
    let id = &profile.id;
    let sessions: i64 = tx.value(
        "SELECT count(*) FROM sessions WHERE profile_id = ? AND closed_at = ''",
        [id.as_str()],
    )?;
    let automations: i64 = tx.value(
        "SELECT count(*) FROM automation_definitions WHERE profile_id = ? AND deleted_at = ''",
        [id.as_str()],
    )?;
    let desktops = ordinary_desktops(profile_desktops(tx, id.as_str())?).into_iter();
    let tiles: usize = desktops
        .map(|desktop| layouttree::tile_ids(&desktop.tree).len())
        .sum();
    let seeds = count_open_profile_seeds(tx, id.as_str())?;
    let pending = count_pending_profile_delegations(tx, id.as_str())?;
    if (sessions, members, automations, tiles, seeds, pending) != (0, 0, 0, 0, 0, 0) {
        return Err(StoreError::new(format!(
            "profile {} is not empty: {sessions} live agents, {members} crew members, {automations} automations, {tiles} tiles, {seeds} open seeds and {pending} pending delegations; clean up the profile yourself or ask your agent before deleting it",
            quote(&profile.name)
        )));
    }
    Ok(())
}

/// The ids, without the empty ones.
fn ids(tx: &Connection, query: &str, params: impl rusqlite::Params) -> Result<Vec<String>> {
    let mut ids: Vec<String> = tx.column(query, params)?;
    ids.retain(|id| !id.is_empty());
    Ok(ids)
}

fn profile_seed_ids(tx: &Connection, profile_id: &str) -> Result<Vec<String>> {
    let seeds = docstore::collection_in(tx, garden::NAMESPACE, garden::COLLECTION_SEEDS)?;
    let Some(seeds) = seeds else {
        return Ok(Vec::new());
    };
    let table = seeds.table();
    let query = format!("SELECT id FROM {table} WHERE json_extract(body, '$.profile_id') = ?");
    ids(tx, &query, [profile_id])
}

fn owned(tx: &Connection, id: &str) -> Result<Owned> {
    let sessions = ids(tx, "SELECT id FROM sessions WHERE profile_id = ?", [id])?;
    let members = ids(
        tx,
        "SELECT member_key FROM crew_members WHERE profile_id = ?",
        [id],
    )?;
    let clients = ids(tx, "SELECT id FROM clients WHERE profile_id = ?", [id])?;
    let seeds = profile_seed_ids(tx, id)?;
    let runs = ids(
        tx,
        "SELECT id FROM automation_runs WHERE profile_id = ? OR definition_id IN (SELECT id FROM automation_definitions WHERE profile_id = ?)",
        [id, id],
    )?;
    let mut addresses = vec![format!("profile:{id}")];
    addresses.extend(sessions.iter().map(|id| format!("session:{id}")));
    addresses.extend(members.iter().map(|key| format!("member:{key}")));
    addresses.extend(clients.iter().map(|id| format!("client:{id}")));
    addresses.extend(seeds.iter().map(|id| format!("seed:{id}")));
    Ok(Owned {
        addresses: golang::json(&addresses)?,
        seed_ids: golang::json(&seeds)?,
        run_ids: golang::json(&runs)?,
    })
}

fn delete_desktops(tx: &Connection, id: &str) -> Result<()> {
    tx.exec(
        "DELETE FROM desktop_panes WHERE desktop_id IN (SELECT id FROM desktops WHERE profile_id = ?)",
        [id],
    )?;
    tx.exec(
        "DELETE FROM launch_desktops WHERE desktop_id IN (SELECT id FROM desktops WHERE profile_id = ?)
		OR (kind = 'crew' AND item_id IN (SELECT member_key FROM crew_members WHERE profile_id = ?))
		OR (kind = 'automation' AND item_id IN (SELECT CAST(id AS TEXT) FROM automation_definitions WHERE profile_id = ?))",
        [id, id, id],
    )?;
    tx.exec("DELETE FROM desktops WHERE profile_id = ?", [id])?;
    Ok(())
}

/// The ids of the asks.
fn delete_asks(tx: &Connection, id: &str, owned: &Owned) -> Result<Vec<String>> {
    let closed = changed_asks(
        tx,
        "DELETE FROM asks WHERE session_id IN (SELECT id FROM sessions WHERE profile_id = ?)
		 OR address IN (SELECT value FROM json_each(?)) RETURNING id",
        [id, &owned.addresses],
    )?;
    if !closed.is_empty() {
        let ask_ids = golang::json(&closed)?;
        for table in ["ask_references", "ask_amendments", "ask_command_runs"] {
            tx.exec(
                &format!("DELETE FROM {table} WHERE ask_id IN (SELECT value FROM json_each(?))"),
                [&ask_ids],
            )?;
        }
    }
    tx.exec(
        "DELETE FROM ask_command_runs WHERE session_id IN (SELECT id FROM sessions WHERE profile_id = ?)",
        [id],
    )?;
    Ok(closed)
}

fn delete_inbox(tx: &Connection, id: &str, owned: &Owned) -> Result<()> {
    tx.exec(
        "DELETE FROM inbox_items WHERE address IN (SELECT value FROM json_each(?))",
        [&owned.addresses],
    )?;
    tx.exec(
        "DELETE FROM inbox_delivery WHERE address IN (SELECT value FROM json_each(?))",
        [&owned.addresses],
    )?;
    tx.exec(
        "DELETE FROM inbox_doorbells WHERE session_id IN (SELECT id FROM sessions WHERE profile_id = ?)",
        [id],
    )?;
    tx.exec(
        "DELETE FROM peer_messages WHERE sender IN (SELECT value FROM json_each(?))",
        [&owned.addresses],
    )?;
    Ok(())
}

fn delete_watches_and_garden_meta(tx: &Connection, id: &str, owned: &Owned) -> Result<()> {
    tx.exec(
        "DELETE FROM pull_request_watches WHERE session_id IN (SELECT id FROM sessions WHERE profile_id = ?)
		 OR address IN (SELECT value FROM json_each(?))",
        [id, &owned.addresses],
    )?;
    tx.exec(
        "DELETE FROM garden_seed_watches WHERE watcher IN (SELECT value FROM json_each(?))
		 OR seed_id IN (SELECT value FROM json_each(?))",
        [&owned.addresses, &owned.seed_ids],
    )?;
    tx.exec(
        "DELETE FROM garden_seed_artifact_observations WHERE seed_id IN (SELECT value FROM json_each(?))",
        [&owned.seed_ids],
    )?;
    tx.exec(
        "DELETE FROM garden_seed_event_sources
		 WHERE (source_kind = 'seed' AND source_id IN (SELECT value FROM json_each(?)))
		 OR (source_kind = 'automation_run' AND source_id IN (SELECT value FROM json_each(?)))",
        [&owned.seed_ids, &owned.run_ids],
    )?;
    Ok(())
}

fn delete_automations(tx: &Connection, id: &str) -> Result<()> {
    for table in ["automation_runs", "automation_continuity_bindings"] {
        tx.exec(
            &format!("DELETE FROM {table} WHERE profile_id = ? OR definition_id IN (SELECT id FROM automation_definitions WHERE profile_id = ?)"),
            [id, id],
        )?;
    }
    for table in AUTOMATION_DEFINITION_TABLES {
        tx.exec(
            &format!("DELETE FROM {table} WHERE definition_id IN (SELECT id FROM automation_definitions WHERE profile_id = ?)"),
            [id],
        )?;
    }
    tx.exec(
        "DELETE FROM automation_definitions WHERE profile_id = ?",
        [id],
    )?;
    Ok(())
}

fn delete_what_sessions_left(tx: &Connection, id: &str) -> Result<()> {
    for table in SESSION_TABLES {
        tx.exec(
            &format!("DELETE FROM {table} WHERE session_id IN (SELECT id FROM sessions WHERE profile_id = ?)"),
            [id],
        )?;
    }
    tx.exec(
        "DELETE FROM terminal_open_commands WHERE opener_session_id IN (SELECT id FROM sessions WHERE profile_id = ?)",
        [id],
    )?;
    tx.exec(
        "DELETE FROM held_phone_pushes WHERE subject = ? OR subject IN (SELECT id FROM sessions WHERE profile_id = ?)",
        [id, id],
    )?;
    tx.exec(
        "DELETE FROM jobs
		 WHERE (kind IN ('session_title', 'session_activity') AND (unique_key IN (SELECT id FROM sessions WHERE profile_id = ?) OR json_extract(payload, '$.session_id') IN (SELECT id FROM sessions WHERE profile_id = ?)))
		 OR (kind = 'conversation_keep' AND unique_key = ?)",
        [id, id, id],
    )?;
    tx.exec(
        "DELETE FROM tasks WHERE subject IN (SELECT id FROM sessions WHERE profile_id = ?)",
        [id],
    )?;
    Ok(())
}

fn delete_owned_rows(tx: &Connection, id: &str) -> Result<()> {
    delete_bot_versions(tx, "profile_id", id)?;
    tx.exec(
        "DELETE FROM artifact_versions WHERE artifact_id IN (SELECT id FROM artifacts WHERE profile_id = ?)",
        [id],
    )?;
    tx.exec(
        "DELETE FROM delegation_operations
		WHERE profile_id = ?
		   OR session_id IN (SELECT id FROM sessions WHERE profile_id = ?)
		   OR json_extract(request_json, '$.profile_id') = ?
		   OR json_extract(request_json, '$.source_session_id') IN (SELECT id FROM sessions WHERE profile_id = ?)",
        [id, id, id, id],
    )?;
    for table in PROFILE_OWNED_TABLES {
        tx.exec(&format!("DELETE FROM {table} WHERE profile_id = ?"), [id])?;
    }
    Ok(())
}

fn delete_documents(at: &Arranging, id: &str, owned: &Owned) -> Result<()> {
    let declared: Vec<(String, String)> = at.tx.all(
        "SELECT namespace, collection FROM document_collections",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    for (namespace, name) in declared {
        if let Some(collection) = docstore::collection_in(at.tx, &namespace, &name)? {
            delete_documents_of(at, &collection, id, &owned.seed_ids)?;
        }
    }
    Ok(())
}

fn delete_documents_of(at: &Arranging, of: &Collection, id: &str, seeds: &str) -> Result<()> {
    let (which, params): (&str, &[&dyn ToSql]) = match (
        &of.schema.namespace[..],
        &of.schema.collection[..],
    ) {
        (garden::NAMESPACE, garden::COLLECTION_SEED_BODIES) => {
            ("id IN (SELECT value FROM json_each(?))", params![seeds])
        }
        (garden::NAMESPACE, garden::COLLECTION_NOTES | garden::COLLECTION_BODY_VERSIONS) => (
            "json_extract(body, '$.seed') IN (SELECT value FROM json_each(?))",
            params![seeds],
        ),
        (garden::NAMESPACE, garden::COLLECTION_DISPATCHES) => (
            "json_extract(body, '$.crown') IN (SELECT value FROM json_each(?)) OR json_extract(body, '$.session_id') IN (SELECT id FROM sessions WHERE profile_id = ?)",
            params![seeds, id],
        ),
        (crew::NAMESPACE, crew::COLLECTION_MEMBERS) => (
            "id IN (SELECT member_key FROM crew_members WHERE profile_id = ?) OR json_extract(body, '$.profile_id') = ?",
            params![id, id],
        ),
        _ => ("json_extract(body, '$.profile_id') = ?", params![id]),
    };
    let table = of.table();
    if !of.schema.text.is_empty() {
        let query =
            format!("DELETE FROM {table}_text WHERE id IN (SELECT id FROM {table} WHERE {which})");
        at.tx.exec(&query, params)?;
    }
    if at
        .tx
        .exec(&format!("DELETE FROM {table} WHERE {which}"), params)?
        > 0
    {
        at.store.documents.writing().reset(of);
    }
    Ok(())
}

fn append_facts(
    at: &Arranging,
    id: &str,
    facts: &DeleteProfileFacts,
    asks: &[String],
) -> Result<()> {
    let now = at.store.clock.wall();
    bus::append_facts_for_ids(at.tx, &facts.ask_closed, asks, now)?;
    let named = [&facts.phones_changed, &facts.profile_deleted].into_iter();
    let named = named.filter(|name| !name.is_empty());
    let trailing: Vec<Event> = named.map(|name| Event::new(name, id)).collect();
    bus::append(at.tx, &trailing, now)?;
    Ok(())
}

impl Store {
    /// Refuses a profile that something still works in. The answer has the ids of the asks that went with it.
    pub async fn delete_profile(
        &self,
        id: &str,
        expected_revision: i64,
        members: i64,
        facts: DeleteProfileFacts,
    ) -> Result<(Profile, Vec<String>)> {
        let id = id.to_string();
        let delete = move |at: &Arranging| {
            let tx = at.tx;
            let mut profile = load_live_profile(tx, &id)?;
            require_revision("profile", &id, expected_revision, profile.revision)?;
            ensure_not_last_profile(tx, &profile)?;
            ensure_no_pending_migration(tx, &profile)?;
            ensure_empty(tx, &profile, members)?;
            let owned = owned(tx, &id)?;
            delete_desktops(tx, &id)?;
            let closed_asks = delete_asks(tx, &id, &owned)?;
            delete_inbox(tx, &id, &owned)?;
            delete_watches_and_garden_meta(tx, &id, &owned)?;
            delete_automations(tx, &id)?;
            delete_what_sessions_left(tx, &id)?;
            delete_owned_rows(tx, &id)?;
            delete_documents(at, &id, &owned)?;
            tx.exec(
                "UPDATE crew_members SET retired_at = CASE WHEN retired_at = '' THEN ? ELSE retired_at END, latest_session = '' WHERE profile_id = ?",
                [at.now, &id],
            )?;
            profile.current_desktop_id.clear();
            profile.chief_session_id = attn_protocol::SessionID::default();
            profile.deleted_at = at.now.into();
            profile.revision += 1;
            tx.exec(
                "UPDATE profiles SET current_desktop_id = '', chief_session_id = '', deleted_at = ?, revision = ? WHERE id = ?",
                params![at.now, profile.revision, id],
            )?;
            append_facts(at, &id, &facts, &closed_asks)?;
            Ok((profile, closed_asks))
        };
        self.0.profiles_tx(delete).await
    }
}
