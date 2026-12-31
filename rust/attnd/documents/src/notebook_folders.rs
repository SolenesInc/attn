use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use attn_documents::notebook;
use attn_foundation::setting;
use attn_protocol::{SessionID, SetSettingMessage};
use attn_rt::files;
use attn_rt::golang::filepath;
use attn_rt::receive::PartError;
use attn_store::NotebookFolderKey;

use crate::notebook::{home_notebook_root, is_within};
use crate::prelude::*;
use attnd_base::daemon::command_scope::profile_asked;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::documents::notebook_folders::NotebookFolder;

/// A profile's Notebook folder, or the default one, which no profile owns.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileNotebook {
    pub profile_id: String,
    pub profile_name: String,
    pub path: String,
    pub own_instructions: bool,
}

impl std::fmt::Display for ProfileNotebook {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (name, path) = (&self.profile_name, &self.path);
        if self.profile_id.is_empty() {
            write!(to, "the default Notebook folder {path}")
        } else {
            write!(to, "profile {name}'s Notebook folder {path}")
        }
    }
}

fn nestings(notebooks: &[ProfileNotebook]) -> Vec<(&ProfileNotebook, &ProfileNotebook)> {
    let pairs = notebooks
        .iter()
        .flat_map(|inner| notebooks.iter().map(move |outer| (inner, outer)));
    pairs
        .filter(|(inner, outer)| {
            filepath::rel(&outer.path, &inner.path).is_ok_and(|rel| is_within(&rel))
        })
        .collect()
}

fn folders_of(
    keys: &HashMap<String, NotebookFolderKey>,
    notebooks: Vec<ProfileNotebook>,
) -> Vec<NotebookFolder> {
    let mut by_path: BTreeMap<String, NotebookFolder> = BTreeMap::new();
    for notebook in notebooks {
        let folder = by_path.entry(notebook.path.clone()).or_insert_with(|| {
            let key = keys.get(&notebook.path).cloned().unwrap_or_default();
            NotebookFolder {
                id: key.id,
                key: key.key,
                name: key.copy_name,
                home_path: notebook.path.clone(),
                epoch: String::new(),
                profiles: Vec::new(),
                own_instructions: Vec::new(),
            }
        });
        if notebook.own_instructions {
            folder.own_instructions.push(notebook.profile_id.clone());
        }
        folder.profiles.push(notebook.profile_id);
    }
    let mut folders: Vec<NotebookFolder> = by_path.into_values().collect();
    for folder in &mut folders {
        folder.profiles.sort();
        folder.own_instructions.sort();
    }
    folders.sort_by(|a, b| a.id.cmp(&b.id));
    folders
}

#[methods]
impl Daemon {
    pub async fn profile_notebooks(&self) -> Result<Vec<ProfileNotebook>, String> {
        let live = self.store.list_profiles(false).await;
        let mut notebooks = Vec::new();
        for profile in live.map_err(|err| err.to_string())? {
            let path = self
                .notebook_root(profile.id.as_str())
                .await
                .map_err(|err| format!("the Notebook folder of profile {}: {err}", profile.name))?;
            notebooks.push(ProfileNotebook {
                own_instructions: self.has_own_instructions(profile.id.as_str()).await,
                profile_id: profile.id.into_inner(),
                profile_name: profile.name,
                path,
            });
        }
        notebooks.sort_by(|a, b| a.profile_name.cmp(&b.profile_name));
        Ok(notebooks)
    }

    pub async fn notebook_folders(&self) -> Result<Vec<NotebookFolder>, String> {
        let notebooks = self.profile_notebooks().await?;
        let roots = notebooks
            .iter()
            .map(|notebook| notebook.path.clone())
            .collect();
        let keys = self.notebook_folder_keys(roots).await?;
        Ok(folders_of(&keys, notebooks))
    }

    async fn notebook_folder_keys(
        &self,
        roots: Vec<String>,
    ) -> Result<HashMap<String, NotebookFolderKey>, String> {
        let daemon = self.daemon_instance_id.clone();
        let fresh = move |root: &str| {
            let key = notebook::folder_key(root);
            NotebookFolderKey {
                id: format!("notebook-{daemon}-{key}"),
                key,
                copy_name: notebook::copy_name(root),
            }
        };
        let keys = self.store.notebook_folder_keys(roots, fresh).await;
        keys.map_err(|err| err.to_string())
    }

    pub async fn notebook_folder_id(&self, root: &str) -> Result<String, String> {
        let mut keys = self.notebook_folder_keys(vec![root.to_owned()]).await?;
        Ok(keys.remove(root).unwrap_or_default().id)
    }

    /// Refuses a Notebook folder that lies inside or around that of another profile.
    pub async fn refuse_nested_notebook_setting(
        &self,
        asked: &SetSettingMessage,
    ) -> Result<(), PartError> {
        if asked.key != setting::NOTEBOOK_ROOT.key || !self.role.active() {
            return Ok(());
        }
        let session = asked.source_session_id.as_ref().map(SessionID::as_str);
        let target = self.settings_profile(session, profile_asked(&asked.profile_id));
        let profile_id = &target.await?.id;
        let live = self.store.list_profiles(false).await;
        let mut notebooks = Vec::new();
        for profile in live.map_err(|err| err.to_string())? {
            let path = if profile.id == *profile_id {
                let value = asked.value.clone();
                let root = files::outside(move |fs| home_notebook_root(fs, &value)).await;
                root.map_err(|err| {
                    format!("the Notebook folder of profile {}: {err}", profile.name)
                })?
            } else {
                self.notebook_root(profile.id.as_str())
                    .await
                    .unwrap_or_default()
            };
            if !path.is_empty() {
                notebooks.push(ProfileNotebook {
                    profile_id: profile.id.into_inner(),
                    profile_name: profile.name,
                    path,
                    ..ProfileNotebook::default()
                });
            }
        }
        notebooks.sort_by(|a, b| a.profile_name.cmp(&b.profile_name));
        notebooks.push(ProfileNotebook {
            path: files::outside(move |fs| notebook::instance_root(fs)).await?,
            ..ProfileNotebook::default()
        });
        let of_profile = |notebook: &ProfileNotebook| notebook.profile_id == profile_id.as_str();
        let nested = nestings(&notebooks);
        match nested
            .iter()
            .find(|(inner, outer)| of_profile(inner) || of_profile(outer))
        {
            Some((inner, outer)) => Err(format!(
                "{inner} is inside {outer}; a Notebook folder cannot sit inside or around another, or the default folder, where new profiles start"
            )
            .into()),
            None => Ok(()),
        }
    }

    /// Follows the folders that the profiles chose.
    pub async fn notebook_folders_changed(self: &Arc<Self>) {
        self.prune_root_watchers().await;
        if self.role.active() {
            self.configure_notebook_sync().await;
        }
    }
}
