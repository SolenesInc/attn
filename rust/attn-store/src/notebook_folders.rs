use std::collections::HashMap;

use attn_rt::golang;
use rusqlite::{OptionalExtension, params};

use crate::error::Result;
use crate::sql::Sql;
use crate::store::Store;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotebookFolderKey {
    pub id: String,
    pub key: String,
    pub copy_name: String,
}

impl Store {
    /// The key of each root. `fresh` makes one for a root that has none, and it is kept from then on.
    pub async fn notebook_folder_keys(
        &self,
        roots: Vec<String>,
        mut fresh: impl FnMut(&str) -> NotebookFolderKey + Send + 'static,
    ) -> Result<HashMap<String, NotebookFolderKey>> {
        self.0
            .locked(move |files| {
                let mut keys = HashMap::with_capacity(roots.len());
                let tx = files.begin()?;
                for root in roots {
                    let query = "SELECT id, folder_key, copy_name FROM notebook_folders WHERE root_path = ?";
                    let found = tx
                        .one(query, [&root], |row| {
                            Ok(NotebookFolderKey {
                                id: row.get(0)?,
                                key: row.get(1)?,
                                copy_name: row.get(2)?,
                            })
                        })
                        .optional()?;
                    let key = match found {
                        Some(key) => key,
                        None => {
                            let key = fresh(&root);
                            let created = golang::rfc3339_nano(files.store.clock.wall());
                            tx.exec(
                                "INSERT INTO notebook_folders (id, folder_key, copy_name, root_path, created_at) VALUES (?, ?, ?, ?, ?)",
                                params![key.id, key.key, key.copy_name, root, created],
                            )?;
                            key
                        }
                    };
                    keys.insert(root, key);
                }
                tx.commit()?;
                Ok(keys)
            })
            .await
    }
}
