use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use attn_protocol::{CopyRow, CopyTable, SessionID};
use attn_rt::bus::{Event, log};
use attn_rt::files::Fs;
use attn_rt::golang::{self, quote};
use attn_rt::{db, panics};
use attn_schema::backup;
use rusqlite::{Connection, params};

use crate::error::{Doing, Result, StoreError};
use crate::files::Files;
use crate::outpost_copy::{OutboxBatch, copy_row, copy_seq, current_copy_rows, query_outbox};
use crate::sql::{Row, Sql};
use crate::store::{Shared, in_memory};

/// Go's HomeStore: what of home.db needs no session, no copy and nothing of the machine.
#[derive(Clone)]
pub struct HomeStore(pub(crate) Arc<Shared>);

/// Go's lift function. Dropping it lets the home write again.
#[must_use]
pub struct Fence(Arc<Shared>);

impl Drop for Fence {
    fn drop(&mut self) {
        self.0.documents.fence(false);
        self.0.writes.fence(false);
    }
}

pub(crate) fn read_settings(home: &Connection) -> Result<BTreeMap<String, String>> {
    let setting = |row: &Row| {
        Ok((
            row.get(0)?,
            row.get::<Option<String>>(1)?.unwrap_or_default(),
        ))
    };
    let read = home.all("SELECT key, value FROM settings", [], setting);
    Ok(read.doing(|| "read settings")?.into_iter().collect())
}

impl Files<'_> {
    pub(crate) fn append_home_facts(&self, facts: &[Event]) -> Result<()> {
        if !facts.is_empty() {
            log::append(self.home(), facts, self.store.clock.wall())?;
        }
        Ok(())
    }

    pub(crate) fn exec_with_facts(
        &self,
        query: &str,
        params: impl rusqlite::Params,
        facts: &[Event],
    ) -> Result<usize> {
        let tx = self.begin()?;
        let changed = tx.exec(query, params)?;
        self.append_home_facts(facts)?;
        tx.commit()?;
        Ok(changed)
    }

    pub(crate) fn exec_with_facts_if_changed(
        &self,
        query: &str,
        params: impl rusqlite::Params,
        facts: &[Event],
    ) -> Result<usize> {
        let tx = self.begin()?;
        let changed = tx.exec(query, params)?;
        if changed > 0 {
            self.append_home_facts(facts)?;
        }
        tx.commit()?;
        Ok(changed)
    }

    pub(crate) fn set_home_setting(&self, key: &str, value: &str, facts: &[Event]) -> Result<()> {
        let set = || -> Result<()> {
            let tx = self.begin()?;
            tx.exec(
                "INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)",
                [key, value],
            )?;
            self.append_home_facts(facts)?;
            Ok(tx.commit()?)
        };
        set().doing(|| format!("set setting {}", quote(key)))?;
        let mut settings = self.store.home_settings.write();
        settings.insert(key.into(), value.into());
        Ok(())
    }

    pub(crate) fn delete_home_setting(&self, key: &str) -> Result<()> {
        self.home()
            .exec("DELETE FROM settings WHERE key = ?", [key])?;
        self.store.home_settings.write().remove(key);
        Ok(())
    }
}

impl HomeStore {
    /// Refuses every write of the home's state until the fence is dropped.
    pub fn fence(&self) -> Fence {
        self.0.documents.fence(true);
        self.0.writes.fence(true);
        Fence(self.0.clone())
    }

    pub fn fenced(&self) -> bool {
        self.0.writes.fenced()
    }

    pub fn setting(&self, key: &str) -> String {
        let settings = self.0.home_settings.read();
        settings.get(key).cloned().unwrap_or_default()
    }

    pub fn all_settings(&self) -> BTreeMap<String, String> {
        self.0.home_settings.read().clone()
    }

    pub async fn set_setting(&self, key: &str, value: &str, facts: Vec<Event>) -> Result<()> {
        let (key, value) = (key.to_string(), value.to_string());
        self.0
            .locked(move |files| files.set_home_setting(&key, &value, &facts))
            .await
    }

    /// Resolves when a copy is queued for an outpost after this call. That is before its commit: whoever wakes reads the rows
    /// through the lock, as `outbox_batch` does, and does not ask `setting`.
    pub fn outbox_changed(&self) -> impl Future<Output = ()> + Send + 'static {
        self.0.writes.outbox_changed()
    }

    /// The oldest copies that wait for the outpost, as the rows are now, up to `budget` bytes of JSON.
    pub async fn outbox_batch(&self, host: &str, budget: usize) -> Result<OutboxBatch> {
        let host = host.to_string();
        self.0
            .read(move |files| outbox_batch(files.home(), &host, budget))
            .await
    }

    pub async fn ack_outbox(&self, ids: Vec<i64>) -> Result<()> {
        let ids = golang::json(&ids)?;
        let ack = move |files: &Files| {
            files.home().exec(
                "DELETE FROM outpost_outbox WHERE id IN (SELECT value FROM json_each(?))",
                [ids],
            )?;
            Ok(())
        };
        self.0.unlocked_write(ack).await
    }

    pub async fn session_copy(&self, session: &str) -> Result<Vec<CopyRow>> {
        self.launch_copy(session, "").await
    }

    /// The copy of a session and, when a terminal is named, of its place in the session.
    pub async fn launch_copy(&self, session: &str, terminal: &str) -> Result<Vec<CopyRow>> {
        let (session, terminal) = (session.to_string(), terminal.to_string());
        let copy = move |files: &Files| {
            let seq = copy_seq(files.home())?;
            let row = copy_row(
                files.home(),
                CopyTable::Sessions,
                &session,
                "SELECT * FROM sessions WHERE id = ? AND closed_at = ''",
                [&session],
            )?;
            let mut rows = vec![CopyRow { seq, ..row }];
            if !terminal.is_empty() {
                let columns = [
                    ("terminal_id".to_string(), terminal.clone().into()),
                    ("session_id".to_string(), session.into()),
                ];
                rows.push(CopyRow {
                    table: CopyTable::TerminalBindings,
                    key: terminal,
                    columns: Some(columns.into()),
                    seq: 0,
                });
            }
            Ok(rows)
        };
        self.0.read(copy).await
    }

    /// Queues everything that the outpost should hold.
    pub async fn requeue_outpost_copy(&self, host: &str) -> Result<()> {
        let host = host.to_string();
        let requeue = move |files: &mut Files| {
            let tx = files.begin()?;
            for query in [
                "INSERT INTO outpost_outbox(host,tbl,key) SELECT host,'sessions',id FROM sessions WHERE host = ? AND closed_at = '' ON CONFLICT(host,tbl,key) DO NOTHING",
                "INSERT INTO outpost_outbox(host,tbl,key) SELECT s.host,'terminal_bindings',b.terminal_id FROM terminal_bindings b JOIN sessions s ON s.id = b.session_id WHERE s.host = ? AND s.closed_at = '' ON CONFLICT(host,tbl,key) DO NOTHING",
                "INSERT INTO outpost_outbox(host,tbl,key) SELECT ?, 'settings', key FROM settings WHERE attn_home_setting(key) ON CONFLICT(host,tbl,key) DO NOTHING",
                "INSERT INTO outpost_outbox(host,tbl,key) SELECT ?, 'approval_rules', id FROM approval_rules WHERE true ON CONFLICT(host,tbl,key) DO NOTHING",
            ] {
                tx.exec(query, [&host])?;
            }
            Ok(tx.commit()?)
        };
        self.0.locked(requeue).await
    }

    pub async fn remember_github_host(&self, host: &str) -> Result<()> {
        let host = host.to_string();
        let remember = move |files: &mut Files| {
            let query = "INSERT OR IGNORE INTO github_hosts (host) VALUES (?)";
            files.exec_log(files.home(), query, [host]);
            Ok(())
        };
        self.0.locked(remember).await
    }

    pub async fn is_github_host(&self, host: &str) -> bool {
        let host = host.to_string();
        let known = move |files: &Files| {
            let query = "SELECT EXISTS (SELECT 1 FROM github_hosts WHERE host = ?)";
            Ok(files.home().value(query, [host])?)
        };
        self.0.or_log("IsGitHubHost", self.0.read(known).await)
    }

    /// Writes home.db as it is now to a file of its own. It has a connection of its own, because VACUUM refuses to run in a
    /// transaction and takes long. `carry_secrets` puts into the copy what the home keeps in the keychain; Go's store
    /// does that itself, in secrets.go.
    pub async fn snapshot(
        &self,
        to: &Path,
        carry_secrets: impl FnOnce(&Path) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;

        let from = self.0.home_path().to_path_buf();
        if from == Path::new(":memory:") {
            return Err(StoreError::new("a store in memory has no file to copy"));
        }
        let to = to.to_path_buf();
        let copy = move |fs: &Fs| {
            match fs.remove_file(&to) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                    return Err(StoreError::from(err).context(format!("remove {}", to.display())));
                }
                _ => {}
            }
            let conn = db::connect_read_only(fs, &from)?;
            conn.execute("VACUUM INTO ?", params![to.to_string_lossy()])?;
            if let Err(err) = fs.set_permissions(&to, std::fs::Permissions::from_mode(0o600)) {
                let _ = fs.remove_file(&to);
                return Err(StoreError::from(err).context(format!("chmod {}", to.display())));
            }
            carry_secrets(&to)
        };
        self.0.db.alone(copy).await
    }

    /// Writes home.db as it is now to a file in `dir` that is named by the moment. The answer is its path.
    pub async fn backup_now(&self, dir: &Path) -> Result<PathBuf> {
        let from = self.0.home_path().to_path_buf();
        if in_memory(&from) {
            return Err(StoreError::new(
                "backup: store is not durably backed (in-memory fallback), skipping backup",
            ));
        }
        let (dir, at) = (dir.to_path_buf(), self.0.clock.wall());
        let take = move |fs: &Fs| {
            panics::catch(|| {
                let source = db::connect_read_only(fs, &from).doing(|| "backup")?;
                backup::take(fs, &source, &dir, at).doing(|| "backup")
            })
            .unwrap_or_else(|panic| Err(StoreError::new(format!("backup: panicked: {panic}"))))
        };
        self.0.db.alone(take).await
    }
}

fn outbox_batch(home: &Connection, host: &str, budget: usize) -> Result<OutboxBatch> {
    let seq = copy_seq(home)?;
    let mut batch = OutboxBatch::default();
    let mut size = "[]".len();
    let mut carried: HashSet<SessionID> = HashSet::new();
    for entry in query_outbox(home, host)? {
        let mut rows = current_copy_rows(home, host, &entry, &carried)?;
        let mut grown = size;
        for row in &mut rows {
            row.seq = seq;
            grown += golang::json(row)?.len() + ",".len();
        }
        if grown > budget {
            if batch.ids.is_empty() {
                return Err(StoreError::new(format!(
                    "copy of {} {} for outpost {host} is {grown} bytes, over the {budget}-byte batch budget",
                    entry.table, entry.key
                )));
            }
            break;
        }
        size = grown;
        let sessions = rows.iter().filter(|row| row.table == CopyTable::Sessions);
        carried.extend(sessions.map(|row| attn_protocol::SessionID::new(&row.key)));
        batch.ids.push(entry.id);
        batch.rows.append(&mut rows);
    }
    Ok(batch)
}
