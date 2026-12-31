use std::collections::HashMap;
use std::time::{Duration, SystemTime};

use attn_rt::bus::Event;
use attn_rt::clock;
use attn_rt::golang::{self, quote};
use rusqlite::types::ToSql;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::error::{Kind, Result, StoreError};
use crate::files::Files;
use crate::sql::{Row, Sql};
use crate::store::Store;

const LAST_USED_INTERVAL: Duration = Duration::from_secs(60);
const COLUMNS: &str = "id, profile_id, name, kind, created_at, last_used_at, revoked_at";

pub const CLIENT_KIND_SENDER: &str = "sender";
pub const CLIENT_KIND_MCP: &str = "mcp";

/// A program outside attn that the user paired with one profile.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Client {
    pub id: String,
    pub profile_id: String,
    pub name: String,
    pub kind: String,
    pub created_at: String,
    pub last_used_at: String,
    pub revoked_at: String,
}

/// A client that may send as the user, in the profile that allowed it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PairedSender {
    #[serde(flatten)]
    pub sender: attn_protocol::PairedSender,
    pub profile_id: String,
}

impl Client {
    pub fn into_sender(self) -> attn_protocol::PairedSender {
        attn_protocol::PairedSender {
            id: self.id,
            name: self.name,
            created_at: self.created_at,
            last_used_at: Some(self.last_used_at).filter(|used| !used.is_empty()),
            kind: Some(attn_protocol::ClientKind::from_wire(self.kind)),
        }
    }
}

fn client(row: &Row) -> rusqlite::Result<Client> {
    Ok(Client {
        id: row.get(0)?,
        profile_id: row.get(1)?,
        name: row.get(2)?,
        kind: row.get(3)?,
        created_at: row.get(4)?,
        last_used_at: row.get(5)?,
        revoked_at: row.get(6)?,
    })
}

fn is_due(last_used: &str, at: SystemTime) -> bool {
    golang::parse_rfc3339(last_used).is_none_or(|last| {
        at.duration_since(last)
            .is_ok_and(|since| since >= LAST_USED_INTERVAL)
    })
}

impl Store {
    /// The live clients of a profile, of one kind or, without one, of all.
    pub(crate) async fn clients(&self, profile_id: &str, kind: &str) -> Result<Vec<Client>> {
        let (profile_id, kind) = (profile_id.to_string(), kind.to_string());
        let list = move |files: &Files| {
            let query = format!(
                "SELECT {COLUMNS} FROM clients WHERE profile_id = ?1 AND (?2 = '' OR kind = ?2) AND revoked_at = '' ORDER BY created_at, id"
            );
            Ok(files.home().all(&query, [profile_id, kind], client)?)
        };
        self.0.read(list).await
    }

    pub(crate) async fn add_client(
        &self,
        client: Client,
        token_hash: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        let token_hash = token_hash.to_string();
        let add = move |files: &mut Files| {
            let tx = files.begin()?;
            let added = tx.exec(
                "INSERT INTO clients(id, profile_id, name, kind, token_hash, created_at) VALUES(?,?,?,?,?,?)",
                params![client.id, client.profile_id, client.name, client.kind, token_hash, client.created_at],
            );
            added.map_err(|err| match err.to_string().contains("clients.name") {
                true => StoreError::of(
                    Kind::PairedSenderNameTaken,
                    format!(
                        "a paired sender already has this name: {}",
                        quote(&client.name)
                    ),
                ),
                false => err.into(),
            })?;
            files.append_home_facts(&facts)?;
            Ok(tx.commit()?)
        };
        self.0.locked(add).await
    }

    pub(crate) async fn client_name_taken(&self, profile_id: &str, name: &str) -> Result<bool> {
        let (profile_id, name) = (profile_id.to_string(), name.to_string());
        let taken = move |files: &Files| {
            let query =
                "SELECT id FROM clients WHERE profile_id = ? AND name = ? AND revoked_at = ''";
            let id = files.home().value::<String>(query, [profile_id, name]);
            Ok(id.optional()?.is_some())
        };
        self.0.read(taken).await
    }

    /// The live client of that kind that holds the token, noted as used `at` once a minute.
    pub async fn use_client(
        &self,
        token_hash: &str,
        kind: &str,
        at: SystemTime,
    ) -> Result<Option<Client>> {
        let (token_hash, kind) = (token_hash.to_string(), kind.to_string());
        let find = move |files: &Files| {
            let query = format!(
                "SELECT {COLUMNS} FROM clients WHERE token_hash = ? AND kind = ? AND revoked_at = ''"
            );
            Ok(files
                .home()
                .one(&query, [token_hash, kind], client)
                .optional()?)
        };
        let Some(mut found) = self.0.read(find).await? else {
            return Ok(None);
        };
        if !is_due(&found.last_used_at, at) {
            return Ok(Some(found));
        }
        found.last_used_at = golang::rfc3339(at);
        let (id, used) = (found.id.clone(), found.last_used_at.clone());
        let note = move |files: &mut Files| {
            Ok(files.home().exec(
                "UPDATE clients SET last_used_at = ? WHERE id = ? AND revoked_at = ''",
                [used, id],
            )?)
        };
        let noted = self.0.locked(note).await?;
        Ok((noted > 0).then_some(found))
    }

    /// Whether the profile had a live client of that id or name, and of that kind when one is given.
    pub(crate) async fn revoke_client(
        &self,
        profile_id: &str,
        id_or_name: &str,
        kind: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let args = [now(), profile_id.into(), kind.into(), id_or_name.into()];
        let revoke = "UPDATE clients SET token_hash = NULL, revoked_at = ?1 WHERE profile_id = ?2 AND (?3 = '' OR kind = ?3) AND (id = ?4 OR name = ?4) AND revoked_at = ''";
        Ok(self.change_clients(revoke, args.into(), facts).await? > 0)
    }

    pub(crate) async fn revoke_all_clients(
        &self,
        profile_id: &str,
        kind: &str,
        facts: Vec<Event>,
    ) -> Result<usize> {
        let args = [now(), profile_id.into(), kind.into()];
        let revoke = "UPDATE clients SET token_hash = NULL, revoked_at = ?1 WHERE profile_id = ?2 AND (?3 = '' OR kind = ?3) AND revoked_at = ''";
        self.change_clients(revoke, args.into(), facts).await
    }

    pub(crate) async fn delete_client(
        &self,
        profile_id: &str,
        id: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let args = [profile_id.into(), id.into()];
        let delete = "DELETE FROM clients WHERE profile_id = ? AND id = ?";
        Ok(self.change_clients(delete, args.into(), facts).await? > 0)
    }

    async fn change_clients(
        &self,
        sql: &'static str,
        args: Vec<String>,
        facts: Vec<Event>,
    ) -> Result<usize> {
        let change = move |files: &mut Files| {
            let tx = files.begin()?;
            let args: Vec<&dyn ToSql> = args.iter().map(|arg| arg as &dyn ToSql).collect();
            let changed = tx.exec(sql, args.as_slice())?;
            if changed > 0 {
                files.append_home_facts(&facts)?;
            }
            tx.commit()?;
            Ok(changed)
        };
        self.0.locked(change).await
    }

    /// The names of all clients, also of revoked ones, by their ids.
    pub async fn client_names(&self) -> Result<HashMap<String, String>> {
        let names = |files: &Files| {
            let query = "SELECT id, name FROM clients";
            let named = files
                .home()
                .all(query, [], |row| Ok((row.get(0)?, row.get(1)?)))?;
            Ok(named.into_iter().collect())
        };
        self.0.read(names).await
    }

    /// The name of a client, also of a revoked one.
    pub async fn client_name(&self, id: &str) -> Result<Option<String>> {
        let id = id.to_string();
        let named = move |files: &Files| {
            let name = files
                .home()
                .value("SELECT name FROM clients WHERE id = ?", [id]);
            Ok(name.optional()?)
        };
        self.0.read(named).await
    }

    pub async fn client_token_live(&self, token_hash: &str, kind: &str) -> Result<bool> {
        let (token_hash, kind) = (token_hash.to_string(), kind.to_string());
        let live = move |files: &Files| {
            let query = "SELECT EXISTS(SELECT 1 FROM clients WHERE token_hash = ? AND kind = ? AND revoked_at = '')";
            Ok(files.home().value(query, [token_hash, kind])?)
        };
        self.0.read(live).await
    }

    /// The sender that holds the token. None when no sender holds it.
    pub async fn use_paired_sender(
        &self,
        token_hash: &str,
        at: SystemTime,
    ) -> Result<Option<PairedSender>> {
        let used = self.use_client(token_hash, CLIENT_KIND_SENDER, at).await?;
        Ok(used.map(|client| PairedSender {
            profile_id: client.profile_id.clone(),
            sender: attn_protocol::PairedSender {
                kind: None,
                ..client.into_sender()
            },
        }))
    }

    pub async fn has_paired_senders(&self) -> Result<bool> {
        let any = |files: &Files| {
            let query =
                "SELECT EXISTS(SELECT 1 FROM clients WHERE kind = 'sender' AND revoked_at = '')";
            Ok(files.home().value(query, [])?)
        };
        self.0.read(any).await
    }
}

fn now() -> String {
    golang::rfc3339(clock::process().wall())
}
