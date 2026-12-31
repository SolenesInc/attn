use attn_protocol::{Attachment, AttachmentOwner};
use rusqlite::{Connection, OptionalExtension, Params, params};

use crate::error::{Kind, Result, StoreError};
use crate::sql::{Row, Sql};
use crate::store::Store;

pub const ATTACHMENT_STAGED: &str = "staged";
pub const ATTACHMENT_READY: &str = "ready";
pub const ATTACHMENT_COMMITTED: &str = "committed";
pub const ATTACHMENT_DISCARDED: &str = "discarded";

#[derive(Debug, Clone, Default)]
pub struct StoredAttachment {
    pub profile_id: String,
    pub owner: AttachmentOwner,
    pub attachment: Attachment,
    pub state: String,
}

const ATTACHMENT_SELECT: &str = "SELECT attachment_id,profile_id,owner_kind,owner_id,name,media_type,byte_count,state FROM attachments";

fn stored_attachment(row: &Row) -> rusqlite::Result<StoredAttachment> {
    Ok(StoredAttachment {
        attachment: Attachment {
            id: row.get(0)?,
            name: row.get(4)?,
            media_type: row.get(5)?,
            bytes: row.get(6)?,
        },
        profile_id: row.get(1)?,
        owner: AttachmentOwner {
            kind: attn_protocol::AttachmentOwnerKind::from_wire(row.get::<String>(2)?),
            id: row.get(3)?,
        },
        state: row.get(7)?,
    })
}

fn attachments_where(
    conn: &Connection,
    condition: &str,
    args: impl Params,
) -> rusqlite::Result<Vec<StoredAttachment>> {
    let query = format!("{ATTACHMENT_SELECT} {condition}");
    conn.all(&query, args, stored_attachment)
}

/// For what is sent with the attachments.
pub(crate) fn commit_attachments(
    tx: &Connection,
    profile: &str,
    owner: &AttachmentOwner,
    ids: &[String],
) -> Result<()> {
    for (position, id) in (0_i64..).zip(ids) {
        let found: Option<(String, String)> = tx
            .one(
                "SELECT name,state FROM attachments WHERE attachment_id=? AND profile_id=? AND owner_kind=? AND owner_id=?",
                params![id, profile, owner.kind.as_str(), owner.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((name, state)) = found else {
            return Err(StoreError::new(format!(
                "attachment {id} does not belong to {} {}",
                owner.kind, owner.id
            )));
        };
        if state != ATTACHMENT_READY {
            return Err(StoreError::new(format!(
                "attachment {id} ({}) is {state}, expected ready",
                attn_rt::golang::quote(&name)
            )));
        }
        tx.exec(
            "UPDATE attachments SET state='committed',position=? WHERE attachment_id=?",
            params![position, id],
        )?;
    }
    Ok(())
}

pub(crate) fn committed_attachments(
    conn: &Connection,
    profile: &str,
    owner: &AttachmentOwner,
) -> rusqlite::Result<Vec<Attachment>> {
    let query = "SELECT attachment_id,name,media_type,byte_count FROM attachments WHERE profile_id=? AND owner_kind=? AND owner_id=? AND state='committed' ORDER BY position,attachment_id";
    conn.all(
        query,
        params![profile, owner.kind.as_str(), owner.id],
        |row| {
            Ok(Attachment {
                id: row.get(0)?,
                name: row.get(1)?,
                media_type: row.get(2)?,
                bytes: row.get(3)?,
            })
        },
    )
}

impl Store {
    pub(crate) async fn attachment(&self, id: &str) -> Result<Option<StoredAttachment>> {
        let id = id.to_string();
        self.0
            .read(move |files| {
                let query = format!("{ATTACHMENT_SELECT} WHERE attachment_id=?");
                Ok(files
                    .home()
                    .one(&query, [id], stored_attachment)
                    .optional()?)
            })
            .await
    }

    pub(crate) async fn save_attachment(&self, saved: StoredAttachment) -> Result<()> {
        self.0
            .locked(move |files| {
                let StoredAttachment {
                    profile_id,
                    owner,
                    attachment,
                    state,
                } = saved;
                let changed = files.home().exec(
                    "INSERT INTO attachments(attachment_id,profile_id,owner_kind,owner_id,name,media_type,byte_count,state)
SELECT ?,?,?,?,?,?,?,?
WHERE ?!='ask' OR EXISTS(SELECT 1 FROM asks WHERE id=? AND answered_at='') OR EXISTS(SELECT 1 FROM attachments WHERE attachment_id=?)
ON CONFLICT(attachment_id) DO UPDATE SET media_type=excluded.media_type,byte_count=excluded.byte_count,state=excluded.state WHERE attachments.state NOT IN ('committed','discarded')",
                    params![attachment.id, profile_id, owner.kind.as_str(), owner.id, attachment.name, attachment.media_type, attachment.bytes, state,
                        owner.kind.as_str(), owner.id, attachment.id],
                )?;
                match changed {
                    0 => Err(StoreError::of(
                        Kind::AttachmentNotSaved,
                        "the attachment is discarded, committed, or its ask is gone",
                    )),
                    _ => Ok(()),
                }
            })
            .await
    }

    pub async fn attachments_in(&self, states: &[&str]) -> Result<Vec<StoredAttachment>> {
        let states: Vec<String> = states.iter().map(|state| state.to_string()).collect();
        self.0
            .read(move |files| {
                let mut result = Vec::new();
                for state in states {
                    let condition = "WHERE state=? ORDER BY attachment_id";
                    result.extend(attachments_where(files.home(), condition, [state])?);
                }
                Ok(result)
            })
            .await
    }

    pub async fn discarded_attachments_of(
        &self,
        kind: &str,
        owners: &[String],
    ) -> Result<Vec<StoredAttachment>> {
        let (kind, owners) = (kind.to_string(), owners.to_vec());
        self.0
            .read(move |files| {
                let mut result = Vec::new();
                for owner in owners {
                    let condition = "WHERE owner_kind=? AND owner_id=? AND state=?";
                    let args = params![kind, owner, ATTACHMENT_DISCARDED];
                    result.extend(attachments_where(files.home(), condition, args)?);
                }
                Ok(result)
            })
            .await
    }

    /// Every attachment of the owner in the profile, whatever its state.
    pub(crate) async fn attachments_owned_by(
        &self,
        profile: &str,
        owner: &AttachmentOwner,
    ) -> Result<Vec<StoredAttachment>> {
        let (profile, owner) = (profile.to_string(), owner.clone());
        self.0
            .read(move |files| {
                let condition =
                    "WHERE profile_id=? AND owner_kind=? AND owner_id=? ORDER BY attachment_id";
                let args = params![profile, owner.kind.as_str(), owner.id];
                Ok(attachments_where(files.home(), condition, args)?)
            })
            .await
    }

    /// Makes `owner` the owner of an attachment that nothing was sent with.
    pub(crate) async fn give_attachment(&self, id: &str, owner: &AttachmentOwner) -> Result<()> {
        let (id, owner) = (id.to_string(), owner.clone());
        self.0
            .locked(move |files| {
                files.home().exec(
                    "UPDATE attachments SET owner_kind=?,owner_id=? WHERE attachment_id=? AND state='ready'",
                    params![owner.kind.as_str(), owner.id, id],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn forget_attachment(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.0
            .locked(move |files| {
                files
                    .home()
                    .exec("DELETE FROM attachments WHERE attachment_id=?", [id])?;
                Ok(())
            })
            .await
    }

    /// The attachments that were sent with what the owner names, in the order they were given.
    pub async fn owned_attachments(
        &self,
        profile: &str,
        owner: &AttachmentOwner,
    ) -> Result<Vec<Attachment>> {
        let (profile, owner) = (profile.to_string(), owner.clone());
        self.0
            .read(move |files| Ok(committed_attachments(files.home(), &profile, &owner)?))
            .await
    }
}

#[cfg(test)]
mod tests {
    use attn_protocol::AttachmentOwner;

    use crate::play;

    use super::commit_attachments;

    #[tokio::test]
    async fn what_is_sent_keeps_the_order_it_was_given_in_and_is_ready_and_its_owners() {
        let dir = tempfile::tempdir().unwrap();
        let mirror = play::new_folder(dir.path(), &[]);
        let store = play::World::open(dir.path(), &mirror).store;
        play::execute(
            &dir.path().join("home.db"),
            &["INSERT INTO attachments VALUES ('a', 'p', 'chat', 'c', 'A', 'text/plain', 1, 'ready', 0), ('b', 'p', 'chat', 'c', 'B', 'text/plain', 1, 'ready', 0)".into()],
        );
        let owner = AttachmentOwner {
            kind: attn_protocol::AttachmentOwnerKind::Chat,
            id: "c".into(),
        };
        let send = |ids: &[&str]| {
            let owner = owner.clone();
            let ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
            store.0.locked(move |files| {
                let tx = files.begin()?;
                commit_attachments(&tx, "p", &owner, &ids)?;
                tx.commit()?;
                Ok(())
            })
        };
        let refused = |sent: crate::Result<()>| sent.unwrap_err().to_string();
        assert_eq!(
            refused(send(&["b", "missing"]).await),
            "attachment missing does not belong to chat c"
        );
        send(&["b", "a"]).await.unwrap();
        assert_eq!(
            refused(send(&["a"]).await),
            r#"attachment a ("A") is committed, expected ready"#
        );
        let sent = store.owned_attachments("p", &owner).await.unwrap();
        let ids: Vec<&str> = sent.iter().map(|sent| &sent.id[..]).collect();
        assert_eq!(ids, ["b", "a"]);
    }
}
