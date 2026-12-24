use std::collections::HashMap;

use rusqlite::OptionalExtension;

use crate::error::Result;
use crate::machine_store::MachineStore;
use crate::sql::Sql;

/// Terminals that belong to an adapter of a harness, and the session that owns each.
impl MachineStore {
    pub async fn save_adapter_terminal(&self, terminal: &str, owner: &str) -> Result<()> {
        let row = [terminal.to_string(), owner.to_string()];
        self.0.machine_exec("INSERT INTO adapter_terminals (terminal_id, owner) VALUES (?, ?) ON CONFLICT(terminal_id) DO UPDATE SET owner = excluded.owner", row).await
    }

    pub async fn delete_adapter_terminal(&self, terminal: &str) -> Result<()> {
        let query = "DELETE FROM adapter_terminals WHERE terminal_id = ?";
        self.0.machine_exec(query, [terminal.to_string()]).await
    }

    pub async fn adapter_terminal_owner(&self, terminal: &str) -> Result<Option<String>> {
        let terminal = terminal.to_string();
        self.0
            .machine_read(move |files| {
                let query = "SELECT owner FROM adapter_terminals WHERE terminal_id = ?";
                Ok(files.machine().value(query, [terminal]).optional()?)
            })
            .await
    }

    pub async fn adapter_terminals(&self) -> Result<HashMap<String, String>> {
        self.0
            .machine_read(|files| {
                let query = "SELECT terminal_id, owner FROM adapter_terminals";
                let owners = files
                    .machine()
                    .all(query, [], |row| Ok((row.get(0)?, row.get(1)?)))?;
                Ok(owners.into_iter().collect())
            })
            .await
    }
}
