use std::time::SystemTime;

use attn_rt::bus::Event;
use attn_rt::golang;
use rusqlite::params;

use super::{Result, Store, StoreError, append_facts};

/// What the event log tells the user. Go's record has more fields, which wait for the notifications to be converted.
pub struct Notification {
    pub kind: &'static str,
    pub severity: &'static str,
    pub title: String,
    pub body: String,
    pub detail: String,
    pub source_kind: &'static str,
    pub source_id: String,
}

impl Store {
    pub async fn add_notification(
        &self,
        added: Notification,
        now: SystemTime,
        created_fact: &'static str,
    ) -> Result<()> {
        let id = uuid::Uuid::new_v4().to_string();
        let written = self.home.write(move |tx| {
            tx.execute(
                "INSERT INTO notifications (id, kind, severity, title, body, detail, trigger, impact, cause, diagnostic, actions_json, source_kind, source_id, profile_id, created_at, read_at)
                 VALUES (?, ?, ?, ?, ?, ?, '', '', '', '', 'null', ?, ?, '', ?, '')",
                params![id, added.kind, added.severity, added.title, added.body, added.detail, added.source_kind, added.source_id, golang::sortable(now)],
            )?;
            append_facts(tx, &[Event::new(created_fact, &id)])?;
            Ok::<_, StoreError>(())
        });
        written
            .await
            .map_err(|err| StoreError::Db(format!("store: add notification: {err}")))
    }
}
