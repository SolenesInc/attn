use std::time::SystemTime;

use attn_foundation::who::Address;
use attn_garden::inbox;
use attn_protocol::{
    AttachmentOwner, QuickCaptureMailbox, QuickCaptureRecord, QuickCaptureSendMessage,
};
use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use crate::attachments::{commit_attachments, committed_attachments};
use crate::error::{Doing, Kind, Result, StoreError};
use crate::inbox::put_inbox;
use crate::sql::{Row, Sql};
use crate::store::Store;

const QUICK_CAPTURE_SELECT: &str = "SELECT u.id,u.mailbox_kind,u.mailbox_member_id,u.mailbox_session_id,u.body,u.created_at,COALESCE(i.read_at,''),u.submission->>'$.module'
 FROM quick_captures u LEFT JOIN inbox_items i ON i.id=u.inbox_item_id AND i.kind='quick_capture'";

pub fn quick_capture_inbox_id(profile: &str, capture_id: &str) -> String {
    let name = format!("{profile}:{capture_id}");
    Uuid::new_v5(&Uuid::NAMESPACE_OID, name.as_bytes()).to_string()
}

fn quick_capture_submission(msg: &QuickCaptureSendMessage) -> Result<String> {
    let mut msg = msg.clone();
    msg.request_id = None;
    msg.profile_id = None;
    msg.sender_token = None;
    msg.cmd = "quick_capture_send".to_string();
    Ok(golang::json(&msg)?)
}

fn owner(capture_id: &str) -> AttachmentOwner {
    AttachmentOwner {
        kind: attn_protocol::AttachmentOwnerKind::QuickCapture,
        id: capture_id.to_string(),
    }
}

fn different_payload(capture_id: &str) -> StoreError {
    StoreError::new(format!(
        "capture_id {capture_id} already saved with a different payload"
    ))
}

fn saved_submission(conn: &Connection, profile: &str, capture_id: &str) -> Result<Option<String>> {
    let query = "SELECT submission FROM quick_captures WHERE profile_id=? AND id=?";
    Ok(conn.value(query, [profile, capture_id]).optional()?)
}

fn some_text(text: String) -> Option<String> {
    Some(text).filter(|text| !text.is_empty())
}

fn scan_quick_capture(row: &Row) -> rusqlite::Result<QuickCaptureRecord> {
    Ok(QuickCaptureRecord {
        id: row.get(0)?,
        mailbox: QuickCaptureMailbox {
            kind: attn_protocol::QuickCaptureMailboxKind::from_wire(row.get::<String>(1)?),
            member_id: some_text(row.get(2)?),
            session_id: some_text(row.get(3)?).map(attn_protocol::SessionID::new),
        },
        content: row.get(4)?,
        created_at: row.get(5)?,
        read_at: some_text(row.get(6)?),
        module: row.get(7)?,
        ..QuickCaptureRecord::default()
    })
}

fn quick_capture_record(conn: &Connection, profile: &str, id: &str) -> Result<QuickCaptureRecord> {
    let query = format!("{QUICK_CAPTURE_SELECT} WHERE u.profile_id=? AND u.id=?");
    let found = conn
        .one(&query, [profile, id], scan_quick_capture)
        .optional()?;
    let mut record = found
        .ok_or_else(|| StoreError::of(Kind::QuickCaptureNotFound, "quick capture not found"))?;
    record.attachments = committed_attachments(conn, profile, &owner(id))?;
    Ok(record)
}

impl Store {
    /// Whether the capture is already saved. It is an error to send its id again with another payload.
    pub(crate) async fn quick_capture_replay(
        &self,
        profile: &str,
        msg: QuickCaptureSendMessage,
    ) -> Result<bool> {
        let profile = profile.to_string();
        self.0
            .read(move |files| {
                let Some(saved) = saved_submission(files.home(), &profile, &msg.capture_id)? else {
                    return Ok(false);
                };
                if saved != quick_capture_submission(&msg)? {
                    return Err(different_payload(&msg.capture_id));
                }
                Ok(true)
            })
            .await
    }

    pub(crate) async fn save_quick_capture(
        &self,
        profile: &str,
        msg: QuickCaptureSendMessage,
        to: Address,
        at: SystemTime,
    ) -> Result<()> {
        let profile = profile.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                if let Some(prior) = saved_submission(&tx, &profile, &msg.capture_id)? {
                    if prior != quick_capture_submission(&msg)? {
                        return Err(different_payload(&msg.capture_id));
                    }
                    return Ok(());
                }
                let capture = &msg.capture_id;
                commit_attachments(&tx, &profile, &owner(capture), &msg.attachment_ids)?;
                let inbox_id = quick_capture_inbox_id(&profile, capture);
                let session = msg.mailbox.session_id.as_ref().map(ToString::to_string);
                tx.exec(
                    "INSERT INTO quick_captures(profile_id,id,inbox_item_id,submission,mailbox_kind,mailbox_member_id,mailbox_session_id,body,created_at) VALUES(?,?,?,?,?,?,?,?,?)",
                    params![
                        profile,
                        capture,
                        inbox_id,
                        quick_capture_submission(&msg)?,
                        msg.mailbox.kind.as_str(),
                        msg.mailbox.member_id.as_deref().unwrap_or_default(),
                        session.unwrap_or_default(),
                        msg.content,
                        golang::sortable(at)
                    ],
                )?;
                let item = inbox::Item {
                    id: inbox_id,
                    to,
                    kind: inbox::QUICK_CAPTURE.to_string(),
                    text: msg.content.clone(),
                    hint: String::new(),
                    source: capture.clone(),
                    key: String::new(),
                    notice: None,
                };
                put_inbox(&tx, &item, at)?;
                Ok(tx.commit()?)
            })
            .await
    }

    pub(crate) async fn quick_capture(
        &self,
        profile: &str,
        id: &str,
    ) -> Result<QuickCaptureRecord> {
        let (profile, id) = (profile.to_string(), id.to_string());
        self.0
            .read(move |files| quick_capture_record(files.home(), &profile, &id))
            .await
    }

    /// The captures for crew members, the newest first, and the cursor of the next page.
    pub(crate) async fn quick_captures(
        &self,
        profile: &str,
        limit: i64,
        cursor: &str,
    ) -> Result<(Vec<QuickCaptureRecord>, Option<String>)> {
        let (profile, cursor) = (profile.to_string(), cursor.to_string());
        self.0
            .read(move |files| {
                if limit <= 0 {
                    return Err(StoreError::new(format!(
                        "quick_capture_list limit must be positive, asked for {limit}"
                    )));
                }
                let conn = files.home();
                let mut filter = " WHERE profile_id=? AND mailbox_kind!='session'".to_string();
                let mut args: Vec<&dyn rusqlite::ToSql> = vec![&profile];
                let created: String;
                if !cursor.is_empty() {
                    let query = "SELECT created_at FROM quick_captures WHERE profile_id=? AND id=?";
                    created = conn.value(query, [&profile, &cursor]).doing(|| {
                        format!("invalid quick capture cursor {}", golang::quote(&cursor))
                    })?;
                    filter.push_str(" AND (created_at < ? OR (created_at = ? AND id < ?))");
                    args.extend([&created as &dyn rusqlite::ToSql, &created, &cursor]);
                }
                args.push(&limit);
                let query = format!(
                    "SELECT id FROM quick_captures{filter} ORDER BY created_at DESC,id DESC LIMIT ?"
                );
                let ids: Vec<String> = conn.column(&query, args.as_slice())?;
                let mut result = Vec::with_capacity(ids.len());
                for id in ids {
                    result.push(quick_capture_record(conn, &profile, &id)?);
                }
                let mut next = None;
                if let Some(last) = result.last().filter(|_| result.len() as i64 == limit) {
                    let query = "SELECT EXISTS(SELECT 1 FROM quick_captures WHERE profile_id=? AND (created_at < ? OR (created_at = ? AND id < ?)))";
                    let args = [&profile, &last.created_at, &last.created_at, &last.id];
                    if conn.value(query, args)? {
                        next = Some(last.id.clone());
                    }
                }
                Ok((result, next))
            })
            .await
    }
}
