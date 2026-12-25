use std::collections::HashMap;

use attn_git::git::expand_path;
use attn_rt::files;
use attn_rt::golang::filepath::{clean, eval_symlinks};
use parking_lot::Mutex;

use super::checkout_coordinator::{canonical, path_at_or_below};
use crate::daemon::Daemon;

/// Go's machine.normalize for this machine: "" for nothing.
pub async fn normalized(path: &str) -> String {
    match path.trim() {
        "" => String::new(),
        path => canonical(path).await,
    }
}

/// Where the folders that sessions worked in really are. One that is not there is asked for again each time.
#[derive(Default)]
pub struct SessionDirectories(Mutex<HashMap<String, String>>);

impl SessionDirectories {
    pub async fn canonical(&self, raw: &str) -> String {
        let raw = raw.trim();
        if raw.is_empty() {
            return String::new();
        }
        if let Some(known) = self.0.lock().get(raw) {
            return known.clone();
        }
        let named = expand_path(raw);
        let resolved = files::outside(move |fs| eval_symlinks(fs, &named)).await;
        match resolved {
            Ok(resolved) => {
                let path = clean(&resolved);
                self.0.lock().insert(raw.into(), path.clone());
                path
            }
            Err(_) => canonical(raw).await,
        }
    }
}

/// The profiles that made worktrees since the daemon started.
#[derive(Default)]
pub struct WorktreeCreators(Mutex<Creators>);

#[derive(Default)]
struct Creators {
    by_path: HashMap<String, String>,
    by_repo: HashMap<String, Vec<String>>,
}

impl WorktreeCreators {
    pub async fn record(&self, main_repo: &str, path: &str, profile: &str) {
        let profile = profile.trim();
        if profile.is_empty() {
            return;
        }
        let (path, repo) = (normalized(path).await, normalized(main_repo).await);
        let mut creators = self.0.lock();
        if !path.is_empty() {
            creators.by_path.insert(path, profile.into());
        }
        if !repo.is_empty() {
            let owners = creators.by_repo.entry(repo).or_default();
            if !owners.iter().any(|owner| owner == profile) {
                owners.push(profile.into());
            }
        }
    }

    fn of_path(&self, path: &str) -> String {
        let creators = self.0.lock();
        creators.by_path.get(path).cloned().unwrap_or_default()
    }

    fn of_repo(&self, repo: &str) -> Vec<String> {
        let creators = self.0.lock();
        creators.by_repo.get(repo).cloned().unwrap_or_default()
    }

    pub fn forget_profile(&self, profile: &str) {
        let mut creators = self.0.lock();
        creators.by_path.retain(|_, owner| owner != profile);
        creators.by_repo.retain(|_, owners| {
            owners.retain(|owner| owner != profile);
            !owners.is_empty()
        });
    }
}

#[derive(Default)]
struct Owners(Vec<String>);

impl Owners {
    fn add(&mut self, profile: &str) {
        let profile = profile.trim();
        if !profile.is_empty() && !self.0.iter().any(|owner| owner == profile) {
            self.0.push(profile.into());
        }
    }
}

impl Daemon {
    /// Remembers who made a worktree on this machine. An empty host is this machine.
    pub async fn record_local_worktree_creator(
        &self,
        host: &str,
        main_repo: &str,
        path: &str,
        profile: &str,
    ) {
        if profile.is_empty() || !self.is_here(host) {
            return;
        }
        let known = self.store.worktree(path).await.map(|wt| wt.main_repo);
        let known = known.filter(|repo| !repo.is_empty());
        let repo = known.as_deref().unwrap_or(main_repo);
        let creators = &self.repositories.worktree_creators;
        creators.record(repo, path, profile).await;
    }

    /// The profiles that are told of a worktree. `requester` comes first.
    pub async fn worktree_owner_profiles(&self, path: &str, requester: &str) -> Vec<String> {
        let mut owners = Owners::default();
        owners.add(requester);
        let root = normalized(path).await;
        if root.is_empty() {
            return owners.0;
        }
        owners.add(&self.repositories.worktree_creators.of_path(&root));
        let saved = self.store.saved_checkouts_for("", &root, "").await;
        for row in saved.unwrap_or_default() {
            if row.path == root {
                owners.add(&row.owner);
            }
        }
        self.add_workers(&mut owners, &[root]).await;
        owners.0
    }

    pub async fn repo_owner_profiles(&self, repo: &str) -> Vec<String> {
        let mut owners = Owners::default();
        let repo = normalized(repo).await;
        if repo.is_empty() {
            return owners.0;
        }
        let creators = &self.repositories.worktree_creators;
        for profile in creators.of_repo(&repo) {
            owners.add(&profile);
        }
        let mut roots = vec![repo.clone()];
        for wt in self.store.worktrees_of_repo(&repo).await {
            let path = normalized(&wt.path).await;
            owners.add(&creators.of_path(&path));
            roots.push(path);
        }
        let saved = self.store.saved_checkouts(&repo).await;
        for row in saved.unwrap_or_default() {
            owners.add(&row.owner);
        }
        self.add_workers(&mut owners, &roots).await;
        owners.0
    }

    /// The profiles whose sessions work or worked in one of the folders on this machine.
    async fn add_workers(&self, owners: &mut Owners, roots: &[String]) {
        let directories = &self.repositories.session_directories;
        let within = |dir: &str| roots.iter().any(|root| path_at_or_below(dir, root));
        let uses = self.store.session_directory_uses().await;
        for of in uses.unwrap_or_default() {
            if self.is_here(&of.host) && within(&directories.canonical(&of.directory).await) {
                owners.add(&of.profile);
            }
        }
        for session in self.store.sessions("").await {
            if self.runs_here(&session).await {
                let directory = self.local_directory(&session).await;
                if within(&directories.canonical(&directory).await) {
                    owners.add(&session.profile_id);
                }
            }
        }
    }
}
