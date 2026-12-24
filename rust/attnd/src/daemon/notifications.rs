use attn_rt::bus::{self, Event};
use attn_rt::golang;
use attn_store::{Result, StoreError};
use rusqlite::params;

use super::Daemon;

pub const NOTIFICATION_CREATED: &str = "notification.created";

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

impl Daemon {
    pub async fn add_notification(&self, added: Notification) -> Result<()> {
        let (id, now) = (uuid::Uuid::new_v4().to_string(), self.clock.wall());
        let database = self.store.database();
        let written = database.write(move |tx| {
            tx.execute(
                "INSERT INTO notifications (id, kind, severity, title, body, detail, trigger, impact, cause, diagnostic, actions_json, source_kind, source_id, profile_id, created_at, read_at)
                 VALUES (?, ?, ?, ?, ?, ?, '', '', '', '', 'null', ?, ?, '', ?, '')",
                params![id, added.kind, added.severity, added.title, added.body, added.detail, added.source_kind, added.source_id, golang::sortable(now)],
            )?;
            bus::log::append(tx, &[Event::new(NOTIFICATION_CREATED, &id)], now)?;
            Ok::<_, StoreError>(())
        });
        written
            .await
            .map_err(|err| err.context("store: add notification"))
    }
}
