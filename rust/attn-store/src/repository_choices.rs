use rusqlite::{Connection, params};

use crate::error::Result;
use crate::sql::{Row, Sql};
use crate::store::Store;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepositoryChoice {
    pub identity: String,
    pub host: String,
    pub pinned: bool,
    pub default_clone: String,
}

fn choice(row: &Row) -> rusqlite::Result<RepositoryChoice> {
    Ok(RepositoryChoice {
        identity: row.get(0)?,
        host: row.get(1)?,
        pinned: row.get(2)?,
        default_clone: row.get(3)?,
    })
}

fn forget_empty_repository_choices(tx: &Connection) -> rusqlite::Result<()> {
    tx.exec(
        "DELETE FROM repository_choices WHERE pinned = 0 AND default_clone IS NULL",
        [],
    )?;
    Ok(())
}

impl Store {
    pub async fn repository_choices(&self) -> Result<Vec<RepositoryChoice>> {
        self.0
            .read(|files| {
                let query = "SELECT identity, host, pinned, COALESCE(default_clone, '') FROM repository_choices ORDER BY identity, host";
                Ok(files.home().all(query, [], choice)?)
            })
            .await
    }

    /// An empty host unpins.
    pub async fn pin_repository(&self, identity: &str, host: &str) -> Result<()> {
        let (identity, host) = (identity.to_string(), host.to_string());
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                tx.exec(
                    "UPDATE repository_choices SET pinned = 0 WHERE identity = ?",
                    [&identity],
                )?;
                if !host.is_empty() {
                    tx.exec(
                        "INSERT INTO repository_choices (identity, host, pinned) VALUES (?, ?, 1)
			ON CONFLICT (identity, host) DO UPDATE SET pinned = 1",
                        [&identity, &host],
                    )?;
                }
                forget_empty_repository_choices(&tx)?;
                Ok(tx.commit()?)
            })
            .await
    }

    /// An empty path removes the default.
    pub async fn set_repository_default_clone(
        &self,
        identity: &str,
        host: &str,
        path: &str,
    ) -> Result<()> {
        let (identity, host, path) = (identity.to_string(), host.to_string(), path.to_string());
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                tx.exec(
                    "INSERT INTO repository_choices (identity, host, default_clone) VALUES (?, ?, NULLIF(?, ''))
		ON CONFLICT (identity, host) DO UPDATE SET default_clone = excluded.default_clone",
                    params![identity, host, path],
                )?;
                forget_empty_repository_choices(&tx)?;
                Ok(tx.commit()?)
            })
            .await
    }
}
