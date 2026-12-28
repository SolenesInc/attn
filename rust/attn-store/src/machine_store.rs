use std::collections::BTreeMap;
use std::sync::Arc;

use attn_rt::bus::Event;
use attn_rt::golang::quote;
use rusqlite::{Connection, OptionalExtension, Params};

use crate::error::{Doing, Result};
use crate::files::Files;
use crate::sql::{Row, Sql};
use crate::store::Shared;

pub const MACHINE_DB_FILE_NAME: &str = "machine.db";

/// Go's MachineStore: what belongs to this machine and not to the home.
#[derive(Clone)]
pub struct MachineStore(pub(crate) Arc<Shared>);

pub(crate) fn read_machine_settings(machine: &Connection) -> Result<BTreeMap<String, String>> {
    let setting = |row: &Row| {
        Ok((
            row.get(0)?,
            row.get::<Option<String>>(1)?.unwrap_or_default(),
        ))
    };
    let read = machine.all("SELECT key, value FROM machine_settings", [], setting);
    Ok(read
        .doing(|| "read machine settings")?
        .into_iter()
        .collect())
}

/// The machine's own row, or the home's row for its own machine when machine.db has none.
pub(crate) fn read_machine_id(machine: &Connection, home: &Connection) -> Result<String> {
    let own: Option<String> = machine
        .value("SELECT id FROM machine_identity WHERE singleton = 1", [])
        .optional()?;
    match own.filter(|id| !id.is_empty()) {
        Some(id) => Ok(id),
        None => home
            .value("SELECT id FROM machines WHERE transport = 'self'", [])
            .doing(|| "this database names no machine of its own"),
    }
}

/// The caller holds the machine store's lock.
impl Files<'_> {
    pub(crate) fn set_machine_setting(
        &self,
        key: &str,
        value: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        let query = "INSERT OR REPLACE INTO machine_settings (key, value) VALUES (?, ?)";
        self.change_machine_settings(query, [key, value], facts)
            .doing(|| format!("set setting {}", quote(key)))?;
        let mut settings = self.store.machine_settings.write();
        settings.insert(key.into(), value.into());
        Ok(())
    }

    pub(crate) fn delete_machine_setting(&self, key: &str, facts: Vec<Event>) -> Result<()> {
        let query = "DELETE FROM machine_settings WHERE key = ?";
        self.change_machine_settings(query, [key], facts)?;
        self.store.machine_settings.write().remove(key);
        Ok(())
    }

    fn change_machine_settings(
        &self,
        query: &str,
        params: impl Params,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.save_with_following(|tx| {
            tx.exec(query, params)?;
            Ok(((), facts))
        })
    }
}

impl Files<'_> {
    pub(crate) fn machine_exec_log(&self, query: &str, params: impl Params) {
        if let Err(err) = self.machine().exec(query, params) {
            let start: String = query.chars().take(50).collect();
            let failed = format!("machine exec error: {err} (query: {start}...)");
            self.store.log(failed);
        }
    }
}

impl Shared {
    /// One statement under the machine store's lock.
    pub(crate) async fn machine_exec(
        self: &Arc<Self>,
        query: &'static str,
        params: impl Params + Send + 'static,
    ) -> Result<()> {
        self.machine_locked(move |files| {
            files.machine().exec(query, params)?;
            Ok(())
        })
        .await
    }

    /// `machine_exec` for a method that answers nothing.
    pub(crate) async fn machine_run(
        self: &Arc<Self>,
        query: &'static str,
        params: impl Params + Send + 'static,
    ) {
        let run = move |files: &Files| {
            files.machine_exec_log(query, params);
            Ok(())
        };
        self.or_log("machine exec error", self.machine_locked(run).await);
    }
}

impl MachineStore {
    pub fn setting(&self, key: &str) -> Option<String> {
        self.0.machine_settings.read().get(key).cloned()
    }

    pub fn all_settings(&self) -> BTreeMap<String, String> {
        self.0.machine_settings.read().clone()
    }

    pub async fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let (key, value) = (key.to_string(), value.to_string());
        self.0
            .machine_locked(move |files| files.set_machine_setting(&key, &value, Vec::new()))
            .await
    }

    pub async fn delete_setting(&self, key: &str) -> Result<()> {
        let key = key.to_string();
        self.0
            .machine_locked(move |files| files.delete_machine_setting(&key, Vec::new()))
            .await
    }
}
