use std::collections::HashMap;

use attn_protocol::SessionID;
use rusqlite::params;

use crate::error::Result;
use crate::sql::Sql;
use crate::store::Store;

impl Store {
    pub async fn record_code_nav_setup(
        &self,
        host: &str,
        repository: &str,
        language: &str,
        session: &SessionID,
    ) -> Result<()> {
        let (host, repository) = (host.to_string(), repository.to_string());
        let (language, session) = (language.to_string(), session.to_string());
        self.0
            .locked(move |files| {
                files.home().exec(
                    "INSERT INTO code_nav_setups (host, repository, language, session_id) VALUES (?, ?, ?, ?)
		ON CONFLICT (host, repository, language) DO UPDATE SET session_id = excluded.session_id",
                    params![host, repository, language, session],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn code_nav_setups(
        &self,
        host: &str,
        repository: &str,
    ) -> Result<HashMap<String, SessionID>> {
        let (host, repository) = (host.to_string(), repository.to_string());
        self.0
            .read(move |files| {
                let query = "SELECT language, session_id FROM code_nav_setups WHERE host = ? AND repository = ?";
                let setups = files.home().all(query, [host, repository], |row| {
                    Ok((row.get(0)?, row.scalar(1)?))
                })?;
                Ok(setups.into_iter().collect())
            })
            .await
    }
}
