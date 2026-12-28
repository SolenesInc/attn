use std::collections::HashMap;
use std::time::SystemTime;

use attn_foundation::protocol::timestamp_time;
use attn_rt::bus::Event;
use attn_rt::gojson::{self, is_default};
use attn_rt::golang::{self, rfc3339_local};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::files::Files;
use crate::following::{Following, WaitingJob};
use crate::saved_checkouts::mark_saved_checkout_removed;
use crate::sql::{Row, Sql};
use crate::store::Store;

pub const WORKTREE_ORIGIN_ATTN: &str = "attn";
pub const WORKTREE_ORIGIN_GIT: &str = "git";

/// Nothing is decided.
pub const WORKTREE_SWEEP_UNKNOWN: &str = "";
pub const WORKTREE_SWEEP_SCHEDULED: &str = "scheduled";
pub const WORKTREE_SWEEP_PINNED: &str = "pinned";
pub const WORKTREE_SWEEP_KEPT_DIRTY: &str = "kept_dirty";
pub const WORKTREE_SWEEP_KEPT_UNMERGED: &str = "kept_unmerged";
pub const WORKTREE_SWEEP_KEPT_UNPUSHED: &str = "kept_unpushed";
pub const WORKTREE_SWEEP_KEPT_DETACHED: &str = "kept_detached";
pub const WORKTREE_SWEEP_KEPT_LIVE_SESSION: &str = "kept_live_session";
pub const WORKTREE_SWEEP_KEPT_OPEN_SEED: &str = "kept_open_seed";
pub const WORKTREE_SWEEP_KEPT_STALE: &str = "kept_stale";
pub const WORKTREE_SWEEP_KEPT_UNSAVEABLE: &str = "kept_unsaveable";
pub const WORKTREE_SWEEP_KEPT_IN_USE: &str = "kept_in_use";
pub const WORKTREE_SWEEP_KEPT_OUTSIDE_ATTN: &str = "kept_outside_attn";
pub const WORKTREE_SWEEP_REMOVED: &str = "removed";

pub const MERGED_SIGNAL_PULL_REQUEST: &str = "pull_request";
pub const MERGED_SIGNAL_ANCESTOR: &str = "ancestor";
pub const MERGED_SIGNAL_TREE: &str = "tree";
pub const MERGED_SIGNAL_PATCH: &str = "patch";

/// The plugins that set the checkout up, or None when that is not known.
pub type SetupPlugins = Option<Vec<String>>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Worktree {
    pub path: String,
    pub branch: String,
    pub main_repo: String,
    pub created_at: Option<SystemTime>,
    pub origin: String,
    pub pinned_at: String,

    pub observed_at: String,
    pub head_sha: String,
    pub detached: bool,
    pub dirty: bool,
    pub dirty_files: i64,
    pub stashes: i64,
    pub unpushed: i64,
    pub merged_signal: String,
    pub prunable: bool,
    pub last_activity_at: String,
    pub refresh_error: String,

    pub sweep_status: String,
    pub sweep_reason: String,
    pub sweep_at: String,

    pub setup: SetupPlugins,
}

impl Worktree {
    pub fn pinned(&self) -> bool {
        !self.pinned_at.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorktreeObservation {
    pub branch: String,
    pub head_sha: String,
    pub detached: bool,
    pub dirty: bool,
    pub dirty_files: i64,
    pub stashes: i64,
    pub unpushed: i64,
    pub merged_signal: String,
    pub prunable: bool,
    pub last_activity_at: Option<SystemTime>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorktreeSweepLogEntry {
    pub id: String,
    pub path: String,
    pub main_repo: String,
    #[serde(skip_serializing_if = "is_default")]
    pub branch: String,
    pub action: String,
    #[serde(skip_serializing_if = "is_default")]
    pub reason: String,
    pub at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RepoIntegrationBranch {
    pub main_repo: String,
    pub branch: String,
    pub source: String,
    pub resolved_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MergedBranch {
    pub branch: String,
    #[serde(skip_serializing_if = "is_default")]
    pub merged_at: String,
    #[serde(skip_serializing_if = "is_default")]
    pub number: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub url: String,
    #[serde(skip_serializing_if = "is_default")]
    pub head_sha: String,
}

const COLUMNS: &str = "path, branch, main_repo, created_at, origin, pinned_at,
	observed_at, head_sha, detached, dirty, dirty_files, stashes, unpushed, merged_signal,
	prunable, last_activity_at, sweep_status, sweep_reason, sweep_at, refresh_error, setup_plugins";

/// Go's WorktreeSetup.column.
pub(crate) fn setup_column(setup: &SetupPlugins) -> Result<Option<String>> {
    Ok(setup.as_ref().map(golang::json).transpose()?)
}

pub(crate) fn read_setup(column: Option<String>) -> Result<SetupPlugins> {
    let read = |text: String| gojson::parse::<Option<Vec<String>>>(text.as_bytes());
    let plugins = column.map(read).transpose()?;
    Ok(plugins.map(Option::unwrap_or_default))
}

/// The text of a moment that Go formats as it is, so that its zero time is written too.
fn written(at: Option<SystemTime>) -> String {
    match at {
        Some(at) => rfc3339_local(at),
        None => golang::rfc3339(golang::zero_time()),
    }
}

/// None for a row that Go passes over.
fn worktree(row: &Row) -> rusqlite::Result<Option<Worktree>> {
    let read = || -> rusqlite::Result<(Worktree, Option<String>)> {
        let worktree = Worktree {
            path: row.get(0)?,
            branch: row.get(1)?,
            main_repo: row.get(2)?,
            created_at: timestamp_time(&row.get::<String>(3)?),
            origin: row.get(4)?,
            pinned_at: row.get(5)?,
            observed_at: row.get(6)?,
            head_sha: row.get(7)?,
            detached: row.get(8)?,
            dirty: row.get(9)?,
            dirty_files: row.get(10)?,
            stashes: row.get(11)?,
            unpushed: row.get(12)?,
            merged_signal: row.get(13)?,
            prunable: row.get(14)?,
            last_activity_at: row.get(15)?,
            sweep_status: row.get(16)?,
            sweep_reason: row.get(17)?,
            sweep_at: row.get(18)?,
            refresh_error: row.get(19)?,
            setup: None,
        };
        Ok((worktree, row.get(20)?))
    };
    let Ok((worktree, setup)) = read() else {
        return Ok(None);
    };
    let setup = read_setup(setup).ok();
    Ok(setup.map(|setup| Worktree { setup, ..worktree }))
}

fn sweep_log_entry(row: &Row) -> rusqlite::Result<WorktreeSweepLogEntry> {
    Ok(WorktreeSweepLogEntry {
        id: row.get(0)?,
        path: row.get(1)?,
        main_repo: row.get(2)?,
        branch: row.get(3)?,
        action: row.get(4)?,
        reason: row.get(5)?,
        at: row.get(6)?,
    })
}

fn remove_worktree(tx: &Connection, path: &str) -> Result<()> {
    tx.exec("DELETE FROM worktrees WHERE path = ?", [path])?;
    Ok(())
}

fn add_worktree(tx: &Connection, worktree: &Worktree) -> Result<()> {
    tx.exec(
        "INSERT INTO worktrees (path, branch, main_repo, created_at, origin, pinned_at, setup_plugins)
		VALUES (?1, ?2, ?3, ?4, ?5, CASE WHEN ?5 = ?6 THEN COALESCE((SELECT pinned_at FROM forgotten_worktree_pins WHERE path = ?1), '') ELSE '' END, ?7)
		ON CONFLICT(path) DO UPDATE SET
			branch = excluded.branch,
			main_repo = excluded.main_repo,
			setup_plugins = COALESCE(excluded.setup_plugins, worktrees.setup_plugins)",
        params![
            worktree.path,
            worktree.branch,
            worktree.main_repo,
            written(worktree.created_at),
            worktree.origin,
            WORKTREE_ORIGIN_GIT,
            setup_column(&worktree.setup)?,
        ],
    )?;
    let forget = "DELETE FROM forgotten_worktree_pins WHERE path = ?";
    tx.exec(forget, [&worktree.path])?;
    Ok(())
}

fn forget_worktree_repository(tx: &Connection, main_repo: &str) -> Result<()> {
    for statement in [
        "INSERT INTO forgotten_worktree_pins (path, main_repo, pinned_at)
			SELECT path, main_repo, pinned_at FROM worktrees WHERE main_repo = ? AND pinned_at != ''
			ON CONFLICT(path) DO UPDATE SET main_repo = excluded.main_repo, pinned_at = excluded.pinned_at",
        "DELETE FROM worktrees WHERE main_repo = ?",
        "DELETE FROM monitored_worktree_repositories WHERE main_repo = ?",
    ] {
        tx.exec(statement, [main_repo])?;
    }
    Ok(())
}

impl Files<'_> {
    fn worktrees(&self, only: &str, of: impl rusqlite::Params) -> Result<Vec<Worktree>> {
        let query = format!("SELECT {COLUMNS} FROM worktrees {only}");
        let rows = self.machine().all(&query, of, worktree)?;
        Ok(rows.into_iter().flatten().collect())
    }

    fn sweep_log(&self, main_repo: &str, limit: i64) -> Result<(Vec<WorktreeSweepLogEntry>, i64)> {
        let mut only = "";
        let mut of: Vec<&dyn rusqlite::ToSql> = Vec::new();
        if !main_repo.is_empty() {
            only = " WHERE main_repo = ?";
            of.push(&main_repo);
        }
        let count = format!("SELECT COUNT(*) FROM worktree_sweep_log{only}");
        let total: i64 = self.machine().value(&count, &*of)?;
        of.push(&limit);
        let entries = self.machine().readable(
            &format!(
                "SELECT id, path, main_repo, branch, action, reason, at
		FROM worktree_sweep_log{only}
		ORDER BY at DESC, id DESC LIMIT ?"
            ),
            &*of,
            sweep_log_entry,
        )?;
        let omitted = total - entries.len() as i64;
        Ok((entries, omitted.max(0)))
    }
}

/// What is saved once the folder of a worktree is gone.
pub struct WorktreeRemoval {
    pub path: String,
    /// Of the save that holds its files, when attn made one.
    pub generation: Option<String>,
    pub facts: Vec<Event>,
    pub job: WaitingJob,
}

#[derive(Debug, Default)]
pub struct WorktreeRemoved {
    /// The refs of the older saves that this one replaces.
    pub superseded: Vec<String>,
    /// False while the job waits, because the home that is moving takes none.
    pub queued: bool,
}

impl Store {
    /// Saves in one transaction that the worktree is gone, that its save is all there is of it, and the job that must follow.
    pub async fn finish_worktree_removal(
        &self,
        removal: WorktreeRemoval,
        now: SystemTime,
    ) -> Result<WorktreeRemoved> {
        let finish = move |files: &mut Files| {
            let WorktreeRemoval {
                path,
                generation,
                facts,
                job,
            } = removal;
            let superseded = files.under_machine_lock(|| {
                files.save_with_following(|tx| {
                    let superseded = match generation {
                        Some(generation) => mark_saved_checkout_removed(tx, &generation, now)?,
                        None => Vec::new(),
                    };
                    remove_worktree(tx, &path)?;
                    let following = Following {
                        facts,
                        jobs: vec![job],
                    };
                    Ok((superseded, following))
                })
            })?;
            Ok(WorktreeRemoved {
                superseded,
                queued: files.carry_following(),
            })
        };
        self.0.locked(finish).await
    }

    /// A change of the machine's worktrees, saved together with the facts about it. False when it was not saved.
    async fn change_worktree(
        &self,
        doing: String,
        facts: Vec<Event>,
        change: impl FnOnce(&Connection) -> Result<()> + Send + 'static,
    ) -> bool {
        let without_facts = facts.is_empty();
        let save = move |files: &Files| {
            files
                .under_machine_lock(|| files.save_with_following(|tx| Ok((change(tx)?, facts))))?;
            if !without_facts {
                files.carry_following();
            }
            Ok(true)
        };
        let changed = match without_facts {
            true => self.0.unlocked_write(save).await,
            false => self.0.locked(move |files| save(files)).await,
        };
        self.0.or_log(doing, changed)
    }

    /// False when it was not saved. A worktree that is known already keeps what else is known of it.
    pub async fn add_worktree(&self, worktree: Worktree, facts: Vec<Event>) -> bool {
        let doing = format!("add worktree {}", worktree.path);
        self.change_worktree(doing, facts, move |tx| add_worktree(tx, &worktree))
            .await
    }

    pub async fn remove_worktree(&self, path: &str, facts: Vec<Event>) -> bool {
        let doing = format!("remove worktree {path}");
        let path = path.to_string();
        self.change_worktree(doing, facts, move |tx| remove_worktree(tx, &path))
            .await
    }

    async fn query_worktrees(&self, only: &'static str, of: Vec<String>) -> Vec<Worktree> {
        let read = move |files: &Files| files.worktrees(only, rusqlite::params_from_iter(of));
        self.0.machine_read(read).await.unwrap_or_default()
    }

    pub async fn worktree(&self, path: &str) -> Option<Worktree> {
        let found = self.query_worktrees("WHERE path = ?", vec![path.into()]);
        found.await.pop()
    }

    pub async fn worktrees_of_repo(&self, main_repo: &str) -> Vec<Worktree> {
        let only = "WHERE main_repo = ? ORDER BY path";
        self.query_worktrees(only, vec![main_repo.into()]).await
    }

    pub async fn worktrees(&self) -> Vec<Worktree> {
        self.query_worktrees("ORDER BY main_repo, path", Vec::new())
            .await
    }

    pub async fn monitor_worktree_repository(&self, main_repo: &str) {
        let query = "INSERT INTO monitored_worktree_repositories (main_repo) VALUES (?) ON CONFLICT DO NOTHING";
        self.0.machine_run(query, [main_repo.to_string()]).await;
    }

    /// The pins of its worktrees are kept for when git lists them again.
    pub async fn forget_worktree_repository(&self, main_repo: &str, facts: Vec<Event>) {
        let doing = format!("forget worktree repository {main_repo}");
        let main_repo = main_repo.to_string();
        let forget = move |tx: &Connection| forget_worktree_repository(tx, &main_repo);
        self.change_worktree(doing, facts, forget).await;
    }

    pub async fn discard_forgotten_worktree_pins(&self, main_repo: &str) {
        let query = "DELETE FROM forgotten_worktree_pins WHERE main_repo = ?";
        self.0.machine_run(query, [main_repo.to_string()]).await;
    }

    pub async fn monitored_worktree_repositories(&self) -> Vec<String> {
        let read = |files: &Files| {
            let query = "SELECT main_repo FROM monitored_worktree_repositories ORDER BY main_repo";
            Ok(files.machine().readable(query, [], |row| row.get(0))?)
        };
        self.0.machine_read(read).await.unwrap_or_default()
    }

    /// What git's list of worktrees says of one.
    pub async fn apply_worktree_inventory(
        &self,
        path: &str,
        branch: &str,
        head: &str,
        detached: bool,
        prunable: bool,
    ) {
        let [path, branch, head] = [path, branch, head].map(str::to_string);
        self.0.machine_run(
            "UPDATE worktrees SET branch = ?, head_sha = ?, detached = ?, prunable = ? WHERE path = ?",
            (branch, head, detached, prunable, path),
        ).await;
    }

    pub async fn record_worktree_observation(
        &self,
        path: &str,
        seen: WorktreeObservation,
        now: SystemTime,
    ) {
        let last_activity = seen.last_activity_at.map(rfc3339_local);
        self.0
            .machine_run(
                "UPDATE worktrees SET
			branch = ?, head_sha = ?, detached = ?, dirty = ?, dirty_files = ?, stashes = ?,
			unpushed = ?, merged_signal = ?, prunable = ?, last_activity_at = ?,
			observed_at = ?, refresh_error = ?
		WHERE path = ?",
                (
                    seen.branch,
                    seen.head_sha,
                    seen.detached,
                    seen.dirty,
                    seen.dirty_files,
                    seen.stashes,
                    seen.unpushed,
                    seen.merged_signal,
                    seen.prunable,
                    last_activity.unwrap_or_default(),
                    rfc3339_local(now),
                    "",
                    path.to_string(),
                ),
            )
            .await;
    }

    pub async fn record_worktree_refresh_error(&self, path: &str, message: &str) {
        let query = "UPDATE worktrees SET refresh_error = ? WHERE path = ?";
        self.0
            .machine_run(query, [message.to_string(), path.to_string()])
            .await;
    }

    pub async fn set_worktree_sweep(
        &self,
        path: &str,
        status: &str,
        reason: &str,
        at: Option<SystemTime>,
        facts: impl FnOnce(&Worktree) -> Vec<Event> + Send + 'static,
    ) -> Option<Worktree> {
        let [path, status, reason] = [path, status, reason].map(str::to_string);
        let at = at.map(rfc3339_local).unwrap_or_default();
        let set = move |files: &mut Files| {
            let found = files.under_machine_lock(|| {
                files.save_with_following(|tx| {
                    tx.exec(
                        "UPDATE worktrees SET sweep_status = ?, sweep_reason = ?, sweep_at = ? WHERE path = ?",
                        [&status, &reason, &at, &path],
                    )?;
                    let found = files.worktrees("WHERE path = ?", [&path])?.pop();
                    let facts = found.as_ref().map(facts).unwrap_or_default();
                    Ok((found, facts))
                })
            })?;
            files.carry_following();
            Ok(found)
        };
        self.0
            .or_log("set worktree sweep", self.0.locked(set).await)
    }

    /// False for a worktree that nobody knows.
    pub async fn set_worktree_pin(&self, path: &str, pinned: bool, now: SystemTime) -> bool {
        let at = match pinned {
            true => rfc3339_local(now),
            false => String::new(),
        };
        let path = path.to_string();
        let pin = move |files: &Files| {
            let query = "UPDATE worktrees SET pinned_at = ? WHERE path = ?";
            Ok(files.machine().exec(query, [at, path])? > 0)
        };
        self.0.machine_locked(pin).await.unwrap_or_default()
    }

    /// The id of the entry, which is a new one unless the entry brings it.
    pub async fn append_worktree_sweep_log(
        &self,
        entry: WorktreeSweepLogEntry,
        now: SystemTime,
        facts: Vec<Event>,
    ) -> String {
        let id = match entry.id.is_empty() {
            true => uuid::Uuid::new_v4().to_string(),
            false => entry.id,
        };
        let at = match entry.at.is_empty() {
            true => golang::rfc3339_nano_local(now),
            false => entry.at,
        };
        let row = [
            id.clone(),
            entry.path,
            entry.main_repo,
            entry.branch,
            entry.action,
            entry.reason,
            at,
        ];
        let append = move |tx: &Connection| {
            tx.exec(
                "INSERT OR REPLACE INTO worktree_sweep_log (id, path, main_repo, branch, action, reason, at)
		VALUES (?, ?, ?, ?, ?, ?, ?)",
                row,
            )?;
            Ok(())
        };
        self.change_worktree("append worktree sweep log".into(), facts, append)
            .await;
        id
    }

    /// The newest entries, of one repository or of all, and how many more there are.
    pub async fn worktree_sweep_log(
        &self,
        main_repo: &str,
        limit: i64,
    ) -> (Vec<WorktreeSweepLogEntry>, i64) {
        let main_repo = main_repo.to_string();
        let read = move |files: &Files| files.sweep_log(&main_repo, limit);
        self.0.machine_read(read).await.unwrap_or_default()
    }

    /// Whether the sweep has removed a worktree for being idle alone. Its reasons for merged ones start with "merged (".
    pub async fn sweep_removed_an_unmerged_worktree(&self) -> bool {
        let read = |files: &Files| {
            let query = "SELECT EXISTS (SELECT 1 FROM worktree_sweep_log
		WHERE action = 'removed' AND reason LIKE 'idle %')";
            Ok(files.machine().value(query, [])?)
        };
        self.0.machine_read(read).await.unwrap_or_default()
    }

    pub async fn set_repo_integration_branch(
        &self,
        main_repo: &str,
        branch: &str,
        source: &str,
        now: SystemTime,
    ) {
        let [main_repo, branch, source] = [main_repo, branch, source].map(str::to_string);
        self.0
            .machine_run(
                "INSERT OR REPLACE INTO repo_integration_branches (main_repo, branch, source, resolved_at)
		VALUES (?, ?, ?, ?)",
                [main_repo, branch, source, rfc3339_local(now)],
            )
            .await;
    }

    pub async fn repo_integration_branch(&self, main_repo: &str) -> Option<RepoIntegrationBranch> {
        let main_repo = main_repo.to_string();
        let read = move |files: &Files| {
            let branch = files.machine().one(
                "SELECT main_repo, branch, source, resolved_at
		FROM repo_integration_branches WHERE main_repo = ?",
                [main_repo],
                |row| {
                    Ok(RepoIntegrationBranch {
                        main_repo: row.get(0)?,
                        branch: row.get(1)?,
                        source: row.get(2)?,
                        resolved_at: row.get(3)?,
                    })
                },
            )?;
            Ok(branch)
        };
        self.0.machine_read(read).await.ok()
    }

    pub async fn record_repo_merged_branches(
        &self,
        main_repo: &str,
        branches: Vec<MergedBranch>,
        now: SystemTime,
    ) {
        if branches.is_empty() {
            return;
        }
        let (main_repo, seen) = (main_repo.to_string(), rfc3339_local(now));
        let record = move |files: &Files| {
            for branch in branches.iter().filter(|branch| !branch.branch.is_empty()) {
                files.machine_exec_log(
                    "INSERT OR REPLACE INTO repo_merged_branches (main_repo, branch, merged_at, number, url, head_sha, observed_at)
			VALUES (?, ?, ?, ?, ?, ?, ?)",
                    params![
                        main_repo,
                        branch.branch,
                        branch.merged_at,
                        branch.number,
                        branch.url,
                        branch.head_sha,
                        seen
                    ],
                );
            }
            Ok(())
        };
        let recorded = self.0.machine_locked(record).await;
        self.0.or_log("machine exec error", recorded);
    }

    /// The merged branches of a repository, by their names.
    pub async fn repo_merged_branches(&self, main_repo: &str) -> HashMap<String, MergedBranch> {
        let main_repo = main_repo.to_string();
        let read = move |files: &Files| {
            let branch = |row: &Row| {
                Ok(MergedBranch {
                    branch: row.get(0)?,
                    merged_at: row.get(1)?,
                    number: row.get(2)?,
                    url: row.get(3)?,
                    head_sha: row.get(4)?,
                })
            };
            let query = "SELECT branch, merged_at, number, url, head_sha
		FROM repo_merged_branches WHERE main_repo = ?";
            Ok(by_name(files.machine().readable(
                query,
                [main_repo],
                branch,
            )?))
        };
        self.0.machine_read(read).await.unwrap_or_default()
    }

    pub async fn merged_session_pull_request_branches(&self) -> HashMap<String, MergedBranch> {
        let read = |files: &Files| {
            let branch = |row: &Row| {
                Ok(MergedBranch {
                    branch: row.get(0)?,
                    number: row.get(1)?,
                    url: row.get(2)?,
                    head_sha: row.get(3)?,
                    ..MergedBranch::default()
                })
            };
            let query = "SELECT head_branch, number, url, head_sha FROM session_pull_requests
		WHERE state = 'merged' AND head_branch != ''";
            Ok(by_name(files.home().readable(query, [], branch)?))
        };
        self.0.read(read).await.unwrap_or_default()
    }
}

fn by_name(branches: Vec<MergedBranch>) -> HashMap<String, MergedBranch> {
    let named = branches
        .into_iter()
        .map(|branch| (branch.branch.clone(), branch));
    named.collect()
}
