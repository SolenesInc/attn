//! What the store reads out of mirror.db and how it empties it. attn-schema makes, checks and rebuilds the file.

use std::collections::{BTreeMap, HashSet};

use attn_protocol::SessionID;
use rusqlite::{Connection, OptionalExtension};

use crate::error::{Doing, Result};
use crate::outpost_copy::{APPROVAL_RULES, SESSIONS, SETTINGS, TERMINAL_BINDINGS};
use crate::sql::Sql;

pub const MIRROR_DB_FILE_NAME: &str = "mirror.db";

pub(crate) struct MirrorTable {
    pub name: &'static str,
    /// The table's name in a copied row. What runs of a session is not copied: the outpost writes it.
    pub copy_table: Option<&'static str>,
    pub primary_key: &'static str,
}

pub(crate) const MIRROR_TABLES: [MirrorTable; 5] = [
    MirrorTable {
        name: "terminal_bindings",
        copy_table: Some(TERMINAL_BINDINGS),
        primary_key: "terminal_id",
    },
    MirrorTable {
        name: "session_runtime",
        copy_table: None,
        primary_key: "session_id",
    },
    MirrorTable {
        name: "sessions",
        copy_table: Some(SESSIONS),
        primary_key: "id",
    },
    MirrorTable {
        name: "approval_rules",
        copy_table: Some(APPROVAL_RULES),
        primary_key: "id",
    },
    MirrorTable {
        name: "settings",
        copy_table: Some(SETTINGS),
        primary_key: "key",
    },
];

/// What the store remembers of the mirror. It chooses the file that a session is read from.
#[derive(Default)]
pub(crate) struct MirrorState {
    /// Whether this machine has a mirror.db.
    pub exists: bool,
    pub home_id: String,
    pub sessions: HashSet<SessionID>,
    pub runtimes: HashSet<SessionID>,
    pub settings: BTreeMap<String, String>,
    pub has_data: bool,
}

impl MirrorState {
    pub fn has_session(&self, id: &str) -> bool {
        self.has_data && self.sessions.contains(id)
    }

    pub fn has_runtime(&self, id: &str) -> bool {
        self.has_data && (self.sessions.contains(id) || self.runtimes.contains(id))
    }

    pub fn mark_runtime(&mut self, id: &str) {
        self.runtimes.insert(id.into());
        self.has_data = true;
    }

    pub fn has_setting(&self, key: &str) -> bool {
        !self.home_id.is_empty() && self.settings.contains_key(key)
    }

    /// The settings that were copied from this home, or nothing when the copy is of another.
    pub fn settings_of(&self, home: &str) -> Option<&BTreeMap<String, String>> {
        (self.exists && self.home_id == home).then_some(&self.settings)
    }
}

pub(crate) fn load_mirror_state(mirror: &Connection) -> Result<MirrorState> {
    let home_id: Option<String> = mirror
        .value("SELECT home_id FROM mirror_meta WHERE singleton = 1", [])
        .optional()
        .doing(|| "read mirror meta")?;
    let sessions: Vec<SessionID> = mirror
        .column("SELECT id FROM sessions", [])
        .doing(|| "read mirror sessions")?;
    let runtimes: Vec<SessionID> = mirror
        .column("SELECT session_id FROM session_runtime", [])
        .doing(|| "read mirror session runtime")?;
    let setting = |row: &rusqlite::Row| {
        Ok((
            row.get(0)?,
            row.get::<_, Option<String>>(1)?.unwrap_or_default(),
        ))
    };
    let settings = mirror
        .all("SELECT key, value FROM settings", [], setting)
        .doing(|| "read mirror settings")?;
    let rules_or_bindings: bool = mirror.value(
        "SELECT EXISTS(SELECT 1 FROM approval_rules) OR EXISTS(SELECT 1 FROM terminal_bindings)",
        [],
    )?;
    let mut state = MirrorState {
        exists: true,
        home_id: home_id.unwrap_or_default(),
        sessions: sessions.into_iter().collect(),
        runtimes: runtimes.into_iter().collect(),
        settings: settings.into_iter().collect(),
        has_data: rules_or_bindings,
    };
    state.has_data |= !state.home_id.is_empty()
        || !state.sessions.is_empty()
        || !state.runtimes.is_empty()
        || !state.settings.is_empty();
    Ok(state)
}

pub(crate) fn wipe_mirror(tx: &Connection) -> rusqlite::Result<()> {
    for table in MIRROR_TABLES {
        tx.exec(&format!("DELETE FROM {}", table.name), [])?;
    }
    tx.exec("DELETE FROM mirror_meta", []).map(drop)
}
