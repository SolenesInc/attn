use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use attn_foundation::setting::{self, Class};
use attn_protocol::{CopyRow, CopyTable, SessionID};
use attn_rt::golang::{self, quote};
use attn_rt::{CancelCtx, pausepoint};
use rusqlite::Connection;

use crate::error::{Doing, Result, StoreError};
use crate::files::{Files, begin};
use crate::mirror_db::{MIRROR_TABLES, MirrorTable, load_mirror_state, wipe_mirror};
use crate::outpost_copy::{delete_mirrored_sessions, table_columns, upsert_copy_row};
use crate::session_ledger::finalize_session_cost_in;
use crate::sql::Sql;
use crate::store::Shared;

const COPY_BATCH_STAGED: &str = "copy-batch-staged";

/// Go's MirrorStore: on an outpost, the copies of its home's rows.
#[derive(Clone)]
pub struct MirrorStore(pub(crate) Arc<Shared>);

fn mirror_table(copy_table: &CopyTable) -> Option<&'static MirrorTable> {
    MIRROR_TABLES
        .iter()
        .find(|table| table.copy_table.as_ref() == Some(copy_table))
}

/// The rows of one message in the order they are applied: what a row refers to is there before it.
#[derive(Default)]
struct Sorted<'a> {
    sessions: Vec<&'a CopyRow>,
    bindings: Vec<&'a CopyRow>,
    settings: Vec<&'a CopyRow>,
    rules: Vec<&'a CopyRow>,
    deleted_sessions: Vec<&'a str>,
}

impl<'a> Sorted<'a> {
    fn of(rows: &'a [CopyRow]) -> Result<Sorted<'a>> {
        let mut sorted = Sorted::default();
        for row in rows {
            match &row.table {
                CopyTable::Sessions if row.columns.is_none() => {
                    sorted.deleted_sessions.push(&row.key)
                }
                CopyTable::Sessions => sorted.sessions.push(row),
                CopyTable::TerminalBindings => sorted.bindings.push(row),
                CopyTable::Settings if setting::class_of(&row.key) != Class::Home => {
                    return Err(StoreError::new(format!(
                        "cannot copy machine setting {}",
                        row.key
                    )));
                }
                CopyTable::Settings => sorted.settings.push(row),
                CopyTable::ApprovalRules => sorted.rules.push(row),
                CopyTable::Unrecognized(unknown) => {
                    return Err(StoreError::new(format!(
                        "copy row names unknown table {}",
                        quote(unknown)
                    )));
                }
            }
        }
        Ok(sorted)
    }
}

pub(crate) fn ended(ctx: &CancelCtx) -> Result<()> {
    match ctx.err() {
        Some(err) => Err(StoreError::new(err.to_string())),
        None => Ok(()),
    }
}

pub(crate) fn clear_analytics_outbox(home: &Connection) -> rusqlite::Result<usize> {
    let cleared = home.exec("DELETE FROM analytics_outbox", [])?;
    home.exec("DELETE FROM analytics_builds", [])?;
    Ok(cleared)
}

impl Files<'_> {
    fn reload_mirror(&self) -> Result<()> {
        if let Some(mirror) = self.mirror_file() {
            let state = load_mirror_state(mirror)?;
            *self.store.mirror.write() = state;
        }
        Ok(())
    }

    /// Go's homeSettingLocked: a setting of this home, or of the one that it copies.
    pub(crate) fn setting_of(&self, key: &str, home: &str) -> String {
        if home.is_empty() {
            let settings = self.store.home_settings.read();
            return settings.get(key).cloned().unwrap_or_default();
        }
        let mirror = self.store.mirror.read();
        let settings = mirror.settings_of(home);
        settings
            .and_then(|settings| settings.get(key).cloned())
            .unwrap_or_default()
    }

    fn copy_ends_analytics_generation(&self, settings: &[&CopyRow], home: &str) -> bool {
        let of_the_generation = [
            &*setting::ANALYTICS_SUBJECT_SECRET.key,
            &*setting::ANALYTICS_CLEARED_AT.key,
        ];
        settings.iter().any(|row| {
            let columns = row.columns.as_ref();
            let value = columns.and_then(|columns| columns.get("value")?.as_str());
            of_the_generation.contains(&row.key.as_str())
                && value.unwrap_or_default() != self.setting_of(&row.key, home)
        })
    }

    fn stage_copy(&self, tx: &Connection, home: &str, sorted: &Sorted, now: &str) -> Result<()> {
        if !home.is_empty() {
            tx.exec(
                "INSERT OR REPLACE INTO mirror_meta (singleton, home_id) VALUES (1, ?)",
                [home],
            )
            .doing(|| format!("record mirror home {home}"))?;
        }
        let mut known: HashMap<&str, HashSet<String>> = HashMap::new();
        for table in MIRROR_TABLES
            .iter()
            .filter(|table| table.copy_table.is_some())
        {
            known.insert(table.name, table_columns(tx, table.name)?);
        }
        let rows = [
            &sorted.sessions,
            &sorted.bindings,
            &sorted.settings,
            &sorted.rules,
        ];
        for row in rows.into_iter().flatten() {
            let table = mirror_table(&row.table).expect("the rows were sorted by table");
            let applied = match row.columns {
                None => tx
                    .exec(
                        &format!("DELETE FROM {} WHERE {} = ?", table.name, table.primary_key),
                        [&row.key],
                    )
                    .map(drop)
                    .map_err(StoreError::from),
                Some(_) => upsert_copy_row(tx, table, row, &known[table.name]),
            };
            applied.doing(|| format!("apply copy of {} {}", row.table, row.key))?;
        }
        for id in &sorted.deleted_sessions {
            self.save_unsaved_session_cost(tx, id)?;
            if tx.value("SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ?)", [id])? {
                finalize_session_cost_in(tx, id)?;
            }
        }
        if !sorted.deleted_sessions.is_empty() {
            let deleted = golang::json(&sorted.deleted_sessions)?;
            delete_mirrored_sessions(
                tx,
                now,
                "id IN (SELECT value FROM json_each(?1))",
                &[&deleted],
            )?;
        }
        Ok(())
    }

    fn apply_copy(&mut self, ctx: &CancelCtx, home: &str, mut rows: Vec<CopyRow>) -> Result<()> {
        ended(ctx)?;
        self.ensure_mirror()?;
        {
            let seen = self.store.copied_session_seq.lock();
            rows.retain(|row| {
                row.table != CopyTable::Sessions
                    || row.seq >= seen.get(row.key.as_str()).copied().unwrap_or_default()
            });
        }
        let sorted = Sorted::of(&rows)?;
        let resets_analytics = self.copy_ends_analytics_generation(&sorted.settings, home);
        let mirror = self.mirror_file().expect("ensure_mirror opened it");
        let tx = begin(mirror)?;
        let now = golang::sortable(self.store.clock.wall());
        self.stage_copy(&tx, home, &sorted, &now)?;
        pausepoint::at_blocking(COPY_BATCH_STAGED);
        ended(ctx)?;
        tx.commit()?;
        if resets_analytics {
            clear_analytics_outbox(self.home())?;
        }
        for row in rows.iter().filter(|row| row.table == CopyTable::Sessions) {
            let mut seen = self.store.copied_session_seq.lock();
            let newest = seen.entry(SessionID::new(&row.key)).or_default();
            *newest = row.seq.max(*newest);
            if row.columns.is_none() {
                self.forget_session_cost(&row.key);
            }
        }
        self.copies_changed()
    }

    /// What follows every commit that changed which copies there are.
    fn copies_changed(&self) -> Result<()> {
        self.reload_mirror()?;
        self.store.writes.count_sessions();
        self.announce_terminal_bindings();
        Ok(())
    }

    fn drop_copy_not_from(&self, home: &str) -> Result<()> {
        let Some(mirror) = self.mirror_file() else {
            return Ok(());
        };
        let tx = begin(mirror)?;
        let of_another = home.is_empty() || home != self.store.mirror.read().home_id;
        let removed: Vec<SessionID>;
        if of_another {
            removed = tx.scalar_column(
                "SELECT session_id FROM session_runtime UNION SELECT id FROM sessions",
                [],
            )?;
            wipe_mirror(&tx)?;
        } else {
            removed = tx.scalar_column("SELECT id FROM sessions WHERE closed_at != ''", [])?;
            tx.exec("DELETE FROM session_runtime WHERE session_id IN (SELECT id FROM sessions WHERE closed_at != '')", [])?;
            let now = golang::sortable(self.store.clock.wall());
            delete_mirrored_sessions(&tx, &now, "closed_at != ''", &[])?;
        }
        tx.commit()?;
        for id in &removed {
            self.forget_session_cost(id.as_str());
        }
        self.copies_changed()
    }
}

impl MirrorStore {
    /// Whether this machine holds copies.
    pub fn active(&self) -> bool {
        let mirror = self.0.mirror.read();
        mirror.exists && mirror.has_data
    }

    /// The home that the copies are of, or nothing.
    pub fn home_id(&self) -> String {
        self.0.mirror.read().home_id.clone()
    }

    pub fn has_session(&self, id: &str) -> bool {
        self.0.mirror.read().has_session(id)
    }

    pub fn has_runtime(&self, id: &str) -> bool {
        self.0.mirror.read().has_runtime(id)
    }

    pub fn copied_setting(&self, key: &str, home: &str) -> String {
        if home.is_empty() {
            return String::new();
        }
        let mirror = self.0.mirror.read();
        let settings = mirror.settings_of(home);
        settings
            .and_then(|settings| settings.get(key).cloned())
            .unwrap_or_default()
    }

    pub fn copied_settings(&self, home: &str) -> BTreeMap<String, String> {
        let mirror = self.0.mirror.read();
        mirror.settings_of(home).cloned().unwrap_or_default()
    }

    /// A new connection to the home counts its copies from the start.
    pub async fn start_copy_order(&self) -> Result<()> {
        let start = |files: &mut Files| {
            files.store.copied_session_seq.lock().clear();
            Ok(())
        };
        self.0.locked(start).await
    }

    /// Writes what the home sent, all of it or nothing. A session's row that is older than the one it has is passed over.
    pub async fn apply_copy(&self, ctx: &CancelCtx, home: &str, rows: Vec<CopyRow>) -> Result<()> {
        let (ctx, home) = (ctx.clone(), home.to_string());
        self.0
            .locked(move |files| files.apply_copy(&ctx, &home, rows))
            .await
    }

    /// Drops the copies of any other home, and of this one those of sessions that are closed.
    pub async fn drop_copy_not_from(&self, home: &str) -> Result<()> {
        let home = home.to_string();
        self.0
            .locked(move |files| files.drop_copy_not_from(&home))
            .await
    }

    /// Takes the copies of `from` as those of `to`, for a home that moved. False when they are not of `from`.
    pub async fn adopt_copy_source(&self, from: &str, to: &str) -> Result<bool> {
        let (from, to) = (from.to_string(), to.to_string());
        let adopt = move |files: &mut Files| {
            let mirror = match files.mirror_file() {
                Some(mirror) if !from.is_empty() && files.store.mirror.read().home_id == from => {
                    mirror
                }
                _ => return Ok(false),
            };
            let adopted = mirror.exec(
                "UPDATE mirror_meta SET home_id = ? WHERE singleton = 1 AND home_id = ?",
                [&to, &from],
            )?;
            if adopted == 0 {
                return Ok(false);
            }
            files.reload_mirror()?;
            Ok(true)
        };
        self.0.locked(adopt).await
    }
}
