use attn_foundation::setting::DELEGATION_ROUTING;
use attn_rt::bus::{Event, log};
use attn_rt::docstore::collection_in;
use attn_rt::golang::{self, quote};
use attn_schema::outpost_rekey::rekey_outpost_references;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::error::{Result, StoreError};
use crate::files::Files;
use crate::home_store::read_settings;
use crate::machine_store::read_machine_settings;
use crate::mirror_db::load_mirror_state;
use crate::session_routings::{RoutingFacts, forget_lost_routings};
use crate::sql::{Row, Sql};
use crate::store::{Shared, Store};

pub const TRANSPORT_REVERSE: &str = "reverse";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Machine {
    pub id: String,
    pub name: String,
    pub transport: String,
    pub destination: String,
    pub host_key: String,
    pub daemon_id: String,
    pub home: String,
    pub platform: String,
    pub added_at: String,
    pub projects_directory: String,
    pub groups: Vec<String>,
}

impl Machine {
    pub fn reverse(&self) -> bool {
        self.transport == TRANSPORT_REVERSE
    }
}

/// What a pin under a new machine id moved, for the daemon to tell of.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct OutpostRekey {
    pub sessions: bool,
    pub asks: bool,
    pub settings: bool,
    pub garden_dispatches: bool,
    pub garden_beds: bool,
    pub desktop_profiles: Vec<String>,
}

pub(crate) fn outpost_write_result(id: &str, changed: rusqlite::Result<usize>) -> Result<()> {
    match changed? {
        0 => Err(StoreError::new(format!(
            "outpost {} does not exist",
            quote(id)
        ))),
        _ => Ok(()),
    }
}

fn no_outpost(id: &str) -> StoreError {
    StoreError::new(format!("outpost {} does not exist", quote(id)))
}

pub(crate) fn read_groups(text: &str) -> Result<Vec<String>> {
    let groups: Option<Vec<Option<String>>> = serde_json::from_str(text)
        .map_err(|err| StoreError::new(format!("read machine groups {}: {err}", quote(text))))?;
    let groups = groups.unwrap_or_default();
    Ok(groups.into_iter().map(Option::unwrap_or_default).collect())
}

fn outpost(row: &Row) -> rusqlite::Result<(Machine, String)> {
    let machine = Machine {
        id: row.get(0)?,
        name: row.get(1)?,
        transport: row.get(2)?,
        destination: row.get(3)?,
        host_key: row.get(4)?,
        daemon_id: row.get(5)?,
        home: row.get(6)?,
        platform: row.get(7)?,
        added_at: row.get(8)?,
        projects_directory: row.get(9)?,
        groups: Vec::new(),
    };
    Ok((machine, row.get(10)?))
}

fn own_machine(row: &Row) -> rusqlite::Result<(Machine, String)> {
    let machine = Machine {
        id: row.get(0)?,
        name: row.get(1)?,
        transport: row.get(2)?,
        added_at: row.get(3)?,
        ..Machine::default()
    };
    Ok((machine, row.get(4)?))
}

fn with_groups((machine, groups): (Machine, String)) -> Result<Machine> {
    Ok(Machine {
        groups: read_groups(&groups)?,
        ..machine
    })
}

impl Shared {
    /// Go's StoredHost: a session that names no machine runs on this one.
    pub(crate) fn stored_host(&self, host: Option<&str>) -> String {
        match host {
            None | Some("") => self.machine_id.clone(),
            Some(host) => host.into(),
        }
    }
}

impl Files<'_> {
    fn follow_forgotten_routing(&self, homes_forgotten: bool) {
        if homes_forgotten {
            let mut settings = self.store.home_settings.write();
            settings.remove(&*DELEGATION_ROUTING.key);
        }
    }

    fn reload_settings(&self) -> Result<()> {
        let home = read_settings(self.home())?;
        *self.store.home_settings.write() = home;
        self.under_machine_lock(|| -> Result<()> {
            let machine = read_machine_settings(self.machine())?;
            *self.store.machine_settings.write() = machine;
            Ok(())
        })?;
        if let Some(mirror) = self.mirror_file() {
            let state = load_mirror_state(mirror)?;
            *self.store.mirror.write() = state;
        }
        Ok(())
    }
}

impl Store {
    /// The machine as the wire names it: none for this one.
    pub fn wire_host(&self, machine: &str) -> Option<String> {
        let other = !machine.is_empty() && machine != self.machine_id();
        other.then(|| machine.to_string())
    }

    /// The machine as the rows name it, for one that the wire names or leaves out.
    pub fn stored_host(&self, host: Option<&str>) -> String {
        self.0.stored_host(host)
    }

    /// `facts_for_id` answers with the facts to log about the machine's new id.
    pub async fn add_outpost(
        &self,
        name: &str,
        destination: &str,
        facts_for_id: impl FnOnce(&str) -> Vec<Event> + Send + 'static,
    ) -> Result<Machine> {
        let now = self.0.clock.wall();
        let row = Machine {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            transport: "ssh".into(),
            destination: destination.into(),
            added_at: golang::rfc3339_nano(now),
            ..Machine::default()
        };
        let add = move |files: &mut Files| {
            let tx = files.begin()?;
            tx.exec(
                "INSERT INTO machines (id,name,transport,destination,added_at) VALUES (?,?,'ssh',?,?)",
                params![row.id, row.name, row.destination, row.added_at],
            )?;
            let facts = facts_for_id(&row.id);
            log::append(&tx, &facts, now)?;
            tx.commit()?;
            Ok(row)
        };
        self.0.locked(add).await
    }

    pub async fn add_reverse_machine(
        &self,
        id: &str,
        name: &str,
        host_key: &str,
        daemon_id: &str,
        facts: Vec<Event>,
    ) -> Result<Machine> {
        let now = self.0.clock.wall();
        let stamp = golang::rfc3339_nano(now);
        let row = Machine {
            id: id.into(),
            name: name.into(),
            transport: TRANSPORT_REVERSE.into(),
            host_key: host_key.into(),
            daemon_id: daemon_id.into(),
            added_at: stamp,
            ..Machine::default()
        };
        let add = move |files: &mut Files| {
            let tx = files.begin()?;
            tx.exec(
                "INSERT INTO machines (id,name,transport,host_key,daemon_id,added_at,paired_at) VALUES (?,?,'reverse',?,?,?,?)",
                params![row.id, row.name, row.host_key, row.daemon_id, row.added_at, row.added_at],
            )?;
            log::append(&tx, &facts, now)?;
            tx.commit()?;
            Ok(row)
        };
        self.0.locked(add).await
    }

    pub async fn self_machine(&self) -> Result<Machine> {
        let own = move |home: &Connection| {
            let query =
                "SELECT id,name,transport,added_at,groups FROM machines WHERE transport = 'self'";
            with_groups(home.one(query, [], own_machine)?)
        };
        self.0.unlocked_read(own).await
    }

    pub async fn list_outposts(&self) -> Result<Vec<Machine>> {
        let list = move |home: &Connection| {
            let query = "SELECT id,name,transport,destination,COALESCE(host_key,''),COALESCE(daemon_id,''),COALESCE(home,''),COALESCE(platform,''),added_at,projects_directory,groups FROM machines WHERE transport != 'self' ORDER BY added_at,id";
            let rows = home.all(query, [], outpost)?;
            rows.into_iter().map(with_groups).collect()
        };
        self.0.unlocked_read(list).await
    }

    pub async fn set_machine_groups(
        &self,
        id: &str,
        groups: Vec<String>,
        facts: Vec<Event>,
        routing_facts: RoutingFacts,
    ) -> Result<()> {
        let id = id.to_string();
        let encoded = golang::json(&groups)?;
        let set = move |files: &mut Files| {
            let now = files.store.clock.wall();
            let tx = files.begin()?;
            let changed = tx.exec("UPDATE machines SET groups=? WHERE id=?", [&encoded, &id]);
            outpost_write_result(&id, changed)?;
            let homes_forgotten = forget_lost_routings(&tx, routing_facts, now)?;
            log::append(&tx, &facts, now)?;
            tx.commit()?;
            files.follow_forgotten_routing(homes_forgotten);
            Ok(())
        };
        self.0.locked(set).await
    }

    /// Pins the outpost `id` to the key and daemon it showed, under `machine_id` when that is not empty.
    pub async fn pin_outpost(
        &self,
        id: &str,
        machine_id: &str,
        host_key: &str,
        daemon_id: &str,
        facts: Vec<Event>,
    ) -> Result<OutpostRekey> {
        let now = self.0.clock.wall();
        let machine_id = if machine_id.is_empty() {
            id
        } else {
            machine_id
        };
        let (id, machine_id) = (id.to_string(), machine_id.to_string());
        let (host_key, daemon_id) = (host_key.to_string(), daemon_id.to_string());
        let pin = move |files: &mut Files| {
            let tx = files.begin()?;
            let changed = tx.exec(
                "UPDATE machines SET id=?,host_key=?,daemon_id=?,paired_at=? WHERE id=? AND transport != 'self'",
                params![machine_id, host_key, daemon_id, golang::rfc3339_nano(now), id],
            );
            outpost_write_result(&id, changed)?;
            let moved = match machine_id == id {
                true => Default::default(),
                false => rekey_outpost_references(&tx, &id, &machine_id, &golang::sortable(now))
                    .map_err(|err| StoreError::new(err.to_string()))?,
            };
            let mut rewritten = Vec::new();
            for (name, changed) in [
                ("dispatches", moved.garden_dispatches),
                ("beds", moved.garden_beds),
            ] {
                if changed {
                    rewritten.extend(collection_in(&tx, "core/garden", name)?);
                }
            }
            log::append(&tx, &facts, now)?;
            tx.commit()?;
            if moved.sessions {
                files.store.writes.count_sessions();
            }
            if !moved.desktop_profiles.is_empty() {
                files.store.profiles.count_change();
            }
            for collection in &rewritten {
                files.store.documents.writing().reset(collection);
            }
            if moved.settings {
                files.reload_settings()?;
            }
            Ok(OutpostRekey {
                sessions: moved.sessions,
                asks: moved.asks,
                settings: moved.settings,
                garden_dispatches: moved.garden_dispatches,
                garden_beds: moved.garden_beds,
                desktop_profiles: moved.desktop_profiles,
            })
        };
        self.0.locked(pin).await
    }

    /// Whether the outpost's home or projects folder changed. An empty `home` keeps the one it has.
    pub async fn set_outpost_identity(
        &self,
        id: &str,
        home: &str,
        projects_directory: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let (id, home) = (id.to_string(), home.to_string());
        let projects_directory = projects_directory.to_string();
        let set = move |files: &mut Files| {
            let tx = files.begin()?;
            let query = "SELECT COALESCE(home,''), projects_directory FROM machines WHERE id=? AND transport != 'self'";
            let current = tx.one(query, [&id], |row| {
                Ok((row.get::<String>(0)?, row.get::<String>(1)?))
            });
            let Some((current_home, current_projects)) = current.optional()? else {
                return Err(no_outpost(&id));
            };
            let next_home = if home.is_empty() {
                &current_home
            } else {
                &home
            };
            if *next_home == current_home && projects_directory == current_projects {
                return Ok(false);
            }
            tx.exec(
                "UPDATE machines SET home=?, projects_directory=? WHERE id=? AND transport != 'self'",
                [next_home, &projects_directory, &id],
            )?;
            log::append(&tx, &facts, files.store.clock.wall())?;
            tx.commit()?;
            Ok(true)
        };
        self.0.locked(set).await
    }

    pub async fn set_outpost_projects_directory(
        &self,
        id: &str,
        folder: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        let folder = folder.to_string();
        self.update_outpost(id, facts, move |tx, id| {
            tx.exec(
                "UPDATE machines SET projects_directory=? WHERE id=? AND transport != 'self'",
                [&folder, id],
            )
        })
        .await
    }

    pub async fn set_outpost_platform(&self, id: &str, platform: &str) -> Result<()> {
        let (id, platform) = (id.to_string(), platform.to_string());
        let set = move |files: &Files| {
            let changed = files.home().exec(
                "UPDATE machines SET platform=? WHERE id=? AND transport != 'self'",
                [&platform, &id],
            );
            outpost_write_result(&id, changed)
        };
        self.0.unlocked_write(set).await
    }

    pub async fn clear_outpost_pins(&self, id: &str, facts: Vec<Event>) -> Result<()> {
        self.update_outpost(id, facts, |tx, id| {
            tx.exec(
                "UPDATE machines SET host_key=NULL,daemon_id=NULL,paired_at=NULL WHERE id=? AND transport != 'self'",
                [id],
            )
        })
        .await
    }

    pub async fn delete_outpost(
        &self,
        id: &str,
        facts: Vec<Event>,
        routing_facts: RoutingFacts,
    ) -> Result<()> {
        let id = id.to_string();
        let delete = move |files: &mut Files| {
            let tx = files.begin()?;
            let changed = tx.exec(
                "DELETE FROM machines WHERE id=? AND transport != 'self'",
                [&id],
            );
            outpost_write_result(&id, changed)?;
            for table in [
                "outpost_outbox",
                "file_activity",
                "recent_locations",
                "markdown_annotation_drafts",
                "repository_choices",
            ] {
                tx.exec(&format!("DELETE FROM {table} WHERE host=?"), [&id])?;
            }
            let now = files.store.clock.wall();
            let homes_forgotten = forget_lost_routings(&tx, routing_facts, now)?;
            log::append(&tx, &facts, now)?;
            tx.commit()?;
            files.follow_forgotten_routing(homes_forgotten);
            Ok(())
        };
        self.0.locked(delete).await
    }

    async fn update_outpost(
        &self,
        id: &str,
        facts: Vec<Event>,
        exec: impl FnOnce(&Connection, &str) -> rusqlite::Result<usize> + Send + 'static,
    ) -> Result<()> {
        let now = self.0.clock.wall();
        let id = id.to_string();
        let update = move |files: &mut Files| {
            let tx = files.begin()?;
            outpost_write_result(&id, exec(&tx, &id))?;
            log::append(&tx, &facts, now)?;
            Ok(tx.commit()?)
        };
        self.0.locked(update).await
    }
}
