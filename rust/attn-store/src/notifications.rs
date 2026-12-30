use std::time::SystemTime;

use attn_protocol::SessionID;
use attn_rt::bus::Event;
use attn_rt::{from_json, gojson, golang, to_json};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::bus;
use crate::error::{Doing, Result, StoreError};
use crate::sql::{Row, Sql};
use crate::store::Store;
use crate::timestamps::parse_store_time;

const NOTIFICATIONS_SEEN_BY: &str = "profile_id IN ('', ?)";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NotificationSeverity {
    #[default]
    Info,
    Warning,
    Critical,
}

impl NotificationSeverity {
    /// Any text that names no other severity is Info.
    #[must_use]
    pub fn normalize(raw: &str) -> NotificationSeverity {
        match golang::text::to_lower(raw.trim()).as_str() {
            "warning" => NotificationSeverity::Warning,
            "critical" => NotificationSeverity::Critical,
            _ => NotificationSeverity::Info,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            NotificationSeverity::Info => "info",
            NotificationSeverity::Warning => "warning",
            NotificationSeverity::Critical => "critical",
        }
    }
}

#[derive(Debug, Clone)]
pub struct NotificationRecord {
    pub id: String,
    pub kind: String,
    pub severity: NotificationSeverity,
    pub title: String,
    pub body: String,
    pub detail: String,
    pub trigger: String,
    pub impact: String,
    pub cause: String,
    pub diagnostic: String,
    /// Go's nil and empty slices, which are stored differently.
    pub actions: Option<Vec<NotificationAction>>,
    pub source_kind: String,
    pub source_id: String,
    pub profile_id: String,
    pub created_at: SystemTime,
    /// Go's zero time while unread.
    pub read_at: SystemTime,
}

impl Default for NotificationRecord {
    fn default() -> NotificationRecord {
        NotificationRecord {
            id: String::new(),
            kind: String::new(),
            severity: NotificationSeverity::Info,
            title: String::new(),
            body: String::new(),
            detail: String::new(),
            trigger: String::new(),
            impact: String::new(),
            cause: String::new(),
            diagnostic: String::new(),
            actions: None,
            source_kind: String::new(),
            source_id: String::new(),
            profile_id: String::new(),
            created_at: golang::zero_time(),
            read_at: golang::zero_time(),
        }
    }
}

from_json! {
    #[derive(Clone, PartialEq, Serialize)]
    pub struct NotificationAction {
        pub kind: String,
        pub label: String,
        pub target_id: SessionID,
        /// An RFC 3339 time, or nothing.
        #[serde(skip_serializing_if = "String::is_empty")]
        pub due_at: String,
    }
}

to_json!(NotificationAction);

fn insert_notification_tx(
    x: &Connection,
    insert: &str,
    mut rec: NotificationRecord,
    now: SystemTime,
    created_fact: &str,
) -> Result<(NotificationRecord, bool)> {
    rec.created_at = now;
    rec.read_at = golang::zero_time();
    let actions_json = golang::json(&rec.actions).doing(|| "store: encode notification actions")?;
    let query = format!(
        "{insert} INTO notifications (id, kind, severity, title, body, detail, trigger, impact, cause, diagnostic, actions_json, source_kind, source_id, profile_id, created_at, read_at)
		 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, '')"
    );
    let inserted = x
        .exec(
            &query,
            params![
                rec.id,
                rec.kind,
                rec.severity.as_str(),
                rec.title,
                rec.body,
                rec.detail,
                rec.trigger,
                rec.impact,
                rec.cause,
                rec.diagnostic,
                actions_json,
                rec.source_kind,
                rec.source_id,
                rec.profile_id,
                golang::sortable(rec.created_at),
            ],
        )
        .doing(|| "store: add notification")?;
    if inserted == 1 && !created_fact.is_empty() {
        bus::append(x, &[Event::new(created_fact, &rec.id)], now)
            .doing(|| "store: add notification")?;
    }
    Ok((rec, inserted == 1))
}

fn scan_notification_row(row: &Row) -> Result<NotificationRecord> {
    let text = |column| row.get(column);
    let moment = |stored: String| parse_store_time(&stored).unwrap_or_else(golang::zero_time);
    let mut rec = NotificationRecord {
        id: text(0)?,
        kind: text(1)?,
        title: text(3)?,
        body: text(4)?,
        detail: text(5)?,
        trigger: text(6)?,
        impact: text(7)?,
        cause: text(8)?,
        diagnostic: text(9)?,
        source_kind: text(11)?,
        source_id: text(12)?,
        profile_id: text(13)?,
        ..NotificationRecord::default()
    };
    let (severity, actions_json) = (text(2)?, text(10)?);
    let (created, read) = (text(14)?, text(15)?);
    if !actions_json.is_empty() {
        rec.actions =
            gojson::parse(actions_json.as_bytes()).doing(|| "decode notification actions")?;
    }
    rec.severity = NotificationSeverity::normalize(&severity);
    rec.created_at = moment(created);
    rec.read_at = moment(read);
    Ok(rec)
}

impl Store {
    /// Keeps the notification under a new id. An empty `created_fact` appends no event.
    pub async fn add_notification(
        &self,
        mut rec: NotificationRecord,
        now: SystemTime,
        created_fact: &str,
    ) -> Result<NotificationRecord> {
        rec.id = uuid::Uuid::new_v4().to_string();
        let (rec, _) = self
            .insert_notification("INSERT", rec, now, created_fact)
            .await?;
        Ok(rec)
    }

    /// The flag is false when a notification has the id already, which then stays as it is.
    pub async fn ensure_notification(
        &self,
        rec: NotificationRecord,
        now: SystemTime,
        created_fact: &str,
    ) -> Result<(NotificationRecord, bool)> {
        if rec.id.is_empty() {
            return Err(StoreError::new("store: ensure notification needs an id"));
        }
        self.insert_notification("INSERT OR IGNORE", rec, now, created_fact)
            .await
    }

    async fn insert_notification(
        &self,
        insert: &'static str,
        rec: NotificationRecord,
        now: SystemTime,
        created_fact: &str,
    ) -> Result<(NotificationRecord, bool)> {
        let created_fact = created_fact.to_string();
        self.0
            .unlocked_write(move |files| {
                let tx = files.begin().doing(|| "store: add notification")?;
                let added = insert_notification_tx(&tx, insert, rec, now, &created_fact)?;
                tx.commit().doing(|| "store: add notification")?;
                Ok(added)
            })
            .await
    }

    /// Like `ensure_notification`, but a read notification with the id is replaced.
    pub async fn raise_notification(
        &self,
        rec: NotificationRecord,
        now: SystemTime,
        created_fact: &str,
    ) -> Result<(NotificationRecord, bool)> {
        if rec.id.is_empty() {
            return Err(StoreError::new("store: raise notification needs an id"));
        }
        let created_fact = created_fact.to_string();
        self.0
            .unlocked_write(move |files| {
                let failed = format!("store: raise notification {}", rec.id);
                let tx = files.begin().doing(|| &failed)?;
                tx.exec(
                    "DELETE FROM notifications WHERE id = ? AND read_at != ''",
                    [&rec.id],
                )
                .doing(|| &failed)?;
                let raised =
                    insert_notification_tx(&tx, "INSERT OR IGNORE", rec, now, &created_fact)?;
                tx.commit().doing(|| &failed)?;
                Ok(raised)
            })
            .await
    }

    /// The profile's notifications and those of no profile, newest first.
    pub(crate) async fn notifications(&self, profile_id: &str) -> Result<Vec<NotificationRecord>> {
        let profile_id = profile_id.to_string();
        self.0
            .unlocked_read(move |home| {
                let failed = || "store: list notifications";
                let query = format!(
                    "SELECT id, kind, severity, title, body, detail, trigger, impact, cause, diagnostic, actions_json, source_kind, source_id, profile_id, created_at, read_at
		 FROM notifications WHERE {NOTIFICATIONS_SEEN_BY} ORDER BY created_at DESC, id DESC"
                );
                let mut query = home.prepare_cached(&query).doing(failed)?;
                let mut rows = query.query([&profile_id]).doing(failed)?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    out.push(scan_notification_row(&Row::of(row)).doing(|| "store: scan notification")?);
                }
                Ok(out)
            })
            .await
    }

    pub(crate) async fn unread_notification_count(&self, profile_id: &str) -> Result<i64> {
        let profile_id = profile_id.to_string();
        self.0
            .unlocked_read(move |home| {
                let query = format!(
                    "SELECT COUNT(*) FROM notifications WHERE read_at = '' AND {NOTIFICATIONS_SEEN_BY}"
                );
                home.value(&query, [&profile_id])
                    .doing(|| "store: unread notification count")
            })
            .await
    }

    /// How many are unread and critical, and the title of the newest of them.
    pub(crate) async fn unread_critical_notifications(
        &self,
        profile_id: &str,
    ) -> Result<(i64, String)> {
        let profile_id = profile_id.to_string();
        self.0
            .unlocked_read(move |home| {
                let critical = NotificationSeverity::Critical.as_str();
                let query = format!(
                    "SELECT COUNT(*),
		        COALESCE((SELECT title FROM notifications
		                  WHERE read_at = '' AND severity = ? AND {NOTIFICATIONS_SEEN_BY}
		                  ORDER BY created_at DESC, id DESC LIMIT 1), '')
		 FROM notifications WHERE read_at = '' AND severity = ? AND {NOTIFICATIONS_SEEN_BY}"
                );
                let args = params![critical, profile_id, critical, profile_id];
                home.one(&query, args, |row| Ok((row.get(0)?, row.get(1)?)))
                    .doing(|| "store: unread critical notifications")
            })
            .await
    }

    /// Marks it read and takes its actions away. False when that changed nothing.
    pub async fn resolve_notification(
        &self,
        id: &str,
        now: SystemTime,
        read_fact: &str,
    ) -> Result<bool> {
        let (id, read_fact) = (id.to_string(), read_fact.to_string());
        self.0
            .unlocked_write(move |files| {
                let failed = || format!("store: resolve notification {id}");
                let tx = files.begin().doing(failed)?;
                let resolved = tx
                    .exec(
                        "UPDATE notifications SET actions_json = '[]', read_at = CASE WHEN read_at = '' THEN ? ELSE read_at END
		 WHERE id = ? AND (read_at = '' OR actions_json NOT IN ('[]', 'null'))",
                        params![golang::sortable(now), id],
                    )
                    .doing(failed)?;
                if resolved > 0 && !read_fact.is_empty() {
                    bus::append(&tx, &[Event::new(&read_fact, &id)], now).doing(failed)?;
                }
                tx.commit().doing(failed)?;
                Ok(resolved > 0)
            })
            .await
    }

    /// None when no notification has that id.
    pub async fn notification(&self, id: &str) -> Result<Option<NotificationRecord>> {
        let id = id.to_string();
        self.0
            .unlocked_read(move |home| {
                let failed = || format!("store: get notification {id}");
                let query = "SELECT id, kind, severity, title, body, detail, trigger, impact, cause, diagnostic, actions_json, source_kind, source_id, profile_id, created_at, read_at
		 FROM notifications WHERE id = ?";
                let found = home
                    .one(query, [&id], |row| Ok(scan_notification_row(row)))
                    .optional()
                    .doing(failed)?;
                found.transpose().doing(failed)
            })
            .await
    }

    /// False when the profile has no unread notification with that id.
    pub(crate) async fn mark_notification_read(
        &self,
        profile_id: &str,
        id: &str,
        now: SystemTime,
        read_fact: &str,
    ) -> Result<bool> {
        let (profile_id, id) = (profile_id.to_string(), id.to_string());
        let read_fact = read_fact.to_string();
        self.0
            .unlocked_write(move |files| {
                let failed = || format!("store: mark notification read {id}");
                let tx = files.begin().doing(failed)?;
                let query = format!(
                    "UPDATE notifications SET read_at = ? WHERE id = ? AND read_at = '' AND {NOTIFICATIONS_SEEN_BY}"
                );
                let marked = tx
                    .exec(&query, params![golang::sortable(now), id, profile_id])
                    .doing(failed)?;
                if marked > 0 && !read_fact.is_empty() {
                    bus::append(&tx, &[Event::new(&read_fact, &id)], now).doing(failed)?;
                }
                tx.commit().doing(failed)?;
                Ok(marked > 0)
            })
            .await
    }

    /// The ids of those that were unread.
    pub(crate) async fn mark_all_notifications_read(
        &self,
        profile_id: &str,
        now: SystemTime,
        read_fact: &str,
    ) -> Result<Vec<String>> {
        let (profile_id, read_fact) = (profile_id.to_string(), read_fact.to_string());
        self.0
            .unlocked_write(move |files| {
                let failed = || "store: mark all notifications read";
                let tx = files.begin().doing(failed)?;
                let query = format!(
                    "UPDATE notifications SET read_at = ? WHERE read_at = '' AND {NOTIFICATIONS_SEEN_BY} RETURNING id"
                );
                let args = params![golang::sortable(now), profile_id];
                let ids = tx
                    .all(&query, args, |row| row.get(0))
                    .doing(failed)?;
                bus::append_facts_for_ids(&tx, &read_fact, &ids, now).doing(failed)?;
                tx.commit().doing(failed)?;
                Ok(ids)
            })
            .await
    }
}
