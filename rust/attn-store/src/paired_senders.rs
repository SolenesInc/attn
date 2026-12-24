use std::time::SystemTime;

use attn_rt::bus::Event;
use attn_rt::golang::{self, quote};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::error::{Kind, Result, StoreError};
use crate::files::Files;
use crate::sql::{Row, Sql};
use crate::store::Store;

/// A program that may send as the user, in the profile that allowed it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PairedSender {
    #[serde(flatten)]
    pub sender: attn_protocol::PairedSender,
    pub profile_id: String,
}

fn listed(row: &Row) -> rusqlite::Result<attn_protocol::PairedSender> {
    let used: String = row.get(3)?;
    Ok(attn_protocol::PairedSender {
        id: row.get(0)?,
        name: row.get(1)?,
        created_at: row.get(2)?,
        last_used_at: Some(used).filter(|used| !used.is_empty()),
    })
}

fn with_token(row: &Row) -> rusqlite::Result<PairedSender> {
    Ok(PairedSender {
        sender: attn_protocol::PairedSender {
            id: row.get(0)?,
            name: row.get(2)?,
            created_at: row.get(3)?,
            last_used_at: None,
        },
        profile_id: row.get(1)?,
    })
}

impl Store {
    pub async fn paired_senders(
        &self,
        profile_id: &str,
    ) -> Result<Vec<attn_protocol::PairedSender>> {
        let profile_id = profile_id.to_string();
        let list = move |files: &Files| {
            let query = "SELECT id, name, created_at, last_used_at FROM paired_senders WHERE profile_id = ? ORDER BY created_at, id";
            Ok(files.home().all(query, [profile_id], listed)?)
        };
        self.0.read(list).await
    }

    pub async fn add_paired_sender(
        &self,
        sender: PairedSender,
        token_hash: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        let token_hash = token_hash.to_string();
        let add = move |files: &mut Files| {
            let tx = files.begin()?;
            let PairedSender { sender, profile_id } = sender;
            let added = tx.exec(
                "INSERT INTO paired_senders(id, profile_id, name, token_hash, created_at) VALUES(?,?,?,?,?)",
                params![sender.id, profile_id, sender.name, token_hash, sender.created_at],
            );
            added.map_err(
                |err| match err.to_string().contains("paired_senders.name") {
                    true => StoreError::of(
                        Kind::PairedSenderNameTaken,
                        format!(
                            "a paired sender already has this name: {}",
                            quote(&sender.name)
                        ),
                    ),
                    false => err.into(),
                },
            )?;
            files.append_home_facts(&facts)?;
            Ok(tx.commit()?)
        };
        self.0.locked(add).await
    }

    pub async fn paired_sender_name_taken(&self, profile_id: &str, name: &str) -> Result<bool> {
        let (profile_id, name) = (profile_id.to_string(), name.to_string());
        let taken = move |files: &Files| {
            let query = "SELECT id FROM paired_senders WHERE profile_id = ? AND name = ?";
            let id = files.home().value::<String>(query, [profile_id, name]);
            Ok(id.optional()?.is_some())
        };
        self.0.read(taken).await
    }

    /// The sender that holds the token, noted as used `at`. None when no sender holds it.
    pub async fn use_paired_sender(
        &self,
        token_hash: &str,
        at: SystemTime,
    ) -> Result<Option<PairedSender>> {
        let token_hash = token_hash.to_string();
        let used_by = move |files: &mut Files| {
            let query =
                "SELECT id, profile_id, name, created_at FROM paired_senders WHERE token_hash = ?";
            let found = files.home().one(query, [token_hash], with_token);
            let Some(mut sender) = found.optional()? else {
                return Ok(None);
            };
            let used = golang::rfc3339(at);
            files.home().exec(
                "UPDATE paired_senders SET last_used_at = ? WHERE id = ?",
                [&used, &sender.sender.id],
            )?;
            sender.sender.last_used_at = Some(used);
            Ok(Some(sender))
        };
        self.0.locked(used_by).await
    }

    /// Whether the profile had a sender of that id or name.
    pub async fn remove_paired_sender(
        &self,
        profile_id: &str,
        id_or_name: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let (profile_id, id_or_name) = (profile_id.to_string(), id_or_name.to_string());
        let remove = move |files: &mut Files| {
            let tx = files.begin()?;
            let removed = tx.exec(
                "DELETE FROM paired_senders WHERE profile_id = ? AND (id = ? OR name = ?)",
                [&profile_id, &id_or_name, &id_or_name],
            )?;
            if removed > 0 {
                files.append_home_facts(&facts)?;
            }
            tx.commit()?;
            Ok(removed > 0)
        };
        self.0.locked(remove).await
    }

    pub async fn has_paired_senders(&self) -> Result<bool> {
        let any = |files: &Files| {
            let query = "SELECT EXISTS(SELECT 1 FROM paired_senders)";
            Ok(files.home().value(query, [])?)
        };
        self.0.read(any).await
    }
}
