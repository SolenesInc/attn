//! The recent locations of store.go.

use std::collections::BTreeMap;
use std::task::Poll;
use std::time::{Duration, SystemTime};

use attn_git::git::main_repo_from_worktree;
use attn_protocol::RecentLocation;
use attn_rt::files::{self, Fs};
use attn_rt::golang::{filepath, parse_rfc3339, rfc3339_local};
use rusqlite::params;

use crate::error::Result;
use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;

const DEFAULT_LIMIT: usize = 20;
const HOUR: Duration = Duration::from_hours(1);

/// The folder that stands for the path, and its repository: the main repository when the path is in a linked worktree.
fn recent_location_target(fs: &Fs, path: &str) -> (String, String) {
    let mut dir = filepath::clean(path);
    loop {
        if fs.symlink_metadata(filepath::join(&[&dir, ".git"])).is_ok() {
            return match main_repo_from_worktree(fs, &dir) {
                Some(main_repo) => (main_repo.clone(), main_repo),
                None => (path.into(), dir),
            };
        }
        let parent = filepath::dir(&dir);
        if parent == dir {
            return (path.into(), String::new());
        }
        dir = parent;
    }
}

fn frecency(location: &RecentLocation, now: SystemTime) -> f64 {
    let age = parse_rfc3339(&location.last_seen).map(|at| now.duration_since(at));
    let weight = match age.map(std::result::Result::unwrap_or_default) {
        Some(age) if age < HOUR => 4.0,
        Some(age) if age < 24 * HOUR => 2.0,
        Some(age) if age < 7 * 24 * HOUR => 0.5,
        _ => 0.25,
    };
    location.use_count as f64 * weight
}

fn some_text(text: String) -> Option<String> {
    Some(text).filter(|text| !text.is_empty())
}

/// One location for each folder that is there, and the paths of this machine that are gone.
fn merged(fs: &Fs, stored: Vec<RecentLocation>) -> (Vec<RecentLocation>, Vec<String>) {
    let mut gone = Vec::new();
    let mut merged: BTreeMap<(Option<String>, String), RecentLocation> = BTreeMap::new();
    for mut location in stored {
        if location.host.is_none() {
            let there = fs.metadata(&location.path);
            if there.is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound) {
                gone.push(location.path);
                continue;
            }
            let (path, repo_root) = recent_location_target(fs, &location.path);
            (location.path, location.repo_root) = (path, some_text(repo_root));
        }
        let key = (location.host.clone(), location.path.clone());
        match merged.get_mut(&key) {
            Some(known) => {
                known.use_count += location.use_count;
                if location.last_seen > known.last_seen {
                    known.last_seen = location.last_seen;
                }
            }
            None => {
                merged.insert(key, location);
            }
        }
    }
    (merged.into_values().collect(), gone)
}

impl Files<'_> {
    fn recent_locations(&self, profile: &str, home_only: bool) -> Result<Vec<RecentLocation>> {
        let machine = &self.store.machine_id;
        let rows = self.home().readable(
            "SELECT host, path, COALESCE(repo_root, ''), last_seen, use_count
				FROM recent_locations
				WHERE (?1 = '' OR profile_id = ?1) AND (host = ?2 OR NOT ?3)",
            params![profile, machine, home_only],
            |row| {
                let location = RecentLocation {
                    host: some_text(self.wire_host(row.get(0)?)),
                    path: row.get(1)?,
                    repo_root: some_text(row.get(2)?),
                    last_seen: row.get(3)?,
                    use_count: row.get(4)?,
                };
                Ok(location)
            },
        )?;
        Ok(rows)
    }

    fn forget_recent_locations(&self, profile: &str, paths: &[String]) {
        let (home, machine) = (self.home(), &self.store.machine_id);
        for path in paths {
            if profile.is_empty() {
                let query = "DELETE FROM recent_locations WHERE host = ? AND path = ?";
                self.exec_log(home, query, [machine, path]);
            } else {
                let query =
                    "DELETE FROM recent_locations WHERE profile_id = ? AND host = ? AND path = ?";
                self.exec_log(home, query, [profile, machine, path]);
            }
        }
    }
}

impl Store {
    /// A path of this machine is saved as the main repository when it is in a linked worktree, and its `repo_root` is
    /// found anew at each read.
    pub async fn upsert_recent_location(
        &self,
        profile: &str,
        host: &str,
        path: &str,
        repo_root: &str,
    ) {
        if profile.is_empty() {
            return;
        }
        let [profile, host, mut path, mut repo_root] =
            [profile, host, path, repo_root].map(str::to_string);
        if host == self.0.machine_id {
            path = files::outside(move |fs| recent_location_target(fs, &path).0).await;
            repo_root = String::new();
        }
        let upsert = move |files: &mut Files| {
            let now = rfc3339_local(files.store.clock.wall());
            files.exec_log(
                files.home(),
                "INSERT INTO recent_locations (profile_id, host, path, repo_root, last_seen, use_count)
		VALUES (?, ?, ?, NULLIF(?, ''), ?, 1)
		ON CONFLICT(profile_id, host, path) DO UPDATE SET
			repo_root = excluded.repo_root,
			last_seen = excluded.last_seen,
			use_count = use_count + 1",
                [profile, host, path, repo_root, now],
            );
            Ok(())
        };
        self.0.or_log("exec error", self.0.locked(upsert).await);
    }

    /// The profile's locations, the most used of late first. A limit of 0 is 20.
    pub async fn recent_locations(
        &self,
        profile: &str,
        limit: usize,
        home_only: bool,
    ) -> Vec<RecentLocation> {
        match profile.is_empty() {
            true => Vec::new(),
            false => self.get_recent_locations(profile, limit, home_only).await,
        }
    }

    /// Those of every profile.
    pub async fn all_recent_locations(&self, limit: usize, home_only: bool) -> Vec<RecentLocation> {
        self.get_recent_locations("", limit, home_only).await
    }

    async fn get_recent_locations(
        &self,
        profile: &str,
        limit: usize,
        home_only: bool,
    ) -> Vec<RecentLocation> {
        let of = profile.to_string();
        let read = move |files: &Files| files.recent_locations(&of, home_only);
        let Ok(stored) = self.0.read(read).await else {
            return Vec::new();
        };
        let (mut found, gone) = files::outside(move |fs| merged(fs, stored)).await;
        let now = self.0.clock.wall();
        found.sort_by(|a, b| {
            frecency(b, now)
                .total_cmp(&frecency(a, now))
                .then_with(|| b.last_seen.cmp(&a.last_seen))
                .then_with(|| a.path.cmp(&b.path))
                .then_with(|| a.host.cmp(&b.host))
        });
        found.truncate(match limit {
            0 => DEFAULT_LIMIT,
            limit => limit,
        });
        if !gone.is_empty() {
            self.queue_forgetting(profile.into(), gone).await;
        }
        found
    }

    /// Queues it and does not wait for it, as Go leaves it to a goroutine. A queued job runs without its caller. When the
    /// queue is full nothing is forgotten, and the next read asks for it again.
    async fn queue_forgetting(&self, profile: String, gone: Vec<String>) {
        let forget = move |files: &mut Files| {
            files.forget_recent_locations(&profile, &gone);
            Ok(())
        };
        let mut forgetting = std::pin::pin!(self.0.locked(forget));
        std::future::poll_fn(|cx| {
            let _ = forgetting.as_mut().poll(cx);
            Poll::Ready(())
        })
        .await;
    }
}
