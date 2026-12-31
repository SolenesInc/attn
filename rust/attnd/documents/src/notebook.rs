use std::collections::HashSet;
use std::sync::Arc;

use attn_documents::notebook;
use attn_documents::notebook::{Entry, Store};
use attn_foundation::{config, setting};
use attn_protocol::{
    NotebookBacklinksMessage, NotebookBacklinksResultMessage, NotebookEntry, ProfileID,
};
use attn_rt::files;
use attn_rt::files::Fs;
use attn_rt::receive::From;

use crate::prelude::*;
use attnd_base::documents::notebook::expand_notebook_root;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// Whether a path relative to a folder names something below it.
pub fn is_within(rel: &str) -> bool {
    rel != "." && rel != ".." && !rel.starts_with("../")
}

pub fn home_notebook_root(fs: &Fs, configured: &str) -> Result<String, String> {
    let configured = configured.trim();
    if configured.is_empty() {
        return notebook::instance_root(fs);
    }
    let root = expand_notebook_root(configured)?;
    config::require_within_harness(fs, &setting::NOTEBOOK_ROOT.key, &root)?;
    Ok(root)
}

fn wire(entry: Entry) -> NotebookEntry {
    let given = |text: String| (!text.is_empty()).then_some(text);
    NotebookEntry {
        path: entry.path,
        size: entry.size as i64,
        r#type: given(entry.kind),
        title: given(entry.title),
        summary: given(entry.summary),
        updated: given(entry.updated),
    }
}

#[methods]
impl Daemon {
    pub async fn notebook_store_for(
        self: &Arc<Self>,
        profile_id: &str,
    ) -> Result<Arc<Store>, String> {
        let root = self.notebook_root(profile_id).await?;
        let store = {
            let mut stores = self.open_documents.notebooks.stores.lock();
            let store = stores
                .entry(root.clone())
                .or_insert_with(|| Arc::new(Store::new(&root)));
            store.clone()
        };
        self.ensure_notebook_watcher(&root).await;
        Ok(store)
    }

    pub async fn notebook_root(&self, profile_id: &str) -> Result<String, String> {
        let status = self.enrollment_status();
        if status.is_outpost() {
            return self.outpost_notebook_root(&status, profile_id);
        }
        let configured = self.profile_notebook_root(profile_id).await;
        files::outside(move |fs| home_notebook_root(fs, &configured)).await
    }

    /// The Notebook folder that the profile chose, or empty.
    pub async fn profile_notebook_root(&self, profile_id: &str) -> String {
        if profile_id.is_empty() || !self.enrollment_status().is_home() {
            return String::new();
        }
        let key = &setting::NOTEBOOK_ROOT.key;
        let configured = self.store.for_profile(profile_id).setting(key).await;
        configured.trim().to_owned()
    }

    pub async fn notebook_roots(&self) -> HashSet<String> {
        if self.enrollment_status().is_outpost() {
            return self.outpost_notebook_roots().into_iter().collect();
        }
        match self.profile_notebooks().await {
            Ok(notebooks) => notebooks
                .into_iter()
                .map(|notebook| notebook.path)
                .collect(),
            Err(err) => {
                self.logf(&format!("notebook roots: {err}"));
                HashSet::new()
            }
        }
    }

    pub async fn is_notebook_root(&self, root: &str) -> bool {
        self.notebook_roots().await.contains(root)
    }

    /// What the watch of a folder reports: files that changed below the root, by another hand than attn's.
    pub async fn root_changed(self: &Arc<Self>, root: &str, paths: &[String]) {
        let in_notebook = self.is_notebook_root(root).await;
        if in_notebook {
            if self.role.active() {
                self.merge_attn_doc_conflicts(root, paths).await;
            }
            self.live_doc_files_changed(root, paths).await;
        } else {
            self.notify_open_local_live_docs(root, paths).await;
        }
        self.broadcast_fs_changed(root, "external", paths).await;
        if in_notebook {
            self.open_documents.sync.tell_changed();
        }
        if in_notebook && self.role.active() {
            self.seed_files_changed(paths).await;
        }
    }

    /// The root, and whether anything was made in it.
    pub async fn ensure_notebook_scaffold(
        self: &Arc<Self>,
        profile_id: &str,
    ) -> Result<(String, bool), String> {
        let store = self.notebook_store_for(profile_id).await?;
        let root = store.root().to_owned();
        let scaffold = move |fs: &Fs| {
            let (made, done) = store.ensure_scaffold(fs);
            let paths: Vec<String> = made.iter().map(|write| write.rel.clone()).collect();
            ((paths, done), made)
        };
        let (made, done) = self.mutate_root(&root, scaffold).await;
        if !made.is_empty() {
            self.broadcast_fs_changed(&root, "agent", &made).await;
            self.ensure_notebook_watcher(&root).await;
        }
        done?;
        Ok((root, !made.is_empty()))
    }

    pub async fn session_notebook_profile(&self, session: &str) -> Result<ProfileID, String> {
        let session = session.trim();
        if !self.enrollment_status().is_outpost() {
            return self.caller_profile(session).await;
        }
        if session.is_empty() {
            return Err("on an outpost the Notebook belongs to the calling session's profile; run this inside an attn session".to_owned());
        }
        let profile = self.store.session_profile_id(session).await;
        profile.map_err(|err| err.to_string())
    }

    pub async fn send_notebook_backlinks(
        self: Arc<Self>,
        from: From<Self>,
        msg: NotebookBacklinksMessage,
    ) {
        let mut answer = NotebookBacklinksResultMessage {
            request_id: msg.request_id.unwrap_or_default(),
            ..NotebookBacklinksResultMessage::default()
        };
        match self.notebook_backlinks(&from.profile, msg.path).await {
            Ok(entries) => {
                let entries: Vec<_> = entries.into_iter().map(wire).collect();
                (answer.success, answer.entries) = (true, (!entries.is_empty()).then_some(entries));
            }
            Err(err) => answer.error = Some(err),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn notebook_backlinks(
        self: &Arc<Self>,
        profile_id: &str,
        path: String,
    ) -> Result<Vec<Entry>, String> {
        let store = self.notebook_store_for(profile_id).await?;
        files::outside(move |fs| store.backlinks(fs, &path)).await
    }
}
