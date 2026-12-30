use std::sync::Arc;

use attn_git::git::canonicalize_path;
use attn_protocol::go_values::REFUSAL_INVALID_INPUT;
use attn_rt::files;
use attn_rt::golang::{filepath, quote};

use crate::prelude::*;
use attnd_base::garden::error::{Result, refuse};
use attnd_base::garden::places::Place;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// Who names a folder, for one that is not a whole path.
#[derive(Debug, Clone, Default)]
pub struct Asker {
    pub session: String,
    pub directory: String,
    /// The machine that asked, or "" for this one.
    pub origin: String,
}

#[methods]
impl Place {
    pub fn at_or_below(&self, root: &Place) -> bool {
        if self.path.is_empty() || root.path.is_empty() || self.machine != root.machine {
            return false;
        }
        let way = filepath::rel(&root.path, &self.path);
        way.is_ok_and(|way| way != ".." && !way.starts_with("../"))
    }
}

#[methods]
impl Daemon {
    /// This machine for an empty id, as its own id says it.
    pub fn machine_id_of(&self, id: &str) -> String {
        match id {
            "" => self.store.machine_id().into(),
            id => id.into(),
        }
    }

    pub async fn place(&self, machine: &str, path: &str) -> Place {
        let machine = self.machine_id_of(machine);
        let path = path.trim().to_string();
        let path = match path.is_empty() {
            true => path,
            false if machine == self.store.machine_id() => {
                files::outside(move |fs| canonicalize_path(fs, &path)).await
            }
            false => filepath::clean(&path),
        };
        Place { machine, path }
    }

    /// The id of the machine that a session runs on, or None when nobody knows it.
    pub async fn session_machine(&self, id: &str) -> Option<String> {
        let (host, copied) = self.store.session_host(id).await?;
        Some(self.machine_id_of(if copied { "" } else { &host }))
    }

    /// The folder that somebody's text names, which may lead with a machine.
    pub async fn named_place(self: &Arc<Self>, asker: &Asker, text: &str) -> Result<Place> {
        let by_session = asker.directory.is_empty() && !asker.session.is_empty();
        let mut machine = match by_session {
            true => self.session_machine(&asker.session).await,
            false => Some(asker.origin.clone()),
        };
        let mut path = text.to_string();
        if let Some((named, rest)) = self.read_machine_path(text).await? {
            (machine, path) = (Some(named.outpost().into()), rest);
        }
        if path == "~" {
            path = "~/".into();
        }
        if !path.starts_with('/') && !path.trim().starts_with("~/") && path.trim() != "~" {
            let folder = match (&asker.directory[..], &asker.session[..]) {
                ("", "") => None,
                ("", session) => self
                    .store
                    .across_profiles("relative place lookup reads asking session directory")
                    .session(session)
                    .await
                    .map(|session| session.directory.into_unverified_string()),
                (directory, _) => Some(directory.into()),
            };
            let Some(folder) = folder.filter(|folder| !folder.is_empty()) else {
                return refuse(
                    REFUSAL_INVALID_INPUT,
                    format!(
                        "repo {} is relative and this caller has no working directory; pass an absolute path",
                        quote(&path)
                    ),
                );
            };
            path = filepath::join(&[&folder, &path]);
        }
        let Some(machine) = machine else {
            let text = format!("choose a machine for repository path {}", quote(&path));
            return refuse(REFUSAL_INVALID_INPUT, text);
        };
        if self.machine_id_of(&machine) != self.store.machine_id() {
            path = self.remote_folder(&machine, &path).await?;
        }
        Ok(self.place(&machine, &path).await)
    }
}
