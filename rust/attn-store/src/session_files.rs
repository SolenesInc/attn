use std::time::SystemTime;

use attn_rt::golang::{self, parse_rfc3339, sortable};
use rusqlite::params;

use crate::error::Result;
use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;

/// How a session came to have shown a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionFileUse {
    Edited,
    Shown,
    Named,
}

impl SessionFileUse {
    pub fn name(self) -> &'static str {
        match self {
            SessionFileUse::Edited => "edited",
            SessionFileUse::Shown => "shown",
            SessionFileUse::Named => "named",
        }
    }

    fn parse(name: &str) -> SessionFileUse {
        match name {
            "edited" => SessionFileUse::Edited,
            "shown" => SessionFileUse::Shown,
            _ => SessionFileUse::Named,
        }
    }
}

/// A file on the session's own machine that the session itself edited, opened, sent or named.
#[derive(Debug, Clone)]
pub struct SessionFile {
    pub path: String,
    pub how: SessionFileUse,
    pub at: SystemTime,
}

impl Files<'_> {
    /// A name changes nothing about a file that is there. `machine` is where the paths are, and a session on another one
    /// keeps none of them.
    pub(crate) fn record_session_files(
        &self,
        session: &str,
        machine: &str,
        paths: &[String],
        how: SessionFileUse,
        at: SystemTime,
    ) -> Result<()> {
        let query = "INSERT INTO session_files (session_id, path, how, at)
		SELECT s.id, p.value, ?, ? FROM sessions s, json_each(?) p WHERE s.id = ? AND s.host = ?
		ON CONFLICT(session_id, path) DO UPDATE SET how = excluded.how, at = excluded.at
		WHERE excluded.how != 'named' AND (how = 'named' OR julianday(excluded.at) >= julianday(at))";
        let stamp = sortable(at);
        let of = params![how.name(), stamp, golang::json(&paths)?, session, machine];
        self.home().exec(query, of)?;
        Ok(())
    }
}

impl Store {
    pub async fn record_session_files(
        &self,
        session: &str,
        machine: &str,
        paths: Vec<String>,
        how: SessionFileUse,
        at: SystemTime,
    ) {
        if session.is_empty() || paths.is_empty() {
            return;
        }
        let (session, machine) = (session.to_string(), machine.to_string());
        let record = move |files: &mut Files| {
            files.record_session_files(&session, &machine, &paths, how, at)
        };
        self.0
            .or_log("record session files", self.0.locked(record).await);
    }

    /// The files of a session, the latest first.
    pub async fn session_files(&self, session: &str) -> Result<Vec<SessionFile>> {
        let session = session.to_string();
        let read = self.0.read(move |files| {
            let query = "SELECT path, how, at FROM session_files WHERE session_id = ?";
            let rows = files.home().all(query, [session], |row| {
                Ok(SessionFile {
                    path: row.get(0)?,
                    how: SessionFileUse::parse(&row.get::<String>(1)?),
                    at: parse_rfc3339(&row.get::<String>(2)?).unwrap_or(SystemTime::UNIX_EPOCH),
                })
            });
            Ok(rows?)
        });
        let mut files: Vec<SessionFile> = read.await?;
        files.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.path.cmp(&b.path)));
        Ok(files)
    }

    pub async fn has_session_file(&self, session: &str, path: &str) -> Result<bool> {
        let of = [session.to_string(), path.to_string()];
        let read = self.0.read(move |files| {
            let query =
                "SELECT EXISTS(SELECT 1 FROM session_files WHERE session_id = ? AND path = ?)";
            Ok(files.home().one(query, of, |row| row.get::<bool>(0))?)
        });
        read.await
    }
}
