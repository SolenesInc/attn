use std::collections::HashMap;
use std::time::{Duration, SystemTime};

use attn_protocol::SessionID;
use attn_rt::{gojson, golang};
use attn_transcript::sessioncost::{Checkpoint, Totals};
use rusqlite::{Connection, params};

use crate::error::{Doing, Result};
use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;

/// Spaces saves of transcript-derived cost. Each save is a consistent snapshot with its cursor, so after a crash
/// re-reading from that cursor rebuilds the rest.
const SESSION_COST_SAVE_INTERVAL: Duration = Duration::from_secs(30);

pub(crate) const UPSERT_RUNTIME_COST: &str =
    "INSERT INTO session_runtime (session_id, session_cost_json)
	SELECT ?, ? WHERE EXISTS (SELECT 1 FROM sessions WHERE id = ?";
pub(crate) const ON_RUNTIME_COST_CONFLICT: &str =
    ") ON CONFLICT (session_id) DO UPDATE SET session_cost_json = excluded.session_cost_json";

/// The cost of an open session, which memory has first.
#[derive(Clone, Default)]
pub(crate) struct CostEntry {
    pub state: Checkpoint,
    pub unsaved: bool,
    pub saved_at: Option<SystemTime>,
}

impl CostEntry {
    pub fn saved_lately(&self, now: SystemTime) -> bool {
        self.saved_at.is_some_and(|saved| {
            now.duration_since(saved)
                .map_or(true, |since| since < SESSION_COST_SAVE_INTERVAL)
        })
    }
}

pub(crate) fn decode_session_monitor_cost(raw: &str) -> Result<Checkpoint> {
    if raw.trim().is_empty() {
        return Ok(Checkpoint::default());
    }
    Ok(gojson::parse(raw.as_bytes())?)
}

pub(crate) fn finalize_session_cost(state: &mut Checkpoint) -> bool {
    let mut changed = false;
    for source in state.sources.values_mut() {
        if source.observations.is_empty() {
            continue;
        }
        changed = true;
        let observations = std::mem::take(&mut source.observations);
        source.finalized.extend(observations.into_keys());
        source.finalized.sort();
        source.finalized.dedup();
    }
    changed
}

impl Files<'_> {
    /// The session's cost, and whether the session is open. Only an open one's stays in memory.
    pub(crate) fn live_session_cost(&self, id: &str) -> Result<(CostEntry, bool)> {
        if let Some(entry) = self.store.live_costs.lock().get(id) {
            return Ok((entry.clone(), true));
        }
        let (raw, closed_at): (String, String) = self.of_runtime(id).0.one(
            "SELECT r.session_cost_json, COALESCE(s.closed_at, 'closed')
		FROM session_runtime r LEFT JOIN sessions s ON s.id = r.session_id WHERE r.session_id = ?1
		UNION ALL SELECT '', closed_at FROM sessions WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM session_runtime WHERE session_id = ?1)",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let state =
            decode_session_monitor_cost(&raw).doing(|| format!("decode session cost for {id}"))?;
        let entry = CostEntry {
            state,
            ..CostEntry::default()
        };
        let live = closed_at.is_empty();
        if live {
            let mut costs = self.store.live_costs.lock();
            costs.insert(SessionID::new(id), entry.clone());
        }
        Ok((entry, live))
    }

    pub(crate) fn forget_session_cost(&self, id: &str) {
        self.store.live_costs.lock().remove(id);
    }

    fn write_session_cost(&self, id: &str, state: &Checkpoint) -> Result<()> {
        let encoded = encoded(id, state)?;
        let (conn, mirrored) = self.of_session(id);
        let written = conn.exec(
            &format!("{UPSERT_RUNTIME_COST} AND closed_at = ''{ON_RUNTIME_COST_CONFLICT}"),
            params![id, encoded, id],
        )?;
        if mirrored && written > 0 {
            self.store.mirror.write().mark_runtime(id);
        }
        Ok(())
    }

    /// For a transaction that ends the session: the cost that only memory has goes with it.
    pub(crate) fn save_unsaved_session_cost(&self, tx: &Connection, id: &str) -> Result<()> {
        let entry = self.store.live_costs.lock().get(id).cloned();
        if let Some(entry) = entry.filter(|entry| entry.unsaved) {
            tx.exec(
                &format!("{UPSERT_RUNTIME_COST}{ON_RUNTIME_COST_CONFLICT}"),
                params![id, encoded(id, &entry.state)?, id],
            )?;
        }
        Ok(())
    }
}

pub(crate) fn encoded(id: &str, state: &Checkpoint) -> Result<String> {
    golang::json(state).doing(|| format!("encode session cost for {id}"))
}

impl Store {
    pub(crate) async fn flush_session_costs(&self) -> Result<()> {
        let flush = |files: &mut Files| {
            let unsaved: Vec<_> = {
                let costs = files.store.live_costs.lock();
                let unsaved = costs.iter().filter(|(_, entry)| entry.unsaved);
                unsaved
                    .map(|(id, entry)| (id.clone(), entry.state.clone()))
                    .collect()
            };
            for (id, state) in unsaved {
                match files.write_session_cost(id.as_str(), &state) {
                    Ok(()) => {
                        if let Some(entry) = files.store.live_costs.lock().get_mut(&id) {
                            entry.unsaved = false;
                        }
                    }
                    Err(err) => files.store.log(format!("session cost: saving {id}: {err}")),
                }
            }
            Ok(())
        };
        self.0.locked(flush).await
    }

    pub async fn session_cost_checkpoint(&self, id: &str) -> Result<Checkpoint> {
        let id = id.to_string();
        self.0
            .read(move |files| Ok(files.live_session_cost(&id)?.0.state))
            .await
    }

    pub async fn session_cost(&self, id: &str) -> Result<Totals> {
        Ok(self.session_cost_checkpoint(id).await?.usage())
    }

    pub async fn session_main_loop_model(&self, id: &str) -> Result<String> {
        Ok(self.session_cost_checkpoint(id).await?.main_loop_model())
    }

    pub async fn session_cost_usages(
        &self,
        ids: Vec<SessionID>,
    ) -> Result<HashMap<SessionID, Totals>> {
        let read = move |files: &Files| {
            let mut usages = HashMap::with_capacity(ids.len());
            let mut stored = Vec::new();
            {
                let costs = files.store.live_costs.lock();
                for id in &ids {
                    match costs.get(id) {
                        Some(entry) => drop(usages.insert(id.clone(), entry.state.usage())),
                        None => stored.push(id),
                    }
                }
            }
            if stored.is_empty() {
                return Ok(usages);
            }
            let stored = golang::json(&stored)?;
            for conn in files.all() {
                let rows = conn
                    .all(
                        "SELECT id, session_cost_json FROM sessions_with_runtime WHERE id IN (SELECT value FROM json_each(?))",
                        [&stored],
                        |row| Ok((row.scalar(0)?, row.get(1)?)),
                    )
                    .doing(|| "read session costs")?;
                for (id, raw) in rows {
                    let (id, raw): (SessionID, String) = (id, raw);
                    match decode_session_monitor_cost(&raw) {
                        Ok(state) => drop(usages.insert(id, state.usage())),
                        Err(err) => files
                            .store
                            .log(format!("session cost: decoding {id}: {err}")),
                    }
                }
                if usages.len() >= ids.len() {
                    break;
                }
            }
            Ok(usages)
        };
        self.0.read(read).await
    }

    /// Keeps the newest cost in memory and saves it when it is `durable` or the last save is long ago.
    pub async fn apply_session_cost_snapshot(
        &self,
        id: &str,
        state: Checkpoint,
        durable: bool,
    ) -> Result<()> {
        let id = id.to_string();
        let apply = move |files: &mut Files| {
            let (mut entry, live) = files.live_session_cost(&id)?;
            if !live {
                return Ok(());
            }
            let now = files.store.clock.wall();
            entry.unsaved = !durable && entry.saved_lately(now);
            entry.state = state;
            if !entry.unsaved {
                if let Err(err) = files.write_session_cost(&id, &entry.state) {
                    files.forget_session_cost(&id);
                    return Err(err);
                }
                entry.saved_at = Some(now);
            }
            files
                .store
                .live_costs
                .lock()
                .insert(SessionID::new(id), entry);
            Ok(())
        };
        self.0.locked(apply).await
    }
}
