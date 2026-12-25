use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_documents::notebook::{self, Entry, Store};
use attn_foundation::{config, setting};
use attn_protocol::{NotebookBacklinksMessage, NotebookBacklinksResultMessage, NotebookEntry};
use attn_rt::files::{self, Fs};
use attn_rt::golang::{filepath, quote};
use attn_rt::receive::From;
use parking_lot::Mutex;

use crate::daemon::Daemon;

#[derive(Default)]
pub struct Notebooks {
    stores: Mutex<HashMap<String, Arc<Store>>>,
}

/// Whether a path relative to a folder names something below it.
pub fn is_within(rel: &str) -> bool {
    rel != "." && rel != ".." && !rel.starts_with("../")
}

pub fn expand_notebook_root(configured: &str) -> Result<String, String> {
    if configured.contains('\n') {
        return Err(format!(
            "{} has a line break, which a Notebook folder path cannot hold",
            quote(configured)
        ));
    }
    if let Some(rest) = configured.strip_prefix("~/") {
        let home = config::user_home_dir()
            .ok_or("resolve home directory: $HOME is not defined".to_owned())?;
        return Ok(filepath::join(&[&home, rest]));
    }
    Ok(filepath::clean(configured))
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
            let home = match status.home_name.as_str() {
                "" => status.copied_from(),
                name => name,
            };
            return Err(format!(
                "{home} has not sent the Notebook folder for profile {profile_id} yet"
            ));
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
        let configured = self.store.profile_setting(profile_id, key).await;
        configured.trim().to_owned()
    }

    pub async fn notebook_roots(&self) -> HashSet<String> {
        if self.enrollment_status().is_outpost() {
            return HashSet::new();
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
        if in_notebook && self.role.active() {
            self.seed_files_changed(paths).await;
        }
    }

    /// The root, and whether anything was made in it.
    #[expect(
        dead_code,
        reason = "the commands and watches of files are not converted"
    )]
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

    pub async fn session_notebook_profile(&self, session: &str) -> Result<String, String> {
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
