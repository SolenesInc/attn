use std::collections::HashSet;

use attn_harness::Named;
use attn_harness::harness::Lifetime;
use attn_protocol::{SessionID, SessionKind, TerminalID};
use attn_rt::golang;
use rusqlite::{Connection, ToSql, params};

use crate::error::{Doing, Result};
use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;

/// A terminal that shows what a linked attn runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerminalView {
    pub terminal_id: TerminalID,
    pub link: String,
    pub profile_id: String,
}

/// The successor's conversation runs where the terminal shows it.
pub(crate) fn route_through_terminal(
    tx: &Connection,
    here: &str,
    terminal: &str,
    from: &str,
    to: &str,
) -> Result<()> {
    tx.exec(
        "UPDATE sessions
		SET lifetime = CASE
			WHEN EXISTS (SELECT 1 FROM terminal_views WHERE terminal_id = ?) THEN 'server'
			WHEN (SELECT host FROM sessions WHERE id = ?) != ? THEN COALESCE((SELECT lifetime FROM sessions WHERE id = ?), 'terminal')
			ELSE 'terminal'
		END
		WHERE id = ?",
        [terminal, from, here, from, to],
    )?;
    Ok(())
}

impl Files<'_> {
    /// The first session that the query finds, in home.db and then in the copies.
    fn first_session(&self, query: &str, params: &[&dyn ToSql]) -> SessionID {
        let mut found = self
            .all()
            .filter_map(|conn| conn.scalar_value(query, params).ok());
        found.next().unwrap_or_default()
    }

    fn session_ids(&self, query: &str, params: &[&dyn ToSql]) -> Vec<SessionID> {
        let mut seen = HashSet::new();
        let mut ids = Vec::new();
        for conn in self.all() {
            match conn.scalar_column::<SessionID>(query, params) {
                Ok(found) => {
                    for id in found {
                        if seen.insert(id.clone()) {
                            ids.push(id);
                        }
                    }
                }
                Err(err) => self.store.log(format!("query open session ids: {err}")),
            }
        }
        ids
    }
}

impl Store {
    pub async fn save_terminal_view(&self, view: TerminalView) -> Result<()> {
        let save = move |files: &mut Files| {
            let now = golang::rfc3339_nano(files.store.clock.wall());
            files
                .home()
                .exec(
                    "INSERT INTO terminal_views (terminal_id, link, profile_id, created_at) VALUES (?, ?, ?, ?)
		ON CONFLICT(terminal_id) DO UPDATE SET link = excluded.link, profile_id = excluded.profile_id",
                    [view.terminal_id.as_str(), &view.link, &view.profile_id, &now],
                )
                .doing(|| format!("save the {} view of terminal {}", view.link, view.terminal_id))?;
            Ok(())
        };
        self.0.locked(save).await
    }

    pub async fn delete_terminal_view(&self, terminal: &str) -> Result<()> {
        let terminal = terminal.to_string();
        let delete = move |files: &mut Files| {
            let query = "DELETE FROM terminal_views WHERE terminal_id = ?";
            let deleted = files.home().exec(query, [&terminal]);
            deleted.doing(|| format!("forget the view of terminal {terminal}"))?;
            Ok(())
        };
        self.0.locked(delete).await
    }

    /// The oldest first.
    pub async fn terminal_views(&self, link: &str) -> Result<Vec<TerminalView>> {
        let link = link.to_string();
        let query = "SELECT terminal_id, link, profile_id FROM terminal_views WHERE link = ? ORDER BY rtrim(created_at, 'Z')";
        let list = move |files: &Files| {
            let views = files.home().all(query, [&link], |row| {
                Ok(TerminalView {
                    terminal_id: row.scalar(0)?,
                    link: row.get(1)?,
                    profile_id: row.get(2)?,
                })
            });
            views.doing(|| format!("list {link} terminal views"))
        };
        self.0.read(list).await
    }

    /// The agent and the kind of the session, and where its conversation runs. A session that is not there is a terminal's.
    pub async fn session_lifetime(&self, id: &str) -> (String, SessionKind, Lifetime) {
        let id = id.to_string();
        let query = "SELECT agent, kind, lifetime FROM sessions WHERE id = ?";
        let read = move |files: &Files| {
            let row = files.of_session(&id).0.one(query, [&id], |row| {
                let lifetime: String = row.get(2)?;
                let lifetime = Lifetime::read(&lifetime).unwrap_or(Lifetime::InTerminal);
                Ok((
                    row.get(0)?,
                    SessionKind::from_wire(row.get::<String>(1)?),
                    lifetime,
                ))
            });
            Ok(row?)
        };
        let none = |_| (String::new(), SessionKind::Terminal, Lifetime::InTerminal);
        self.0.read(read).await.unwrap_or_else(none)
    }

    pub async fn set_session_lifetime(&self, id: &str, lifetime: Lifetime) -> Result<()> {
        let id = id.to_string();
        let set = move |files: &mut Files| {
            let query = "UPDATE sessions SET lifetime = ? WHERE id = ?";
            let set = files.home().exec(query, [lifetime.as_str(), &id]);
            set.doing(|| {
                format!("record session {id}'s conversation as running in its {lifetime}")
            })?;
            Ok(())
        };
        self.0.locked(set).await
    }

    /// The open session of another profile that holds the conversation, or "".
    pub(crate) async fn open_session_holding_outside(
        &self,
        profile_id: &str,
        native_id: &str,
    ) -> SessionID {
        let query = "SELECT id FROM sessions WHERE profile_id != ? AND resume_session_id = ? AND closed_at = '' LIMIT 1";
        self.open_session_by(query, native_id, [profile_id, native_id])
            .await
    }

    pub(crate) async fn open_session_holding_on_host(
        &self,
        profile_id: &str,
        host: &str,
        native_id: &str,
    ) -> SessionID {
        let query = "SELECT id FROM sessions WHERE profile_id = ? AND host = ? AND resume_session_id = ? AND closed_at = '' LIMIT 1";
        self.open_session_by(query, native_id, [profile_id, host, native_id])
            .await
    }

    pub(crate) async fn open_session_holding(
        &self,
        profile_id: &str,
        native_id: &str,
    ) -> SessionID {
        let query = "SELECT id FROM sessions WHERE profile_id = ? AND resume_session_id = ? AND closed_at = '' LIMIT 1";
        self.open_session_by(query, native_id, [profile_id, native_id])
            .await
    }

    async fn open_session_by<const N: usize>(
        &self,
        query: &'static str,
        native_id: &str,
        params: [&str; N],
    ) -> SessionID {
        if native_id.is_empty() {
            return SessionID::default();
        }
        let params = params.map(String::from);
        let find = move |files: &Files| {
            let params = params.each_ref().map(|param| param as &dyn ToSql);
            Ok(files.first_session(query, &params))
        };
        self.0.read(find).await.unwrap_or_default()
    }

    pub async fn open_sessions_holding_on_host(
        &self,
        host: &str,
        native_id: &str,
    ) -> Vec<SessionID> {
        if native_id.is_empty() {
            return Vec::new();
        }
        let params = [host.to_string(), native_id.to_string()];
        let query = "SELECT id FROM sessions WHERE host = ? AND resume_session_id = ? AND closed_at = '' ORDER BY id";
        let find = move |files: &Files| Ok(files.session_ids(query, params![params[0], params[1]]));
        self.0.read(find).await.unwrap_or_default()
    }

    pub async fn open_sessions_holding(&self, native_id: &str) -> Vec<SessionID> {
        if native_id.is_empty() {
            return Vec::new();
        }
        let native_id = native_id.to_string();
        let query =
            "SELECT id FROM sessions WHERE resume_session_id = ? AND closed_at = '' ORDER BY id";
        let find = move |files: &Files| Ok(files.session_ids(query, params![native_id]));
        self.0.read(find).await.unwrap_or_default()
    }
}
